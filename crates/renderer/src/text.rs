use std::collections::HashMap;
use std::fmt;
use std::sync::Arc;

use glyphon::{
    Attrs, Buffer, Cache, Color, Family, FontSystem, Metrics, Resolution, Shaping, Style,
    SwashCache, TextArea, TextAtlas, TextBounds, TextRenderer, Viewport, Weight, Wrap, fontdb,
};
use wgpu::{Device, MultisampleState, Queue, RenderPass, TextureFormat};

use crate::scene::{Cluster, Scene};

const MAX_LAYOUTS: usize = 2048;
const MAX_RASTER_ENTRIES: usize = 4096;

// Each face is paired with its native pixel size, if it has one.
const UNSCII_16: &[u8] = include_bytes!("../../../assets/fonts/unscii/unscii-16.ttf");

const BUNDLED: [(&[u8], Option<u16>); 10] = [
    (
        include_bytes!("../../../assets/fonts/terminus/TerminusTTF-4.49.3.ttf"),
        Some(12),
    ),
    (
        include_bytes!("../../../assets/fonts/departure-mono/DepartureMono-Regular.otf"),
        Some(11),
    ),
    (
        include_bytes!("../../../assets/fonts/iosevka-term/IosevkaTerm-Regular.ttf"),
        None,
    ),
    (
        include_bytes!("../../../assets/fonts/jetbrains-mono/JetBrainsMono-Regular.ttf"),
        None,
    ),
    (
        include_bytes!("../../../assets/fonts/fira-code/FiraCode-Regular.ttf"),
        None,
    ),
    (
        include_bytes!("../../../assets/fonts/hack/Hack-Regular.ttf"),
        None,
    ),
    (
        include_bytes!("../../../assets/fonts/unscii/unscii-8.ttf"),
        Some(8),
    ),
    (UNSCII_16, Some(16)),
    (
        include_bytes!("../../../assets/fonts/vt323/VT323-Regular.ttf"),
        None,
    ),
    (
        include_bytes!("../../../assets/fonts/share-tech-mono/ShareTechMono-Regular.ttf"),
        None,
    ),
];

/// The font system, the native pixel size and the faces that need synthetic bold.
pub struct Fonts(FontSystem, Option<u16>, Vec<fontdb::ID>);

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FontError {
    pub family: String,
}

impl fmt::Display for FontError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "font family `{}` is not installed", self.family)
    }
}

impl std::error::Error for FontError {}

impl Fonts {
    pub fn system() -> Self {
        Self::system_family(None).expect("no family requested")
    }

    /// `None` selects the system monospace family. Named families prefer the bundled face.
    pub fn system_family(family: Option<&str>) -> Result<Self, FontError> {
        Self::with_family(FontSystem::new(), family)
    }

    fn with_family(fonts: FontSystem, family: Option<&str>) -> Result<Self, FontError> {
        let (locale, mut db) = fonts.into_locale_and_db();
        let mut bundled = fontdb::Database::new();
        let mut bundled_family = None;
        let mut native_size = None;
        let mut synthetic_bold = Vec::new();
        for (bytes, pixel_size) in BUNDLED {
            for id in bundled.load_font_source(fontdb::Source::Binary(Arc::new(bytes))) {
                let mut face = bundled.face(id).unwrap().clone();
                // Give each bundled face a distinct name in the database so font matching
                // can select it independently of installed weights and styles.
                let alias = format!("retro-term bundled {}", face.families[0].0);
                let selected = family.is_some_and(|requested| {
                    face.families
                        .iter()
                        .any(|(name, _)| name.eq_ignore_ascii_case(requested))
                });
                if selected {
                    bundled_family = Some(alias.clone());
                    native_size = pixel_size;
                }
                for (name, _) in &mut face.families {
                    name.clone_from(&alias);
                }
                // Cosmic Text requires an exact weight match for the primary face.
                // Some bundled default faces report a weight other than 400.
                face.weight = Weight::NORMAL;
                if selected {
                    // Bold cells use the regular glyphs. Without a bold face, Cosmic Text
                    // selects an installed bold monospace family for them.
                    synthetic_bold.push(db.push_face_info(fontdb::FaceInfo {
                        weight: Weight::BOLD,
                        ..face.clone()
                    }));
                }
                db.push_face_info(face);
            }
        }
        let family = match family {
            Some(requested) => Some(
                bundled_family
                    .or_else(|| {
                        db.faces()
                            .flat_map(|face| &face.families)
                            .map(|(name, _)| name)
                            .find(|name| name.eq_ignore_ascii_case(requested))
                            .cloned()
                    })
                    .ok_or_else(|| FontError {
                        family: requested.into(),
                    })?,
            ),
            None => db
                .faces()
                .find(|face| face.monospaced)
                .and_then(|face| face.families.first())
                .map(|(name, _)| name.clone())
                .filter(|_| {
                    db.query(&fontdb::Query {
                        families: &[fontdb::Family::Monospace],
                        ..fontdb::Query::default()
                    })
                    .is_none()
                }),
        };
        if let Some(family) = family {
            db.set_monospace_family(family);
        }
        Ok(Self(
            FontSystem::new_with_locale_and_db(locale, db),
            native_size,
            synthetic_bold,
        ))
    }

