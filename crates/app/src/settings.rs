//! Quick Settings drafts appearance separately from the shared TOML document.

use std::path::{Path, PathBuf};

use toml_edit::{DocumentMut, Item, Value};

use crate::config::{
    Appearance, Config, FONT_SIZE, Layer, MAX_SCROLLBACK_LINES, Overrides, SELECTABLE_PRESETS,
    Shared, TAB_HEIGHT, TAB_PADDING, TAB_WIDTH, TabPosition,
};
use crate::panel::Line;
use crate::profiles::{self, Entry, SaveReport, Target};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Key {
    Up,
    Down,
    Left,
    Right,
    Enter,
    Escape,
    First,
    Last,
    NextCategory,
    PreviousCategory,
    /// Toggles an on/off row or opens the profile list.
    Activate,
    Character(char),
    Backspace,
    /// Mouse: open the category with this index.
    Category(usize),
    /// Mouse: select the row with this index.
    Row(usize),
    /// Mouse: select a row, then change it like Left or Right.
    Decrease(usize),
    Increase(usize),
    /// Mouse: confirm the choice with this index in a dialog.
    Choice(usize),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Outcome {
    Nothing,
    Redraw,
    Close,
    /// Validate the preview and save this exact text.
    Save(String),
    SaveAppearance(AppearanceAction),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum AppearanceAction {
    Keep,
    Create(String),
    Update,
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
        key: "preset",
        value: |config| config.preset.clone(),
        change: |_, _| unreachable!("handled by profile navigation"),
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

fn rows_in(group: &str) -> impl Iterator<Item = usize> {
    (0..ROW_COUNT).filter(move |&index| category(index) == group)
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

/// The second choice of the discard dialog.
const DISCARD: usize = 1;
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

struct Editor {
    document: DocumentMut,
    config_file: Option<Appearance>,
    file: Config,
    origin: Appearance,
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
            target,
        })
    }

    fn dirty(&self) -> bool {
        self.origin != Appearance::from(&self.file)
    }
}

#[derive(Clone, Default)]
enum Dialog {
    #[default]
    Settings,
    Profiles(usize),
    Save(usize),
    Name(String),
    Discard {
        index: usize,
        confirm: bool,
    },
}

#[derive(Clone, Copy)]
enum SaveChoice {
    Keep,
    New,
    Update,
    Shared,
}

impl SaveChoice {
    fn label(self) -> &'static str {
        match self {
            Self::Keep => "Save Current Appearance",
            Self::New => "Save as New Profile",
            Self::Update => "Update Profile",
            Self::Shared => "Save Shared Settings",
        }
    }
}

pub(crate) struct ProfileDraft {
    pub(crate) entries: Vec<Entry>,
    pub(crate) expected: Option<Vec<u8>>,
    pub(crate) committed: Option<Target>,
    pub(crate) active: Option<Appearance>,
    pub(crate) error: Option<String>,
}

impl ProfileDraft {
    /// The main file, the saved profiles, and the presets.
    fn choice_count(&self) -> usize {
        1 + self.entries.len() + SELECTABLE_PRESETS.len()
    }
}

impl Default for ProfileDraft {
    fn default() -> Self {
        Self {
            entries: Vec::new(),
            expected: None,
            committed: Some(Target::ConfigFile),
            active: None,
            error: None,
        }
    }
}

/// One list on the panel: a settings category or the choices of a dialog.
pub struct Category {
    pub title: &'static str,
    pub strip: Option<CategoryStrip>,
    pub items: Vec<Line>,
    pub footer: CategoryFooter,
}

/// The category names, or only the current one where the names do not fit.
pub struct CategoryStrip {
    pub full: Line,
    pub narrow: Line,
}

