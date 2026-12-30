use std::path::PathBuf;

use retro_app::config::{Overrides, SaveError, Source, load, save};
use retro_app::settings::{Key, Outcome, Save, Settings};

const THEME: usize = 0;
const CRT: usize = 1;
const SIZE: usize = 2;
const LINE_OFFSET: usize = 3;
const SCROLLBACK: usize = 4;
const TAB_POSITION: usize = 5;

fn temp_path(name: &str) -> PathBuf {
    std::env::temp_dir().join(format!("retro-term-{}-{name}.toml", std::process::id()))
}

fn open(text: Option<&str>) -> Settings {
    Settings::open(
        Some(temp_path("unused")),
        text.map(Into::into),
        Overrides::default(),
    )
}

fn select(settings: &mut Settings, row: usize) {
    let (category, offset) = match row {
        THEME => (0, 1),
        CRT => (2, 0),
        SIZE => (1, 0),
        LINE_OFFSET => (1, 1),
        SCROLLBACK => (3, 0),
        TAB_POSITION => (4, 0),
        _ => unreachable!(),
    };
    for _ in 0..category {
        settings.key(Key::NextCategory);
    }
    for _ in 0..offset {
        settings.key(Key::Down);
    }
}

fn saved(settings: &mut Settings) -> String {
    match settings.key(Key::Enter) {
        Outcome::Save(Save::Draft { main: Some(text) }) => text,
        other => panic!("expected a save, got {other:?}"),
    }
}

fn change(text: &str, row: usize, key: Key) -> String {
    let mut settings = open(Some(text));
    select(&mut settings, row);
    assert_eq!(settings.key(key), Outcome::Redraw);
    saved(&mut settings)
}

#[test]
fn edit_keeps_comments_and_unrelated_keys() {
    let input = "# my retro-term file\n\npreset = \"static-crt\"\n\n[font]\nsize = 10.5   # points\n\n[shell]\nprogram = \"zsh\"\n\n[terminal]\nscrollback_lines = 9000   # lines\n";
    let expected = input.replace("9000", "10000");
    assert_eq!(change(input, SCROLLBACK, Key::Right), expected);
}

#[test]
fn edit_supports_inline_tables_and_dotted_keys() {
    assert_eq!(
        change(
            "terminal = { scrollback_lines = 9000 }\n",
            SCROLLBACK,
            Key::Right
        ),
        "terminal = { scrollback_lines = 10000 }\n"
    );
    assert_eq!(
        change("terminal.scrollback_lines = 9000\n", SCROLLBACK, Key::Right),
        "terminal.scrollback_lines = 10000\n"
    );
}

#[test]
fn shared_edit_appends_missing_keys_and_tables() {
    assert_eq!(
        change("preset = 'plain' # keep\n", SCROLLBACK, Key::Right),
        "preset = 'plain' # keep\n\n[terminal]\nscrollback_lines = 11000\n"
    );
}

#[test]
fn tab_position_cycles_through_the_four_sides() {
    assert_eq!(
        change("", TAB_POSITION, Key::Right),
        "[tabs]\nposition = \"bottom\"\n"
    );
    assert_eq!(
        change("", TAB_POSITION, Key::Left),
        "[tabs]\nposition = \"right\"\n"
    );
    assert_eq!(
        change("[tabs]\nposition = \"right\"\n", TAB_POSITION, Key::Right),
        "[tabs]\nposition = \"top\"\n"
    );
}

#[test]
fn tabs_category_steps_and_toggles_tab_keys() {
    let mut settings = open(None);
    select(&mut settings, TAB_POSITION);
    assert!(
        settings
            .lines()
            .iter()
            .any(|line| line.text.contains("[Tabs]"))
    );
    settings.key(Key::Down);
    assert_eq!(settings.key(Key::Left), Outcome::Nothing);
    assert_eq!(settings.key(Key::Right), Outcome::Redraw);
    for _ in 0..3 {
        settings.key(Key::Down);
    }
    assert_eq!(settings.key(Key::Right), Outcome::Redraw);
    settings.key(Key::Down);
    assert_eq!(settings.key(Key::Right), Outcome::Redraw);
    assert_eq!(settings.key(Key::Down), Outcome::Nothing);
    assert_eq!(
        saved(&mut settings),
        "[tabs]\nheight = 2\nborder = true\nalways_show = true\n"
    );
    assert_eq!(settings.key(Key::NextCategory), Outcome::Redraw);
    assert!(
        settings
            .lines()
            .iter()
            .any(|line| line.text.contains("[General]"))
    );
}

