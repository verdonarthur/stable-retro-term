use std::fs::{self, File};
use std::io;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::config::{self, Colors, Config, ConfigError, Effects, Font, SaveError};

#[derive(Clone, Debug, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Appearance {
    preset: Option<String>,
    effects: Effects,
    font: Font,
    colors: Colors,
}

impl From<&Config> for Appearance {
    fn from(config: &Config) -> Self {
        Self {
            preset: Some(config.preset.clone()),
            effects: config.effects.clone(),
            font: config.font.clone(),
            colors: config.colors.clone(),
        }
    }
}

impl Appearance {
    pub(crate) fn preset_name(&self) -> &str {
        self.preset.as_deref().unwrap_or(config::DEFAULT_PRESET)
    }

    pub(crate) fn apply(&self, config: &mut Config) {
        config.preset = self.preset_name().into();
        config.effects.clone_from(&self.effects);
        config.font.clone_from(&self.font);
        config.colors.clone_from(&self.colors);
    }

    fn validate(&self) -> Result<(), ConfigError> {
        let mut config = Config::default();
        self.apply(&mut config);
        config.validate()
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Target {
    ConfigFile,
    Unnamed,
    Named(String),
}

#[derive(Default, Deserialize, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub(crate) enum Selection {
    #[default]
    ConfigFile,
    Unnamed {
        appearance: Box<Appearance>,
    },
    Named {
        name: String,
    },
}

impl Selection {
    pub(crate) fn target(&self) -> Target {
        match self {
            Self::ConfigFile => Target::ConfigFile,
            Self::Unnamed { .. } => Target::Unnamed,
            Self::Named { name } => Target::Named(name.clone()),
        }
    }
}

#[derive(Clone, Debug)]
pub(crate) struct Entry {
    pub(crate) name: String,
    pub(crate) text: String,
    pub(crate) appearance: Appearance,
}

pub(crate) enum Write {
    ConfigFile,
    Unnamed(Appearance),
    Activate(Entry),
    Named {
        name: String,
        appearance: Appearance,
        expected: Option<String>,
    },
}

impl Write {
    pub(crate) fn target(&self) -> Target {
        match self {
            Self::ConfigFile => Target::ConfigFile,
            Self::Unnamed(_) => Target::Unnamed,
            Self::Activate(entry) => Target::Named(entry.name.clone()),
            Self::Named { name, .. } => Target::Named(name.clone()),
        }
    }
}

pub(crate) struct SaveReport {
    pub(crate) selector: Result<Option<Vec<u8>>, String>,
    pub(crate) written: Option<Entry>,
}

#[derive(Debug)]
pub(crate) struct Store {
    root: PathBuf,
}

pub(crate) fn valid_name(name: &str) -> bool {
    let alphanumeric = |c: u8| c.is_ascii_lowercase() || c.is_ascii_digit();
    let bytes = name.as_bytes();
    (1..=64).contains(&bytes.len())
        && alphanumeric(bytes[0])
        && alphanumeric(bytes[bytes.len() - 1])
        && bytes.iter().all(|&c| alphanumeric(c) || c == b'-')
}

impl Store {
    pub(crate) fn new(main: &Path) -> Self {
        let mut root = main.as_os_str().to_owned();
        root.push(".profiles");
        Self { root: root.into() }
    }

    fn current_path(&self) -> PathBuf {
        self.root.join("current.toml")
    }

    /// The file that holds the appearance of `target`.
    pub(crate) fn target_path(&self, target: &Target) -> Option<PathBuf> {
        match target {
            Target::ConfigFile => None,
            Target::Unnamed => Some(self.current_path()),
            Target::Named(name) => self.named_path(name).ok(),
        }
    }

