use std::ffi::OsString;
use std::path::PathBuf;

use retro_terminal::Rgb;

use retro_app::config::{
    Changes, Config, ConfigError, Layer, Overrides, PRESETS, Rasterization, SaveError, Source,
    TabPosition, format_tab_label, load, reload, save, user_config_path,
};

fn resolve(text: &str) -> Result<Config, ConfigError> {
    Config::resolve(Layer::parse(text)?, &Overrides::default())
}

fn error(text: &str) -> String {
    resolve(text).unwrap_err().to_string()
}

fn temp_path(name: &str) -> PathBuf {
    std::env::temp_dir().join(format!("retro-term-{}-{name}.toml", std::process::id()))
}

#[test]
fn defaults_match_the_base_behavior() {
    let config = Config::default();
    assert!(config.effects.crt);
    assert!(!config.effects.animation);
    assert_eq!(config.preset, "static-crt");
    assert_eq!(config.font.normal.family, "");
    assert_eq!(config.font.size, 10.5);
    assert_eq!(config.font.width, 1.0);
    assert_eq!(
        (config.font.pixels(), config.font.line_height()),
        (14.0, 19.0)
    );
    assert_eq!(config.colors.palette(), retro_terminal::Palette::default());
    assert_eq!(config.terminal.scrollback_lines, 10_000);
    assert_eq!(config.shell.program, "");
    assert!(config.shell.args.is_empty());
    assert_eq!(config.shell.working_directory, "");
}

#[test]
fn empty_file_and_missing_default_file_give_defaults() {
    assert_eq!(resolve("").unwrap(), Config::default());
    let overrides = Overrides::default();
    let missing = temp_path("missing-default");
    assert_eq!(
        load(&Source::Default(Some(missing)), &overrides).unwrap(),
        Config::default()
    );
    assert_eq!(
        load(&Source::Default(None), &overrides).unwrap(),
        Config::default()
    );
}

#[test]
fn missing_explicit_file_is_an_error() {
    let missing = temp_path("missing-explicit");
    assert!(matches!(
        load(&Source::Explicit(missing), &Overrides::default()),
        Err(ConfigError::Io(_))
    ));
}

#[test]
fn explicit_file_is_loaded() {
    let path = temp_path("explicit");
    std::fs::write(&path, "[font]\nsize = 15\noffset = { y = -1 }\n").unwrap();
    let config = load(&Source::Explicit(path.clone()), &Overrides::default());
    std::fs::remove_file(&path).unwrap();
    assert_eq!(config.unwrap().font.line_height(), 24.0);
}

#[test]
fn precedence_is_defaults_then_preset_then_user_then_cli() {
    let plain = resolve("preset = \"plain\"").unwrap();
    assert!(!plain.effects.crt);
    assert_eq!(plain.preset, "plain");
    let user = "preset = \"plain\"\n[effects]\ncrt = true\n[font]\nsize = 12\n";
    let config = resolve(user).unwrap();
    assert!(config.effects.crt);
    assert_eq!(config.font.size, 12.0);
    let overrides = Overrides {
        plain: true,
        program: Some(("vi".into(), vec!["-u".into()])),
    };
    let config = Config::resolve(
        Layer::parse(&format!("{user}[shell]\nprogram = \"zsh\"\n")).unwrap(),
        &overrides,
    )
    .unwrap();
    assert!(!config.effects.crt);
    assert_eq!(config.shell.program, "vi");
    assert_eq!(config.shell.args, ["-u"]);
}

#[test]
fn unknown_key_reports_key_and_line() {
    let top = error("presett = \"plain\"");
    assert!(top.contains("presett") && top.contains("line 1"), "{top}");
    let nested = error("[effects]\ncrt = true\n[font]\nsizee = 3\n");
    assert!(
        nested.contains("sizee") && nested.contains("line 4"),
        "{nested}"
    );
}

#[test]
fn wrong_type_reports_key() {
    let message = error("[font]\nsize = \"big\"\n");
    assert!(
        message.contains("size") && message.contains("line 2"),
        "{message}"
    );
}

#[test]
fn font_width_defaults_and_accepts_a_multiplier() {
    let font: retro_app::config::Font =
        toml::from_str("normal = { family = '' }\nsize = 10.5\noffset = { y = 1 }").unwrap();
    assert_eq!(font.width, 1.0);
    assert_eq!(resolve("[font]\nwidth = 1.25").unwrap().font.width, 1.25);
    assert!(error("[font]\nwidthh = 1.25").contains("widthh"));
}

