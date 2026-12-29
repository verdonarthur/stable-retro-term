//! Quick Settings drafts the look of the current profile and the shared TOML settings.
//! A look is the saved look of the profile, then a built-in theme, then the edits in this panel.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use toml_edit::{DocumentMut, Item, Value};

use crate::config::{
    Appearance, Config, FONT_SIZE, Layer, MAX_SCROLLBACK_LINES, Overrides, SELECTABLE_PRESETS,
    Shared, TAB_HEIGHT, TAB_PADDING, TAB_WIDTH, TabPosition,
};
use crate::profiles::{self, Entry, SaveReport, SaveRequest, Target, Write};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Key {
    Up,
    Down,
    Left,
    Right,
    Enter,
    Escape,
    NextCategory,
    Browse,
    Character(char),
    Backspace,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Outcome {
    Nothing,
    Redraw,
    Close,
    Save(Save),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Save {
    /// Save all edits and the selected profile. `main` is the new text of the main file, if it changes.
    Draft {
        main: Option<String>,
    },
    /// Save the current look as a new profile and select it.
    Create(String),
    Delete(String),
}

/// The result of Left (-1) or Right (+1) on a row, computed from the file values.
enum Change {
    Set(Value),
    /// No change. `Some` explains which other row sets the bound.
    Stop(Option<String>),
}

/// One editable key. A new key is one new entry in `ROWS`.
struct Row {
    category: &'static str,
    label: &'static str,
    key: &'static str,
    value: fn(&Config) -> String,
    change: fn(&Config, i64) -> Change,
    /// The command-line option that overrides this key, if it is active.
    overridden: fn(&Overrides) -> Option<&'static str>,
}

const ROWS: &[Row] = &[
    Row {
        category: "General",
        label: "Profile",
        key: "",
        value: |_| unreachable!("handled by profile_label"),
        change: |_, _| unreachable!("handled by step_profile"),
        overridden: |_| None,
    },
    Row {
        category: "General",
        label: "Theme",
        key: "preset",
        value: |config| config.preset.clone(),
        change: |_, _| unreachable!("handled by step_theme"),
        overridden: |_| None,
    },
    Row {
        category: "Effects",
        label: "CRT effects",
        key: "effects.crt",
        value: |config| on_off(config.effects.crt),
        change: |config, _| Change::Set((!config.effects.crt).into()),
        overridden: |overrides| overrides.plain.then_some("--plain"),
    },
    Row {
        category: "Terminal",
        label: "Font size (points)",
        key: "font.size",
        value: |config| config.font.size.to_string(),
        change: font_size,
        overridden: |_| None,
    },
    Row {
        category: "Terminal",
        label: "Line offset",
        key: "font.offset.y",
        value: |config| config.font.offset.y.to_string(),
        change: line_offset,
        overridden: |_| None,
    },
    Row {
        category: "Advanced",
        label: "Scrollback (new shells)",
        key: "terminal.scrollback_lines",
        value: |config| config.terminal.scrollback_lines.to_string(),
        change: scrollback,
        overridden: |_| None,
    },
    Row {
        category: "Tabs",
        label: "Tab position",
        key: "tabs.position",
        value: |config| config.tabs.position.name().into(),
        change: tab_position,
        overridden: |_| None,
    },
    Row {
        category: "Tabs",
        label: "Tab height (cells)",
        key: "tabs.height",
        value: |config| config.tabs.height.to_string(),
        change: |config, direction| step(config.tabs.height, direction, TAB_HEIGHT),
        overridden: |_| None,
    },
    Row {
        category: "Tabs",
        label: "Side tab width (columns)",
        key: "tabs.width",
        value: |config| config.tabs.width.to_string(),
        change: |config, direction| step(config.tabs.width, direction, TAB_WIDTH),
        overridden: |_| None,
    },
    Row {
        category: "Tabs",
        label: "Tab padding (columns)",
        key: "tabs.padding",
        value: |config| config.tabs.padding.to_string(),
        change: |config, direction| step(config.tabs.padding, direction, TAB_PADDING),
        overridden: |_| None,
    },
    Row {
        category: "Tabs",
        label: "Tab border",
        key: "tabs.border",
        value: |config| on_off(config.tabs.border),
        change: |config, _| Change::Set((!config.tabs.border).into()),
        overridden: |_| None,
    },
    Row {
        category: "Tabs",
        label: "Show bar with one tab",
        key: "tabs.always_show",
        value: |config| on_off(config.tabs.always_show),
        change: |config, _| Change::Set((!config.tabs.always_show).into()),
        overridden: |_| None,
    },
];

const PROFILE_ROW: usize = 0;
const THEME_ROW: usize = 1;

const ANIMATION: Row = Row {
    category: "Effects",
    label: "Legacy flicker",
    key: "effects.animation",
    value: |config| on_off(config.effects.animation),
    change: |config, _| Change::Set((!config.effects.animation).into()),
    overridden: |overrides| overrides.plain.then_some("--plain"),
};

const CONTROLS: &[(&str, &str, u8)] = &retro_renderer::CRT_CONTROLS;
const FIRST_CONTROL: usize = ROWS.len() + 1;
const ROW_COUNT: usize = FIRST_CONTROL + CONTROLS.len();

/// The order of Tab in the panel.
const CATEGORIES: [&str; 5] = ["General", "Terminal", "Effects", "Advanced", "Tabs"];

fn category(index: usize) -> &'static str {
    if let Some(row) = row(index) {
        return row.category;
    }
    control_category(CONTROLS[index - FIRST_CONTROL].0)
}

fn control_category(key: &str) -> &'static str {
    match key {
        "brightness" | "contrast" | "margin" | "radius" | "frame_size" | "frame_red"
        | "frame_green" | "frame_blue" => "General",
        "red" | "green" | "blue" | "background_red" | "background_green" | "background_blue"
        | "chroma" | "saturation" => "Terminal",
        _ => "Effects",
    }
}

