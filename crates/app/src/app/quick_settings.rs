use std::time::{Duration, Instant};

use winit::keyboard::Key;

use super::{AppResult, State};
use crate::config::{Changes, Config};
use crate::config_io::{Completion, Request};
use crate::input;
use crate::profiles::SaveReport;
use crate::settings::{Key as SettingsKey, Outcome, Save, Settings};

#[derive(Default)]
pub(super) struct QuickSettings {
    panel: Option<Settings>,
    opening: Option<u64>,
    read_pending: bool,
    request_id: u64,
    pending_save: Option<PendingSave>,
    saved_config: Option<Config>,
    /// The last saved state that the renderer accepted, if it rejects `saved_config`.
    accepted_config: Option<Config>,
    deadline: Option<Instant>,
}

impl QuickSettings {
    pub(super) fn panel(&self) -> Option<&Settings> {
        self.panel.as_ref()
    }

    pub(super) fn deadline(&self) -> Option<Instant> {
        self.deadline
    }

    pub(super) fn save_pending(&self) -> bool {
        self.pending_save.is_some()
    }
}

struct PendingSave {
    close_when_done: bool,
}

impl State {
    pub(super) fn settings_input(&mut self, key: Key<&str>) -> AppResult<()> {
        let settings_key = input::settings_key(key.clone(), self.modifiers).or_else(|| {
            self.settings
                .panel()
                .filter(|settings| settings.accepts_text())
                .and_then(|_| input::settings_text_key(key, self.modifiers))
        });
        if let Some(key) = settings_key {
            self.settings_key(key)?;
        }
        Ok(())
    }

    pub(super) fn settings_cover(&self) -> bool {
        self.settings.opening.is_some() || self.settings.panel.is_some()
    }

    pub(super) fn open_settings(&mut self) -> AppResult<()> {
        self.release_mouse()?;
        self.settings.request_id = self.settings.request_id.wrapping_add(1);
        let id = self.settings.request_id;
        if !self.settings.read_pending {
            self.read_settings(id)?;
        }
        self.settings.opening = Some(id);
        self.ime.clear_preedit();
        self.window.set_ime_allowed(false);
        self.resize_current()
    }

    fn read_settings(&mut self, id: u64) -> AppResult<()> {
        self.config_requests.send(Request::Open(id))?;
        self.settings.read_pending = true;
        Ok(())
    }

    fn close_settings(&mut self) -> AppResult<()> {
        self.flush_resize()?;
        self.settings.opening = None;
        self.settings.panel = None;
        self.settings.deadline = None;
        self.ime.reset_cursor();
        self.window.set_ime_allowed(true);
        if let Some(saved) = self.settings.saved_config.take()
            && let Some(error) = self.apply_settings_config(saved)?
        {
            if let Some(accepted) = self.settings.accepted_config.take() {
                self.apply_settings_config(accepted)?;
            }
            self.show(error.to_string());
        }
        self.resize_current()
    }

    fn settings_outcome(&mut self, outcome: Outcome) -> AppResult<()> {
        match outcome {
            Outcome::Nothing => {}
            Outcome::Redraw => self.scheduler.invalidate(),
            Outcome::Close => self.close_settings()?,
            Outcome::Save(save) => self.start_settings_save(save)?,
        }
        Ok(())
    }

    fn start_settings_save(&mut self, save: Save) -> AppResult<()> {
        let Some(settings) = self.settings.panel() else {
            return Ok(());
        };
        // The renderer must accept the look that this save makes active, for example its font.
        let candidate = match &save {
            Save::Delete(name) => settings.default_after_delete(name),
            Save::Draft { .. } | Save::Create(_) => Some(settings.preview().clone()),
        };
        let Some((path, request)) = settings.save_request(save) else {
            return Ok(());
        };
        if let Some(candidate) = candidate {
            self.settings.deadline = None;
            if let Some(error) = self.apply_settings_config(candidate)? {
                if let Some(settings) = &mut self.settings.panel {
                    settings.set_status(error.to_string());
                }
                self.scheduler.invalidate();
                return Ok(());
            }
        }
        self.config_requests
            .send(Request::Save(path, Box::new(request)))?;
        self.settings.pending_save = Some(PendingSave {
            close_when_done: false,
        });
        if let Some(settings) = &mut self.settings.panel {
            settings.set_status("Saving…".into());
        }
        self.scheduler.invalidate();
        Ok(())
    }

