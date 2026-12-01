use std::fs;
use std::io;
use std::path::PathBuf;
use std::sync::mpsc::Receiver;

use crate::config::{self, Config, ConfigError, Overrides, SaveError, Source};
use crate::settings::Settings;

pub(crate) enum Request {
    Reload,
    Open(u64),
    Save {
        path: PathBuf,
        expected: Option<String>,
        text: String,
    },
}

pub(crate) enum Completion {
    Reload(Result<Config, ConfigError>),
    Open(u64, Box<Settings>),
    Save {
        text: String,
        result: Result<(), SaveError>,
    },
}

/// File operations and their completions run in request order on one thread.
pub(crate) fn run(
    requests: Receiver<Request>,
    source: Source,
    overrides: Overrides,
    mut complete: impl FnMut(Completion) -> bool,
) {
    for request in requests {
        let event = match request {
            Request::Reload => Completion::Reload(config::load(&source, &overrides)),
            Request::Open(id) => Completion::Open(id, Box::new(open(&source, &overrides))),
            Request::Save {
                path,
                expected,
                text,
            } => {
                let result = config::save(&path, expected.as_deref(), &text);
                if let Err(error) = &result {
                    eprintln!("retro-term: settings: {error}");
                }
                Completion::Save { text, result }
            }
        };
        if !complete(event) {
            break;
        }
    }
}

fn open(source: &Source, overrides: &Overrides) -> Settings {
    let path = source.path().map(ToOwned::to_owned);
    if let Some(path) = path {
        match fs::read_to_string(&path) {
            Ok(text) => Settings::open(Some(path), Some(text), overrides.clone()),
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                Settings::open(Some(path), None, overrides.clone())
            }
            Err(error) => Settings::unreadable(path, &error, overrides.clone()),
        }
    } else {
        Settings::open(None, None, overrides.clone())
    }
}

#[cfg(test)]
mod tests {
    use std::sync::mpsc;

    use super::*;

    #[test]
    fn save_completes_before_reload_and_open_and_keeps_exact_text() {
        let path = std::env::temp_dir().join(format!(
            "retro-term-{}-config-worker.toml",
            std::process::id()
        ));
        let original = "# Original\npreset = 'plain'\n";
        let draft = "# Keep this comment\npreset = 'static-crt'\n";
        fs::write(&path, original).unwrap();
        let (send, requests) = mpsc::channel();
        for text in [draft, original] {
            send.send(Request::Save {
                path: path.clone(),
                expected: Some(original.into()),
                text: text.into(),
            })
            .unwrap();
        }
        send.send(Request::Reload).unwrap();
        send.send(Request::Open(7)).unwrap();
        drop(send);

        let mut events = Vec::new();
        run(
            requests,
            Source::Explicit(path.clone()),
            Overrides::default(),
            |event| {
                events.push(event);
                true
            },
        );
        assert_eq!(fs::read_to_string(&path).unwrap(), draft);
        fs::remove_file(path).unwrap();
        assert!(matches!(
            &events[..],
            [
                Completion::Save { text: written, result: Ok(()) },
                Completion::Save { text: rejected, result: Err(SaveError::Changed) },
                Completion::Reload(Ok(config)),
                Completion::Open(7, settings),
            ] if written == draft && rejected == original
                && config.effects.crt && settings.original() == Some(draft)
        ));
    }
}