pub struct CategoryFooter {
    pub details: Vec<String>,
    pub status: Option<String>,
    pub help: Line,
    /// Replaces `help` where it does not fit.
    pub short_help: Line,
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
        if let Key::Decrease(index) | Key::Increase(index) = key {
            let selected = self.key(Key::Row(index));
            let changed = self.key(if matches!(key, Key::Decrease(_)) {
                Key::Left
            } else {
                Key::Right
            });
            return if changed == Outcome::Nothing {
                selected
            } else {
                changed
            };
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
            Key::Up | Key::Down | Key::Decrease(_) | Key::Increase(_) => {
                unreachable!("handled above")
            }
            Key::First => return self.select(rows_in(category(self.selected)).next()),
            Key::Last => return self.select(rows_in(category(self.selected)).last()),
            Key::Row(index) => return self.select(Some(index).filter(|&index| index < ROW_COUNT)),
            Key::NextCategory => return self.key(Key::Category(self.next_category())),
            Key::PreviousCategory => return self.key(Key::Category(self.previous_category())),
            Key::Category(index) => {
                let group = CATEGORIES.get(index);
                return self.select(group.and_then(|group| rows_in(group).next()));
            }
            Key::Activate if self.selected == 0 => {
                let editor = self.editor.as_ref().unwrap();
                let index = match &editor.target {
                    Target::Named(name) => self
                        .profiles
                        .entries
                        .iter()
                        .position(|entry| &entry.name == name)
                        .map_or(0, |index| index + 1),
                    _ => 0,
                };
                self.dialog = Dialog::Profiles(index);
                return Outcome::Redraw;
            }
            Key::Enter => return self.enter(),
            Key::Activate => {
                let file = &self.editor.as_ref().unwrap().file;
                let toggle = row(self.selected).map(|row| (row.key, (row.change)(file, 1)));
                return match toggle {
                    Some((key, change @ Change::Set(Value::Boolean(_)))) => self.apply(key, change),
                    _ => Outcome::Nothing,
                };
            }
            Key::Character(_) | Key::Backspace | Key::Choice(_) => return Outcome::Nothing,
            Key::Left => -1,
            Key::Right => 1,
        };
        let editor = self.editor.as_ref().unwrap();
        if self.selected == 0 {
            let entries = &self.profiles.entries;
            let count = (entries.len() + SELECTABLE_PRESETS.len()) as i64;
            let preset_index = || {
                SELECTABLE_PRESETS
                    .iter()
                    .position(|(name, _)| *name == editor.file.preset)
                    .map(|index| entries.len() + index)
            };
            let index = match &editor.target {
                Target::Named(name) if !editor.dirty() => {
                    entries.iter().position(|entry| &entry.name == name)
                }
                Target::Unnamed if !editor.dirty() && !entries.is_empty() => {
                    let index = if direction > 0 { 1 } else { entries.len() };
                    return self.choose_profile(index);
                }
                _ => preset_index(),
            }
            .map_or(if direction > 0 { count - 1 } else { 0 }, |index| {
                index as i64
            });
            let mut next = (index + direction).rem_euclid(count) as usize;
            if editor.dirty()
                && let Target::Named(name) = &editor.target
                && entries.get(next).is_some_and(|entry| &entry.name == name)
            {
                next = (next as i64 + direction).rem_euclid(count) as usize;
            }
            return self.choose_profile(next + 1);
        }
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

    fn select(&mut self, row: Option<usize>) -> Outcome {
        match row {
            Some(row) if row != self.selected => {
                self.selected = row;
                Outcome::Redraw
            }
            _ => Outcome::Nothing,
        }
    }

    fn category_index(&self) -> usize {
        let group = category(self.selected);
        CATEGORIES
            .iter()
            .position(|&name| name == group)
            .unwrap_or(0)
    }

    fn next_category(&self) -> usize {
        (self.category_index() + 1) % CATEGORIES.len()
    }

    fn previous_category(&self) -> usize {
        (self.category_index() + CATEGORIES.len() - 1) % CATEGORIES.len()
    }

    fn enter(&mut self) -> Outcome {
        let editor = self.editor.as_ref().unwrap();
        let dirty = editor.dirty();
        let switched = self.profiles.committed.as_ref() != Some(&editor.target);
        let shared = self.shared_draft();
        if !dirty && switched && shared.is_none() {
            return Outcome::SaveAppearance(AppearanceAction::Keep);
        }
        if !dirty
            && !switched
            && let Some(text) = shared
        {
            return Outcome::Save(text);
        }
        self.dialog = Dialog::Save(0);
        Outcome::Redraw
    }

