use std::path::PathBuf;
use std::sync::mpsc::Receiver;

use crate::config::{self, Config, ConfigError, Overrides, Source};
use crate::profiles::{SaveReport, SaveRequest, Selection, Store};
use crate::settings::{ProfileDraft, Settings};

pub(crate) enum Request {
    Reload,
    Open(u64),
    Save(PathBuf, Box<SaveRequest>),
}

pub(crate) enum Completion {
    Reload(Result<Box<Config>, ConfigError>),
    Open(u64, Box<Settings>),
    /// `loaded` is the configuration on disk after the save, if it is valid.
    Save {
        report: Box<SaveReport>,
        loaded: Option<Box<Config>>,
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
            Request::Save(path, request) => {
                let report = Store::new(&path).save(&source, *request);
                if let Err(error) = &report.result {
                    eprintln!("retro-term: settings: {error}");
                }
                Completion::Save {
                    report: Box::new(report),
                    loaded: config::load(&source, &overrides).ok().map(Box::new),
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
        if matches!(selection, Selection::Unnamed { .. }) {
            profiles.legacy.clone_from(&active);
        }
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
    use crate::config::{Appearance, SaveError};
    use crate::profiles::{Entry, Target, Write};
    use crate::settings::{Key, Outcome, Save};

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

    /// Saves on the worker, then checks that a reload and a new panel give the same configuration.
    fn save(source: &Source, settings: &mut Settings, save: Save) -> Result<(), String> {
        let (path, request) = settings.save_request(save).unwrap();
        let (sender, receiver) = mpsc::channel();
        sender.send(Request::Save(path, Box::new(request))).unwrap();
        sender.send(Request::Reload).unwrap();
        sender.send(Request::Open(7)).unwrap();
        drop(sender);
        let mut events = Vec::new();
        run(receiver, source.clone(), Overrides::default(), |event| {
            events.push(event);
            true
        });
        let mut events = events.into_iter();
        let Some(Completion::Save { report, loaded }) = events.next() else {
            panic!("expected save completion")
        };
        let (Some(Completion::Reload(reloaded)), Some(Completion::Open(7, reopened))) =
            (events.next(), events.next())
        else {
            panic!("expected worker to reload and open after save");
        };
        assert_eq!(loaded, reloaded.ok());
        if let Some(loaded) = loaded {
            assert_eq!(&*loaded, reopened.preview());
        }
        settings.finish_save(*report)
    }

    fn enter(source: &Source, settings: &mut Settings) -> Result<(), String> {
        let Outcome::Save(draft @ Save::Draft { .. }) = settings.key(Key::Enter) else {
            panic!("expected a save, got {:?}", settings.status());
        };
        save(source, settings, draft)
    }

    /// Chooses the profile in `row` of the profile list.
    fn choose(settings: &mut Settings, row: usize) {
        open_profile(settings, row);
        settings.key(Key::Enter);
    }

    fn open_profile(settings: &mut Settings, row: usize) {
        settings.key(Key::Activate);
        for _ in 0..100 {
            let items = settings.category().unwrap().items;
            if items.get(row).is_some_and(|line| line.selected) {
                return;
            }
            settings.key(Key::Down);
        }
        panic!("no row {row}");
    }

    fn delete(source: &Source, settings: &mut Settings, row: usize) -> Result<(), String> {
        open_profile(settings, row);
        settings.key(Key::Character('d'));
        settings.key(Key::Down);
        let Outcome::Save(delete @ Save::Delete(_)) = settings.key(Key::Enter) else {
            panic!("expected a delete");
        };
        save(source, settings, delete)
    }

    fn category(settings: &mut Settings, name: &str) {
        let current = format!("[{name}]");
        let strip = |settings: &Settings| settings.category().unwrap().strip.unwrap();
        while !strip(settings).full.text.contains(&current) {
            settings.key(Key::NextCategory);
        }
    }

    fn profile_row(settings: &Settings) -> String {
        settings.category().unwrap().items[0].text.clone()
    }

    fn selected_line(settings: &Settings) -> String {
        let lines = settings.lines();
        lines.into_iter().find(|line| line.selected).unwrap().text
    }

    #[test]
    fn mouse_keys_delete_only_after_a_confirmation() {
        let test = TestConfig::new("mouse-delete");
        let mut settings = open(&test.source, &Overrides::default());
        save(&test.source, &mut settings, Save::Create("a".into())).unwrap();
        for (choice, expected) in [
            (0, Outcome::Redraw),
            (1, Outcome::Save(Save::Delete("a".into()))),
        ] {
            open_profile(&mut settings, 1);
            settings.key(Key::Character('d'));
            assert!(selected_line(&settings).contains("Go Back"));
            let choices = settings.category().unwrap().items;
            assert_eq!(choices[1].text.trim(), "Delete a");
            assert_eq!(settings.key(Key::Choice(choice)), expected);
        }
    }

    fn legacy_selector(appearance: &Appearance) -> String {
        let mut table = toml::Table::new();
        table.insert("kind".into(), "unnamed".into());
        table.insert(
            "appearance".into(),
            toml::Value::try_from(appearance).unwrap(),
        );
        toml::to_string(&table).unwrap()
    }

    fn look(source: &Source) -> Appearance {
        Appearance::from(&config::load(source, &Overrides::default()).unwrap())
    }

    #[test]
    fn a_new_profile_is_selected_and_later_edits_stay_in_it() {
        let test = TestConfig::new("save-profiles");
        let mut settings = open(
            &test.source,
            &Overrides {
                plain: true,
                ..Overrides::default()
            },
        );
        settings.key(Key::Down);
        settings.key(Key::Left); // E-ink supplies effect levels.
        settings.key(Key::Up);
        open_profile(&mut settings, 1);
        settings.key(Key::Enter);
        assert!(settings.accepts_text());
        for key in [Key::Character('d'), Key::Character('-'), Key::Backspace] {
            settings.key(key);
        }
        let Outcome::Save(create @ Save::Create(_)) = settings.key(Key::Enter) else {
            panic!("expected a new profile")
        };
        save(&test.source, &mut settings, create).unwrap();
        let entry = test.store().entry("d").unwrap();
        for shared in ["shell", "terminal", "[tabs"] {
            assert!(!entry.text.contains(shared));
        }
        assert!(entry.text.contains("crt = true")); // Display-only --plain did not persist.
        assert!(!profile_row(&settings).contains('('));

        let mut settings = open(&test.source, &Overrides::default());
        assert_eq!(settings.preview().preset, "e-ink");
        assert_eq!(settings.preview().terminal.scrollback_lines, 9000);
        category(&mut settings, "Terminal");
        settings.key(Key::Right);
        category(&mut settings, "General");
        assert!(profile_row(&settings).contains("d (edited)"));
        enter(&test.source, &mut settings).unwrap();
        assert_eq!(
            test.store().entry("d").unwrap().appearance,
            look(&test.source)
        );
        assert_eq!(look(&test.source), Appearance::from(settings.preview()));
        assert_eq!(fs::read_to_string(test.path()).unwrap(), MAIN);
        assert_eq!(settings.key(Key::Enter), Outcome::Redraw);
        assert_eq!(settings.status(), "Nothing to save");
    }

    #[test]
    fn one_save_writes_the_default_look_and_the_shared_settings_to_the_main_file() {
        let test = TestConfig::new("save-default");
        let mut settings = open(&test.source, &Overrides::default());
        category(&mut settings, "Advanced");
        settings.key(Key::Right);
        category(&mut settings, "General");
        settings.key(Key::Down);
        settings.key(Key::Left); // E-ink
        enter(&test.source, &mut settings).unwrap();
        assert_eq!(
            fs::read_to_string(test.path()).unwrap(),
            format!("{}preset = \"e-ink\"\n", MAIN.replace("9000", "10000"))
        );
        assert!(!test.dir.join("config.toml.profiles").exists());
        assert_eq!(settings.key(Key::Enter), Outcome::Redraw);
        assert_eq!(settings.status(), "Nothing to save");
    }

    #[test]
    fn switching_profiles_confirms_dirty_look_and_keeps_shared_edits() {
        let test = TestConfig::new("switch-profiles");
        let mut settings = open(&test.source, &Overrides::default());
        for name in ["a", "b"] {
            settings.key(Key::Down);
            settings.key(Key::Right);
            settings.key(Key::Up);
            save(&test.source, &mut settings, Save::Create(name.into())).unwrap();
        }
        let original_a = test.store().entry("a").unwrap().text;
        category(&mut settings, "Advanced");
        settings.key(Key::Right); // Shared scrollback draft.
        category(&mut settings, "Effects");
        settings.key(Key::Right); // CRT off.
        category(&mut settings, "General");
        let draft = settings.preview().clone();

        choose(&mut settings, 1);
        assert!(selected_line(&settings).contains("Go Back"));
        settings.key(Key::Enter);
        assert_eq!(settings.preview(), &draft);
        choose(&mut settings, 1);
        settings.key(Key::Down);
        settings.key(Key::Enter);
        assert!(profile_row(&settings).contains("a (not saved)"));
        assert_eq!(settings.preview().preset, "plain");
        assert_eq!(settings.preview().terminal.scrollback_lines, 10000);

        enter(&test.source, &mut settings).unwrap();
        assert_eq!(test.store().entry("a").unwrap().text, original_a);
        let loaded = config::load(&test.source, &Overrides::default()).unwrap();
        assert_eq!(&loaded, settings.preview());
        settings.key(Key::Right);
        assert!(profile_row(&settings).contains("b (not saved)"));
    }

    #[test]
    fn a_failed_selection_keeps_the_new_profile_and_can_be_retried() {
        let test = TestConfig::new("retry-profile");
        let store = test.store();
        let mut settings = open(&test.source, &Overrides::default());
        category(&mut settings, "Effects");
        settings.key(Key::Right);
        let root = test.dir.join("config.toml.profiles");
        fs::create_dir(&root).unwrap();
        let block = root.join(format!(".current.toml.{}.tmp", std::process::id()));
        fs::write(&block, "").unwrap();
        let error = save(&test.source, &mut settings, Save::Create("night".into())).unwrap_err();
        assert!(error.contains("Profile night was saved"), "{error}");
        let entry = store.entry("night").unwrap();
        assert_eq!(store.read_current().unwrap(), None);

        fs::remove_file(block).unwrap();
        enter(&test.source, &mut settings).unwrap();
        assert_eq!(store.entry("night").unwrap().text, entry.text);
        assert_eq!(look(&test.source), entry.appearance);
    }

    #[test]
    fn a_partial_save_keeps_the_written_main_file_and_the_unsaved_look() {
        let test = TestConfig::new("partial-save");
        let mut settings = open(&test.source, &Overrides::default());
        save(&test.source, &mut settings, Save::Create("night".into())).unwrap();
        let saved_look = look(&test.source);
        category(&mut settings, "Advanced");
        settings.key(Key::Right);
        category(&mut settings, "Effects");
        settings.key(Key::Right);
        let named = test.dir.join("config.toml.profiles/named");
        let block = named.join(format!(".night.toml.{}.tmp", std::process::id()));
        fs::write(&block, "").unwrap();
        let error = enter(&test.source, &mut settings).unwrap_err();
        assert!(error.contains("The config file was saved"), "{error}");
        let loaded = config::load(&test.source, &Overrides::default()).unwrap();
        assert_eq!(loaded.terminal.scrollback_lines, 10000);
        assert_eq!(Appearance::from(&loaded), saved_look);

        fs::remove_file(block).unwrap();
        assert!(matches!(
            settings.key(Key::Enter),
            Outcome::Save(Save::Draft { main: None })
        ));
        enter(&test.source, &mut settings).unwrap();
        assert!(!look(&test.source).eq(&saved_look));
    }

    #[test]
    fn a_change_on_disk_refuses_the_save_before_any_write() {
        let test = TestConfig::new("save-conflict");
        let mut settings = open(&test.source, &Overrides::default());
        save(&test.source, &mut settings, Save::Create("night".into())).unwrap();
        category(&mut settings, "Advanced");
        settings.key(Key::Right);
        category(&mut settings, "Effects");
        settings.key(Key::Right);
        let named = test.dir.join("config.toml.profiles/named/night.toml");
        let external = format!("# external\n{}", fs::read_to_string(&named).unwrap());
        fs::write(&named, &external).unwrap();
        let error = enter(&test.source, &mut settings).unwrap_err();
        assert_eq!(error, SaveError::Changed.to_string());
        assert_eq!(fs::read_to_string(&named).unwrap(), external);
        assert_eq!(fs::read_to_string(test.path()).unwrap(), MAIN);
    }

    #[test]
    fn a_selection_change_in_another_window_refuses_a_shared_save() {
        let test = TestConfig::new("selector-conflict");
        let mut settings = open(&test.source, &Overrides::default());
        save(&test.source, &mut settings, Save::Create("a".into())).unwrap();
        category(&mut settings, "Advanced");
        settings.key(Key::Right);
        let mut other = open(&test.source, &Overrides::default());
        choose(&mut other, 0);
        enter(&test.source, &mut other).unwrap();
        let error = enter(&test.source, &mut settings).unwrap_err();
        assert_eq!(error, SaveError::Changed.to_string());
        assert_eq!(fs::read_to_string(test.path()).unwrap(), MAIN);
    }

    #[test]
    fn the_default_look_is_checked_only_when_a_delete_makes_it_active() {
        let test = TestConfig::new("delete-default-check");
        let mut settings = open(&test.source, &Overrides::default());
        let default = settings.preview().clone();
        for name in ["a", "b"] {
            category(&mut settings, "Terminal");
            settings.key(Key::Right);
            save(&test.source, &mut settings, Save::Create(name.into())).unwrap();
        }
        assert_eq!(settings.default_after_delete("a"), None);
        assert_eq!(settings.default_after_delete("b"), Some(default));
    }

    #[test]
    fn deleting_the_active_profile_returns_to_default_and_keeps_shared_edits() {
        let test = TestConfig::new("delete-active");
        let mut settings = open(&test.source, &Overrides::default());
        let default = look(&test.source);
        category(&mut settings, "Effects");
        settings.key(Key::Right);
        save(&test.source, &mut settings, Save::Create("night".into())).unwrap();
        assert_ne!(look(&test.source), default);
        category(&mut settings, "Advanced");
        settings.key(Key::Right);
        category(&mut settings, "General");

        open_profile(&mut settings, 0);
        settings.key(Key::Character('d'));
        assert!(settings.status().contains("cannot be deleted"));
        settings.key(Key::Escape);
        delete(&test.source, &mut settings, 1).unwrap();
        assert!(test.store().entry("night").is_err());
        assert_eq!(look(&test.source), default);
        assert_eq!(Appearance::from(settings.preview()), default);
        assert_eq!(settings.preview().terminal.scrollback_lines, 10000);
        assert!(!profile_row(&settings).contains("saved"));
        enter(&test.source, &mut settings).unwrap(); // The pending shared edit.
    }

    #[test]
    fn deleting_another_profile_keeps_the_draft() {
        let test = TestConfig::new("delete-other");
        let mut settings = open(&test.source, &Overrides::default());
        for name in ["a", "b"] {
            save(&test.source, &mut settings, Save::Create(name.into())).unwrap();
        }
        category(&mut settings, "Effects");
        settings.key(Key::Right);
        category(&mut settings, "General");
        let draft = settings.preview().clone();
        delete(&test.source, &mut settings, 1).unwrap();
        assert_eq!(settings.preview(), &draft);
        assert!(profile_row(&settings).contains("b (edited)"));
        enter(&test.source, &mut settings).unwrap();

        // The saved active profile goes while the panel shows another one.
        choose(&mut settings, 0);
        delete(&test.source, &mut settings, 1).unwrap();
        assert!(profile_row(&settings).contains("Default (config file)"));
        assert!(!profile_row(&settings).contains("not saved"));
    }

    #[test]
    fn a_failed_delete_reports_the_active_default_and_the_remaining_file() {
        let test = TestConfig::new("delete-failure");
        let store = test.store();
        let mut settings = open(&test.source, &Overrides::default());
        save(&test.source, &mut settings, Save::Create("night".into())).unwrap();
        let entry = store.entry("night").unwrap();
        let mut report = store.save(
            &test.source,
            settings
                .save_request(Save::Delete("night".into()))
                .unwrap()
                .1,
        );
        assert!(report.result.is_ok());
        // The state after a removal that failed.
        fs::write(
            test.dir.join("config.toml.profiles/named/night.toml"),
            &entry.text,
        )
        .unwrap();
        report.deleted.as_mut().unwrap().removed = false;
        report.result = Err("Default is active, but profile night still exists".into());
        assert!(settings.finish_save(report).is_err());
        assert!(settings.status().contains("still exists"));
        assert!(profile_row(&settings).contains("Default (config file)"));
        delete(&test.source, &mut settings, 1).unwrap();
        assert!(store.entry("night").is_err());
    }

    #[test]
    fn a_profile_that_cannot_be_checked_is_not_deleted() {
        let test = TestConfig::new("delete-unchecked");
        let mut settings = open(&test.source, &Overrides::default());
        for name in ["a", "b"] {
            save(&test.source, &mut settings, Save::Create(name.into())).unwrap();
        }
        let path = test.dir.join("config.toml.profiles/named/a.toml");
        let moved = path.with_extension("moved");
        fs::rename(&path, &moved).unwrap();
        std::os::unix::fs::symlink(&moved, &path).unwrap();
        assert!(delete(&test.source, &mut settings, 1).is_err());
        assert!(fs::symlink_metadata(&path).unwrap().is_symlink());
    }

    #[test]
    fn a_profile_cannot_be_deleted_when_the_default_look_is_invalid() {
        let test = TestConfig::new("delete-invalid-default");
        let mut settings = open(&test.source, &Overrides::default());
        save(&test.source, &mut settings, Save::Create("night".into())).unwrap();
        fs::write(test.path(), "font.size = 100\n").unwrap();
        let mut settings = open(&test.source, &Overrides::default());
        assert_eq!(settings.status(), "");
        open_profile(&mut settings, 1);
        settings.key(Key::Character('d'));
        assert!(settings.status().contains("invalid"));
        assert!(test.store().entry("night").is_ok());
    }

    #[test]
    fn a_legacy_look_becomes_a_profile_on_save_and_a_retry_makes_no_copy() {
        let test = TestConfig::new("legacy-convert");
        let named = test.dir.join("config.toml.profiles/named");
        fs::create_dir_all(&named).unwrap();
        fs::write(named.join("saved-look.toml"), "not a profile").unwrap();
        let mut config = Config::default();
        config.font.size = 12.0;
        let legacy = Appearance::from(&config);
        let selector = test.dir.join("config.toml.profiles/current.toml");
        fs::write(&selector, legacy_selector(&legacy)).unwrap();
        assert_eq!(look(&test.source), legacy);

        let mut settings = open(&test.source, &Overrides::default());
        assert!(profile_row(&settings).contains("Saved look"));
        category(&mut settings, "Terminal");
        settings.key(Key::Right);
        let edited = Appearance::from(settings.preview());
        let root = selector.parent().unwrap();
        let block = root.join(format!(".current.toml.{}.tmp", std::process::id()));
        fs::write(&block, "").unwrap();
        assert!(enter(&test.source, &mut settings).is_err());
        assert_eq!(look(&test.source), legacy);
        fs::remove_file(block).unwrap();
        enter(&test.source, &mut settings).unwrap();
        assert_eq!(look(&test.source), edited);
        category(&mut settings, "General");
        assert!(profile_row(&settings).contains("saved-look-2"));
        assert_eq!(fs::read_dir(&named).unwrap().count(), 2);
        assert_eq!(
            fs::read_to_string(named.join("saved-look.toml")).unwrap(),
            "not a profile"
        );
    }

    #[test]
    fn a_legacy_copy_leaves_a_requested_or_existing_name_alone() {
        let test = TestConfig::new("legacy-names");
        let store = test.store();
        let root = test.dir.join("config.toml.profiles");
        let selector = root.join("current.toml");
        fs::create_dir(&root).unwrap();
        let mut config = Config::default();
        config.font.size = 12.0;
        let legacy = Appearance::from(&config);
        let legacy_text = legacy_selector(&legacy);
        fs::write(&selector, &legacy_text).unwrap();

        let mut settings = open(&test.source, &Overrides::default());
        category(&mut settings, "Terminal");
        settings.key(Key::Right);
        let created = Appearance::from(settings.preview());
        let create = Save::Create("saved-look".into());
        save(&test.source, &mut settings, create).unwrap();
        assert_eq!(store.entry("saved-look").unwrap().appearance, created);
        assert_eq!(store.entry("saved-look-2").unwrap().appearance, legacy);

        // An equal profile that already exists is not the copy of this look.
        fs::write(&selector, &legacy_text).unwrap();
        let mut settings = open(&test.source, &Overrides::default());
        enter(&test.source, &mut settings).unwrap();
        assert_eq!(store.entry("saved-look-3").unwrap().appearance, legacy);
    }

    #[test]
    fn a_switch_keeps_the_legacy_look_as_a_profile() {
        let test = TestConfig::new("legacy-switch");
        let root = test.dir.join("config.toml.profiles");
        fs::create_dir(&root).unwrap();
        let mut config = Config::default();
        config.font.size = 12.0;
        let legacy = Appearance::from(&config);
        fs::write(root.join("current.toml"), legacy_selector(&legacy)).unwrap();

        let mut settings = open(&test.source, &Overrides::default());
        settings.key(Key::Right);
        assert!(profile_row(&settings).contains("Default (config file) (not saved)"));
        enter(&test.source, &mut settings).unwrap();
        assert_eq!(test.store().entry("saved-look").unwrap().appearance, legacy);
        settings.key(Key::Right);
        assert!(profile_row(&settings).contains("saved-look (not saved)"));
        assert_eq!(settings.preview().font.size, 12.0);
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
            enter(&test.source, &mut settings).unwrap();
            assert!(config::load(&test.source, &Overrides::default()).is_ok());
        }
        fs::remove_file(test.path()).unwrap();
        let mut settings = open(&test.source, &Overrides::default());
        assert!(settings.status().contains("read-only"));
        assert_eq!(settings.key(Key::Activate), Outcome::Nothing);
        assert_eq!(settings.key(Key::Enter), Outcome::Nothing);
        assert!(!test.path().exists());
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
        choose(&mut settings, 1);
        assert!(profile_row(&settings).contains("night (not saved)"));
        enter(&test.source, &mut settings).unwrap();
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
        let commit = |write| {
            store.save(
                &test.source,
                SaveRequest {
                    main_expected: Some(MAIN.into()),
                    selector_expected: store.read_current().unwrap(),
                    main: None,
                    profile: Some(write),
                    legacy_copy: None,
                },
            )
        };
        let mut config = Config::default();
        let create = |config: &Config| Write::Create {
            name: "night".into(),
            appearance: Appearance::from(config),
        };
        assert!(commit(create(&config)).result.is_ok());
        let original: Entry = store.entry("night").unwrap();
        config.font.size += 1.0;
        assert!(
            commit(create(&config))
                .result
                .unwrap_err()
                .contains("already exists")
        );
        assert_eq!(store.entry("night").unwrap().text, original.text);
        let report = commit(Write::Update {
            entry: original.clone(),
            appearance: Appearance::from(&config),
        });
        assert!(report.result.is_ok());
        assert!(report.selected.is_none()); // Already selected. Only the profile is replaced.
        for write in [
            Write::Activate(original.clone()),
            Write::Delete(original.clone()),
        ] {
            assert!(commit(write).result.is_err());
        }
        assert!(store.entry("night").is_ok());
        fs::remove_file(test.dir.join("config.toml.profiles/named/night.toml")).unwrap();
        let catalog = store.catalog(Some(original.clone()));
        assert_eq!(catalog.len(), 1);
        assert_eq!(catalog[0].text, original.text);
        assert!(commit(Write::Activate(original)).result.is_err());
        assert_eq!(
            store
                .selection(store.read_current().unwrap().as_deref())
                .unwrap()
                .target(),
            Target::Named("night".into())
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
            let request = SaveRequest {
                main_expected: Some(original.into()),
                selector_expected: None,
                main: Some(text.into()),
                profile: None,
                legacy_copy: None,
            };
            send.send(Request::Save(path.clone(), Box::new(request)))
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
                Completion::Save { report: written, .. },
                Completion::Save { report: rejected, .. },
                Completion::Reload(Ok(config)),
                Completion::Open(7, settings),
            ] if written.main.as_deref() == Some(draft) && written.result.is_ok()
                && rejected.main.is_none()
                && rejected.result == Err(SaveError::Changed.to_string())
                && config.effects.crt && settings.original() == Some(draft)
        ));
    }
}
