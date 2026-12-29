//! Applies a changed configuration to the running window.

use super::{AppResult, State};
use crate::config::{Changes, Config, ConfigError, Source};
use crate::config_io::Request;

impl State {
    pub(super) fn apply_settings_config(
        &mut self,
        candidate: Config,
    ) -> AppResult<Option<ConfigError>> {
        self.flush_resize()?;
        let mode = self.renderer.mode();
        let next_mode = candidate.render_mode();
        let family = font_family(&candidate);
        let family_changed = font_family(&self.config) != family;
        if (mode != next_mode || family_changed)
            && self.renderer.reconfigure(next_mode, family).is_err()
        {
            return Ok(Some(font_error(&candidate)));
        }
        let font_changed = self.config.font != candidate.font;
        let colors_changed = self.config.colors != candidate.colors;
        let tabs_changed = self.config.tabs != candidate.tabs;
        self.config = candidate;
        if colors_changed {
            let palette = self.config.colors.palette();
            for pane in self.panes.values_mut() {
                pane.session.set_palette(palette);
            }
        }
        if mode != next_mode && !mode.has_same_geometry(next_mode, self.renderer.size()) {
            self.ime.reset_cursor();
        }
        if font_changed {
            self.resize_for_font()?;
        } else if tabs_changed {
            self.layout_all_tabs()?;
        }
        Ok(None)
    }

    pub(super) fn reload(&mut self) -> AppResult<()> {
        // Keep one follow-up read when the shortcut repeats during a reload.
        if self.reloads_pending < 2 {
            self.config_requests.send(Request::Reload)?;
            self.reloads_pending += 1;
        }
        Ok(())
    }

    /// Applies a valid file. An invalid file keeps the running state and shows the error.
    pub(super) fn finish_reload(
        &mut self,
        candidate: Result<Config, ConfigError>,
    ) -> AppResult<()> {
        let candidate = match candidate {
            Ok(candidate) => candidate,
            Err(error) => {
                self.show(config_message(&self.source, &error));
                return Ok(());
            }
        };
        let changes = Changes::between(&self.config, &candidate);
        if let Some(error) = self.apply_settings_config(candidate)? {
            self.show(config_message(&self.source, &error));
            return Ok(());
        }
        self.banner.clear();
        self.scheduler.invalidate();
        if changes.new_sessions {
            self.show(
                "configuration reloaded; shell and scrollback settings apply to new panes and tabs"
                    .into(),
            );
        }
        Ok(())
    }
}

pub(super) fn font_family(config: &Config) -> Option<&str> {
    Some(config.font.normal.family.as_str()).filter(|family| !family.is_empty())
}

pub(super) fn font_error(config: &Config) -> ConfigError {
    ConfigError::Font {
        family: config.font.normal.family.clone(),
    }
}

pub(super) fn config_message(source: &Source, error: &ConfigError) -> String {
    match source.path() {
        Some(path) => format!("config {}: {error}", path.display()),
        None => format!("config: {error}"),
    }
}