#[test]
fn rasterization_defaults_to_smooth_and_can_override_a_preset() {
    let font: retro_app::config::Font =
        toml::from_str("normal = { family = '' }\nsize = 10.5\noffset = { y = 1 }").unwrap();
    assert_eq!(font.rasterization, Rasterization::Smooth);
    let smooth = resolve("preset = 'commodore-64'\n[font]\nrasterization = 'smooth'").unwrap();
    let native = resolve(
        "preset = 'commodore-64'\n[font]\nrasterization = 'native'\n[effects.levels]\nscanlines = 0",
    )
    .unwrap();
    assert_eq!(smooth.font.rasterization, Rasterization::Smooth);
    assert_eq!(native.font.rasterization, Rasterization::Native);
    assert_eq!(native.effects.levels["scanlines"], 0);
    assert!(Changes::between(&smooth, &native).layout);
    for invalid in ["1", "'pixel'"] {
        assert!(error(&format!("[font]\nrasterization = {invalid}")).contains("rasterization"));
    }
}

#[test]
fn out_of_range_values_name_the_range() {
    for (text, key, range) in [
        ("[font]\nsize = 0", "font.size", "4.5..=54"),
        ("[font]\nsize = 200", "font.size", "4.5..=54"),
        ("[font]\nwidth = 0.49", "font.width", "0.5..=2"),
        ("[font]\nwidth = 2.01", "font.width", "0.5..=2"),
        ("[font.offset]\ny = -5", "font.offset.y", "-4..=10"),
        (
            "[terminal]\nscrollback_lines = 100001",
            "terminal.scrollback_lines",
            "0..=100000",
        ),
        ("[shell]\nargs = [\"-l\"]", "shell.args", "shell.program"),
        ("[tabs]\nheight = 0", "tabs.height", "1..=4"),
        ("[tabs]\nwidth = 81", "tabs.width", "8..=80"),
        ("[tabs]\npadding = 5", "tabs.padding", "0..=4"),
        ("[tabs]\nlabel = \"{name}\"", "tabs.label", "{name}"),
        ("[tabs]\nlabel = \"{index\"", "tabs.label", "{{"),
        ("[tabs]\nlabel = \"index}\"", "tabs.label", "}}"),
        ("[tabs.colors]\nrunning = \"red\"", "running", "#rrggbb"),
    ] {
        let message = error(text);
        assert!(
            message.contains(key) && message.contains(range),
            "{message}"
        );
    }
}

#[test]
fn unknown_preset_lists_known_names() {
    let message = error("preset = \"amber\"");
    assert!(
        message.contains("amber") && message.contains("static-crt, plain"),
        "{message}"
    );
}

#[test]
fn example_file_equals_defaults() {
    let example = include_str!("../../../assets/config.example.toml");
    let config = resolve(example).unwrap();
    assert!(!config.effects.animation);
    assert_eq!(config, Config::default());
}

#[test]
fn animated_preset_enables_animation() {
    let preset = "preset = \"animated-crt\"\n";
    let config = resolve(preset).unwrap();
    assert!(config.effects.crt && config.effects.animation);
    let config = resolve(&format!("{preset}[effects]\nanimation = false\n")).unwrap();
    assert!(config.effects.crt && !config.effects.animation);
    let plain = Overrides {
        plain: true,
        ..Overrides::default()
    };
    let config = Config::resolve(Layer::parse(preset).unwrap(), &plain).unwrap();
    assert!(!config.effects.crt);
}

#[test]
fn every_builtin_preset_resolves() {
    for (name, text) in PRESETS {
        assert!(Layer::parse(text).unwrap().preset.is_none(), "{name}");
        let config = resolve(&format!("preset = \"{name}\"")).unwrap();
        assert_eq!(config.preset, name);
        let family = config.font.normal.family.as_str();
        let family = Some(family).filter(|family| !family.is_empty());
        let fonts = retro_renderer::Fonts::system_family(family)
            .unwrap_or_else(|error| panic!("{name}: {error}"));
        let native_size = match name {
            "commodore-64" | "commodore-pet" | "apple-ii" | "atari-400" => Some(8),
            "default-amber" => Some(12),
            "monochrome-green" => Some(11),
            _ => None,
        };
        if native_size.is_some() {
            assert_eq!(config.font.rasterization, Rasterization::Native, "{name}");
            assert_eq!(fonts.native_size(), native_size, "{name}");
        } else {
            assert_eq!(config.font.rasterization, Rasterization::Smooth, "{name}");
        }
    }
}