    fn shared_draft(&self) -> Option<String> {
        let editor = self.editor.as_ref()?;
        (!editor.saved_shared.matches(&editor.file)).then(|| editor.document.to_string())
    }

    fn save_choices(&self) -> Vec<SaveChoice> {
        let editor = self.editor.as_ref().unwrap();
        let mut choices = Vec::new();
        if editor.dirty() || self.profiles.committed.as_ref() != Some(&editor.target) {
            choices.push(SaveChoice::Keep);
        }
        choices.push(SaveChoice::New);
        if matches!(editor.target, Target::Named(_)) && editor.dirty() {
            choices.push(SaveChoice::Update);
        }
        if self.shared_draft().is_some() {
            choices.push(SaveChoice::Shared);
        }
        choices
    }

    fn dialog_key(&mut self, key: Key) -> Outcome {
        if key == Key::Escape {
            self.dialog = Dialog::Settings;
            self.status.clear();
            return Outcome::Redraw;
        }
        if let Key::Choice(choice) = key {
            self.dialog = match self.dialog {
                Dialog::Profiles(_) if choice < self.profiles.choice_count() => {
                    Dialog::Profiles(choice)
                }
                Dialog::Save(_) if choice < self.save_choices().len() => Dialog::Save(choice),
                Dialog::Discard { index, .. } => Dialog::Discard {
                    index,
                    confirm: choice == DISCARD,
                },
                _ => return Outcome::Nothing,
            };
            return self.dialog_key(Key::Enter);
        }
        match self.dialog.clone() {
            Dialog::Profiles(index) => match key {
                Key::Up | Key::Down | Key::First | Key::Last => {
                    let count = self.profiles.choice_count();
                    self.dialog = Dialog::Profiles(move_index(index, count, key));
                }
                Key::Activate => self.dialog = Dialog::Settings,
                Key::Enter => return self.choose_profile(index),
                _ => return Outcome::Nothing,
            },
            Dialog::Discard { index, confirm } => match key {
                Key::Up | Key::Down | Key::Left | Key::Right => {
                    self.dialog = Dialog::Discard {
                        index,
                        confirm: !confirm,
                    };
                }
                Key::Enter if confirm => self.choose_saved(index),
                Key::Enter => self.dialog = Dialog::Settings,
                _ => return Outcome::Nothing,
            },
            Dialog::Save(index) => match key {
                Key::Up | Key::Down | Key::First | Key::Last => {
                    self.dialog = Dialog::Save(move_index(index, self.save_choices().len(), key));
                }
                Key::Enter => {
                    self.dialog = Dialog::Settings;
                    return match self.save_choices()[index] {
                        SaveChoice::Keep => Outcome::SaveAppearance(AppearanceAction::Keep),
                        SaveChoice::Update => Outcome::SaveAppearance(AppearanceAction::Update),
                        SaveChoice::Shared => Outcome::Save(self.shared_draft().unwrap()),
                        SaveChoice::New => {
                            self.dialog = Dialog::Name(String::new());
                            Outcome::Redraw
                        }
                    };
                }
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
                Key::Enter if self.profiles.entries.iter().any(|entry| entry.name == name) => {
                    return self.report(format!(
                        "Profile {name} already exists. Choose a different name."
                    ));
                }
                Key::Enter => {
                    self.dialog = Dialog::Settings;
                    return Outcome::SaveAppearance(AppearanceAction::Create(name));
                }
                _ => return Outcome::Nothing,
            },
            Dialog::Settings => unreachable!(),
        }
        Outcome::Redraw
    }