fn level(config: &Config, key: &str, default: u8) -> u8 {
    config.effects.levels.get(key).copied().unwrap_or(default)
}

fn row(index: usize) -> Option<&'static Row> {
    ROWS.get(index)
        .or_else(|| (index == ROWS.len()).then_some(&ANIMATION))
}

const LABEL_WIDTH: usize = 25;
const SCROLLBACK_STEP: i64 = 1000;

fn on_off(value: bool) -> String {
    if value { "on" } else { "off" }.into()
}

const FONT_SIZE_STEP: f32 = 0.5;

fn tab_position(config: &Config, direction: i64) -> Change {
    let all = TabPosition::ALL;
    let index = all
        .iter()
        .position(|&position| position == config.tabs.position)
        .unwrap_or(0) as i64;
    let next = (index + direction).rem_euclid(all.len() as i64) as usize;
    Change::Set(all[next].name().into())
}

/// One step within `allowed`; stops at its ends.
fn step(value: u16, direction: i64, allowed: std::ops::RangeInclusive<u16>) -> Change {
    let next = i64::from(value) + direction;
    if (i64::from(*allowed.start())..=i64::from(*allowed.end())).contains(&next) {
        Change::Set(next.into())
    } else {
        Change::Stop(None)
    }
}

fn font_size(config: &Config, direction: i64) -> Change {
    let mut font = config.font.clone();
    font.size += direction as f32 * FONT_SIZE_STEP;
    if !FONT_SIZE.contains(&font.size) {
        return Change::Stop(None);
    }
    if !font.offset_range().contains(&font.offset.y) {
        return Change::Stop(Some(format!(
            "font.offset.y ({}) does not fit font.size {}; change line offset first",
            font.offset.y, font.size
        )));
    }
    Change::Set(f64::from(font.size).into())
}

fn line_offset(config: &Config, direction: i64) -> Change {
    let font = &config.font;
    let next = i64::from(font.offset.y) + direction;
    let range = font.offset_range();
    if next < i64::from(*range.start()) {
        return Change::Stop(Some(
            "line height cannot go below font.size; lower font size first".into(),
        ));
    }
    if next > i64::from(*range.end()) {
        return Change::Stop(Some(
            "line height cannot exceed twice font.size; raise font size first".into(),
        ));
    }
    Change::Set(next.into())
}

fn scrollback(config: &Config, direction: i64) -> Change {
    let current = config.terminal.scrollback_lines as i64;
    let next = (current + direction * SCROLLBACK_STEP).clamp(0, MAX_SCROLLBACK_LINES as i64);
    if next == current {
        Change::Stop(None)
    } else {
        Change::Set(next.into())
    }
}

/// Sets the dotted `key` in place. An existing value keeps its spacing and trailing comment.
/// A missing table is appended as `[table]`; a missing key is appended to its table.
fn set(document: &mut DocumentMut, key: &str, value: Value) -> Result<(), String> {
    let (tables, name) = key.rsplit_once('.').map_or(("", key), |pair| pair);
    let mut table = document.as_table_mut() as &mut dyn toml_edit::TableLike;
    for part in tables.split('.').filter(|part| !part.is_empty()) {
        if !table.contains_key(part) {
            table.insert(part, toml_edit::table());
        }
        table = table
            .get_mut(part)
            .and_then(Item::as_table_like_mut)
            .ok_or_else(|| format!("`{part}` is not a table"))?;
    }
    match table.get_mut(name).and_then(Item::as_value_mut) {
        Some(current) => {
            let decor = current.decor().clone();
            *current = value;
            *current.decor_mut() = decor;
        }
        None => {
            table.insert(name, Item::Value(value));
        }
    }
    Ok(())
}

/// Writes the look of `target` into the main file's `document`. Values that already resolve to the
/// target keep their text, and theme values stay out of the file.
fn set_look(document: &mut DocumentMut, target: &Config) -> Result<(), String> {
    let look = |document: &DocumentMut| {
        Layer::parse(&document.to_string())
            .and_then(Layer::appearance)
            .map_err(|error| error.to_string())
    };
    if look(document)?.preset_name() != target.preset {
        set(document, "preset", target.preset.as_str().into())?;
    }
    let table = |look: &Appearance| toml::Table::try_from(look).map_err(|error| error.to_string());
    let mut changes = Vec::new();
    changed_values(
        "",
        &table(&look(document)?)?,
        &table(&Appearance::from(target))?,
        &mut changes,
    );
    for (key, value) in changes {
        set(document, &key, value)?;
    }
    Ok(())
}

