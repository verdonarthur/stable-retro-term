use crate::target_view;
use crate::text::RainGlyphs;
use wgpu::util::DeviceExt;

// The capture probe in xtask/src/perf/wayland.py fits this geometry.
const SCALE: f32 = 1.025;
const CURVATURE: f32 = 0.018;
/// The curvature of level 100. Level 10 equals the static CRT.
const MAX_CURVATURE: f32 = 0.18;
/// The widest margin, corner radius and frame, as parts of half the short window side.
const MAX_MARGIN: f32 = 0.1;
const MAX_RADIUS: f32 = 0.3;
const MAX_FRAME: f32 = 0.22;
/// Part of the corner radius that a square text corner needs as extra margin: 1 - 1/sqrt(2).
const RADIUS_MARGIN: f32 = 0.293;
/// Uniform floats that depend on the window size or the frame number.
const HEADER: usize = 8;
/// The shader reads whole `vec4` values, so the last one can contain padding.
const UNIFORMS: usize = (HEADER + CRT_CONTROLS.len()).next_multiple_of(4);
// Indexes into `CRT_CONTROLS`.
const BURN_IN: usize = 1;
const CURVATURE_LEVEL: usize = 5;
const MARGIN: usize = 17;
const RADIUS: usize = 18;
const FRAME_SIZE: usize = 19;
const TEXT_FLASH: usize = 28;
const TEXT_SCRAMBLE: usize = 29;
const DIGITAL_RAIN: usize = 33;
/// Controls that move while the scene stays the same.
const ANIMATED: [usize; 12] = [
    BURN_IN,
    2, // Static noise
    3, // Jitter
    4, // Glow line
    7, // Flicker
    8, // Horizontal sync
    TEXT_FLASH,
    TEXT_SCRAMBLE,
    31, // Glitch
    32, // Tape noise
    DIGITAL_RAIN,
    34, // Light grid
];

