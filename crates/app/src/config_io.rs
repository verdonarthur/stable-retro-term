use std::path::PathBuf;
use std::sync::mpsc::Receiver;

use crate::config::{self, Config, ConfigError, Overrides, SaveError, Source};
use crate::profiles::{SaveReport, Selection, Store, Target, Write};
use crate::settings::{ProfileDraft, Settings};

pub(crate) enum Request {
    Reload,
    Open(u64),
    Save {
        path: PathBuf,
        expected: Option<String>,
        text: String,
    },
    SaveAppearance {
        main_expected: Option<String>,
        selector_expected: Option<Vec<u8>>,
        write: Box<Write>,
    },
}

pub(crate) enum Completion {
    Reload(Result<Box<Config>, ConfigError>),
    Open(u64, Box<Settings>),
    Save {
        text: String,
        result: Result<(), SaveError>,
    },
    SaveAppearance {
        target: Target,
        report: Box<SaveReport>,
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
            Request::Reload => Completion::Reload(config::load(&source, &overrides).map(Box::new)),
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
            Request::SaveAppearance {
                main_expected,
                selector_expected,
                write,
            } => {
                let target = write.target();
                let report = match (source.read(), source.path()) {
                    (Ok(actual), Some(path)) if actual == main_expected => {
                        Store::new(path).commit(selector_expected.as_deref(), *write)
                    }
                    (Ok(_), _) => SaveReport {
                        selector: Err(SaveError::Changed.to_string()),
                        written: None,
                    },
                    (Err(error), _) => SaveReport {
                        selector: Err(error.to_string()),
                        written: None,
                    },
                };
                if let Err(error) = &report.selector {
                    if let Some(entry) = &report.written {
                        eprintln!(
                            "retro-term: settings: profile {} saved; selection failed: {error}",
                            entry.name
                        );
                    } else {
                        eprintln!("retro-term: settings: {error}");
                    }
                }
                Completion::SaveAppearance {
                    target,
                    report: Box::new(report),
                }
            }
        };
        if !complete(event) {
            break;
        }
    }
}