/// The dotted keys of `target` that differ from `current`.
fn changed_values(
    prefix: &str,
    current: &toml::Table,
    target: &toml::Table,
    changes: &mut Vec<(String, Value)>,
) {
    for (name, value) in target {
        let key = format!("{prefix}{name}");
        let old = current.get(name);
        let new = match value {
            toml::Value::Table(table) => {
                let empty = toml::Table::new();
                let old = old.and_then(toml::Value::as_table).unwrap_or(&empty);
                changed_values(&format!("{key}."), old, table, changes);
                continue;
            }
            _ if old == Some(value) => continue,
            toml::Value::String(text) => text.as_str().into(),
            toml::Value::Integer(number) => (*number).into(),
            toml::Value::Boolean(flag) => (*flag).into(),
            toml::Value::Float(number) => short_float(*number).into(),
            toml::Value::Datetime(_) | toml::Value::Array(_) => {
                unreachable!("a look has no dates or arrays")
            }
        };
        changes.push((key, new));
    }
}

/// The shortest decimal for a look's `f32` value, for example 1.1 and not 1.100000023841858.
fn short_float(number: f64) -> f64 {
    (number as f32).to_string().parse().unwrap_or(number)
}

struct Editor {
    document: DocumentMut,
    /// The look of the main file. `None`: it is invalid.
    config_file: Option<Appearance>,
    file: Config,
    /// The saved look of `target`.
    origin: Appearance,
    theme: Option<&'static str>,
    edits: BTreeMap<String, Value>,
    target: Target,
    saved_shared: Shared,
}

impl Editor {
    fn open(
        text: &str,
        overrides: &Overrides,
        active: Option<Appearance>,
        target: Target,
    ) -> Result<Self, String> {
        let layer = Layer::parse(text).map_err(|error| error.to_string())?;
        let file = Config::resolve_file(layer, active.as_ref(), overrides)
            .map_err(|error| error.to_string())?;
        let config_file = if active.is_none() {
            Some(Appearance::from(&file))
        } else {
            Layer::parse(text)
                .and_then(|layer| Config::resolve_file(layer, None, overrides))
                .ok()
                .as_ref()
                .map(Appearance::from)
        };
        let document = text
            .parse::<DocumentMut>()
            .map_err(|error| error.to_string())?;
        Ok(Self {
            document,
            config_file,
            origin: Appearance::from(&file),
            saved_shared: Shared::from(&file),
            file,
            theme: None,
            edits: BTreeMap::new(),
            target,
        })
    }

    fn dirty(&self) -> bool {
        self.origin != Appearance::from(&self.file)
    }

    /// The saved look with `theme` and `edits`, and the current shared values.
    fn look(&self, theme: Option<&str>, edits: &BTreeMap<String, Value>) -> Result<Config, String> {
        let mut document = DocumentMut::new();
        for (key, value) in edits {
            set(&mut document, key, value.clone())?;
        }
        let mut saved = self.file.clone();
        self.origin.apply(&mut saved);
        Layer::parse(&document.to_string())
            .and_then(|edits| saved.with_look(theme, edits))
            .map_err(|error| error.to_string())
    }

    fn set_theme(&mut self, theme: Option<&'static str>) -> Result<(), String> {
        self.file = self.look(theme, &self.edits)?;
        self.theme = theme;
        Ok(())
    }

    fn edit_look(&mut self, key: &str, value: Value) -> Result<(), String> {
        let mut edits = self.edits.clone();
        edits.remove(key);
        // A value that is back at its base is not an edit. A later theme can change it.
        let base = self.look(self.theme, &edits).ok();
        let mut edited = edits.clone();
        edited.insert(key.into(), value);
        self.file = self.look(self.theme, &edited)?;
        self.edits = if base.as_ref() == Some(&self.file) {
            edits
        } else {
            edited
        };
        Ok(())
    }

    fn edit_shared(
        &mut self,
        key: &str,
        value: Value,
        overrides: &Overrides,
    ) -> Result<(), String> {
        let mut document = self.document.clone();
        set(&mut document, key, value)?;
        self.file = Layer::parse(&document.to_string())
            .and_then(|layer| {
                Config::resolve_file(layer, Some(&Appearance::from(&self.file)), overrides)
            })
            .map_err(|error| error.to_string())?;
        self.document = document;
        Ok(())
    }

    /// Makes `target` the profile in the panel, with its saved look.
    fn select(&mut self, target: Target, look: &Appearance) {
        look.apply(&mut self.file);
        self.target = target;
        self.mark_look_saved();
    }

    fn mark_look_saved(&mut self) {
        self.origin = Appearance::from(&self.file);
        self.theme = None;
        self.edits.clear();
    }

    /// The main file with the shared edits, and with the look if the main file holds it.
    /// `None`: nothing changed.
    fn main_text(&self, overrides: &Overrides) -> Result<Option<String>, String> {
        let look_changed = self.target == Target::ConfigFile && self.dirty();
        if !look_changed {
            let shared_changed = !self.saved_shared.matches(&self.file);
            return Ok(shared_changed.then(|| self.document.to_string()));
        }
        let mut document = self.document.clone();
        set_look(&mut document, &self.file)?;
        let text = document.to_string();
        let written = Layer::parse(&text)
            .and_then(|layer| Config::resolve_file(layer, None, overrides))
            .map_err(|error| error.to_string())?;
        if written == self.file {
            Ok(Some(text))
        } else {
            Err("The config file cannot hold this look. Save it as a new profile.".into())
        }
    }
}

#[derive(Clone, Default)]
enum Dialog {
    #[default]
    Settings,
    Profiles(usize),
    Themes(usize),
    Name(String),
    Discard {
        target: Target,
        confirm: bool,
    },
    Delete {
        name: String,
        confirm: bool,
    },
}