fn assert_nothing_to_save(settings: &mut Settings) {
    settings.set_status(String::new());
    assert_eq!(settings.key(Key::Enter), Outcome::Redraw);
    assert_eq!(settings.status(), "Nothing to save");
}

#[test]
fn enter_without_edits_saves_nothing() {
    for text in ["[font]\nsize = 10.5\n", "preset = 'plain'"] {
        let mut settings = open(Some(text));
        settings.key(Key::Down);
        settings.key(Key::Up);
        assert_nothing_to_save(&mut settings);
        assert_eq!(settings.original(), Some(text));
    }
}

#[test]
fn toggle_twice_leaves_the_look_clean() {
    let mut settings = open(Some("[effects]\ncrt = true # glow\n"));
    select(&mut settings, CRT);
    settings.key(Key::Right);
    settings.key(Key::Left);
    assert_nothing_to_save(&mut settings);
}

#[test]
fn a_default_look_edit_changes_only_its_keys_in_the_main_file() {
    assert_eq!(
        change(
            "# mine\n[effects]\ncrt = true # glow\n\n[font]\nwidth = 1.1 # wide\n",
            CRT,
            Key::Right
        ),
        "# mine\n[effects]\ncrt = false # glow\n\n[font]\nwidth = 1.1 # wide\n"
    );
    assert_eq!(
        change("font.size = 12 # points\n", SIZE, Key::Right),
        "font.size = 12.5 # points\n"
    );
}

#[test]
fn a_theme_replaces_the_keys_of_the_main_file_that_hide_it() {
    let input = "preset = 'plain' # look\nfont.normal.family = 'Hack' # font\nfont.width = 1.1\neffects.levels.bloom = 24\ncolors.primary.foreground = '#112233'\n";
    let mut settings = open(Some(input));
    settings.key(Key::Down);
    for _ in 0..2 {
        settings.key(Key::Right);
    }
    assert_eq!(settings.preview().preset, "default-amber");
    let expected = settings.preview().clone();
    let text = saved(&mut settings);
    assert_eq!(
        text,
        "preset = \"default-amber\" # look\nfont.normal.family = \"Terminus (TTF)\" # font\nfont.width = 1.1\neffects.levels.bloom = 60\ncolors.primary.foreground = '#112233'\n"
    );
    assert_eq!(open(Some(&text)).preview(), &expected);
}

#[test]
fn steppers_stop_at_the_config_limits() {
    let mut settings = open(Some("[font]\nsize = 54\n"));
    select(&mut settings, SIZE);
    assert_eq!(settings.key(Key::Right), Outcome::Nothing);
    assert_eq!(settings.status(), "");

    let mut settings = open(Some("[terminal]\nscrollback_lines = 0\n"));
    select(&mut settings, SCROLLBACK);
    assert_eq!(settings.key(Key::Left), Outcome::Nothing);
    assert_eq!(
        change(
            "[terminal]\nscrollback_lines = 99500\n",
            SCROLLBACK,
            Key::Right
        ),
        "[terminal]\nscrollback_lines = 100000\n"
    );
    assert_eq!(
        change(
            "[terminal]\nscrollback_lines = 500\n",
            SCROLLBACK,
            Key::Left
        ),
        "[terminal]\nscrollback_lines = 0\n"
    );
}