    fn named_path(&self, name: &str) -> io::Result<PathBuf> {
        if !valid_name(name) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "invalid profile name",
            ));
        }
        Ok(self.root.join("named").join(format!("{name}.toml")))
    }

    pub(crate) fn lock(&self) -> io::Result<File> {
        fs::create_dir_all(&self.root)?;
        let lock = File::options()
            .write(true)
            .create(true)
            .truncate(false)
            .open(self.root.join(".lock"))?;
        lock.lock()?;
        Ok(lock)
    }

    pub(crate) fn read_current(&self) -> Result<Option<Vec<u8>>, ConfigError> {
        let path = self.current_path();
        read_regular(&path).map_err(|error| at(path, error))
    }

    pub(crate) fn selection(&self, text: Option<&[u8]>) -> Result<Selection, ConfigError> {
        let Some(text) = text else {
            return Ok(Selection::ConfigFile);
        };
        let path = self.current_path();
        let text = std::str::from_utf8(text).map_err(|error| at(path.clone(), error))?;
        let selection: Selection = parse(&path, text)?;
        if let Selection::Unnamed { appearance } = &selection {
            appearance.validate().map_err(|error| at(path, error))?;
        }
        Ok(selection)
    }

    pub(crate) fn appearance(
        &self,
        selection: &Selection,
    ) -> Result<Option<Appearance>, ConfigError> {
        match selection {
            Selection::ConfigFile => Ok(None),
            Selection::Unnamed { appearance } => Ok(Some((**appearance).clone())),
            Selection::Named { name } => self.entry(name).map(|entry| Some(entry.appearance)),
        }
    }

    pub(crate) fn entry(&self, name: &str) -> Result<Entry, ConfigError> {
        let path = self
            .named_path(name)
            .map_err(|error| at(self.current_path(), error))?;
        let bytes = read_regular(&path)
            .map_err(|error| at(path.clone(), error))?
            .ok_or_else(|| at(path.clone(), "profile file is missing"))?;
        let text = String::from_utf8(bytes).map_err(|error| at(path.clone(), error))?;
        let appearance: Appearance = parse(&path, &text)?;
        appearance.validate().map_err(|error| at(path, error))?;
        Ok(Entry {
            name: name.into(),
            text,
            appearance,
        })
    }

    pub(crate) fn catalog(&self, active: Option<Entry>) -> Vec<Entry> {
        let Ok(files) = fs::read_dir(self.root.join("named")) else {
            return active.into_iter().collect();
        };
        let mut entries: Vec<_> = files
            .flatten()
            .filter_map(|file| {
                let filename = file.file_name();
                let name = filename.to_str()?.strip_suffix(".toml")?;
                if active.as_ref().is_some_and(|entry| entry.name == name) {
                    return None;
                }
                self.entry(name).ok()
            })
            .collect();
        entries.extend(active);
        entries.sort_by(|a, b| a.name.cmp(&b.name));
        entries
    }

    pub(crate) fn commit(&self, expected: Option<&[u8]>, write: Write) -> SaveReport {
        let mut written = None;
        let selector = self.commit_inner(expected, write, &mut written);
        SaveReport { selector, written }
    }

    fn commit_inner(
        &self,
        expected: Option<&[u8]>,
        write: Write,
        written: &mut Option<Entry>,
    ) -> Result<Option<Vec<u8>>, String> {
        let _lock = self.lock().map_err(|error| error.to_string())?;
        if self
            .read_current()
            .map_err(|error| error.to_string())?
            .as_deref()
            != expected
        {
            return Err(SaveError::Changed.to_string());
        }
        let target = write.target();
        let already_selected = self
            .selection(expected)
            .is_ok_and(|previous| previous.target() == target);
        let selection = match write {
            Write::ConfigFile => Selection::ConfigFile,
            Write::Unnamed(appearance) => {
                appearance.validate().map_err(|error| error.to_string())?;
                Selection::Unnamed {
                    appearance: Box::new(appearance),
                }
            }
            Write::Activate(entry) => {
                let actual = self.entry(&entry.name).map_err(|error| error.to_string())?;
                if actual.text != entry.text {
                    return Err(SaveError::Changed.to_string());
                }
                Selection::Named { name: entry.name }
            }
            Write::Named {
                name,
                appearance,
                expected,
            } => {
                appearance.validate().map_err(|error| error.to_string())?;
                let text =
                    toml::to_string_pretty(&appearance).map_err(|error| error.to_string())?;
                let entry = Entry {
                    name: name.clone(),
                    text,
                    appearance,
                };
                self.save_entry(&entry, expected.as_deref())
                    .map_err(|error| error.to_string())?;
                *written = Some(entry);
                if already_selected {
                    return Ok(None);
                }
                Selection::Named { name }
            }
        };
        let text = toml::to_string_pretty(&selection).map_err(|error| error.to_string())?;
        self.save_current(expected, &text)
            .map_err(|error| error.to_string())?;
        Ok(Some(text.into_bytes()))
    }

    fn save_entry(&self, entry: &Entry, expected: Option<&str>) -> Result<(), SaveError> {
        let path = self.named_path(&entry.name)?;
        if read_regular(&path)?.as_deref() != expected.map(str::as_bytes) {
            return Err(SaveError::Changed);
        }
        config::write_atomic(&path, expected.is_some(), expected.is_none(), &entry.text)
    }

    fn save_current(&self, expected: Option<&[u8]>, text: &str) -> Result<(), SaveError> {
        let path = self.current_path();
        if read_regular(&path)?.as_deref() != expected {
            return Err(SaveError::Changed);
        }
        config::write_atomic(&path, expected.is_some(), expected.is_none(), text)
    }
}

fn read_regular(path: &Path) -> io::Result<Option<Vec<u8>>> {
    match fs::symlink_metadata(path) {
        Ok(metadata) if metadata.is_file() => fs::read(path).map(Some),
        Ok(_) => Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "expected a regular file",
        )),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error),
    }
}

fn parse<T: serde::de::DeserializeOwned>(path: &Path, text: &str) -> Result<T, ConfigError> {
    toml::from_str(text).map_err(|error| at(path.to_owned(), ConfigError::parse(text, &error)))
}

fn at(path: PathBuf, error: impl std::fmt::Display) -> ConfigError {
    ConfigError::Profile {
        path,
        message: error.to_string(),
    }
}