pub(crate) struct ProfileDraft {
    pub(crate) entries: Vec<Entry>,
    pub(crate) expected: Option<Vec<u8>>,
    pub(crate) committed: Option<Target>,
    pub(crate) active: Option<Appearance>,
    /// The unnamed look of an older version. A save converts it to a named profile.
    pub(crate) legacy: Option<Appearance>,
    /// A named copy of the legacy look that could not be selected yet.
    pub(crate) legacy_copy: Option<Entry>,
    pub(crate) error: Option<String>,
}

impl Default for ProfileDraft {
    fn default() -> Self {
        Self {
            entries: Vec::new(),
            expected: None,
            committed: Some(Target::ConfigFile),
            active: None,
            legacy: None,
            legacy_copy: None,
            error: None,
        }
    }
}

pub struct Category {
    pub header: Vec<String>,
    pub items: Vec<(String, bool)>,
    pub footer: CategoryFooter,
}

pub struct CategoryFooter {
    pub details: Vec<String>,
    pub status: Option<String>,
    pub help: &'static str,
}

pub struct Settings {
    path: Option<PathBuf>,
    original: Option<String>,
    overrides: Overrides,
    /// `None`: read-only, `status` says why.
    editor: Option<Editor>,
    preview: Config,
    selected: usize,
    profiles: ProfileDraft,
    dialog: Dialog,
    status: String,
}

impl Settings {
    /// `original` is the file text, or `None` when the file does not exist.
    pub fn open(path: Option<PathBuf>, original: Option<String>, overrides: Overrides) -> Self {
        Self::with_profiles(path, original, overrides, ProfileDraft::default())
    }

    pub(crate) fn with_profiles(
        path: Option<PathBuf>,
        original: Option<String>,
        overrides: Overrides,
        mut profiles: ProfileDraft,
    ) -> Self {
        let text = original.as_deref().unwrap_or("");
        let editable = match &path {
            None => Err("no configuration path ($HOME is not set); read-only".to_string()),
            Some(_) => Editor::open(
                text,
                &overrides,
                profiles.active.take(),
                profiles.committed.clone().unwrap_or(Target::ConfigFile),
            )
            .map_err(|error| format!("{error}; fix the file, then reload with Ctrl+Shift+R")),
        };
        let (editor, preview, status) = match editable {
            Ok(editor) => {
                let preview = editor.file.clone().with_display_override(&overrides);
                (
                    Some(editor),
                    preview,
                    profiles.error.take().unwrap_or_default(),
                )
            }
            Err(status) => (
                None,
                Config::resolve(Layer::default(), &overrides).unwrap_or_default(),
                status,
            ),
        };
        Self {
            path,
            original,
            overrides,
            editor,
            preview,
            selected: 0,
            profiles,
            dialog: Dialog::Settings,
            status,
        }
    }

    /// A read-only panel for a file that exists but cannot be read.
    pub fn unreadable(path: PathBuf, error: &std::io::Error, overrides: Overrides) -> Self {
        let mut settings = Self::open(None, None, overrides);
        settings.path = Some(path);
        settings.status = format!("cannot read the file: {error}; read-only");
        settings
    }

    pub fn key(&mut self, key: Key) -> Outcome {
        if self.editor.is_none() {
            return if key == Key::Escape {
                Outcome::Close
            } else {
                Outcome::Nothing
            };
        }
        if !matches!(self.dialog, Dialog::Settings) {
            return self.dialog_key(key);
        }
        if matches!(key, Key::Up | Key::Down) {
            let group = category(self.selected);
            let next = if key == Key::Up {
                (0..self.selected)
                    .rev()
                    .find(|&index| category(index) == group)
            } else {
                (self.selected + 1..ROW_COUNT).find(|&index| category(index) == group)
            };
            return if let Some(index) = next {
                self.selected = index;
                Outcome::Redraw
            } else {
                Outcome::Nothing
            };
        }
        let direction = match key {
            Key::Escape => return Outcome::Close,
            Key::Up | Key::Down => unreachable!("navigation handled above"),
            Key::NextCategory => {
                let current = CATEGORIES
                    .iter()
                    .position(|&group| group == category(self.selected))
                    .unwrap_or(0);
                let next = CATEGORIES[(current + 1) % CATEGORIES.len()];
                self.selected = (0..ROW_COUNT)
                    .find(|&index| category(index) == next)
                    .unwrap_or(0);
                return Outcome::Redraw;
            }
            Key::Browse if self.selected == PROFILE_ROW => {
                self.status.clear();
                self.dialog = Dialog::Profiles(self.target_index());
                return Outcome::Redraw;
            }
            Key::Browse if self.selected == THEME_ROW => {
                self.status.clear();
                self.dialog = Dialog::Themes(self.theme_index().unwrap_or(0));
                return Outcome::Redraw;
            }
            Key::Enter => return self.enter(),
            Key::Browse | Key::Character(_) | Key::Backspace => return Outcome::Nothing,
            Key::Left => -1,
            Key::Right => 1,
        };
        match self.selected {
            PROFILE_ROW => return self.step_profile(direction),
            THEME_ROW => return self.step_theme(direction),
            _ => {}
        }
        let editor = self.editor.as_ref().unwrap();
        let (key, change) = if let Some(row) = row(self.selected) {
            (row.key.to_owned(), (row.change)(&editor.file, direction))
        } else {
            let (key, _, default) = CONTROLS[self.selected - FIRST_CONTROL];
            let current = i64::from(level(&editor.file, key, default));
            let next = (current + direction * 5).clamp(0, 100);
            let change = if next == current {
                Change::Stop(None)
            } else {
                Change::Set(next.into())
            };
            (format!("effects.levels.{key}"), change)
        };
        self.apply(&key, change)
    }

