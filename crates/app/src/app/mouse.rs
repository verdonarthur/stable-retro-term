//! Pointer input: selection, tab clicks, the wheel, and mouse reports to programs.

use std::mem;

use retro_terminal::{Input, MouseAction, MouseButton, MouseEvent, Position, SessionError};
use winit::event::{ElementState, MouseButton as WinitMouseButton, MouseScrollDelta};

use super::{AppResult, State};
use crate::layout::PaneId;
use crate::settings::Key as SettingsKey;
use crate::{scene, ui};

impl State {
    /// The pointer in window pixels before the CRT warp.
    pub(super) fn pointer_source(&self) -> Option<[f64; 2]> {
        let point = self.pointer?;
        Some(
            self.renderer
                .mode()
                .source_point([point.x, point.y], self.renderer.size()),
        )
    }

    pub(super) fn pane_under_pointer(&self) -> Option<PaneId> {
        let point = self.pointer_source()?;
        let id = self
            .tabs
            .active()
            .layout
            .pane_at(point, self.area(), self.limits())?;
        self.panes.get(&id)?.origin.map(|_| id)
    }

    fn pointer_cell(&self, id: PaneId, clamp: bool) -> Option<Position> {
        let point = self.pointer?;
        let pane = self.panes.get(&id)?;
        scene::pointer_cell(
            [point.x, point.y],
            self.renderer.size(),
            self.renderer.mode(),
            pane.origin?,
            pane.grid,
            clamp,
        )
    }

    fn click_settings(&mut self) -> AppResult<()> {
        if let Some(point) = self.pointer_source()
            && let Some(key) = ui::settings_key_at(
                self.window_rect(),
                self.settings.panel(),
                self.ui_cell(),
                point,
            )
        {
            self.settings_key(key)?;
        }
        Ok(())
    }

    /// Handles the wheel for the control under the pointer. Returns false over a terminal.
    fn scroll_controls(&mut self, delta: MouseScrollDelta) -> AppResult<bool> {
        let over_tabs = self
            .tab_bar()
            .zip(self.pointer_source())
            .is_some_and(|((bar, _), point)| ui::contains(bar, point));
        if !self.menu.is_open() && !self.settings_cover() && !over_tabs {
            self.wheel_fraction = 0.0;
            return Ok(false);
        }
        let [_, line_height] = self.ui_cell();
        let steps = wheel_steps(&mut self.wheel_fraction, delta, line_height);
        if steps == 0 {
            return Ok(true);
        }
        if self.menu.is_open() {
            let (window, cell, pointer) =
                (self.window_rect(), self.ui_cell(), self.pointer_source());
            self.menu.wheel(window, cell, pointer, steps);
            self.scheduler.invalidate();
        } else if self.settings_cover() {
            let key = if steps > 0 {
                SettingsKey::Up
            } else {
                SettingsKey::Down
            };
            for _ in 0..steps.unsigned_abs() {
                self.settings_key(key)?;
            }
        } else {
            let last = self.tabs.len() - 1;
            let active = self.tabs.active_index();
            let index = active.saturating_add_signed(-steps as isize).min(last);
            if index != active {
                self.tabs.select(index);
                self.activate_tab()?;
            }
        }
        Ok(true)
    }

    pub(super) fn press(&mut self) -> AppResult<()> {
        if self.settings_cover() {
            return self.click_settings();
        }
        self.selection_start = None;
        let Some([x, y]) = self.pointer_source() else {
            return Ok(());
        };
        if let Some((bar, _)) = self.tab_bar()
            && ui::contains(bar, [x, y])
        {
            let style = ui::TabStyle::new(&self.config.tabs);
            let tabs = ui::tab_rects(
                bar,
                self.tabs.len(),
                self.tabs.active_index(),
                &style,
                self.ui_cell(),
            );
            if let Some(index) = tabs.tab_at([x, y])
                && index != self.tabs.active_index()
            {
                self.tabs.select(index);
                self.activate_tab()?;
            }
            return Ok(());
        }
        let Some(id) = self.pane_under_pointer() else {
            return Ok(());
        };
        if id != self.tabs.focused() {
            self.tabs.active_mut().layout.set_focus(id);
            self.activate();
        }
        self.selection_start = self.pointer_cell(id, false).map(|start| (id, start));
        if let Some(pane) = self.panes.get_mut(&id) {
            pane.session.clear_selection();
        }
        self.scheduler.invalidate();
        Ok(())
    }

