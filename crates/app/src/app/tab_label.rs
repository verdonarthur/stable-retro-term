//! Turns the facts about a tab into its label.

use std::path::Path;

use super::TITLE;
use crate::config;
use crate::ui;

/// What a tab label can show.
pub(super) struct TabFacts<'a> {
    pub(super) index: usize,
    pub(super) title: Option<&'a str>,
    pub(super) command: Option<&'a str>,
    pub(super) running: bool,
    pub(super) directory: Option<&'a Path>,
    pub(super) home: Option<&'a Path>,
}

/// Fills `format` (validated by the config). `{title}` falls back to the command of the focused
/// pane, then to the window title.
pub(super) fn tab_label(format: &str, facts: TabFacts<'_>, active: bool) -> ui::TabLabel {
    let directory = facts.directory;
    let text = config::format_tab_label(format, |name| match name {
        "index" => (facts.index + 1).to_string(),
        "title" => facts.title.or(facts.command).unwrap_or(TITLE).into(),
        "command" => facts.command.unwrap_or_default().into(),
        "cwd" => directory.map_or_else(String::new, |path| match facts.home {
            Some(home) if path == home => "~".into(),
            Some(home) if path.starts_with(home) => {
                format!("~/{}", path.strip_prefix(home).unwrap_or(path).display())
            }
            _ => path.display().to_string(),
        }),
        "cwd_name" => directory.map_or_else(String::new, |path| {
            path.file_name().map_or_else(
                || path.display().to_string(),
                |name| name.to_string_lossy().into(),
            )
        }),
        _ => String::new(),
    })
    .unwrap_or_default();
    ui::TabLabel {
        text,
        active,
        running: facts.running,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tab_label_keeps_the_title_and_marks_a_running_command() {
        let label = |title, command, running| {
            let facts = TabFacts {
                index: 1,
                title,
                command,
                running,
                directory: None,
                home: None,
            };
            tab_label("{index}: {title} [{command}]", facts, false)
        };
        assert_eq!(
            label(Some("~/src"), Some("cargo"), true).text,
            "2: ~/src [cargo]"
        );
        assert_eq!(label(None, Some("cargo"), true).text, "2: cargo [cargo]");
        // Only an unfocused pane runs a command: the marker shows, the text stays idle.
        let other_pane = label(None, None, true);
        assert!(other_pane.running);
        assert_eq!(other_pane.text, format!("2: {TITLE} []"));
        assert!(!label(None, None, false).running);
    }

    #[test]
    fn tab_label_fills_every_placeholder() {
        let label = |directory: &str| {
            let facts = TabFacts {
                index: 0,
                title: None,
                command: Some("cargo"),
                running: true,
                directory: Some(Path::new(directory)),
                home: Some(Path::new("/home/a")),
            };
            tab_label("{index} {command} {cwd} [{cwd_name}] {{x}}", facts, true).text
        };
        assert_eq!(label("/home/a/src/app"), "1 cargo ~/src/app [app] {x}");
        assert_eq!(label("/home/a"), "1 cargo ~ [a] {x}");
        assert_eq!(label("/home/ab"), "1 cargo /home/ab [ab] {x}");
        assert_eq!(label("/"), "1 cargo / [/] {x}");
    }
}