    pub fn from_data(monospace: &str, data: &[&[u8]]) -> Self {
        let mut db = fontdb::Database::new();
        for bytes in data {
            db.load_font_data(bytes.to_vec());
        }
        db.set_monospace_family(monospace);
        Self(
            FontSystem::new_with_locale_and_db("en-US".into(), db),
            None,
            Vec::new(),
        )
    }

    pub fn native_size(&self) -> Option<u16> {
        self.1
    }

    pub fn cell_width(&mut self, font_size: u16, line_height: u16) -> u16 {
        let cluster = Cluster {
            text: "M".into(),
            bold: false,
            italic: false,
        };
        let buffer = shape(&mut self.0, (font_size, line_height), &cluster);
        buffer
            .layout_runs()
            .next()
            .map_or(font_size.div_ceil(2), |run| run.line_w.round() as u16)
            .max(1)
    }

    fn layout(&mut self, metrics: (u16, u16), cluster: &Cluster) -> Layout {
        let buffer = shape(&mut self.0, metrics, cluster);
        let synthetic_bold = buffer
            .layout_runs()
            .flat_map(|run| run.glyphs)
            .any(|glyph| self.2.contains(&glyph.font_id));
        Layout {
            buffer,
            synthetic_bold,
        }
    }
}

/// A sheet of 8x16 pixel characters for the digital rain effect.
pub(crate) struct RainGlyphs;

impl RainGlyphs {
    /// Half-width katakana, digits and a few signs, as in the film.
    const TEXT: &str = "ｦｱｳｴｵｶｷｹｺｻｼｽｾｿﾀﾂﾃﾅﾆﾇﾈﾊﾋﾎﾏﾐﾑﾒﾓﾔﾕﾗﾘﾜｸﾁﾄﾉﾌﾍﾖﾙﾚﾛﾝ0123456789Z:.=*+-<>";
    const COLUMNS: u32 = 16;
    const ROWS: u32 = 4;
    pub(crate) const SIZE: [u32; 2] = [Self::COLUMNS * 8, Self::ROWS * 16];

    /// The coverage of each pixel.
    pub(crate) fn render() -> Vec<u8> {
        let mut db = fontdb::Database::new();
        db.load_font_source(fontdb::Source::Binary(Arc::new(UNSCII_16)));
        let family = db.faces().next().unwrap().families[0].0.clone();
        db.set_monospace_family(family);
        let mut fonts = FontSystem::new_with_locale_and_db("en-US".into(), db);
        let mut swash = SwashCache::new();
        let [width, height] = Self::SIZE;
        let mut pixels = vec![0; (width * height) as usize];
        for (index, character) in (0..).zip(Self::TEXT.chars()) {
            let [left, top] = [index % Self::COLUMNS * 8, index / Self::COLUMNS * 16];
            let cluster = Cluster {
                text: character.to_string().into(),
                bold: false,
                italic: false,
            };
            shape(&mut fonts, (16, 16), &cluster).draw(
                &mut fonts,
                &mut swash,
                Color::rgb(255, 255, 255),
                |x, y, _, _, color| {
                    if (0..8).contains(&x) && (0..16).contains(&y) {
                        pixels[((top + y as u32) * width + left + x as u32) as usize] = color.a();
                    }
                },
            );
        }
        pixels
    }
}

struct Layout {
    buffer: Buffer,
    /// The face has no bold weight, so the glyph is drawn again 1 pixel to the right.
    synthetic_bold: bool,
}

#[derive(Default)]
struct LayoutCache {
    indices: HashMap<Cluster, usize>,
    layouts: Vec<Layout>,
}

fn shape(
    fonts: &mut FontSystem,
    (font_size, line_height): (u16, u16),
    cluster: &Cluster,
) -> Buffer {
    let mut buffer = Buffer::new(
        fonts,
        Metrics::new(f32::from(font_size), f32::from(line_height)),
    );
    buffer.set_wrap(Wrap::None);
    let attrs = Attrs::new()
        .family(Family::Monospace)
        .weight(if cluster.bold {
            Weight::BOLD
        } else {
            Weight::NORMAL
        })
        .style(if cluster.italic {
            Style::Italic
        } else {
            Style::Normal
        });
    buffer.set_text(&cluster.text, &attrs, Shaping::Advanced, None);
    buffer.shape_until_scroll(fonts, false);
    buffer
}