    pub(super) fn drag(&mut self) -> AppResult<()> {
        if self.settings_cover() || self.selection_start.is_none() {
            return Ok(());
        }
        self.flush_resize()?;
        if let Some((id, start)) = self.selection_start
            && let Some(end) = self.pointer_cell(id, true)
            && let Some(pane) = self.panes.get_mut(&id)
        {
            pane.session.select(start, end);
            self.scheduler.invalidate();
        }
        Ok(())
    }

    /// The pane under the pointer, when its program asks for mouse events.
    /// Shift keeps local selection, menu and scrollback.
    fn mouse_report_target(&self) -> Option<PaneId> {
        if self.settings_cover() || self.menu.is_open() || self.modifiers.shift_key() {
            return None;
        }
        let id = self.pane_under_pointer()?;
        let pane = self.panes.get(&id)?;
        pane.session.mouse_modes().reporting.then_some(id)
    }

    fn report_mouse(&mut self, id: PaneId, action: MouseAction) -> AppResult<()> {
        let last = self
            .mouse_cell
            .and_then(|(cell_pane, cell)| (cell_pane == id).then_some(cell));
        let Some(position) = self.pointer_cell(id, true).or(last) else {
            return Ok(());
        };
        self.mouse_cell = Some((id, position));
        let event = MouseEvent {
            action,
            position,
            ctrl: self.modifiers.control_key(),
            alt: self.modifiers.alt_key(),
        };
        let Some(pane) = self.panes.get_mut(&id) else {
            return Ok(());
        };
        match pane.session.input(Input::Mouse(event)) {
            Ok(()) | Err(SessionError::Closed) => Ok(()),
            Err(error) => Err(error.into()),
        }
    }

    /// Send a button event to the program. Returns true when the event was sent.
    pub(super) fn report_button(
        &mut self,
        state: ElementState,
        button: WinitMouseButton,
    ) -> AppResult<bool> {
        let button = match button {
            WinitMouseButton::Left => MouseButton::Left,
            WinitMouseButton::Middle => MouseButton::Middle,
            WinitMouseButton::Right => MouseButton::Right,
            _ => return Ok(false),
        };
        if state == ElementState::Released {
            let Some(index) = self.mouse_held.iter().position(|&(_, held)| held == button) else {
                return Ok(false);
            };
            let (id, _) = self.mouse_held.remove(index);
            self.report_mouse(id, MouseAction::Release(button))?;
            return Ok(true);
        }
        if self.menu.is_open() || self.settings_cover() {
            return Ok(false);
        }
        self.flush_resize()?;
        let owner = self.mouse_held.first().map(|&(id, _)| id);
        let Some(id) = owner.or_else(|| self.mouse_report_target()) else {
            return Ok(false);
        };
        if id != self.tabs.focused() {
            self.tabs.active_mut().layout.set_focus(id);
            self.activate();
        }
        self.selection_start = None;
        self.mouse_held.retain(|&(_, held)| held != button);
        self.mouse_held.push((id, button));
        self.report_mouse(id, MouseAction::Press(button))?;
        Ok(true)
    }

    /// Ends the drags of terminal programs before a menu or a panel covers them.
    pub(super) fn release_mouse(&mut self) -> AppResult<()> {
        for (id, button) in mem::take(&mut self.mouse_held) {
            self.report_mouse(id, MouseAction::Release(button))?;
        }
        Ok(())
    }

