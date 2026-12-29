use std::fs::{self, File};
use std::io;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::config::{self, Appearance, ConfigError, SaveError, Source};

/// The name of a converted `Selection::Unnamed` look.
const LEGACY_NAME: &str = "saved-look";

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Target {
    ConfigFile,
    /// A look from an older version, stored only in the selection file.
    Unnamed,
    Named(String),
}

#[derive(Default, Deserialize, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub(crate) enum Selection {
    #[default]
    ConfigFile,
    /// Written by older versions only.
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
    Activate(Entry),
    Create {
        name: String,
        appearance: Appearance,
    },
    Update {
        entry: Entry,
        appearance: Appearance,
    },
    /// Save the look of a legacy unnamed selection as a named profile.
    ConvertLegacy(Appearance),
    Delete(Entry),
}

/// One save. The expected values are what the panel read; a difference on disk refuses the save.
pub(crate) struct SaveRequest {
    pub(crate) main_expected: Option<String>,
    pub(crate) selector_expected: Option<Vec<u8>>,
    pub(crate) main: Option<String>,
    pub(crate) profile: Option<Write>,
    /// The copy of the legacy look from an earlier attempt that could not change the selection.
    pub(crate) legacy_copy: Option<Entry>,
}

pub(crate) struct Deleted {
    pub(crate) name: String,
    /// `false`: the profile is no longer selected, but its file still exists.
    pub(crate) removed: bool,
}

/// Every write that finished, also when a later one failed.
pub(crate) struct SaveReport {
    pub(crate) main: Option<String>,
    /// The original legacy look, kept because the save replaced its selection.
    pub(crate) preserved: Option<Entry>,
    pub(crate) saved: Option<Entry>,
    pub(crate) selected: Option<(Target, Vec<u8>)>,
    pub(crate) deleted: Option<Deleted>,
    pub(crate) result: Result<(), String>,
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

    pub(crate) fn save(&self, source: &Source, request: SaveRequest) -> SaveReport {
        let mut report = SaveReport {
            main: None,
            preserved: None,
            saved: None,
            selected: None,
            deleted: None,
            result: Ok(()),
        };
        report.result = self.save_parts(source, request, &mut report);
        report
    }

    /// Checks every file before the first write.
    fn save_parts(
        &self,
        source: &Source,
        request: SaveRequest,
        report: &mut SaveReport,
    ) -> Result<(), String> {
        let SaveRequest {
            main_expected,
            selector_expected,
            main,
            profile,
            legacy_copy,
        } = request;
        // Without a profile directory, a save of the main file does not create one.
        let _lock = (profile.is_some() || self.root.exists())
            .then(|| self.lock())
            .transpose()
            .map_err(text)?;
        if source.read().map_err(text)? != main_expected {
            return Err(text(SaveError::Changed));
        }
        if self.read_current().map_err(text)? != selector_expected {
            return Err(text(SaveError::Changed));
        }
        let mut previous = None;
        if let Some(write) = &profile {
            self.check(write)?;
            previous = self.selection(selector_expected.as_deref()).ok();
            if let Some(Selection::Unnamed { appearance }) = &previous
                && !matches!(write, Write::ConvertLegacy(_) | Write::Delete(_))
            {
                let reserved = match write {
                    Write::Create { name, .. } => Some(name.as_str()),
                    _ => None,
                };
                let copy = self.save_legacy(appearance, legacy_copy.as_ref(), reserved)?;
                report.preserved = Some(copy);
            }
        }
        if let (Some(main), Some(path)) = (main, source.path()) {
            config::save(path, main_expected.as_deref(), &main).map_err(text)?;
            report.main = Some(main);
        }
        let Some(write) = profile else {
            return Ok(());
        };
        let previous = previous.map(|selection| selection.target());
        let expected = selector_expected.as_deref();
        self.write(write, previous, expected, legacy_copy.as_ref(), report)
            .map_err(|error| {
                if report.main.is_some() {
                    format!("The config file was saved. {error}")
                } else {
                    error
                }
            })
    }

    fn check(&self, write: &Write) -> Result<(), String> {
        match write {
            Write::ConfigFile | Write::ConvertLegacy(_) => Ok(()),
            Write::Create { name, .. } => match self.named_path(name) {
                Ok(path) if occupied(&path) => Err(format!(
                    "Profile {name} already exists. Choose a different name."
                )),
                result => result.map(|_| ()).map_err(text),
            },
            Write::Activate(entry) | Write::Update { entry, .. } | Write::Delete(entry) => {
                let path = self.named_path(&entry.name).map_err(text)?;
                if read_regular(&path).map_err(text)?.as_deref() == Some(entry.text.as_bytes()) {
                    Ok(())
                } else {
                    Err(text(SaveError::Changed))
                }
            }
        }
    }