pub(crate) struct Text {
    pub(crate) fonts: Fonts,
    swash: SwashCache,
    cache: Cache,
    atlas: TextAtlas,
    layouts: HashMap<(u16, u16), LayoutCache>,
    layout_indices: Vec<usize>,
}

pub(crate) struct SceneText {
    viewport: Viewport,
    renderer: TextRenderer,
}

impl Text {
    pub(crate) fn new(device: &Device, queue: &Queue, format: TextureFormat, fonts: Fonts) -> Self {
        let cache = Cache::new(device);
        let atlas = TextAtlas::new(device, queue, &cache, format);
        Self {
            fonts,
            swash: SwashCache::new(),
            cache,
            atlas,
            layouts: HashMap::new(),
            layout_indices: Vec::new(),
        }
    }

    pub(crate) fn new_scene(&mut self, device: &Device) -> SceneText {
        SceneText {
            viewport: Viewport::new(device, &self.cache),
            renderer: TextRenderer::new(&mut self.atlas, device, MultisampleState::default(), None),
        }
    }

    pub(crate) fn prepare(
        &mut self,
        scene_text: &mut SceneText,
        device: &Device,
        queue: &Queue,
        size: [u32; 2],
        scene: &Scene,
    ) -> Result<(), glyphon::PrepareError> {
        let metrics = (scene.font_size, scene.line_height);
        let cache = self.layouts.entry(metrics).or_default();
        let [width, height] = size;
        scene_text
            .viewport
            .update(queue, Resolution { width, height });
        self.layout_indices.clear();
        self.layout_indices.extend(scene.glyphs.iter().map(|glyph| {
            *cache
                .indices
                .entry(glyph.cluster.clone())
                .or_insert_with(|| {
                    let index = cache.layouts.len();
                    cache
                        .layouts
                        .push(self.fonts.layout(metrics, &glyph.cluster));
                    index
                })
        }));
        let glyph_layouts = scene.glyphs.iter().zip(&self.layout_indices);
        scene_text.renderer.prepare(
            device,
            queue,
            &mut self.fonts.0,
            &mut self.atlas,
            &scene_text.viewport,
            glyph_layouts.flat_map(|(glyph, &index)| {
                let layout = &cache.layouts[index];
                let bounds = glyph.bounds;
                let crate::scene::Rgb(r, g, b) = glyph.color;
                let area = TextArea {
                    buffer: &layout.buffer,
                    left: bounds.x as f32,
                    top: bounds.y as f32,
                    scale: 1.0,
                    bounds: TextBounds {
                        left: bounds.x as i32,
                        top: bounds.y as i32,
                        right: bounds.x.saturating_add(bounds.width).min(width) as i32,
                        bottom: bounds.y.saturating_add(bounds.height).min(height) as i32,
                    },
                    default_color: Color::rgb(r, g, b),
                    custom_glyphs: &[],
                };
                // The cell bounds clip the shifted copy.
                let bold_copy = layout.synthetic_bold.then(|| TextArea {
                    left: area.left + 1.0,
                    ..area.clone()
                });
                std::iter::once(area).chain(bold_copy)
            }),
            &mut self.swash,
        )
    }

    pub(crate) fn draw(
        &self,
        scene_text: &SceneText,
        pass: &mut RenderPass<'_>,
    ) -> Result<(), glyphon::RenderError> {
        scene_text
            .renderer
            .render(&self.atlas, &scene_text.viewport, pass)
    }