pub const CRT_CONTROLS: [(&str, &str, u8); 35] = [
    ("bloom", "Bloom", 0),
    ("burn_in", "Burn-in", 0),
    ("static_noise", "Static noise", 0),
    ("jitter", "Jitter", 0),
    ("glow_line", "Glow line", 0),
    ("curvature", "Screen curvature", 10),
    ("ambient_light", "Ambient light", 0),
    ("flicker", "Flicker", 0),
    ("horizontal_sync", "Horizontal sync", 0),
    ("rgb_shift", "RGB shift", 0),
    ("frame_shininess", "Frame shininess", 0),
    ("scanlines", "Scanlines", 12),
    ("red", "Red phosphor", 95),
    ("green", "Green phosphor", 100),
    ("blue", "Blue phosphor", 100),
    ("brightness", "Brightness", 50),
    ("contrast", "Contrast", 50),
    ("margin", "Margin", 25),
    ("radius", "Corner radius", 0),
    ("frame_size", "Frame size", 0),
    ("background_red", "Background red", 0),
    ("background_green", "Background green", 0),
    ("background_blue", "Background blue", 0),
    ("chroma", "Chroma", 100),
    ("frame_red", "Frame red", 100),
    ("frame_green", "Frame green", 100),
    ("frame_blue", "Frame blue", 100),
    ("saturation", "Saturation lift", 0),
    ("text_flash", "Text flash", 0),
    ("text_scramble", "Text scramble", 0),
    ("ghost_image", "Ghost image", 0),
    ("glitch", "Glitch", 0),
    ("tape_noise", "Tape noise", 0),
    ("digital_rain", "Digital rain", 0),
    ("light_grid", "Light grid", 0),
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CrtLevels(pub [u8; CRT_CONTROLS.len()]);

impl Default for CrtLevels {
    fn default() -> Self {
        Self(CRT_CONTROLS.map(|(_, _, default)| default))
    }
}

/// The mapping from a display point `p` in -1..=1 to `p * (scale + curvature * |p|^2)`.
#[derive(Clone, Copy, PartialEq)]
struct Geometry {
    scale: [f32; 2],
    curvature: f32,
    /// Margin, corner radius and frame width in units of half the short side.
    glass: [f32; 3],
}

impl CrtLevels {
    fn geometry(self, size: [u32; 2]) -> Geometry {
        let level = |index: usize| f32::from(self.0[index]) / 100.0;
        let radius = level(RADIUS) * MAX_RADIUS;
        let margin = level(MARGIN) * MAX_MARGIN + radius * RADIUS_MARGIN;
        let frame = level(FRAME_SIZE).powf(0.8) * MAX_FRAME;
        let curvature = level(CURVATURE_LEVEL) * MAX_CURVATURE;
        let short = size[0].min(size[1]).max(1) as f32;
        // The glass touches the frame in the middle of each side, for every curvature.
        let scale = size.map(|side| {
            let aspect = side.max(1) as f32 / short;
            let edge = 1.0 - frame / aspect;
            (1.0 + margin / aspect) / edge - curvature * edge * edge
        });
        Geometry {
            scale,
            curvature,
            glass: [margin, radius, frame],
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum RenderMode {
    Plain,
    #[default]
    StaticCrt,
    CustomCrt(CrtLevels),
}

impl RenderMode {
    /// Whether an active CRT path can use `next` without changing its pipelines or targets.
    pub fn can_update_crt(self, next: Self) -> bool {
        self != Self::Plain && next != Self::Plain && self.has_history() == next.has_history()
    }

    /// Whether the effect needs frames even when the scene has not changed.
    pub fn needs_effect_frames(self) -> bool {
        match self {
            Self::CustomCrt(CrtLevels(levels)) => {
                ANIMATED.into_iter().any(|index| levels[index] != 0)
            }
            _ => false,
        }
    }

    /// Whether the effect compares the scene with earlier frames.
    pub(crate) fn has_history(self) -> bool {
        matches!(self, Self::CustomCrt(CrtLevels(levels))
            if [BURN_IN, TEXT_FLASH, TEXT_SCRAMBLE].into_iter().any(|index| levels[index] != 0))
    }

    fn has_rain(self) -> bool {
        matches!(self, Self::CustomCrt(CrtLevels(levels)) if levels[DIGITAL_RAIN] != 0)
    }

    /// Whether the effect samples a blurred copy of the scene.
    pub(crate) fn has_halo(self) -> bool {
        matches!(self, Self::CustomCrt(_))
    }

    fn geometry(self, size: [u32; 2]) -> Geometry {
        match self {
            Self::CustomCrt(levels) => levels.geometry(size),
            Self::Plain | Self::StaticCrt => {
                let (scale, curvature) = if self == Self::Plain {
                    (1.0, 0.0)
                } else {
                    (SCALE, CURVATURE)
                };
                Geometry {
                    scale: [scale; 2],
                    curvature,
                    glass: [0.0; 3],
                }
            }
        }
    }

    /// Whether both modes map points to the same display coordinates.
    pub fn has_same_geometry(self, other: Self, size: [u32; 2]) -> bool {
        self.geometry(size) == other.geometry(size)
    }

    fn header(self, size: [u32; 2], frame: u32) -> [f32; HEADER] {
        let Geometry {
            scale: [x, y],
            curvature,
            glass: [margin, radius, bezel],
        } = self.geometry(size);
        // Noise needs small numbers. The scenery moves steadily, so its clock must not jump.
        let noise_frame = match self {
            Self::CustomCrt(_) => (frame % 16384) as f32,
            _ => -1.0,
        };
        let seconds = (frame % (1 << 21)) as f32 / 30.0;
        [x, y, curvature, noise_frame, margin, radius, bezel, seconds]
    }

    fn uniforms(self, size: [u32; 2], frame: u32) -> [[u8; 4]; UNIFORMS] {
        let levels = match self {
            Self::CustomCrt(levels) => levels,
            _ => CrtLevels::default(),
        };
        let mut uniforms = [0.0; UNIFORMS];
        uniforms[..HEADER].copy_from_slice(&self.header(size, frame));
        for (uniform, level) in uniforms[HEADER..].iter_mut().zip(levels.0) {
            *uniform = f32::from(level) / 100.0;
        }
        uniforms.map(f32::to_ne_bytes)
    }

    pub fn source_point(self, point: [f64; 2], size: [u32; 2]) -> [f64; 2] {
        self.map(point, size, false)
    }

    pub fn display_point(self, point: [f64; 2], size: [u32; 2]) -> [f64; 2] {
        self.map(point, size, true)
    }

    fn map(self, point: [f64; 2], size: [u32; 2], inverse: bool) -> [f64; 2] {
        if self == Self::Plain || size.contains(&0) {
            return point;
        }
        let [w, h] = size.map(f64::from);
        let [x, y] = [point[0] * 2.0 / w - 1.0, point[1] * 2.0 / h - 1.0];
        let geometry = self.geometry(size);
        let [scale_x, scale_y] = geometry.scale.map(f64::from);
        let curvature = f64::from(geometry.curvature);
        let mut radius_squared = x * x + y * y;
        if inverse {
            // Solve |p|^2 = s for the display point p = point / (scale + curvature * s).
            // The error is convex and decreasing, so Newton steps from zero do not overshoot.
            let mut s = 0.0;
            for _ in 0..10 {
                let [kx, ky] = [scale_x + curvature * s, scale_y + curvature * s];
                let [px, py] = [x / kx, y / ky];
                let error = px * px + py * py - s;
                let slope = -2.0 * curvature * (px * px / kx + py * py / ky) - 1.0;
                s -= error / slope;
            }
            radius_squared = s;
        }
        let map = |value: f64, scale: f64, side: f64| {
            let factor = scale + curvature * radius_squared;
            let factor = if inverse { factor.recip() } else { factor };
            (value * factor + 1.0) * side / 2.0
        };
        [map(x, scale_x, w), map(y, scale_y, h)]
    }
}

pub(crate) struct Crt {
    shader: wgpu::ShaderModule,
    layout: wgpu::PipelineLayout,
    pipeline: wgpu::RenderPipeline,
    persistence: Option<wgpu::RenderPipeline>,
    blur: Option<[wgpu::RenderPipeline; 2]>,
    sampler: wgpu::Sampler,
    params: wgpu::Buffer,
    /// The characters of the digital rain. They are written when the effect starts.
    rain_glyphs: wgpu::Texture,
    rain_ready: bool,
    target: Option<Target>,
}

struct Target {
    size: [u32; 2],
    view: wgpu::TextureView,
    bind: wgpu::BindGroup,
    halo: Option<Halo>,
    history: Option<History>,
}

/// A blurred copy of the scene at a quarter of its size.
struct Halo {
    /// The horizontal blur, then the complete blur.
    views: [wgpu::TextureView; 2],
    binds: [wgpu::BindGroup; 2],
    current: bool,
}

struct History {
    views: [wgpu::TextureView; 2],
    binds: [wgpu::BindGroup; 2],
    previous: usize,
}

impl Crt {
    pub(crate) fn new(
        device: &wgpu::Device,
        format: wgpu::TextureFormat,
        mode: RenderMode,
    ) -> Self {
        let shader = device.create_shader_module(wgpu::include_wgsl!("shaders/crt.wgsl"));
        let texture = |binding| wgpu::BindGroupLayoutEntry {
            binding,
            visibility: wgpu::ShaderStages::FRAGMENT,
            ty: wgpu::BindingType::Texture {
                sample_type: wgpu::TextureSampleType::Float { filterable: true },
                view_dimension: wgpu::TextureViewDimension::D2,
                multisampled: false,
            },
            count: None,
        };
        let bind_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("CRT bindings"),
            entries: &[
                texture(0),
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 2,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
                texture(3),
                texture(4),
                texture(5),
            ],
        });
        let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("CRT layout"),
            bind_group_layouts: &[Some(&bind_layout)],
            ..Default::default()
        });
        let pipeline = make_pipeline(device, format, &shader, &layout, "fragment");
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });
        let params = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("CRT geometry"),
            contents: mode.uniforms([1, 1], 0).as_flattened(),
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
        });
        let [width, height] = RainGlyphs::SIZE;
        let rain_glyphs = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("CRT rain characters"),
            size: wgpu::Extent3d {
                width,
                height,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::R8Unorm,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        });
        Self {
            shader,
            layout,
            pipeline,
            persistence: None,
            blur: None,
            sampler,
            params,
            rain_glyphs,
            rain_ready: false,
            target: None,
        }
    }

    pub(crate) fn retain_size(&mut self, size: [u32; 2]) {
        if self
            .target
            .as_ref()
            .is_some_and(|target| target.size != size)
        {
            self.target = None;
        }
    }

    pub(crate) fn reset_history(&mut self) {
        if let Some(target) = &mut self.target {
            target.history = None;
        }
    }

    pub(crate) fn set_mode(&self, queue: &wgpu::Queue, mode: RenderMode) {
        // `set_frame` writes the final header before each draw.
        queue.write_buffer(&self.params, 0, mode.uniforms([1, 1], 0).as_flattened());
    }

    pub(crate) fn set_frame(
        &mut self,
        queue: &wgpu::Queue,
        mode: RenderMode,
        size: [u32; 2],
        frame: u32,
    ) {
        if !self.rain_ready && mode.has_rain() {
            queue.write_texture(
                self.rain_glyphs.as_image_copy(),
                &RainGlyphs::render(),
                wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(RainGlyphs::SIZE[0]),
                    rows_per_image: None,
                },
                self.rain_glyphs.size(),
            );
            self.rain_ready = true;
        }
        if matches!(mode, RenderMode::CustomCrt(_)) {
            let header = mode.header(size, frame).map(f32::to_ne_bytes);
            queue.write_buffer(&self.params, 0, header.as_flattened());
        }
    }

    pub(crate) fn prepare(
        &mut self,
        device: &wgpu::Device,
        format: wgpu::TextureFormat,
        size: [u32; 2],
        mode: RenderMode,
    ) -> &wgpu::TextureView {
        let make_bind =
            |scene: &wgpu::TextureView, history: &wgpu::TextureView, halo: &wgpu::TextureView| {
                device.create_bind_group(&wgpu::BindGroupDescriptor {
                    label: Some("CRT scene"),
                    layout: &self.pipeline.get_bind_group_layout(0),
                    entries: &[
                        wgpu::BindGroupEntry {
                            binding: 0,
                            resource: wgpu::BindingResource::TextureView(scene),
                        },
                        wgpu::BindGroupEntry {
                            binding: 1,
                            resource: wgpu::BindingResource::Sampler(&self.sampler),
                        },
                        wgpu::BindGroupEntry {
                            binding: 2,
                            resource: self.params.as_entire_binding(),
                        },
                        wgpu::BindGroupEntry {
                            binding: 3,
                            resource: wgpu::BindingResource::TextureView(history),
                        },
                        wgpu::BindGroupEntry {
                            binding: 4,
                            resource: wgpu::BindingResource::TextureView(halo),
                        },
                        wgpu::BindGroupEntry {
                            binding: 5,
                            resource: wgpu::BindingResource::TextureView(
                                &self.rain_glyphs.create_view(&Default::default()),
                            ),
                        },
                    ],
                })
            };
        let target = self.target.get_or_insert_with(|| {
            let view = target_view(device, format, size, "CRT scene");
            // The shader skips the history and halo samples of disabled effects.
            let bind = make_bind(&view, &view, &view);
            Target {
                size,
                view,
                bind,
                halo: None,
                history: None,
            }
        });
        if mode.has_halo() && target.halo.is_none() {
            self.blur.get_or_insert_with(|| {
                ["blur_across", "blur_down"]
                    .map(|entry| make_pipeline(device, format, &self.shader, &self.layout, entry))
            });
            let quarter = size.map(|side| side.div_ceil(4));
            let views = std::array::from_fn(|_| target_view(device, format, quarter, "CRT halo"));
            let [across, complete] = &views;
            let binds = [&target.view, across].map(|source| make_bind(source, source, source));
            target.bind = make_bind(&target.view, &target.view, complete);
            target.history = None;
            target.halo = Some(Halo {
                views,
                binds,
                current: false,
            });
        }
        if mode.has_history() && target.history.is_none() {
            self.persistence.get_or_insert_with(|| {
                make_pipeline(device, format, &self.shader, &self.layout, "persistence")
            });
            let views = std::array::from_fn(|_| target_view(device, format, size, "CRT history"));
            // Only custom modes have a history, and they always have a halo.
            let halo = target
                .halo
                .as_ref()
                .map_or(&target.view, |halo| &halo.views[1]);
            let binds = views
                .each_ref()
                .map(|history| make_bind(&target.view, history, halo));
            target.history = Some(History {
                views,
                binds,
                previous: 0,
            });
        }
        &target.view
    }

    /// `scene_changed` tells that the scene target has new content since the last draw.
    pub(crate) fn draw(
        &mut self,
        encoder: &mut wgpu::CommandEncoder,
        view: &wgpu::TextureView,
        mode: RenderMode,
        scene_changed: bool,
    ) {
        let target = self.target.as_mut().unwrap();
        if let Some(halo) = &mut target.halo {
            halo.current &= !scene_changed;
            if mode.has_halo() && !halo.current {
                let pipelines = self.blur.as_ref().unwrap();
                for ((view, pipeline), bind) in halo.views.iter().zip(pipelines).zip(&halo.binds) {
                    Self::draw_pass(encoder, view, pipeline, bind);
                }
                halo.current = true;
            }
        }
        let bind = if let Some(history) = &mut target.history {
            let next = 1 - history.previous;
            Self::draw_pass(
                encoder,
                &history.views[next],
                self.persistence.as_ref().unwrap(),
                &history.binds[history.previous],
            );
            history.previous = next;
            &history.binds[next]
        } else {
            &target.bind
        };
        Self::draw_pass(encoder, view, &self.pipeline, bind);
    }

    fn draw_pass(
        encoder: &mut wgpu::CommandEncoder,
        view: &wgpu::TextureView,
        pipeline: &wgpu::RenderPipeline,
        bind: &wgpu::BindGroup,
    ) {
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                    store: wgpu::StoreOp::Store,
                },
            })],
            ..Default::default()
        });
        pass.set_pipeline(pipeline);
        pass.set_bind_group(0, bind, &[]);
        pass.draw(0..3, 0..1);
    }
}