#[test]
fn config_path_follows_xdg() {
    let path = |xdg: Option<&str>, home: Option<&str>| {
        user_config_path(xdg.map(OsString::from), home.map(OsString::from))
    };
    let expected = |base: &str| Some(PathBuf::from(base).join("stable-retro-term/config.toml"));
    assert_eq!(path(Some("/xdg"), Some("/home/a")), expected("/xdg"));
    assert_eq!(
        path(Some("relative"), Some("/home/a")),
        expected("/home/a/.config")
    );
    assert_eq!(path(Some(""), Some("/home/a")), expected("/home/a/.config"));
    assert_eq!(path(None, Some("/home/a")), expected("/home/a/.config"));
    assert_eq!(path(None, None), None);
}

#[test]
fn changes_classify_live_and_new_session_settings() {
    let old = Config::default();
    let changed = |change: fn(&mut Config)| {
        let mut new = old.clone();
        change(&mut new);
        Changes::between(&old, &new)
    };
    assert_eq!(Changes::between(&old, &old), Changes::default());
    let crt = changed(|c| c.effects.crt = false);
    assert!(crt.renderer && !crt.layout && !crt.new_sessions);
    let animation = changed(|c| c.effects.animation = true);
    assert!(animation.renderer && !animation.layout && !animation.new_sessions);
    let family = changed(|c| c.font.normal.family = "Mono".into());
    assert!(family.renderer && family.layout);
    let size = changed(|c| c.font.size = 12.0);
    assert!(!size.renderer && size.layout && !size.new_sessions);
    let offset = changed(|c| c.font.offset.y = 3);
    assert!(!offset.renderer && offset.layout);
    let colors = changed(|c| c.colors.normal.red = "#ff0000".to_string().try_into().unwrap());
    assert!(colors.palette && !colors.layout && !colors.new_sessions);
    let scrollback = changed(|c| c.terminal.scrollback_lines = 5);
    assert!(!scrollback.renderer && !scrollback.layout && scrollback.new_sessions);
    let shell = changed(|c| c.shell.program = "zsh".into());
    assert!(!shell.layout && shell.new_sessions);
    let tabs = changed(|c| c.tabs.position = TabPosition::Left);
    assert!(!tabs.renderer && tabs.layout && !tabs.new_sessions);
}

#[test]
fn tabs_layer_overrides_only_its_keys() {
    let config = resolve(
        "[tabs]\nposition = \"right\"\nborder = true\n[tabs.colors]\nrunning = \"#00ff00\"",
    )
    .unwrap();
    let defaults = Config::default().tabs;
    assert_eq!(config.tabs.position, TabPosition::Right);
    assert!(config.tabs.border);
    assert_eq!(String::from(config.tabs.colors.running), "#00ff00");
    assert_eq!(config.tabs.height, defaults.height);
    assert_eq!(config.tabs.colors.background, defaults.colors.background);
    assert!(error("[tabs]\nposition = \"middle\"").contains("middle"));
}

#[test]
fn tab_label_replaces_placeholders_and_escaped_braces() {
    let value = |name: &str| name.to_uppercase();
    assert_eq!(
        format_tab_label("{index}: {cwd_name} {{x}}", value).unwrap(),
        "INDEX: CWD_NAME {x}"
    );
    assert_eq!(format_tab_label("plain", value).unwrap(), "plain");
    let unknown = format_tab_label("{foo}", value).unwrap_err();
    assert!(
        unknown.contains("{foo}") && unknown.contains("cwd_name"),
        "{unknown}"
    );
}

#[test]
fn changes_skip_equivalent_renderer_modes() {
    let mut old = Config::default();
    old.effects.crt = false;
    let mut new = old.clone();
    new.effects.animation = true;
    new.effects.levels.insert("bloom".into(), 5);
    assert_eq!(Changes::between(&old, &new), Changes::default());

    new.effects.crt = true;
    old = new.clone();
    new.effects.levels.insert("curvature".into(), 30);
    assert_eq!(Changes::between(&old, &new), Changes::default());
}