    /// Send pointer motion to the program. Returns true when the program owns the pointer.
    pub(super) fn report_motion(&mut self) -> AppResult<bool> {
        if self.selection_start.is_some() {
            return Ok(false);
        }
        let (id, held) = match self.mouse_held.last() {
            Some(&(id, button)) => (id, Some(button)),
            None => match self.mouse_report_target() {
                Some(id) => (id, None),
                None => {
                    self.mouse_cell = None;
                    return Ok(false);
                }
            },
        };
        let cell = self.pointer_cell(id, true).map(|cell| (id, cell));
        if cell.is_some() && cell != self.mouse_cell {
            self.report_mouse(id, MouseAction::Motion(held))?;
        }
        Ok(true)
    }

    pub(super) fn scroll(&mut self, delta: MouseScrollDelta) -> AppResult<()> {
        if self.scroll_controls(delta)? {
            return Ok(());
        }
        let report = self.mouse_report_target();
        let local = self.modifiers.shift_key();
        let Some(id) = self.pane_under_pointer() else {
            return Ok(());
        };
        let Some(pane) = self.panes.get_mut(&id) else {
            return Ok(());
        };
        let lines = match delta {
            MouseScrollDelta::LineDelta(_, y) => f64::from(y) * 3.0,
            MouseScrollDelta::PixelDelta(point) => point.y / f64::from(pane.grid.cell_height),
        };
        pane.scroll_fraction += lines;
        let whole_lines = pane.scroll_fraction.trunc() as i32;
        pane.scroll_fraction -= f64::from(whole_lines);
        if whole_lines == 0 {
            return Ok(());
        }
        if report.is_some() {
            let button = if whole_lines > 0 {
                MouseButton::WheelUp
            } else {
                MouseButton::WheelDown
            };
            for _ in 0..whole_lines.unsigned_abs() {
                self.report_mouse(id, MouseAction::Press(button))?;
            }
            return Ok(());
        }
        if !local && pane.session.mouse_modes().alternate_scroll {
            let arrow: &[u8] = match (
                whole_lines > 0,
                pane.session.keyboard_modes().application_cursor,
            ) {
                (true, true) => b"\x1bOA",
                (true, false) => b"\x1b[A",
                (false, true) => b"\x1bOB",
                (false, false) => b"\x1b[B",
            };
            let arrows = arrow.repeat(whole_lines.unsigned_abs() as usize);
            return match pane.session.input(Input::Bytes(&arrows)) {
                Ok(()) | Err(SessionError::Closed) => Ok(()),
                Err(error) => Err(error.into()),
            };
        }
        pane.session.scroll(whole_lines);
        self.scheduler.invalidate();
        Ok(())
    }
}

/// Whole wheel steps in `delta` and the motion before it. Positive steps go up.
fn wheel_steps(fraction: &mut f64, delta: MouseScrollDelta, line_height: u32) -> i32 {
    *fraction += match delta {
        MouseScrollDelta::LineDelta(_, y) => f64::from(y),
        MouseScrollDelta::PixelDelta(point) => point.y / f64::from(line_height),
    };
    let steps = fraction.trunc();
    *fraction -= steps;
    steps as i32
}

#[cfg(test)]
mod tests {
    use winit::dpi::PhysicalPosition;

    use super::*;

    #[test]
    fn wheel_steps_collect_fractional_motion() {
        let pixels = |y| MouseScrollDelta::PixelDelta(PhysicalPosition::new(0.0, y));
        let mut fraction = 0.0;
        let steps: Vec<_> = [8.0, 8.0, 8.0, -44.0, -20.0]
            .map(|y| wheel_steps(&mut fraction, pixels(y), 20))
            .into();
        assert_eq!(steps, [0, 0, 1, -2, -1]);
        let mut fraction = 0.0;
        let line = MouseScrollDelta::LineDelta(0.0, -1.0);
        assert_eq!(wheel_steps(&mut fraction, line, 20), -1);
    }
}