#[test]
fn steppers_never_produce_an_invalid_file() {
    let mut settings = open(None);
    select(&mut settings, SIZE);
    for _ in 0..5 {
        assert_eq!(settings.key(Key::Right), Outcome::Redraw);
    }
    assert_eq!(settings.preview().font.size, 13.0);

    let mut settings = open(Some("[font]\nsize = 10.5\noffset.y = -4\n"));
    select(&mut settings, LINE_OFFSET);
    assert_eq!(settings.key(Key::Left), Outcome::Redraw);
    assert!(settings.status().contains("font size"));

    // The first stop shows the reason once; a repeated press changes nothing.
    let mut settings = open(Some("[font]\nsize = 10.5\noffset.y = 10\n"));
    select(&mut settings, SIZE);
    assert_eq!(settings.key(Key::Left), Outcome::Redraw);
    assert!(settings.status().contains("font.offset.y"));
    assert_eq!(settings.key(Key::Left), Outcome::Nothing);
    assert_eq!(settings.preview().font.size, 10.5);
}

#[test]
fn invalid_file_opens_read_only() {
    for (text, message) in [
        ("[font\n", "line 1"),
        ("colour = 1\n", "colour"),
        ("[font]\nsize = 100\n", "font.size"),
    ] {
        let mut settings = open(Some(text));
        assert!(settings.status().contains(message), "{}", settings.status());
        assert!(settings.status().contains("Ctrl+Shift+R"));
        for key in [Key::Up, Key::Down, Key::Left, Key::Right, Key::Enter] {
            assert_eq!(settings.key(key), Outcome::Nothing);
        }
        assert_eq!(settings.key(Key::Escape), Outcome::Close);
    }
}

#[test]
fn missing_path_opens_read_only() {
    let mut settings = Settings::open(None, None, Overrides::default());
    assert_eq!(settings.key(Key::Enter), Outcome::Nothing);
    assert!(settings.status().contains("no configuration path"));
}

fn choose_theme(settings: &mut Settings, name: &str) {
    settings.key(Key::Activate);
    for _ in 0..30 {
        let selected = settings
            .lines()
            .into_iter()
            .find(|line| line.selected)
            .unwrap()
            .text;
        if selected.trim() == name {
            assert_eq!(settings.key(Key::Enter), Outcome::Redraw);
            return;
        }
        settings.key(Key::Down);
    }
    panic!("no theme {name}");
}

#[test]
fn themes_apply_present_keys_and_preserve_the_other_values() {
    let input = "font.size = 12\nfont.normal.family = 'monospace'\ncolors.primary.foreground = '#112233'\neffects.crt = true\neffects.levels.bloom = 24\nterminal.scrollback_lines = 2000\nshell.program = 'sh'\n";
    let mut settings = open(Some(input));
    select(&mut settings, THEME);
    let initial = settings.preview().clone();

    assert_eq!(settings.key(Key::Right), Outcome::Redraw);
    let mut expected = initial.clone();
    expected.preset = "plain".into();
    expected.effects.crt = false;
    assert_eq!(settings.preview(), &expected);

    choose_theme(&mut settings, "default-amber");
    let preview = settings.preview();
    assert_eq!(preview.preset, "default-amber");
    assert!(preview.effects.crt);
    assert_eq!(preview.effects.levels["bloom"], 60);
    assert_eq!(preview.font.offset.y, -3);
    assert_eq!(preview.font.normal.family, "Terminus (TTF)");
    assert_eq!(preview.colors, initial.colors);
    assert_eq!(preview.terminal, initial.terminal);
    assert_eq!(preview.shell, initial.shell);
    assert_eq!(settings.original(), Some(input));
}

#[test]
fn a_theme_gives_the_same_look_on_every_path_and_keeps_panel_edits() {
    let edited = || {
        let mut settings = open(None);
        select(&mut settings, SCROLLBACK);
        settings.key(Key::Right);
        for _ in 0..2 {
            settings.key(Key::NextCategory); // Tabs, then back to General.
        }
        settings.key(Key::Down);
        settings.key(Key::Down);
        settings.key(Key::Right); // Brightness
        settings.key(Key::Up);
        settings
    };
    let mut direct = edited();
    let brightness = direct.preview().effects.levels["brightness"];
    choose_theme(&mut direct, "cursed-tape");
    let mut stepped = edited();
    while stepped.preview().preset != "cursed-tape" {
        stepped.key(Key::Right); // Passes Night City with its colors.
    }
    assert_eq!(direct.preview(), stepped.preview());
    assert_eq!(direct.preview().colors, open(None).preview().colors);
    assert_eq!(direct.preview().effects.levels["brightness"], brightness);
    assert_eq!(direct.preview().terminal.scrollback_lines, 11000);
}