    pub(super) fn settings_key(&mut self, key: SettingsKey) -> AppResult<()> {
        if let Some(pending) = &mut self.settings.pending_save {
            pending.close_when_done |= key == SettingsKey::Escape;
        } else if let Some(settings) = &mut self.settings.panel {
            let previous = settings.preview().clone();
            let outcome = settings.key(key);
            if settings.preview() != &previous {
                self.settings.deadline =
                    settings_preview_deadline(&self.config, settings.preview(), Instant::now());
            }
            if key == SettingsKey::Enter
                && outcome == Outcome::Nothing
                && self.settings.deadline.is_some()
            {
                self.apply_settings_preview()?;
                self.scheduler.invalidate();
            }
            self.settings_outcome(outcome)?;
        } else if key == SettingsKey::Escape {
            self.close_settings()?;
        }
        Ok(())
    }

    pub(super) fn config_completed(&mut self, completion: Completion) -> AppResult<()> {
        match completion {
            Completion::Reload(candidate) => {
                self.reloads_pending -= 1;
                self.finish_reload(candidate.map(|config| *config))?;
            }
            Completion::Open(id, settings) => {
                self.settings.read_pending = false;
                if self.settings.opening == Some(id) {
                    self.settings.opening = None;
                    self.settings.saved_config = Some(self.config.clone());
                    self.settings.accepted_config = Some(self.config.clone());
                    self.settings.panel = Some(*settings);
                    self.scheduler.invalidate();
                } else if let Some(reopened) = self.settings.opening {
                    // The previous panel closed during its read. Fetch a new draft.
                    self.read_settings(reopened)?;
                }
            }
            Completion::Save { report, loaded } => {
                self.complete_settings_save(*report, loaded.map(|config| *config))?;
            }
        }
        Ok(())
    }

    fn complete_settings_save(
        &mut self,
        report: SaveReport,
        loaded: Option<Config>,
    ) -> AppResult<()> {
        let Some(pending) = self.settings.pending_save.take() else {
            return Ok(());
        };
        if let Some(loaded) = loaded {
            // The renderer runs `self.config`, so it accepts a look with the same mode and font.
            if !Changes::between(&self.config, &loaded).renderer {
                self.settings.accepted_config = Some(loaded.clone());
            }
            self.settings.saved_config = Some(loaded);
        }
        let result = match &mut self.settings.panel {
            Some(settings) => settings.finish_save(report),
            None => report.result,
        };
        if pending.close_when_done {
            self.close_settings()?;
            if let Err(error) = result {
                self.show(error);
            }
        } else {
            // A delete can change the profile in the panel or show the default look.
            self.apply_settings_preview()?;
        }
        self.scheduler.invalidate();
        Ok(())
    }

    pub(super) fn apply_settings_preview(&mut self) -> AppResult<()> {
        self.settings.deadline = None;
        if let Some(settings) = self.settings.panel()
            && settings.preview() != &self.config
        {
            let candidate = settings.preview().clone();
            if let Some(error) = self.apply_settings_config(candidate)?
                && let Some(settings) = &mut self.settings.panel
            {
                settings.set_status(error.to_string());
            }
        }
        Ok(())
    }
}

fn settings_preview_deadline(
    current: &Config,
    candidate: &Config,
    now: Instant,
) -> Option<Instant> {
    if candidate == current {
        return None;
    }
    let mode = current.render_mode();
    let next_mode = candidate.render_mode();
    let needs_delay =
        current.font != candidate.font || (mode != next_mode && !mode.can_update_crt(next_mode));
    Some(if needs_delay {
        now + Duration::from_millis(150)
    } else {
        now
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn preview_delays_only_font_and_incompatible_mode_changes() {
        let current = Config::default();
        let now = Instant::now();
        let later = Some(now + Duration::from_millis(150));
        let deadline = |candidate: &Config| settings_preview_deadline(&current, candidate, now);

        assert_eq!(deadline(&current), None);
        let mut draft = current.clone();
        draft.effects.levels.insert("curvature".into(), 40);
        assert_eq!(deadline(&draft), Some(now));
        draft.effects.levels.insert("burn_in".into(), 5);
        assert_eq!(deadline(&draft), later);
        let next_edit = now + Duration::from_millis(50);
        assert_eq!(
            settings_preview_deadline(&current, &draft, next_edit),
            Some(next_edit + Duration::from_millis(150))
        );
        draft.effects.levels.remove("burn_in");
        assert_eq!(deadline(&draft), Some(now));
        draft.effects.levels.clear();
        assert_eq!(deadline(&draft), None);

        draft.effects.crt = false;
        assert_eq!(deadline(&draft), later);
        draft = current.clone();
        draft.font.size += 1.0;
        assert_eq!(deadline(&draft), later);
        draft = current.clone();
        draft.terminal.scrollback_lines += 1;
        assert_eq!(deadline(&draft), Some(now));
    }
}