#[test]
fn failed_reload_keeps_the_previous_config() {
    let current = resolve("[font]\nsize = 12").unwrap();
    let (config, failure) = reload(&current, resolve("[font]\nsize = 0"));
    assert_eq!(config, current);
    assert!(failure.is_some());
    let (config, failure) = reload(&current, resolve(""));
    assert_eq!(config, Config::default());
    assert!(failure.is_none());
}

#[test]
fn config_round_trips_through_toml() {
    let mut config = resolve("preset = \"plain\"").unwrap();
    config.shell.program = "zsh".into();
    config.shell.args = vec!["-l".into()];
    config.font.size = 11.25;
    let text = toml::to_string(&config).unwrap();
    assert_eq!(toml::from_str::<Config>(&text).unwrap(), config);
}

fn temp_dir(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("retro-term-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

#[test]
fn stored_appearance_wins_over_legacy_visual_keys_but_keeps_shared_values_and_overrides() {
    let dir = temp_dir("profile-sources");
    let default = dir.join("config.toml");
    let explicit = dir.join("other.toml");
    let main = "preset = 'deep-blue'\nfont.size = 12\nshell.program = 'sh'\nterminal.scrollback_lines = 7000\n";
    std::fs::write(&default, main).unwrap();
    std::fs::write(&explicit, main).unwrap();
    let profiles = dir.join("config.toml.profiles");
    std::fs::create_dir_all(profiles.join("named")).unwrap();
    std::fs::write(profiles.join("named/unused.toml"), "invalid").unwrap();
    let mut appearance = toml::Value::try_from(Config::default()).unwrap();
    let fields = appearance.as_table_mut().unwrap();
    fields.remove("terminal");
    fields.remove("shell");
    fields.remove("tabs");
    fields.insert("preset".into(), "deep-blue".into());
    let mut selector = toml::Table::new();
    selector.insert("kind".into(), "unnamed".into());
    selector.insert("appearance".into(), appearance);
    std::fs::write(
        profiles.join("current.toml"),
        toml::to_string(&selector).unwrap(),
    )
    .unwrap();

    let overrides = Overrides {
        plain: true,
        program: None,
    };
    let config = load(&Source::Default(Some(default)), &overrides).unwrap();
    assert!(!config.effects.crt);
    assert!(config.effects.levels.is_empty());
    assert_eq!(config.font.size, 10.5);
    assert_eq!(config.shell.program, "sh");
    assert_eq!(config.terminal.scrollback_lines, 7000);

    let other = load(&Source::Explicit(explicit), &Overrides::default()).unwrap();
    assert!(other.effects.crt);
    assert!(!other.effects.levels.is_empty());
    assert_eq!(other.font.size, 12.0);
    std::fs::remove_dir_all(dir).unwrap();
}

fn names(dir: &std::path::Path) -> Vec<String> {
    let mut names: Vec<_> = std::fs::read_dir(dir)
        .unwrap()
        .map(|entry| entry.unwrap().file_name().into_string().unwrap())
        .collect();
    names.sort();
    names
}

#[test]
fn save_creates_a_missing_file_and_its_directory() {
    let dir = temp_dir("save-create");
    let path = dir.join("nested/stable-retro-term/config.toml");
    save(&path, None, "preset = \"plain\"\n").unwrap();
    assert_eq!(
        std::fs::read_to_string(&path).unwrap(),
        "preset = \"plain\"\n"
    );
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn save_replaces_the_file_and_leaves_no_temp_file() {
    let dir = temp_dir("save-replace");
    let path = dir.join("config.toml");
    std::fs::write(&path, "a = 1\n").unwrap();
    save(&path, Some("a = 1\n"), "a = 2\n").unwrap();
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "a = 2\n");
    assert_eq!(names(&dir), ["config.toml"]);
    std::fs::remove_dir_all(dir).unwrap();
}

#[cfg(unix)]
#[test]
fn save_keeps_file_permissions() {
    use std::os::unix::fs::PermissionsExt;
    let dir = temp_dir("save-mode");
    let path = dir.join("config.toml");
    std::fs::write(&path, "").unwrap();
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600)).unwrap();
    save(&path, Some(""), "preset = \"plain\"\n").unwrap();
    let mode = std::fs::metadata(&path).unwrap().permissions().mode();
    assert_eq!(mode & 0o777, 0o600);
    std::fs::remove_dir_all(dir).unwrap();
}