#[test]
fn stepping_back_restores_the_saved_look_and_the_list_resets_it_to_the_theme() {
    let mut settings = open(Some("preset = 'e-ink'\neffects.levels.brightness = 40\n"));
    select(&mut settings, THEME);
    let initial = settings.preview().clone();
    settings.key(Key::Left);
    assert_ne!(settings.preview(), &initial);
    settings.key(Key::Right);
    assert_eq!(settings.preview(), &initial);
    assert_nothing_to_save(&mut settings);
    choose_theme(&mut settings, "e-ink");
    assert_eq!(settings.preview().effects.levels["brightness"], 100);
}

#[test]
fn an_invalid_theme_and_edit_combination_keeps_the_draft() {
    let mut settings = open(Some("font.size = 15\nfont.offset.y = 14\n"));
    select(&mut settings, LINE_OFFSET);
    settings.key(Key::Right);
    for _ in 0..4 {
        settings.key(Key::NextCategory);
    }
    settings.key(Key::Down);
    let draft = settings.preview().clone();
    choose_theme(&mut settings, "default-amber");
    assert!(settings.status().contains("font.offset.y"));
    assert_eq!(settings.preview(), &draft);
}

#[test]
fn choosing_the_same_profile_again_can_discard_only_the_look_edits() {
    let mut settings = open(None);
    select(&mut settings, SCROLLBACK);
    settings.key(Key::Right);
    for _ in 0..2 {
        settings.key(Key::NextCategory); // Tabs, then back to General.
    }
    settings.key(Key::Down);
    settings.key(Key::Right);
    settings.key(Key::Up);
    assert!(!settings.preview().effects.crt);

    settings.key(Key::Activate);
    settings.key(Key::Enter);
    assert!(
        settings
            .lines()
            .iter()
            .any(|line| line.selected && line.text.contains("Go Back"))
    );
    settings.key(Key::Down);
    settings.key(Key::Enter);
    assert!(settings.preview().effects.crt);
    assert_eq!(settings.preview().terminal.scrollback_lines, 11000);
}

#[test]
fn cli_override_is_shown_and_file_still_changes() {
    let overrides = Overrides {
        plain: true,
        ..Overrides::default()
    };
    let mut settings = Settings::open(Some(temp_path("unused")), None, overrides);
    select(&mut settings, CRT);
    assert_eq!(settings.key(Key::Right), Outcome::Redraw);
    assert!(!settings.preview().effects.crt);
    let row = &settings
        .lines()
        .into_iter()
        .find(|line| line.selected)
        .unwrap()
        .text;
    assert!(row.contains("off (--plain; file: off)"), "{row}");
    assert_eq!(saved(&mut settings), "[effects]\ncrt = false\n");
}

#[test]
fn plain_preview_validates_the_exact_edited_draft() {
    for input in [
        "effects = { crt = false } # keep\n",
        "effects.crt = false # keep\n",
    ] {
        let overrides = Overrides {
            plain: true,
            ..Overrides::default()
        };
        let mut settings = Settings::open(
            Some(temp_path("unused")),
            Some(input.into()),
            overrides.clone(),
        );
        select(&mut settings, CRT);
        assert_eq!(settings.key(Key::Right), Outcome::Redraw);
        assert!(
            settings
                .lines()
                .iter()
                .any(|line| { line.selected && line.text.contains("off (--plain; file: on)") })
        );
        assert_eq!(settings.original(), Some(input));
        assert!(!settings.preview().effects.crt);
    }
}