    fn enter(&mut self) -> Outcome {
        match self.editor.as_ref().unwrap().main_text(&self.overrides) {
            Ok(None) if self.profile_write().is_none() => self.report("Nothing to save".into()),
            Ok(main) => Outcome::Save(Save::Draft { main }),
            Err(error) => self.report(error),
        }
    }

    /// What Enter must write besides the main file.
    fn profile_write(&self) -> Option<Write> {
        let editor = self.editor.as_ref()?;
        let switched = self.profiles.committed.as_ref() != Some(&editor.target);
        let appearance = || Appearance::from(&editor.file);
        match &editor.target {
            Target::ConfigFile => switched.then_some(Write::ConfigFile),
            Target::Unnamed => Some(Write::ConvertLegacy(appearance())),
            Target::Named(name) if editor.dirty() => Some(Write::Update {
                entry: self.entry(name)?.clone(),
                appearance: appearance(),
            }),
            Target::Named(name) if switched => Some(Write::Activate(self.entry(name)?.clone())),
            Target::Named(_) => None,
        }
    }

    fn entry(&self, name: &str) -> Option<&Entry> {
        self.profiles
            .entries
            .iter()
            .find(|entry| entry.name == name)
    }

    /// The profiles in the order of the list and of Left/Right.
    fn targets(&self) -> Vec<Target> {
        std::iter::once(Target::ConfigFile)
            .chain(self.profiles.legacy.is_some().then_some(Target::Unnamed))
            .chain(
                self.profiles
                    .entries
                    .iter()
                    .map(|entry| Target::Named(entry.name.clone())),
            )
            .collect()
    }

    fn target_index(&self) -> usize {
        let current = &self.editor.as_ref().unwrap().target;
        self.targets()
            .iter()
            .position(|target| target == current)
            .unwrap_or(0)
    }

    fn theme_index(&self) -> Option<usize> {
        let current = &self.editor.as_ref().unwrap().file.preset;
        SELECTABLE_PRESETS
            .iter()
            .position(|(name, _)| name == current)
    }

    fn step_profile(&mut self, direction: i64) -> Outcome {
        let mut targets = self.targets();
        if targets.len() == 1 {
            return self.report("There is only one profile. Press Space to create one.".into());
        }
        let next = (self.target_index() as i64 + direction).rem_euclid(targets.len() as i64);
        self.choose_profile(targets.swap_remove(next as usize))
    }

    fn step_theme(&mut self, direction: i64) -> Outcome {
        let count = SELECTABLE_PRESETS.len() as i64;
        let next = match self.theme_index() {
            Some(index) => (index as i64 + direction).rem_euclid(count) as usize,
            None if direction > 0 => 0,
            None => SELECTABLE_PRESETS.len() - 1,
        };
        let name = SELECTABLE_PRESETS[next].0;
        // Back at the theme of the saved look: show that look, with its own changes to the theme.
        let saved = self.editor.as_ref().unwrap().origin.preset_name() == name;
        self.choose_theme((!saved).then_some(name))
    }

    fn choose_theme(&mut self, theme: Option<&'static str>) -> Outcome {
        let result = self.editor.as_mut().unwrap().set_theme(theme);
        self.edited(result)
    }