fn make_pipeline(
    device: &wgpu::Device,
    format: wgpu::TextureFormat,
    shader: &wgpu::ShaderModule,
    layout: &wgpu::PipelineLayout,
    entry: &str,
) -> wgpu::RenderPipeline {
    device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some("CRT"),
        layout: Some(layout),
        vertex: wgpu::VertexState {
            module: shader,
            entry_point: Some("vertex"),
            buffers: &[],
            compilation_options: Default::default(),
        },
        fragment: Some(wgpu::FragmentState {
            module: shader,
            entry_point: Some(entry),
            targets: &[Some(format.into())],
            compilation_options: Default::default(),
        }),
        primitive: Default::default(),
        depth_stencil: None,
        multisample: Default::default(),
        multiview_mask: None,
        cache: None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn level_indexes_name_their_controls() {
        let key = |index: usize| CRT_CONTROLS[index].0;
        assert_eq!(key(BURN_IN), "burn_in");
        assert_eq!(key(CURVATURE_LEVEL), "curvature");
        assert_eq!(key(MARGIN), "margin");
        assert_eq!(key(RADIUS), "radius");
        assert_eq!(key(FRAME_SIZE), "frame_size");
        assert_eq!(key(TEXT_FLASH), "text_flash");
        assert_eq!(key(TEXT_SCRAMBLE), "text_scramble");
        assert_eq!(key(DIGITAL_RAIN), "digital_rain");
        assert_eq!(
            ANIMATED.map(key),
            [
                "burn_in",
                "static_noise",
                "jitter",
                "glow_line",
                "flicker",
                "horizontal_sync",
                "text_flash",
                "text_scramble",
                "glitch",
                "tape_noise",
                "digital_rain",
                "light_grid",
            ]
        );
    }

    #[test]
    fn crt_updates_require_an_active_path_with_the_same_history_state() {
        let mut levels = CrtLevels::default();
        let custom = RenderMode::CustomCrt(levels);
        levels.0[BURN_IN] = 5;
        let burn_in = RenderMode::CustomCrt(levels);
        levels.0[BURN_IN] = 90;
        let stronger = RenderMode::CustomCrt(levels);

        assert!(RenderMode::StaticCrt.can_update_crt(custom));
        assert!(custom.can_update_crt(RenderMode::StaticCrt));
        assert!(burn_in.can_update_crt(stronger));
        assert!(stronger.can_update_crt(burn_in));
        assert!(!custom.can_update_crt(burn_in));
        assert!(!burn_in.can_update_crt(custom));
        assert!(!RenderMode::Plain.can_update_crt(custom));
        assert!(!custom.can_update_crt(RenderMode::Plain));
        assert!(!RenderMode::Plain.can_update_crt(RenderMode::Plain));
        assert!(burn_in.needs_effect_frames());
        assert!(!custom.needs_effect_frames());
        assert!(!RenderMode::StaticCrt.needs_effect_frames());
    }

    #[test]
    fn geometry_tracks_warp_changes_without_tracking_other_effects() {
        let levels = CrtLevels::default();
        let before = RenderMode::CustomCrt(levels);
        let mut next = levels;
        next.0[0] = 40; // Bloom
        let size = [800, 500];
        assert!(before.has_same_geometry(RenderMode::CustomCrt(next), size));

        next.0[CURVATURE_LEVEL] = 45;
        let after = RenderMode::CustomCrt(next);
        assert!(before.can_update_crt(after));
        assert!(!before.has_same_geometry(after, size));
        assert!(!RenderMode::Plain.has_same_geometry(after, size));
    }

    #[test]
    fn scenery_clock_continues_when_the_noise_frame_restarts() {
        let mode = RenderMode::CustomCrt(CrtLevels::default());
        let [before, after] = [16383, 16384].map(|frame| mode.header([800, 500], frame));
        assert_eq!((before[3], after[3]), (16383.0, 0.0));
        assert!((after[7] - before[7] - 1.0 / 30.0).abs() < 1e-3);
    }

    #[test]
    fn default_custom_curvature_equals_the_static_crt() {
        let geometry = CrtLevels::default().geometry([800, 500]);
        assert!((geometry.curvature - CURVATURE).abs() < 1e-6);
    }

    #[test]
    fn curvature_retains_edges_and_round_trips() {
        let mut strongest = CrtLevels::default();
        for index in [CURVATURE_LEVEL, MARGIN, RADIUS, FRAME_SIZE] {
            strongest.0[index] = 100;
        }
        let mut flat = CrtLevels::default();
        flat.0[CURVATURE_LEVEL] = 0;
        flat.0[MARGIN] = 0;
        let mut curved = flat;
        curved.0[CURVATURE_LEVEL] = 100;
        let modes = [strongest, flat, curved].map(RenderMode::CustomCrt);
        for size in [[800, 500], [500, 900], [1600, 200]] {
            let [w, h] = size.map(f64::from);
            for mode in modes.into_iter().chain([RenderMode::StaticCrt]) {
                for point in [[0.0, 0.0], [w, h], [w / 2.0, h / 2.0], [w, h / 2.0]] {
                    let screen = mode.display_point(point, size);
                    let edge = 1e-3;
                    assert!((-edge..=w + edge).contains(&screen[0]));
                    assert!((-edge..=h + edge).contains(&screen[1]));
                    let source = mode.source_point(screen, size);
                    assert!((source[0] - point[0]).abs() < 1e-8);
                    assert!((source[1] - point[1]).abs() < 1e-8);
                    assert_eq!(RenderMode::Plain.source_point(point, size), point);
                }
            }
        }
    }
}