#[test]
fn shared_save_after_external_change_is_refused() {
    let path = temp_path("settings-external");
    let original = "terminal.scrollback_lines = 9000\n";
    std::fs::write(&path, original).unwrap();
    let mut settings = Settings::open(
        Some(path.clone()),
        Some(original.into()),
        Overrides::default(),
    );
    select(&mut settings, SCROLLBACK);
    settings.key(Key::Right);
    let text = saved(&mut settings);
    let external = "terminal.scrollback_lines = 12000\n";
    std::fs::write(&path, external).unwrap();
    assert!(matches!(
        save(&path, settings.original(), &text),
        Err(SaveError::Changed)
    ));
    assert_eq!(std::fs::read_to_string(&path).unwrap(), external);
    let loaded = load(&Source::Explicit(path.clone()), &Overrides::default()).unwrap();
    assert_eq!(loaded.terminal.scrollback_lines, 12000);
    std::fs::remove_file(path).unwrap();
}

#[test]
fn no_op_keys_do_not_redraw() {
    let mut settings = open(None);
    assert_eq!(settings.key(Key::Up), Outcome::Nothing);
    select(&mut settings, SCROLLBACK);
    assert_eq!(settings.key(Key::Down), Outcome::Nothing);
    let mut settings = open(Some("[terminal]\nscrollback_lines = 0\n"));
    select(&mut settings, SCROLLBACK);
    assert_eq!(settings.key(Key::Left), Outcome::Nothing);
    assert_eq!(settings.key(Key::Right), Outcome::Redraw);
    let mut read_only = open(Some("[font\n"));
    assert_eq!(read_only.key(Key::Down), Outcome::Nothing);
}

#[test]
fn effects_are_editable_and_categories_cycle() {
    let mut settings = open(None);
    for label in ["[Terminal]", "[Effects]"] {
        assert_eq!(settings.key(Key::NextCategory), Outcome::Redraw);
        assert!(
            settings
                .lines()
                .iter()
                .any(|line| line.text.contains(label))
        );
    }
    settings.key(Key::Down); // Bloom
    assert_eq!(settings.key(Key::Right), Outcome::Redraw);
    assert_eq!(settings.preview().effects.levels["bloom"], 5);
}

#[test]
fn general_lists_every_item_with_one_selection() {
    let mut settings = open(None);
    let initial = settings.category().unwrap();
    assert_eq!(initial.items.len(), 10);
    assert!(initial.items.last().unwrap().text.contains("Frame blue"));
    assert!(initial.items[0].selected);

    for _ in 1..initial.items.len() {
        assert_eq!(settings.key(Key::Down), Outcome::Redraw);
    }
    assert_eq!(settings.key(Key::Down), Outcome::Nothing);
    let category = settings.category().unwrap();
    let selected: Vec<_> = category.items.iter().filter(|line| line.selected).collect();
    assert_eq!(selected, [category.items.last().unwrap()]);
}

#[test]
fn profiles_and_themes_have_separate_lists() {
    let mut settings = open(None);
    assert_eq!(settings.key(Key::Right), Outcome::Redraw);
    assert!(settings.status().contains("only one profile"));
    settings.key(Key::Activate);
    let profiles: Vec<_> = settings.lines().into_iter().map(|line| line.text).collect();
    assert!(profiles[1].contains("Default (config file)"));
    assert!(profiles[2].contains("New profile"));
    assert_eq!(profiles.len(), 4);
    settings.key(Key::Escape);

    settings.key(Key::Down);
    settings.key(Key::Activate);
    assert!(settings.lines()[0].text.contains("Themes"));
    assert_eq!(settings.category().unwrap().items.len(), 22);
    settings.key(Key::Down);
    assert_eq!(settings.key(Key::Escape), Outcome::Redraw);
    assert_eq!(settings.preview().preset, "static-crt");
    choose_theme(&mut settings, "plain");
    assert_eq!(settings.preview().preset, "plain");
    assert_eq!(saved(&mut settings), "preset = \"plain\"\n");
}