    fn dialog_key(&mut self, key: Key) -> Outcome {
        if key == Key::Escape {
            self.dialog = Dialog::Settings;
            self.status.clear();
            return Outcome::Redraw;
        }
        match self.dialog.clone() {
            Dialog::Profiles(index) => return self.profiles_key(index, key),
            Dialog::Themes(index) => match key {
                Key::Up | Key::Down => {
                    self.dialog = Dialog::Themes(move_index(index, SELECTABLE_PRESETS.len(), key));
                }
                Key::Browse => self.dialog = Dialog::Settings,
                Key::Enter => {
                    self.dialog = Dialog::Settings;
                    self.choose_theme(Some(SELECTABLE_PRESETS[index].0));
                }
                _ => return Outcome::Nothing,
            },
            Dialog::Discard { target, confirm } => match key {
                Key::Up | Key::Down | Key::Left | Key::Right => {
                    self.dialog = Dialog::Discard {
                        target,
                        confirm: !confirm,
                    };
                }
                Key::Enter if confirm => self.show_profile(target),
                Key::Enter => self.dialog = Dialog::Settings,
                _ => return Outcome::Nothing,
            },
            Dialog::Delete { name, confirm } => match key {
                Key::Up | Key::Down | Key::Left | Key::Right => {
                    self.dialog = Dialog::Delete {
                        name,
                        confirm: !confirm,
                    };
                }
                Key::Enter if confirm => {
                    self.dialog = Dialog::Settings;
                    return Outcome::Save(Save::Delete(name));
                }
                Key::Enter => self.dialog = Dialog::Settings,
                _ => return Outcome::Nothing,
            },
            Dialog::Name(mut name) => match key {
                Key::Character(c)
                    if name.len() < 64
                        && (c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-') =>
                {
                    name.push(c);
                    self.dialog = Dialog::Name(name);
                    self.status.clear();
                }
                Key::Backspace => {
                    name.pop();
                    self.dialog = Dialog::Name(name);
                    self.status.clear();
                }
                Key::Enter if !profiles::valid_name(&name) => {
                    return self.report("Use 1–64 lowercase letters, digits or hyphens. Start and end with a letter or digit.".into());
                }
                Key::Enter if self.entry(&name).is_some() => {
                    return self.report(format!(
                        "Profile {name} already exists. Choose a different name."
                    ));
                }
                Key::Enter => {
                    self.dialog = Dialog::Settings;
                    return Outcome::Save(Save::Create(name));
                }
                _ => return Outcome::Nothing,
            },
            Dialog::Settings => unreachable!(),
        }
        Outcome::Redraw
    }

    /// The profile list: the profiles, then the row that creates one.
    fn profiles_key(&mut self, index: usize, key: Key) -> Outcome {
        let mut targets = self.targets();
        match key {
            Key::Up | Key::Down => {
                self.status.clear();
                self.dialog = Dialog::Profiles(move_index(index, targets.len() + 1, key));
            }
            Key::Browse => self.dialog = Dialog::Settings,
            Key::Enter if index == targets.len() => {
                self.status.clear();
                self.dialog = Dialog::Name(String::new());
            }
            Key::Enter => return self.choose_profile(targets.swap_remove(index)),
            Key::Character('d' | 'D') if index < targets.len() => {
                let name = match targets.swap_remove(index) {
                    Target::ConfigFile => {
                        return self.report("The default profile cannot be deleted".into());
                    }
                    Target::Unnamed => {
                        return self.report("Save this look as a profile first".into());
                    }
                    Target::Named(name) => name,
                };
                if self.profile_after_delete(&name).is_none() {
                    return self.report(
                        "The look in the config file is invalid. Choose another profile first."
                            .into(),
                    );
                }
                self.status.clear();
                self.dialog = Dialog::Delete {
                    name,
                    confirm: false,
                };
            }
            _ => return Outcome::Nothing,
        }
        Outcome::Redraw
    }

    /// The profile in use after `deleted` is gone. `None`: that would need the look of the main
    /// file, which is invalid.
    fn profile_after_delete(&self, deleted: &str) -> Option<Target> {
        let is_deleted = |target: &Target| matches!(target, Target::Named(name) if name == deleted);
        let editor = self.editor.as_ref()?;
        let default = editor.config_file.as_ref().map(|_| Target::ConfigFile);
        let committed = match &self.profiles.committed {
            Some(target) if is_deleted(target) => default?,
            Some(target) => target.clone(),
            None => return default,
        };
        Some(if is_deleted(&editor.target) {
            committed
        } else {
            editor.target.clone()
        })
    }

    /// The configuration that becomes active on disk when `deleted` is the saved active profile.
    pub(crate) fn default_after_delete(&self, deleted: &str) -> Option<Config> {
        let active =
            matches!(&self.profiles.committed, Some(Target::Named(name)) if name == deleted);
        let look = self.editor.as_ref()?.config_file.as_ref()?;
        active.then(|| {
            let mut config = self.preview.clone();
            look.apply(&mut config);
            config.with_display_override(&self.overrides)
        })
    }

    fn choose_profile(&mut self, target: Target) -> Outcome {
        let editor = self.editor.as_ref().unwrap();
        if editor.dirty() {
            self.dialog = Dialog::Discard {
                target,
                confirm: false,
            };
        } else {
            self.show_profile(target);
        }
        Outcome::Redraw
    }

    fn show_profile(&mut self, target: Target) {
        self.dialog = Dialog::Settings;
        let editor = self.editor.as_ref().unwrap();
        let look = match &target {
            Target::ConfigFile => editor.config_file.clone(),
            Target::Unnamed => self.profiles.legacy.clone(),
            Target::Named(name) => self.entry(name).map(|entry| entry.appearance.clone()),
        };
        let Some(look) = look else {
            self.status = "The look in the config file is invalid".into();
            return;
        };
        self.editor.as_mut().unwrap().select(target, &look);
        self.refresh_preview();
    }

    fn refresh_preview(&mut self) {
        self.preview = self
            .editor
            .as_ref()
            .unwrap()
            .file
            .clone()
            .with_display_override(&self.overrides);
        self.status.clear();
    }

    fn apply(&mut self, key: &str, change: Change) -> Outcome {
        let value = match change {
            Change::Set(value) => value,
            Change::Stop(hint) => return self.report(hint.unwrap_or_default()),
        };
        let editor = self.editor.as_mut().unwrap();
        let result = if Layer::is_shared_key(key) {
            editor.edit_shared(key, value, &self.overrides)
        } else {
            editor.edit_look(key, value)
        };
        self.edited(result)
    }

    fn edited(&mut self, result: Result<(), String>) -> Outcome {
        match result {
            Ok(()) => {
                self.refresh_preview();
                Outcome::Redraw
            }
            Err(error) => self.report(error),
        }
    }

    fn report(&mut self, status: String) -> Outcome {
        if status == self.status {
            Outcome::Nothing
        } else {
            self.status = status;
            Outcome::Redraw
        }
    }

    /// The file to save next to, and what to save.
    pub(crate) fn save_request(&self, save: Save) -> Option<(PathBuf, SaveRequest)> {
        let (main, profile) = match save {
            Save::Draft { main } => (main, self.profile_write()),
            Save::Create(name) => {
                let appearance = Appearance::from(&self.editor.as_ref()?.file);
                (None, Some(Write::Create { name, appearance }))
            }
            Save::Delete(name) => (None, Some(Write::Delete(self.entry(&name)?.clone()))),
        };
        let request = SaveRequest {
            main_expected: self.original.clone(),
            selector_expected: self.profiles.expected.clone(),
            main,
            profile,
            legacy_copy: self.profiles.legacy_copy.clone(),
        };
        Some((self.path.clone()?, request))
    }

    /// Records every finished write. Edits that were not written stay in the draft.
    pub(crate) fn finish_save(&mut self, report: SaveReport) -> Result<(), String> {
        let Some(editor) = &mut self.editor else {
            return report.result;
        };
        if let Some(text) = report.main {
            if let Ok(document) = text.parse() {
                editor.document = document;
            }
            editor.saved_shared = Shared::from(&editor.file);
            if editor.target == Target::ConfigFile {
                editor.mark_look_saved();
                editor.config_file = Some(editor.origin.clone());
            }
            self.original = Some(text);
        }
        if let Some(entry) = &report.saved {
            // An unselected copy of a legacy look must not become the draft: a retry finds it again.
            let retry_conversion = editor.target == Target::Unnamed
                && report.selected.is_none()
                && report.preserved.is_none();
            if retry_conversion {
                self.profiles.legacy_copy = Some(entry.clone());
            } else {
                editor.target = Target::Named(entry.name.clone());
                editor.mark_look_saved();
            }
        }
        if report.preserved.is_some() {
            self.profiles.legacy_copy.clone_from(&report.preserved);
        }
        for entry in report.preserved.into_iter().chain(report.saved) {
            let entries = &mut self.profiles.entries;
            match entries.binary_search_by(|existing| existing.name.cmp(&entry.name)) {
                Ok(index) => entries[index] = entry,
                Err(index) => entries.insert(index, entry),
            }
        }
        if let Some((target, selector)) = report.selected {
            self.profiles.expected = Some(selector);
            self.profiles.committed = Some(target);
            self.profiles.legacy = None;
            self.profiles.legacy_copy = None;
        }
        if let Some(deleted) = report.deleted {
            let shown = &self.editor.as_ref().unwrap().target;
            if *shown == Target::Named(deleted.name.clone()) {
                let next = self.profiles.committed.clone();
                self.show_profile(next.unwrap_or(Target::ConfigFile));
            }
            if deleted.removed {
                self.profiles
                    .entries
                    .retain(|entry| entry.name != deleted.name);
            }
        }
        self.status = match &report.result {
            Ok(()) => "Saved".into(),
            Err(error) => error.clone(),
        };
        report.result
    }

    /// The text read at open: what `config::save` expects on disk.
    pub fn original(&self) -> Option<&str> {
        self.original.as_deref()
    }

    fn profile_label(&self) -> String {
        let editor = self.editor.as_ref().unwrap();
        let state = if editor.dirty() {
            " (edited)"
        } else if self.profiles.committed.as_ref() != Some(&editor.target) {
            " (not saved)"
        } else {
            ""
        };
        format!("{}{state}", target_label(&editor.target))
    }

    pub fn path(&self) -> Option<&Path> {
        self.path.as_deref()
    }

    pub fn preview(&self) -> &Config {
        &self.preview
    }

    pub fn status(&self) -> &str {
        &self.status
    }

    pub(crate) fn accepts_text(&self) -> bool {
        matches!(self.dialog, Dialog::Name(_) | Dialog::Profiles(_))
    }

    pub fn set_status(&mut self, status: String) {
        self.status = status;
    }

    /// The editable category, with all its items in keyboard navigation order.
    pub fn category(&self) -> Option<Category> {
        let editor = self.editor.as_ref()?;
        if !matches!(self.dialog, Dialog::Settings) {
            return None;
        }
        let group = category(self.selected);
        let mut header = vec![
            " Settings".into(),
            String::new(),
            format!(" {group}  [Tab switches category]"),
        ];
        match self.selected {
            PROFILE_ROW => header.push(" Space: new, choose or delete a profile.".into()),
            THEME_ROW => header.push(" Space: list the themes.".into()),
            _ => {}
        }
        let items = (0..ROW_COUNT)
            .filter(|&index| category(index) == group)
            .map(|index| {
                let (label, value) = if let Some(row) = row(index) {
                    let mut value = if index == PROFILE_ROW {
                        self.profile_label()
                    } else {
                        (row.value)(&self.preview)
                    };
                    if let Some(option) = (row.overridden)(&self.overrides) {
                        value = format!("{value} ({option}; file: {})", (row.value)(&editor.file));
                    }
                    (row.label, value)
                } else {
                    let (key, label, default) = CONTROLS[index - FIRST_CONTROL];
                    (label, format!("{}%", level(&self.preview, key, default)))
                };
                (field(label, &value), index == self.selected)
            })
            .collect();
        Some(Category {
            header,
            items,
            footer: CategoryFooter {
                details: self.file_details(),
                status: self.status_line(),
                help: " Up/Down select  Left/Right change  Enter save  Esc cancel",
            },
        })
    }

    /// The panel text, one entry per line, with the selected row marked.
    pub fn lines(&self) -> Vec<(String, bool)> {
        match &self.dialog {
            Dialog::Profiles(index) => {
                let rows = self
                    .targets()
                    .iter()
                    .map(|target| target_label(target).to_string())
                    .chain(std::iter::once("+ New profile from this look".into()))
                    .collect();
                let help = " Up/Down select  Enter choose  D delete  Esc back";
                return self.list("Profiles", rows, *index, help);
            }
            Dialog::Themes(index) => {
                let rows = SELECTABLE_PRESETS
                    .iter()
                    .map(|(name, _)| name.to_string())
                    .collect();
                let help = " Up/Down select  Enter choose  Esc back";
                return self.list("Themes", rows, *index, help);
            }
            Dialog::Name(name) => {
                let mut lines = vec![
                    (" New profile from this look".into(), false),
                    (format!(" Profile name  {name}_"), true),
                ];
                lines.extend(self.status_line().into_iter().map(|status| (status, false)));
                lines.push((" Enter save  Esc back".into(), false));
                return lines;
            }
            Dialog::Discard { confirm, .. } => {
                return vec![
                    (" Discard the unsaved look?".into(), false),
                    (" Go Back".into(), !confirm),
                    (" Discard and Switch".into(), *confirm),
                    (" Up/Down select  Enter confirm  Esc back".into(), false),
                ];
            }
            Dialog::Delete { name, confirm } => {
                return vec![
                    (format!(" Delete profile {name}?"), false),
                    (" Go Back".into(), !confirm),
                    (" Delete".into(), *confirm),
                    (" Up/Down select  Enter confirm  Esc back".into(), false),
                ];
            }
            Dialog::Settings => {}
        }
        let unselected = |text| (text, false);
        if let Some(category) = self.category() {
            return category
                .header
                .into_iter()
                .map(unselected)
                .chain(category.items)
                .chain(std::iter::once(unselected(String::new())))
                .chain(category.footer.details.into_iter().map(unselected))
                .chain(std::iter::once(unselected(String::new())))
                .chain(category.footer.status.into_iter().map(unselected))
                .chain(std::iter::once(unselected(category.footer.help.into())))
                .collect();
        }
        let mut lines = vec![unselected(" Settings".into()), unselected(String::new())];
        lines.extend(self.file_details().into_iter().map(unselected));
        lines.push(unselected(String::new()));
        lines.extend(self.status_line().into_iter().map(unselected));
        lines.push(unselected(" Esc close".into()));
        lines
    }

    /// The page of `rows` that holds the selected `index`.
    fn list(
        &self,
        title: &str,
        rows: Vec<String>,
        index: usize,
        help: &str,
    ) -> Vec<(String, bool)> {
        const PAGE_SIZE: usize = 6;
        let mut lines = vec![(format!(" {title}  {}/{}", index + 1, rows.len()), false)];
        lines.extend(
            rows.into_iter()
                .enumerate()
                .skip(index / PAGE_SIZE * PAGE_SIZE)
                .take(PAGE_SIZE)
                .map(|(row, name)| (format!(" {name}"), row == index)),
        );
        lines.extend(self.status_line().into_iter().map(|status| (status, false)));
        lines.push((help.into(), false));
        lines
    }

    fn file_details(&self) -> Vec<String> {
        let family = self.preview.font.normal.family.as_str();
        let family = if family.is_empty() {
            "system monospace"
        } else {
            family
        };
        let path = self.path.as_ref().map_or_else(
            || "none".into(),
            |path| {
                self.profiles
                    .committed
                    .as_ref()
                    .and_then(|target| profiles::Store::new(path).target_path(target))
                    .unwrap_or_else(|| path.clone())
                    .display()
                    .to_string()
            },
        );
        vec![
            field("Font family", family),
            field("File", &path),
            self.path.as_ref().map_or_else(String::new, |path| {
                format!(" Edit {} for shell settings.", path.display())
            }),
        ]
    }

    fn status_line(&self) -> Option<String> {
        (!self.status.is_empty()).then(|| format!(" {} ", self.status))
    }
}

fn target_label(target: &Target) -> &str {
    match target {
        Target::ConfigFile => "Default (config file)",
        Target::Unnamed => "Saved look",
        Target::Named(name) => name,
    }
}

fn move_index(index: usize, count: usize, key: Key) -> usize {
    if key == Key::Up {
        (index + count - 1) % count
    } else {
        (index + 1) % count
    }
}

fn field(label: &str, value: &str) -> String {
    format!(" {label:<LABEL_WIDTH$} {value} ")
}

#[cfg(test)]
mod tests {
    use super::{CONTROLS, FIRST_CONTROL, category};

    #[test]
    fn crt_controls_keep_their_categories() {
        let keys_in = |group: &str| -> Vec<&str> {
            CONTROLS
                .iter()
                .enumerate()
                .filter(|&(index, _)| category(FIRST_CONTROL + index) == group)
                .map(|(_, (key, _, _))| *key)
                .collect()
        };
        assert_eq!(
            keys_in("General"),
            [
                "brightness",
                "contrast",
                "margin",
                "radius",
                "frame_size",
                "frame_red",
                "frame_green",
                "frame_blue"
            ]
        );
        assert_eq!(
            keys_in("Terminal"),
            [
                "red",
                "green",
                "blue",
                "background_red",
                "background_green",
                "background_blue",
                "chroma",
                "saturation"
            ]
        );
        assert_eq!(keys_in("Effects").len(), CONTROLS.len() - 16);
    }
}