#[cfg(unix)]
#[test]
fn save_writes_through_a_symlink() {
    let dir = temp_dir("save-symlink");
    std::fs::create_dir(dir.join("real")).unwrap();
    std::fs::write(dir.join("real/config.toml"), "old\n").unwrap();
    let link = dir.join("config.toml");
    std::os::unix::fs::symlink(dir.join("real/config.toml"), &link).unwrap();
    save(&link, Some("old\n"), "new\n").unwrap();
    assert!(std::fs::symlink_metadata(&link).unwrap().is_symlink());
    assert_eq!(
        std::fs::read_to_string(dir.join("real/config.toml")).unwrap(),
        "new\n"
    );
    assert_eq!(names(&dir.join("real")), ["config.toml"]);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn save_refuses_an_externally_changed_file() {
    let dir = temp_dir("save-changed");
    let path = dir.join("config.toml");
    std::fs::write(&path, "b\n").unwrap();
    assert!(matches!(
        save(&path, Some("a\n"), "c\n"),
        Err(SaveError::Changed)
    ));
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "b\n");
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn save_refuses_a_file_created_since_open() {
    let dir = temp_dir("save-created");
    let path = dir.join("config.toml");
    std::fs::write(&path, "b\n").unwrap();
    assert!(matches!(save(&path, None, "c\n"), Err(SaveError::Changed)));
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "b\n");
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn save_refuses_a_file_deleted_since_open() {
    let dir = temp_dir("save-deleted");
    let path = dir.join("config.toml");
    assert!(matches!(
        save(&path, Some("a\n"), "c\n"),
        Err(SaveError::Changed)
    ));
    assert!(!path.exists());
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn save_failure_keeps_the_old_file() {
    let dir = temp_dir("save-failure");
    let target = dir.join("config.toml");
    std::fs::create_dir(&target).unwrap();
    assert!(matches!(save(&target, None, "x\n"), Err(SaveError::Io(_))));
    assert!(target.is_dir());
    assert_eq!(names(&dir), ["config.toml"]);

    let file = dir.join("file");
    std::fs::write(&file, "keep\n").unwrap();
    assert!(matches!(
        save(&file.join("config.toml"), None, "x\n"),
        Err(SaveError::Io(_))
    ));
    assert_eq!(std::fs::read_to_string(&file).unwrap(), "keep\n");

    #[cfg(unix)]
    {
        let link = dir.join("dangling.toml");
        std::os::unix::fs::symlink(dir.join("missing.toml"), &link).unwrap();
        assert!(matches!(save(&link, None, "x\n"), Err(SaveError::Io(_))));
        assert!(!dir.join("missing.toml").exists());
    }
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn alacritty_font_and_colors_are_read() {
    let config = resolve(
        r##"
[font]
normal = { family = "Source Code Pro" }
size = 12.0
offset = { y = 2 }

[colors.primary]
foreground = "#c5c8c6"
background = "0x1d1f21"

[colors.cursor]
cursor = "#ffffff"

[colors.normal]
red = "#cc6666"

[colors.bright]
white = "#EAEAEA"
"##,
    )
    .unwrap();
    assert_eq!(config.font.normal.family, "Source Code Pro");
    assert_eq!(
        (config.font.pixels(), config.font.line_height()),
        (16.0, 22.0)
    );
    let palette = config.colors.palette();
    let default = retro_terminal::Palette::default();
    assert_eq!(palette.foreground, Rgb(0xc5, 0xc8, 0xc6));
    assert_eq!(palette.background, Rgb(0x1d, 0x1f, 0x21));
    assert_eq!(palette.cursor, Rgb(0xff, 0xff, 0xff));
    assert_eq!(palette.ansi[1], Rgb(0xcc, 0x66, 0x66));
    assert_eq!(palette.ansi[15], Rgb(0xea, 0xea, 0xea));
    assert_eq!(palette.ansi[2], default.ansi[2]);
}

#[test]
fn unsupported_alacritty_keys_are_errors() {
    for (text, key) in [
        ("[font.bold]\nfamily = \"Mono\"", "bold"),
        ("[font.offset]\nx = 1", "x"),
        ("[colors.dim]\nred = \"#000000\"", "dim"),
        ("[colors.cursor]\ntext = \"#000000\"", "text"),
        ("[colors.primary]\nforeground = \"red\"", "#rrggbb"),
    ] {
        let message = error(text);
        assert!(message.contains(key), "{message}");
    }
}