    pub(crate) fn trim(&mut self) {
        self.atlas.trim();
        let layout_count = self
            .layouts
            .values()
            .map(|cache| cache.layouts.len())
            .sum::<usize>();
        if layout_count > MAX_LAYOUTS {
            self.layouts.clear();
        }
        if self.swash.image_cache.len() > MAX_RASTER_ENTRIES {
            self.swash.image_cache.clear();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rain_characters_fill_their_cells() {
        let count = RainGlyphs::COLUMNS * RainGlyphs::ROWS;
        assert_eq!(RainGlyphs::TEXT.chars().count() as u32, count);
        let pixels = RainGlyphs::render();
        let [width, _] = RainGlyphs::SIZE;
        let mut shapes = std::collections::HashSet::new();
        for (index, character) in RainGlyphs::TEXT.chars().enumerate() {
            let cell: Vec<u8> = pixels
                .chunks(width as usize)
                .skip(index / 16 * 16)
                .take(16)
                .flat_map(|row| &row[index % 16 * 8..][..8])
                .copied()
                .collect();
            assert!(cell.iter().any(|&ink| ink > 200), "{character} is empty");
            assert!(shapes.insert(cell), "{character} repeats another character");
        }
    }

    fn empty_database() -> FontSystem {
        FontSystem::new_with_locale_and_db("en-US".into(), fontdb::Database::new())
    }

    #[test]
    fn native_size_follows_named_family_resolution() {
        for (family, expected) in [
            (Some("unscii-8"), Some(8)),
            (Some("UNSCII-8"), Some(8)),
            (Some("unscii"), Some(16)),
            (Some("Terminus (TTF)"), Some(12)),
            (Some("Departure Mono"), Some(11)),
            (Some("Hack"), None),
            (None, None),
        ] {
            let fonts = Fonts::with_family(empty_database(), family).unwrap();
            assert_eq!(fonts.native_size(), expected, "{family:?}");
        }
    }

    #[test]
    fn bundled_families_resolve_without_system_fonts() {
        for family in [
            "Terminus (TTF)",
            "Departure Mono",
            "Iosevka Term",
            "JetBrains Mono",
            "Fira Code",
            "Hack",
            "unscii-8",
            "unscii",
            "VT323",
            "Share Tech Mono",
        ] {
            let mut fonts = Fonts::with_family(empty_database(), Some(family))
                .unwrap()
                .0;
            let selected = face_for_m(&mut fonts, false);
            assert_eq!(
                fonts.db().face(selected).unwrap().families[0].0,
                format!("retro-term bundled {family}")
            );
        }
    }

    #[test]
    fn bundled_family_matches_case_insensitively() {
        assert!(Fonts::with_family(empty_database(), Some("terminus (ttf)")).is_ok());
    }

    #[test]
    fn bundled_face_takes_precedence_over_installed_family() {
        let mut fonts = empty_database();
        let installed = fonts
            .db_mut()
            .load_font_source(fontdb::Source::Binary(Arc::new(BUNDLED[0].0)))[0];
        let mut fonts = Fonts::with_family(fonts, Some("Terminus (TTF)")).unwrap().0;
        let selected = face_for_m(&mut fonts, false);
        assert_ne!(selected, installed);
        assert_eq!(
            fonts.db().face(selected).unwrap().families[0].0,
            "retro-term bundled Terminus (TTF)"
        );
    }

    #[test]
    fn bold_text_keeps_the_bundled_family() {
        let mut fonts = empty_database();
        let regular = fonts
            .db_mut()
            .load_font_source(fontdb::Source::Binary(Arc::new(BUNDLED[3].0)))[0];
        let mut installed_bold = fonts.db().face(regular).unwrap().clone();
        installed_bold.weight = Weight::BOLD;
        fonts.db_mut().push_face_info(installed_bold);
        let mut fonts = Fonts::with_family(fonts, Some("unscii-8")).unwrap().0;
        let selected = face_for_m(&mut fonts, true);
        assert_eq!(
            fonts.db().face(selected).unwrap().families[0].0,
            "retro-term bundled unscii-8"
        );
    }

    #[test]
    fn bold_bundled_text_is_synthetic() {
        let mut fonts = Fonts::with_family(empty_database(), Some("unscii-8")).unwrap();
        assert!(fonts.layout((8, 8), &m_cluster(true)).synthetic_bold);
        assert!(!fonts.layout((8, 8), &m_cluster(false)).synthetic_bold);
    }

    #[test]
    fn installed_bold_face_is_not_synthetic() {
        let mut system = empty_database();
        let id = system
            .db_mut()
            .load_font_source(fontdb::Source::Binary(Arc::new(BUNDLED[3].0)))[0];
        let mut regular = system.db().face(id).unwrap().clone();
        system.db_mut().remove_face(id);
        regular.families = vec![(
            "Installed Mono".into(),
            fontdb::Language::English_UnitedStates,
        )];
        let bold = system.db_mut().push_face_info(fontdb::FaceInfo {
            weight: Weight::BOLD,
            ..regular.clone()
        });
        system.db_mut().push_face_info(regular);
        let mut fonts = Fonts::with_family(system, Some("Installed Mono")).unwrap();
        let layout = fonts.layout((12, 16), &m_cluster(true));
        assert_eq!(
            layout.buffer.layout_runs().next().unwrap().glyphs[0].font_id,
            bold
        );
        assert!(!layout.synthetic_bold);
    }

    fn m_cluster(bold: bool) -> Cluster {
        Cluster {
            text: "M".into(),
            bold,
            italic: false,
        }
    }

    fn face_for_m(fonts: &mut FontSystem, bold: bool) -> fontdb::ID {
        let buffer = shape(
            fonts,
            (12, 16),
            &Cluster {
                text: "M".into(),
                bold,
                italic: false,
            },
        );
        buffer.layout_runs().next().unwrap().glyphs[0].font_id
    }

    #[test]
    fn unknown_family_is_an_error() {
        let Err(error) = Fonts::with_family(empty_database(), Some("no such font")) else {
            panic!("expected a missing family");
        };
        assert_eq!(error.family, "no such font");
    }
}