fn open(source: &Source, overrides: &Overrides) -> Settings {
    let path = source.path().map(ToOwned::to_owned);
    let Some(path) = path else {
        return Settings::open(None, None, overrides.clone());
    };
    let text = match source.read() {
        Ok(text) => text,
        Err(error) => return Settings::unreadable(path, &error, overrides.clone()),
    };
    let store = Store::new(&path);
    let mut profiles = ProfileDraft::default();
    let mut active_entry = None;
    let selected = store.read_current().and_then(|expected| {
        profiles.expected = expected;
        let selection = store.selection(profiles.expected.as_deref())?;
        let active = if let Selection::Named { name } = &selection {
            let entry = store.entry(name)?;
            let appearance = entry.appearance.clone();
            active_entry = Some(entry);
            Some(appearance)
        } else {
            store.appearance(&selection)?
        };
        Ok((selection.target(), active))
    });
    profiles.entries = store.catalog(active_entry);
    match selected {
        Ok((target, active)) => {
            profiles.committed = Some(target);
            profiles.active = active;
        }
        Err(error) => {
            profiles.committed = None;
            profiles.error = Some(error.to_string());
        }
    }
    Settings::with_profiles(Some(path), text, overrides.clone(), profiles)
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::path::Path;
    use std::sync::mpsc;

    use super::*;
    use crate::config::Appearance;
    use crate::settings::{AppearanceAction, Key, Outcome};

    const MAIN: &str = "# keep\nshell.program = 'sh'\nterminal.scrollback_lines = 9000\ncolors.primary.foreground = '#112233'\ntabs.colors.background = '#445566'\n";

    struct TestConfig {
        dir: PathBuf,
        source: Source,
    }

    impl TestConfig {
        fn new(name: &str) -> Self {
            let dir =
                std::env::temp_dir().join(format!("retro-term-{}-{name}", std::process::id()));
            fs::create_dir(&dir).unwrap();
            let path = dir.join("config.toml");
            fs::write(&path, MAIN).unwrap();
            Self {
                dir,
                source: Source::Explicit(path),
            }
        }

        fn path(&self) -> &Path {
            self.source.path().unwrap()
        }

        fn store(&self) -> Store {
            Store::new(self.path())
        }
    }

    impl Drop for TestConfig {
        fn drop(&mut self) {
            fs::remove_dir_all(&self.dir).unwrap();
        }
    }

    fn worker_save(
        source: &Source,
        settings: &Settings,
        action: AppearanceAction,
    ) -> (Target, SaveReport) {
        let (sender, receiver) = mpsc::channel();
        sender
            .send(Request::SaveAppearance {
                main_expected: settings.original().map(ToOwned::to_owned),
                selector_expected: settings.expected_selection().map(ToOwned::to_owned),
                write: Box::new(settings.appearance_write(action).unwrap()),
            })
            .unwrap();
        sender.send(Request::Reload).unwrap();
        sender.send(Request::Open(7)).unwrap();
        drop(sender);
        let mut events = Vec::new();
        run(receiver, source.clone(), Overrides::default(), |event| {
            events.push(event);
            true
        });
        let mut events = events.into_iter();
        let Some(Completion::SaveAppearance { target, report }) = events.next() else {
            panic!("expected save completion")
        };
        let (Some(Completion::Reload(Ok(loaded))), Some(Completion::Open(7, reopened))) =
            (events.next(), events.next())
        else {
            panic!("expected worker to reload and open after save")
        };
        assert_eq!(&*loaded, reopened.preview());
        (target, *report)
    }

    fn keep(settings: &mut Settings) -> AppearanceAction {
        assert_eq!(settings.key(Key::Enter), Outcome::Redraw);
        let Outcome::SaveAppearance(action @ AppearanceAction::Keep) = settings.key(Key::Enter)
        else {
            panic!("expected Save Current Appearance");
        };
        action
    }

    #[test]
    fn named_and_unnamed_saves_reopen_with_shared_values_and_preserve_the_main_file() {
        let test = TestConfig::new("save-profiles");
        let mut settings = open(
            &test.source,
            &Overrides {
                plain: true,
                ..Overrides::default()
            },
        );
        settings.key(Key::Left); // E-ink supplies effect levels.
        settings.key(Key::Enter);
        settings.key(Key::Down);
        settings.key(Key::Enter);
        assert!(settings.accepts_name());
        for key in [Key::Character('a'), Key::Character('-'), Key::Backspace] {
            settings.key(key);
        }
        let Outcome::SaveAppearance(create @ AppearanceAction::Create(_)) =
            settings.key(Key::Enter)
        else {
            panic!("expected new profile action")
        };
        let (target, report) = worker_save(&test.source, &settings, create);
        settings.finish_appearance_save(target, report).unwrap();
        let initial = test.store().entry("a").unwrap().text;
        assert!(!initial.contains("shell"));
        assert!(!initial.contains("terminal"));
        assert!(!initial.contains("[tabs"));
        assert!(initial.contains("crt = true")); // Display-only --plain did not persist.
        let reopened = open(&test.source, &Overrides::default());
        for view in [&settings, &reopened] {
            assert!(view.category().unwrap().items[0].0.contains("a (e-ink)"));
        }
        settings.key(Key::BrowseProfiles);
        assert!(
            settings
                .lines()
                .iter()
                .any(|(line, selected)| { *selected && line.contains("a (e-ink) (saved)") })
        );
        settings.key(Key::Escape);

        settings.key(Key::Right); // Plain turns CRT off and keeps E-ink's levels.
        assert!(
            settings.category().unwrap().items[0]
                .0
                .contains("a (plain) (edited)")
        );
        let action = keep(&mut settings);
        let (target, report) = worker_save(&test.source, &settings, action);
        settings.finish_appearance_save(target, report).unwrap();
        let mut reopened = open(&test.source, &Overrides::default());
        assert!(!reopened.preview().effects.crt);
        assert!(!reopened.preview().effects.levels.is_empty());
        assert_eq!(reopened.preview().shell.program, "sh");
        assert_eq!(reopened.preview().terminal.scrollback_lines, 9000);
        assert_eq!(
            reopened.preview().tabs.colors.background,
            config::Color(retro_terminal::Rgb(0x44, 0x55, 0x66))
        );
        assert!(
            reopened.category().unwrap().items[0]
                .0
                .contains("Current Appearance (plain)")
        );
        reopened.key(Key::BrowseProfiles);
        assert!(
            reopened
                .lines()
                .iter()
                .any(|(line, _)| line.contains("a (e-ink) (saved)"))
        );
        reopened.key(Key::Escape);
        assert_eq!(reopened.key(Key::Right), Outcome::Redraw);
        assert_eq!(reopened.preview().preset, "e-ink");
        assert!(reopened.preview().effects.crt);
        let Outcome::SaveAppearance(action @ AppearanceAction::Keep) = reopened.key(Key::Enter)
        else {
            panic!("expected named profile activation");
        };
        let (target, report) = worker_save(&test.source, &reopened, action);
        assert_eq!(target, Target::Named("a".into()));
        reopened.finish_appearance_save(target, report).unwrap();
        assert!(
            open(&test.source, &Overrides::default())
                .preview()
                .effects
                .crt
        );
        assert_eq!(test.store().entry("a").unwrap().text, initial);
        assert_eq!(fs::read_to_string(test.path()).unwrap(), MAIN);
    }

    #[test]
    fn switching_profiles_confirms_dirty_appearance_and_keeps_shared_edits() {
        let test = TestConfig::new("switch-profiles");
        let mut settings = open(&test.source, &Overrides::default());
        for name in ["a", "b"] {
            settings.key(Key::BrowseProfiles);
            let steps = if name == "a" { 1 } else { 2 };
            for _ in 0..steps {
                settings.key(Key::Down);
            }
            settings.key(Key::Enter);
            let (target, report) = worker_save(
                &test.source,
                &settings,
                AppearanceAction::Create(name.into()),
            );
            settings.finish_appearance_save(target, report).unwrap();
        }
        let original_a = test.store().entry("a").unwrap().text;
        let original_b = test.store().entry("b").unwrap().text;
        for _ in 0..3 {
            settings.key(Key::NextCategory);
        }
        settings.key(Key::Right); // Shared scrollback draft.
        for _ in 0..2 {
            settings.key(Key::NextCategory); // Tabs, then back to General.
        }
        settings.key(Key::Right); // Appearance draft.
        let draft = settings.preview().clone();

        let choose_a = |settings: &mut Settings| {
            settings.key(Key::BrowseProfiles);
            settings.key(Key::Up);
            settings.key(Key::Enter);
        };
        choose_a(&mut settings);
        assert!(
            settings
                .lines()
                .iter()
                .any(|(line, selected)| *selected && line.contains("Go Back"))
        );
        settings.key(Key::Enter);
        assert_eq!(settings.preview(), &draft);
        choose_a(&mut settings);
        settings.key(Key::Down);
        settings.key(Key::Enter);
        assert!(!settings.preview().effects.crt);
        assert_eq!(settings.preview().terminal.scrollback_lines, 10000);

        settings.key(Key::BrowseProfiles);
        for _ in 0..3 {
            settings.key(Key::Down);
        }
        settings.key(Key::Enter); // Animated CRT. Keep target a for the explicit update.
        settings.key(Key::Enter);
        settings.key(Key::Down);
        settings.key(Key::Down);
        assert_eq!(
            settings.key(Key::Enter),
            Outcome::SaveAppearance(AppearanceAction::Update)
        );
        let (target, report) = worker_save(&test.source, &settings, AppearanceAction::Update);
        settings.finish_appearance_save(target, report).unwrap();
        assert_ne!(test.store().entry("a").unwrap().text, original_a);
        assert_eq!(test.store().entry("b").unwrap().text, original_b);
        assert_eq!(settings.preview().terminal.scrollback_lines, 10000);
        assert!(
            matches!(settings.key(Key::Enter), Outcome::Save(text) if text.contains("scrollback_lines = 10000"))
        );
        assert_eq!(fs::read_to_string(test.path()).unwrap(), MAIN);
    }

    #[test]
    fn profile_written_before_a_failed_selection_can_be_activated_on_retry() {
        let test = TestConfig::new("retry-profile");
        let store = test.store();
        let mut settings = open(&test.source, &Overrides::default());
        settings.key(Key::Right);
        let root = test.dir.join("config.toml.profiles");
        fs::create_dir(&root).unwrap();
        let block = root.join(format!(".current.toml.{}.tmp", std::process::id()));
        fs::write(&block, "").unwrap();
        let (target, report) = worker_save(
            &test.source,
            &settings,
            AppearanceAction::Create("night".into()),
        );
        assert!(
            settings
                .finish_appearance_save(target, report)
                .unwrap_err()
                .contains("Profile file saved")
        );
        let entry = store.entry("night").unwrap();
        assert_eq!(store.read_current().unwrap(), None);
        assert!(
            open(&test.source, &Overrides::default())
                .preview()
                .effects
                .crt
        );

        fs::remove_file(block).unwrap();
        let Outcome::SaveAppearance(action @ AppearanceAction::Keep) = settings.key(Key::Enter)
        else {
            panic!("expected activation retry")
        };
        let (target, report) = worker_save(&test.source, &settings, action);
        settings.finish_appearance_save(target, report).unwrap();
        assert_eq!(store.entry("night").unwrap().text, entry.text);
        assert!(
            !open(&test.source, &Overrides::default())
                .preview()
                .effects
                .crt
        );
    }

    #[test]
    fn invalid_active_selection_can_be_replaced_but_missing_explicit_main_is_read_only() {
        let test = TestConfig::new("profile-recovery");
        let root = test.dir.join("config.toml.profiles");
        fs::create_dir(&root).unwrap();
        let selector = root.join("current.toml");
        for broken in [b"kind = 'named'\nname = 'missing'".as_slice(), b"\xff"] {
            fs::write(&selector, broken).unwrap();
            assert!(matches!(
                config::load(&test.source, &Overrides::default()),
                Err(ConfigError::Profile { .. })
            ));
            let mut settings = open(&test.source, &Overrides::default());
            assert!(settings.status().contains(".toml"));
            settings.key(Key::BrowseProfiles);
            settings.key(Key::Enter); // Config File Appearance.
            let Outcome::SaveAppearance(action) = settings.key(Key::Enter) else {
                panic!("expected recovery action")
            };
            let (target, report) = worker_save(&test.source, &settings, action);
            settings.finish_appearance_save(target, report).unwrap();
            assert!(config::load(&test.source, &Overrides::default()).is_ok());
        }
        fs::remove_file(test.path()).unwrap();
        let mut settings = open(&test.source, &Overrides::default());
        assert!(settings.status().contains("read-only"));
        assert_eq!(settings.key(Key::BrowseProfiles), Outcome::Nothing);
        assert_eq!(settings.key(Key::Enter), Outcome::Nothing);
        assert!(!test.path().exists());
    }

    #[test]
    fn profile_recovery_commits_disk_shared_values_and_excludes_pending_shared_edits() {
        let test = TestConfig::new("profile-recovery-shared");
        let root = test.dir.join("config.toml.profiles");
        fs::create_dir(&root).unwrap();
        fs::write(
            root.join("current.toml"),
            "kind = 'named'\nname = 'missing'",
        )
        .unwrap();
        let mut settings = open(&test.source, &Overrides::default());
        for _ in 0..3 {
            settings.key(Key::NextCategory);
        }
        settings.key(Key::Right);
        assert_eq!(settings.preview().terminal.scrollback_lines, 10000);
        let action = keep(&mut settings);
        let committed = settings.appearance_save_config().unwrap();
        let (target, report) = worker_save(&test.source, &settings, action);
        settings.finish_appearance_save(target, report).unwrap();
        assert_eq!(
            committed,
            config::load(&test.source, &Overrides::default()).unwrap()
        );
        assert_eq!(committed.shell.program, "sh");
        assert_eq!(committed.terminal.scrollback_lines, 9000);
        assert_eq!(settings.preview().terminal.scrollback_lines, 10000);

        let Outcome::Save(text) = settings.key(Key::Enter) else {
            panic!("expected pending shared save");
        };
        config::save(test.path(), settings.original(), &text).unwrap();
        settings.mark_saved(text);
        assert_eq!(
            settings
                .appearance_save_config()
                .unwrap()
                .terminal
                .scrollback_lines,
            10000
        );
    }

    #[test]
    fn a_named_profile_without_optional_preset_activates_without_edits() {
        let test = TestConfig::new("profile-without-preset");
        let named = test.dir.join("config.toml.profiles/named");
        fs::create_dir_all(&named).unwrap();
        let mut table = toml::Table::try_from(Appearance::from(&Config::default())).unwrap();
        table.remove("preset");
        let text = toml::to_string(&table).unwrap();
        let path = named.join("night.toml");
        fs::write(&path, &text).unwrap();

        let mut settings = open(&test.source, &Overrides::default());
        settings.key(Key::BrowseProfiles);
        settings.key(Key::Down);
        settings.key(Key::Enter);
        assert!(
            settings.category().unwrap().items[0]
                .0
                .split_whitespace()
                .eq(["Profile", "night"])
        );
        let Outcome::SaveAppearance(action @ AppearanceAction::Keep) = settings.key(Key::Enter)
        else {
            panic!("expected named profile activation");
        };
        let (target, report) = worker_save(&test.source, &settings, action);
        assert_eq!(target, Target::Named("night".into()));
        settings.finish_appearance_save(target, report).unwrap();
        assert_eq!(fs::read_to_string(path).unwrap(), text);
    }

    #[test]
    fn a_named_profile_rejects_shared_tab_colors() {
        let test = TestConfig::new("profile-with-shared-keys");
        let named = test.dir.join("config.toml.profiles/named");
        fs::create_dir_all(&named).unwrap();
        let mut text = toml::to_string_pretty(&Appearance::from(&Config::default())).unwrap();
        text.push_str("\n[tabs.colors]\nbackground = '#445566'\n");
        fs::write(named.join("night.toml"), text).unwrap();

        let error = test.store().entry("night").err().unwrap().to_string();
        assert!(error.contains("unknown field `tabs`"), "{error}");
    }

    #[test]
    fn an_existing_profile_cannot_be_created_again_or_activated_from_stale_text() {
        let test = TestConfig::new("profile-conflicts");
        let store = test.store();
        let mut config = Config::default();
        let create = |config: &Config| Write::Named {
            name: "night".into(),
            appearance: Appearance::from(config),
            expected: None,
        };
        let current = store
            .commit(None, create(&config))
            .selector
            .unwrap()
            .unwrap();
        let original = store.entry("night").unwrap();
        let changed = config.font.size + 1.0;
        config.font.size = changed;
        assert!(
            store
                .commit(Some(&current), create(&config))
                .selector
                .is_err()
        );
        assert_eq!(store.entry("night").unwrap().text, original.text);
        let report = store.commit(
            Some(&current),
            Write::Named {
                name: "night".into(),
                appearance: Appearance::from(&config),
                expected: Some(original.text.clone()),
            },
        );
        assert_eq!(report.selector.unwrap(), None); // Already selected. Only the profile is replaced.
        assert!(
            store
                .commit(Some(&current), Write::Activate(original.clone()))
                .selector
                .is_err()
        );
        fs::remove_file(test.dir.join("config.toml.profiles/named/night.toml")).unwrap();
        let catalog = store.catalog(Some(original.clone()));
        assert_eq!(catalog.len(), 1);
        assert_eq!(catalog[0].text, original.text);
        assert!(
            store
                .commit(Some(&current), Write::Activate(original))
                .selector
                .is_err()
        );
    }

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