    fn write(
        &self,
        write: Write,
        previous: Option<Target>,
        selector: Option<&[u8]>,
        legacy_copy: Option<&Entry>,
        report: &mut SaveReport,
    ) -> Result<(), String> {
        // The writes before this one took time.
        self.check(&write)?;
        let target = match write {
            Write::ConfigFile => Target::ConfigFile,
            Write::Activate(entry) => Target::Named(entry.name),
            Write::Create { name, appearance } => {
                let entry = entry(name, appearance)?;
                self.save_entry(&entry, None).map_err(text)?;
                Target::Named(report.saved.insert(entry).name.clone())
            }
            Write::Update {
                entry: old,
                appearance,
            } => {
                let entry = entry(old.name, appearance)?;
                self.save_entry(&entry, Some(&old.text)).map_err(text)?;
                Target::Named(report.saved.insert(entry).name.clone())
            }
            Write::ConvertLegacy(appearance) => {
                let entry = self.save_legacy(&appearance, legacy_copy, None)?;
                Target::Named(report.saved.insert(entry).name.clone())
            }
            Write::Delete(entry) => return self.delete(entry, previous, selector, report),
        };
        if previous.as_ref() == Some(&target) {
            return Ok(());
        }
        self.select(target, selector, report)
            .map_err(|error| match &report.saved {
                Some(entry) => format!(
                    "Profile {} was saved, but it could not be selected: {error}",
                    entry.name
                ),
                None => error,
            })
    }

    fn delete(
        &self,
        entry: Entry,
        previous: Option<Target>,
        selector: Option<&[u8]>,
        report: &mut SaveReport,
    ) -> Result<(), String> {
        let path = self.named_path(&entry.name).map_err(text)?;
        let name = entry.name;
        let selected = previous == Some(Target::Named(name.clone()));
        if selected {
            self.select(Target::ConfigFile, selector, report)?;
        }
        let result = match read_regular(&path) {
            Ok(Some(bytes)) if bytes == entry.text.as_bytes() => {
                fs::remove_file(path).map_err(SaveError::from)
            }
            Ok(_) => Err(SaveError::Changed),
            Err(error) => Err(error.into()),
        };
        let removed = result.is_ok();
        let message = result.map_err(|error| {
            if selected {
                format!("Default is active, but profile {name} still exists: {error}")
            } else {
                format!("Profile {name} still exists: {error}")
            }
        });
        if selected || removed {
            report.deleted = Some(Deleted { name, removed });
        }
        message
    }

    fn select(
        &self,
        target: Target,
        expected: Option<&[u8]>,
        report: &mut SaveReport,
    ) -> Result<(), String> {
        let selection = match &target {
            Target::ConfigFile => Selection::ConfigFile,
            Target::Named(name) => Selection::Named { name: name.clone() },
            Target::Unnamed => unreachable!("a legacy look is saved as a named profile"),
        };
        let selection = toml::to_string_pretty(&selection).map_err(text)?;
        self.save_current(expected, &selection).map_err(text)?;
        report.selected = Some((target, selection.into_bytes()));
        Ok(())
    }

    /// Saves a legacy look under the first free name, unless `copy` already holds it.
    fn save_legacy(
        &self,
        appearance: &Appearance,
        copy: Option<&Entry>,
        reserved: Option<&str>,
    ) -> Result<Entry, String> {
        if let Some(copy) = copy
            && copy.appearance == *appearance
            && self
                .entry(&copy.name)
                .is_ok_and(|saved| saved.text == copy.text)
        {
            return Ok(copy.clone());
        }
        for number in 1..=999 {
            let name = if number == 1 {
                LEGACY_NAME.into()
            } else {
                format!("{LEGACY_NAME}-{number}")
            };
            if reserved == Some(name.as_str()) || occupied(&self.named_path(&name).map_err(text)?) {
                continue;
            }
            let entry = entry(name, appearance.clone())?;
            self.save_entry(&entry, None).map_err(text)?;
            return Ok(entry);
        }
        Err(format!("too many profiles named {LEGACY_NAME}"))
    }

    fn save_entry(&self, entry: &Entry, expected: Option<&str>) -> Result<(), SaveError> {
        let path = self.named_path(&entry.name)?;
        replace(&path, expected.map(str::as_bytes), &entry.text)
    }

    fn save_current(&self, expected: Option<&[u8]>, text: &str) -> Result<(), SaveError> {
        replace(&self.current_path(), expected, text)
    }
}

/// Writes `text` when the file still holds `expected` (`None`: no file).
fn replace(path: &Path, expected: Option<&[u8]>, text: &str) -> Result<(), SaveError> {
    if read_regular(path)?.as_deref() != expected {
        return Err(SaveError::Changed);
    }
    config::write_atomic(path, expected.is_some(), expected.is_none(), text)
}

fn entry(name: String, appearance: Appearance) -> Result<Entry, String> {
    appearance.validate().map_err(text)?;
    Ok(Entry {
        name,
        text: toml::to_string_pretty(&appearance).map_err(text)?,
        appearance,
    })
}

fn text(error: impl std::fmt::Display) -> String {
    error.to_string()
}

fn occupied(path: &Path) -> bool {
    !matches!(fs::symlink_metadata(path), Err(error) if error.kind() == io::ErrorKind::NotFound)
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
