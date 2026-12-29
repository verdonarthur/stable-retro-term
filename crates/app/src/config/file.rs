//! Finds, reads, and atomically replaces the configuration file.

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::{fmt, fs, io};

use super::{Config, ConfigError, Layer, Overrides};

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Source {
    /// The user file. A missing file gives the defaults.
    Default(Option<PathBuf>),
    /// A file named with `--config`. A missing file is an error.
    Explicit(PathBuf),
}

impl Source {
    pub fn path(&self) -> Option<&Path> {
        match self {
            Self::Default(path) => path.as_deref(),
            Self::Explicit(path) => Some(path),
        }
    }

    pub(crate) fn read(&self) -> io::Result<Option<String>> {
        let Some(path) = self.path() else {
            return Ok(None);
        };
        match fs::read_to_string(path) {
            Err(error)
                if error.kind() == io::ErrorKind::NotFound && matches!(self, Self::Default(_)) =>
            {
                Ok(None)
            }
            result => result.map(Some),
        }
    }
}

pub fn load(source: &Source, overrides: &Overrides) -> Result<Config, ConfigError> {
    let text = source.read().map_err(ConfigError::Io)?;
    let layer = Layer::parse(text.as_deref().unwrap_or_default())?;
    let appearance = source
        .path()
        .map(crate::profiles::Store::new)
        .map(|store| {
            let text = store.read_current()?;
            store.appearance(&store.selection(text.as_deref())?)
        })
        .transpose()?
        .flatten();
    Config::resolve_file(layer, appearance.as_ref(), overrides)
        .map(|config| config.with_display_override(overrides))
}

/// `$XDG_CONFIG_HOME/stable-retro-term/config.toml` when that value is absolute,
/// else `$HOME/.config/stable-retro-term/config.toml`.
pub fn user_config_path(
    xdg_config_home: Option<OsString>,
    home: Option<OsString>,
) -> Option<PathBuf> {
    let absolute = |value: Option<OsString>| value.map(PathBuf::from).filter(|p| p.is_absolute());
    absolute(xdg_config_home)
        .or_else(|| absolute(home).map(|home| home.join(".config")))
        .map(|base| base.join("stable-retro-term").join("config.toml"))
}

/// Replaces the file at `path` with `text` when it still holds `expected` (`None`: no file).
/// Follows a symlink to its target. On any error the old file stays unchanged.
pub fn save(path: &Path, expected: Option<&str>, text: &str) -> Result<(), SaveError> {
    let target = if fs::symlink_metadata(path).is_ok_and(|metadata| metadata.is_symlink()) {
        fs::canonicalize(path)?
    } else {
        path.to_path_buf()
    };
    let current = match fs::read_to_string(&target) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => None,
        result => Some(result?),
    };
    if current.as_deref() != expected {
        return Err(SaveError::Changed);
    }
    write_atomic(&target, current.is_some(), false, text)
}

pub(crate) fn write_atomic(
    target: &Path,
    preserve_permissions: bool,
    create: bool,
    text: &str,
) -> Result<(), SaveError> {
    let (Some(parent), Some(name)) = (target.parent(), target.file_name()) else {
        return Err(io::Error::new(io::ErrorKind::InvalidInput, "not a file path").into());
    };
    fs::create_dir_all(parent)?;
    let mut temp_name = OsString::from(".");
    temp_name.push(name);
    temp_name.push(format!(".{}.tmp", std::process::id()));
    let temp = parent.join(temp_name);
    let mut file = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&temp)?;
    let written = (|| {
        io::Write::write_all(&mut file, text.as_bytes())?;
        if preserve_permissions {
            file.set_permissions(fs::metadata(target)?.permissions())?;
        }
        file.sync_all()?;
        drop(file);
        if create {
            match fs::hard_link(&temp, target) {
                Err(error) if error.kind() != io::ErrorKind::AlreadyExists => {
                    // FAT, exFAT and some FUSE or network mounts have no hard links.
                    write_new(target, text)?;
                }
                result => result?,
            }
            let _ = fs::remove_file(&temp);
            Ok(())
        } else {
            fs::rename(&temp, target)
        }
    })();
    if let Err(error) = written {
        let _ = fs::remove_file(&temp);
        return Err(error.into());
    }
    if let Ok(directory) = fs::File::open(parent) {
        let _ = directory.sync_all();
    }
    Ok(())
}

/// Creates `target` with `text`. Not atomic, but it never replaces an existing file.
fn write_new(target: &Path, text: &str) -> io::Result<()> {
    let mut file = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(target)?;
    io::Write::write_all(&mut file, text.as_bytes())?;
    file.sync_all()
}

#[derive(Debug)]
pub enum SaveError {
    /// The file on disk is not the text read when the panel opened.
    Changed,
    Io(io::Error),
}

impl From<io::Error> for SaveError {
    fn from(error: io::Error) -> Self {
        Self::Io(error)
    }
}

impl fmt::Display for SaveError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Changed => write!(
                f,
                "the file changed on disk; close the panel, press Ctrl+Shift+R, and open it again"
            ),
            Self::Io(error) => write!(f, "cannot save: {error}"),
        }
    }
}

impl std::error::Error for SaveError {}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_file(name: &str) -> PathBuf {
        let path = std::env::temp_dir().join(format!(
            "retro-term-config-{}-{name}.toml",
            std::process::id()
        ));
        let _ = fs::remove_file(&path);
        path
    }

    #[test]
    fn write_new_creates_a_file_and_refuses_an_existing_one() {
        let path = temp_file("write-new");
        write_new(&path, "first").unwrap();
        let error = write_new(&path, "second").unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::AlreadyExists);
        assert_eq!(fs::read_to_string(&path).unwrap(), "first");
        fs::remove_file(path).unwrap();
    }

    #[test]
    fn creating_write_refuses_an_existing_file() {
        let path = temp_file("create");
        write_atomic(&path, false, true, "first").unwrap();
        assert!(write_atomic(&path, false, true, "second").is_err());
        assert_eq!(fs::read_to_string(&path).unwrap(), "first");
        fs::remove_file(path).unwrap();
    }
}