    fn choose_profile(&mut self, index: usize) -> Outcome {
        let saved_count = 1 + self.profiles.entries.len();
        if index >= saved_count {
            let in_picker = matches!(self.dialog, Dialog::Profiles(_));
            self.dialog = Dialog::Settings;
            let outcome = self.apply_preset(SELECTABLE_PRESETS[index - saved_count].0);
            return if in_picker { Outcome::Redraw } else { outcome };
        }
        let editor = self.editor.as_ref().unwrap();
        let same = match (&editor.target, index) {
            (Target::ConfigFile, 0) => true,
            (Target::Named(name), index) if index > 0 => {
                name == &self.profiles.entries[index - 1].name
            }
            _ => false,
        };
        if same && !editor.dirty() && self.profiles.committed.is_some() {
            self.dialog = Dialog::Settings;
        } else if editor.dirty() {
            self.dialog = Dialog::Discard {
                index,
                confirm: false,
            };
        } else {
            self.choose_saved(index);
        }
        Outcome::Redraw
    }

    fn choose_saved(&mut self, index: usize) {
        self.dialog = Dialog::Settings;
        let editor = self.editor.as_mut().unwrap();
        let (appearance, target) = if index == 0 {
            let Some(appearance) = &editor.config_file else {
                self.status = "The main file's appearance is invalid".into();
                return;
            };
            (appearance, Target::ConfigFile)
        } else {
            let entry = &self.profiles.entries[index - 1];
            (&entry.appearance, Target::Named(entry.name.clone()))
        };
        appearance.apply(&mut editor.file);
        editor.origin = Appearance::from(&editor.file);
        editor.target = target;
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

    fn apply_preset(&mut self, name: &str) -> Outcome {
        let editor = self.editor.as_mut().unwrap();
        match editor.file.with_preset(name) {
            Ok(file) => {
                editor.file = file;
                self.refresh_preview();
                Outcome::Redraw
            }
            Err(error) => self.report(error.to_string()),
        }
    }

    fn apply(&mut self, key: &str, change: Change) -> Outcome {
        let value = match change {
            Change::Set(value) => value,
            Change::Stop(hint) => return self.report(hint.unwrap_or_default()),
        };
        let editor = self.editor.as_mut().unwrap();
        let result = if Layer::is_shared_key(key) {
            let mut document = editor.document.clone();
            set(&mut document, key, value).and_then(|()| {
                let layer =
                    Layer::parse(&document.to_string()).map_err(|error| error.to_string())?;
                editor.file = Config::resolve_file(
                    layer,
                    Some(&Appearance::from(&editor.file)),
                    &self.overrides,
                )
                .map_err(|error| error.to_string())?;
                editor.document = document;
                Ok(())
            })
        } else {
            let mut document = DocumentMut::new();
            set(&mut document, key, value).and_then(|()| {
                let layer =
                    Layer::parse(&document.to_string()).map_err(|error| error.to_string())?;
                editor.file = editor
                    .file
                    .with_appearance_layer(layer)
                    .map_err(|error| error.to_string())?;
                Ok(())
            })
        };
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

    pub(crate) fn appearance_write(&self, action: AppearanceAction) -> Option<profiles::Write> {
        let editor = self.editor.as_ref()?;
        let appearance = Appearance::from(&editor.file);
        let entry = |name: &str| {
            self.profiles
                .entries
                .iter()
                .find(|entry| entry.name == name)
        };
        use profiles::Write;
        Some(match action {
            AppearanceAction::Keep if editor.dirty() => Write::Unnamed(appearance),
            AppearanceAction::Keep => match &editor.target {
                Target::ConfigFile => Write::ConfigFile,
                Target::Unnamed => Write::Unnamed(appearance),
                Target::Named(name) => Write::Activate(entry(name)?.clone()),
            },
            AppearanceAction::Create(name) => Write::Named {
                name,
                appearance,
                expected: None,
            },
            AppearanceAction::Update => {
                let Target::Named(name) = &editor.target else {
                    return None;
                };
                Write::Named {
                    name: name.clone(),
                    appearance,
                    expected: Some(entry(name)?.text.clone()),
                }
            }
        })
    }

    pub(crate) fn expected_selection(&self) -> Option<&[u8]> {
        self.profiles.expected.as_deref()
    }

    pub(crate) fn finish_appearance_save(
        &mut self,
        target: Target,
        report: SaveReport,
    ) -> Result<(), String> {
        let wrote_profile = report.written.is_some();
        if let Some(entry) = report.written {
            let editor = self.editor.as_mut().unwrap();
            editor.origin = entry.appearance.clone();
            editor.target = Target::Named(entry.name.clone());
            match self
                .profiles
                .entries
                .binary_search_by(|existing| existing.name.cmp(&entry.name))
            {
                Ok(index) => self.profiles.entries[index] = entry,
                Err(index) => self.profiles.entries.insert(index, entry),
            }
        }
        match report.selector {
            Ok(expected) => {
                if let Some(expected) = expected {
                    self.profiles.expected = Some(expected);
                }
                self.profiles.committed = Some(target.clone());
                let editor = self.editor.as_mut().unwrap();
                editor.origin = Appearance::from(&editor.file);
                editor.target = target;
                self.status = "Saved".into();
                Ok(())
            }
            Err(error) if wrote_profile => Err(format!(
                "Profile file saved. Its selection could not be saved: {error}"
            )),
            Err(error) => Err(error),
        }
    }

    /// The text read at open: what `config::save` expects on disk.
    pub fn original(&self) -> Option<&str> {
        self.original.as_deref()
    }

    pub fn mark_saved(&mut self, text: String) {
        self.original = Some(text);
        if let Some(editor) = &mut self.editor {
            editor.saved_shared = Shared::from(&editor.file);
        }
        self.status = "Saved".into();
    }

    pub(crate) fn appearance_save_config(&self) -> Option<Config> {
        let editor = self.editor.as_ref()?;
        let mut config = self.preview.clone();
        editor.saved_shared.apply(&mut config);
        Some(config)
    }

    fn profile_label(&self) -> String {
        let Some(editor) = &self.editor else {
            return self.preview.preset.clone();
        };
        if let Target::Named(name) = &editor.target {
            let edited = if editor.dirty() { " (edited)" } else { "" };
            profile_with_preset(name, &editor.file.preset, edited)
        } else if editor.target == Target::Unnamed {
            let edited = if editor.dirty() { " (edited)" } else { "" };
            profile_with_preset("Current Appearance", &editor.file.preset, edited)
        } else if editor.file.preset == crate::config::DEFAULT_PRESET {
            if editor.target == Target::ConfigFile && !editor.dirty() {
                "Config File Appearance".into()
            } else {
                "Current Appearance".into()
            }
        } else {
            editor.file.preset.clone()
        }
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

    pub(crate) fn accepts_name(&self) -> bool {
        matches!(self.dialog, Dialog::Name(_))
    }

    pub fn set_status(&mut self, status: String) {
        self.status = status;
    }

    /// The visible list with all its items in keyboard order, or `None` while the panel shows
    /// text entry or a read-only file.
    pub fn category(&self) -> Option<Category> {
        let editor = self.editor.as_ref()?;
        let choices = |title, labels: Vec<String>, selected| Category {
            title,
            strip: None,
            items: labels
                .into_iter()
                .enumerate()
                .map(|(index, label)| {
                    Line::new(format!(" {label}")).row(Key::Choice(index), index == selected)
                })
                .collect(),
            footer: CategoryFooter {
                details: Vec::new(),
                status: self.status_line(),
                help: help(" Up/Down select  ", "Enter choose", "Esc back"),
                short_help: help("", "Enter", "Esc"),
            },
        };
        match &self.dialog {
            Dialog::Settings => Some(self.settings_category(editor)),
            Dialog::Name(_) => None,
            Dialog::Profiles(index) => Some(choices(" Profiles", self.profile_choices(), *index)),
            Dialog::Save(index) => Some(choices(
                " Save appearance",
                self.save_choices()
                    .into_iter()
                    .map(|choice| choice.label().into())
                    .collect(),
                *index,
            )),
            Dialog::Discard { confirm, .. } => Some(choices(
                " Discard unsaved appearance edits?",
                vec!["Go Back".into(), "Discard and Switch".into()],
                if *confirm { DISCARD } else { 0 },
            )),
        }
    }

    fn profile_choices(&self) -> Vec<String> {
        std::iter::once("Config File Appearance".to_string())
            .chain(self.profiles.entries.iter().map(|entry| {
                profile_with_preset(&entry.name, entry.appearance.preset_name(), " (saved)")
            }))
            .chain(SELECTABLE_PRESETS.iter().map(|(name, _)| name.to_string()))
            .collect()
    }

    fn settings_category(&self, editor: &Editor) -> Category {
        Category {
            title: " Settings",
            strip: Some(self.category_strip()),
            items: rows_in(category(self.selected))
                .map(|index| self.setting_line(editor, index))
                .collect(),
            footer: CategoryFooter {
                details: self.file_details(),
                status: self.status_line(),
                help: help(
                    " Up/Down select  Left/Right change  Space toggle or list  Tab category  ",
                    "Enter save",
                    "Esc close",
                ),
                short_help: help("", "Enter", "Esc"),
            },
        }
    }

    fn category_strip(&self) -> CategoryStrip {
        let current = self.category_index();
        let mut full = Line::default();
        for (index, name) in CATEGORIES.iter().enumerate() {
            let name = if index == current {
                format!("[{name}]")
            } else {
                format!(" {name} ")
            };
            full = full.target(&name, Key::Category(index));
        }
        let narrow = Line::default()
            .target(" < ", Key::PreviousCategory)
            .then(CATEGORIES[current])
            .target(" > ", Key::NextCategory);
        CategoryStrip { full, narrow }
    }

    fn setting_line(&self, editor: &Editor, index: usize) -> Line {
        let (label, value) = if let Some(row) = row(index) {
            let mut value = if row.key == "preset" {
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
        let selected = index == self.selected;
        let line = Line::new(format!(" {label:<LABEL_WIDTH$}")).target(" < ", Key::Decrease(index));
        // The selected profile name opens the list, like Space.
        let line = if index == 0 && selected {
            line.target(&value, Key::Activate)
        } else {
            line.then(&value)
        };
        line.target(" > ", Key::Increase(index))
            .row(Key::Row(index), selected)
    }

    /// The panel text, one entry per line, with the selected row marked.
    pub fn lines(&self) -> Vec<Line> {
        if let Some(category) = self.category() {
            return std::iter::once(Line::new(category.title))
                .chain(category.strip.map(|strip| strip.full))
                .chain(category.items)
                .chain(category.footer.details.into_iter().map(Line::new))
                .chain(category.footer.status.map(Line::new))
                .chain([category.footer.help])
                .collect();
        }
        if let Dialog::Name(name) = &self.dialog {
            let mut lines = vec![
                Line::new(" Save as New Profile"),
                Line::new(format!(" Profile name  {name}_")).selected(true),
            ];
            lines.extend(self.status_line().map(Line::new));
            lines.push(help(" ", "Enter save", "Esc back"));
            return lines;
        }
        let mut lines = vec![Line::new(" Settings"), Line::default()];
        lines.extend(self.file_details().into_iter().map(Line::new));
        lines.push(Line::default());
        lines.extend(self.status_line().map(Line::new));
        lines.push(close_button());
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
            " Edit the file for shell settings.".into(),
        ]
    }

    fn status_line(&self) -> Option<String> {
        (!self.status.is_empty()).then(|| format!(" {} ", self.status))
    }
}

fn profile_with_preset(name: &str, preset: &str, status: &str) -> String {
    if preset == crate::config::DEFAULT_PRESET {
        format!("{name}{status}")
    } else {
        format!("{name} ({preset}){status}")
    }
}

fn move_index(index: usize, count: usize, key: Key) -> usize {
    match key {
        Key::First => 0,
        Key::Last => count - 1,
        Key::Up => (index + count - 1) % count,
        _ => (index + 1) % count,
    }
}

/// The keys, then buttons that send Enter and Escape.
fn help(keys: &str, enter: &str, escape: &str) -> Line {
    Line::new(keys)
        .target(&button(enter), Key::Enter)
        .then(" ")
        .target(&button(escape), Key::Escape)
}

pub(crate) fn close_button() -> Line {
    Line::new(" ").target(&button("Esc close"), Key::Escape)
}

/// No-break spaces keep a button on one row.
fn button(label: &str) -> String {
    format!("[{}]", label.replace(' ', "\u{a0}"))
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