#[test]
fn static_crt_is_accepted_in_legacy_configs_but_hidden_in_the_list_and_cycle() {
    let mut settings = open(Some("preset = 'static-crt'\n"));
    select(&mut settings, THEME);
    assert_eq!(settings.preview().preset, "static-crt");
    assert_eq!(settings.key(Key::Activate), Outcome::Redraw);
    for _ in 0..24 {
        assert!(
            settings
                .lines()
                .iter()
                .all(|line| !line.text.contains("static-crt"))
        );
        settings.key(Key::Down);
    }
    settings.key(Key::Escape);
    assert_eq!(settings.key(Key::Left), Outcome::Redraw);
    assert_eq!(settings.preview().preset, "e-ink");
    assert_eq!(settings.key(Key::Right), Outcome::Redraw);
    assert_eq!(settings.preview().preset, "plain");
}

#[test]
fn categories_and_rows_wrap_back_and_jump_to_the_ends() {
    let mut settings = open(None);
    let selected = |settings: &Settings| {
        let lines = settings.lines();
        lines.into_iter().find(|line| line.selected).unwrap().text
    };
    assert_eq!(settings.key(Key::PreviousCategory), Outcome::Redraw);
    assert!(selected(&settings).contains("Tab position"));
    assert_eq!(settings.key(Key::Last), Outcome::Redraw);
    assert!(selected(&settings).contains("Show bar with one tab"));
    assert_eq!(settings.key(Key::Last), Outcome::Nothing);
    assert_eq!(settings.key(Key::First), Outcome::Redraw);
    assert!(selected(&settings).contains("Tab position"));
    assert_eq!(settings.key(Key::NextCategory), Outcome::Redraw);
    assert!(selected(&settings).contains("Profile"));

    settings.key(Key::Activate);
    settings.key(Key::Last);
    assert!(selected(&settings).contains("New profile"));
    settings.key(Key::First);
    assert!(selected(&settings).contains("Default (config file)"));
    settings.key(Key::Escape);

    settings.key(Key::Down);
    settings.key(Key::Activate);
    settings.key(Key::Last);
    assert!(selected(&settings).contains("e-ink"));
    settings.key(Key::First);
    assert!(selected(&settings).contains("plain"));
}

#[test]
fn space_toggles_only_on_off_rows() {
    let mut settings = open(None);
    select(&mut settings, CRT);
    let crt = settings.preview().effects.crt;
    assert_eq!(settings.key(Key::Activate), Outcome::Redraw);
    assert_eq!(settings.preview().effects.crt, !crt);
    settings.key(Key::Last);
    assert_eq!(settings.key(Key::Activate), Outcome::Nothing);

    let mut settings = open(None);
    select(&mut settings, TAB_POSITION);
    assert_eq!(settings.key(Key::Activate), Outcome::Nothing);
    settings.key(Key::Last);
    assert_eq!(settings.key(Key::Activate), Outcome::Redraw);
    assert!(settings.preview().tabs.always_show);
}

#[test]
fn mouse_keys_select_change_and_choose() {
    const THEME_ROW: usize = 1;
    const SIZE_ROW: usize = 3;
    let mut settings = open(None);
    let size = settings.preview().font.size;
    assert_eq!(settings.key(Key::Increase(SIZE_ROW)), Outcome::Redraw);
    assert_eq!(settings.preview().font.size, size + 0.5);
    assert_eq!(settings.key(Key::Decrease(SIZE_ROW)), Outcome::Redraw);
    assert_eq!(settings.preview().font.size, size);
    assert_eq!(settings.key(Key::Row(usize::MAX)), Outcome::Nothing);
    assert_eq!(settings.key(Key::Choice(0)), Outcome::Nothing);

    settings.key(Key::Row(THEME_ROW));
    settings.key(Key::Activate);
    assert_eq!(settings.key(Key::Choice(usize::MAX)), Outcome::Nothing);
    assert_eq!(settings.key(Key::Choice(0)), Outcome::Redraw);
    assert_eq!(settings.preview().preset, "plain");
}
