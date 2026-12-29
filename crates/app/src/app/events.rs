//! Routes window events and runs the actions they ask for.

use std::thread;

use retro_terminal::{Input, SessionError};
use winit::event::{ElementState, MouseButton as WinitMouseButton, WindowEvent};
use winit::event_loop::ActiveEventLoop;
use winit::keyboard::ModifiersState;

use super::{AppResult, Event, State};
use crate::input::{self, Action};
use crate::layout::PaneId;
use crate::platform;
use crate::scheduler::WindowGeometry;

impl State {
    pub(super) fn window_event(
        &mut self,
        events: &ActiveEventLoop,
        event: WindowEvent,
    ) -> AppResult<bool> {
        match event {
            WindowEvent::Resized(size) => self.scheduler.queue_resize(WindowGeometry {
                size,
                scale: self.window.scale_factor(),
            }),
            WindowEvent::ScaleFactorChanged { scale_factor, .. } => {
                self.scheduler.queue_resize(WindowGeometry {
                    size: self.window.inner_size(),
                    scale: scale_factor,
                });
            }
            WindowEvent::Occluded(occluded) => {
                self.occluded = occluded;
                self.resize_current()?;
            }
            WindowEvent::Focused(false) => {
                self.modifiers = ModifiersState::empty();
                self.selection_start = None;
                self.mouse_held.clear();
                self.modal_keys.clear();
                self.ime.clear_preedit();
                self.scheduler.invalidate();
            }
            WindowEvent::Focused(true) => self.resize_current()?,
            WindowEvent::ModifiersChanged(modifiers) => self.modifiers = modifiers.state(),
            WindowEvent::KeyboardInput {
                event,
                is_synthetic: false,
                ..
            } if event.state == ElementState::Pressed && self.ime.preedit().is_empty() => {
                let modal = self.menu.is_open() || self.settings_cover();
                if self
                    .modal_keys
                    .blocks(event.physical_key, event.repeat, modal)
                {
                    return Ok(false);
                }
                if modal {
                    self.flush_resize()?;
                    if event.repeat
                        && input::ignores_repeat(&event.logical_key.as_ref(), self.modifiers)
                    {
                        return Ok(false);
                    }
                }
                if !self.banner.is_empty() {
                    self.banner.clear();
                    self.scheduler.invalidate();
                }
                if self.menu.is_open() {
                    let (action, redraw) = self.menu.key(
                        event.logical_key.as_ref(),
                        self.modifiers,
                        self.window_rect(),
                        self.ui_cell(),
                    );
                    return if redraw || action.is_some() {
                        self.menu_action(action)
                    } else {
                        Ok(false)
                    };
                }
                if self.settings_cover() {
                    if let Some(action @ Action::Zoom(_)) =
                        input::shortcuts::action(&event.logical_key.as_ref(), self.modifiers)
                    {
                        return self.action(action);
                    }
                    self.settings_input(event.logical_key.as_ref())?;
                    return Ok(false);
                }
                let modes = self
                    .focused()
                    .map(|pane| pane.session.keyboard_modes())
                    .unwrap_or_default();
                if let Some(action) = input::key(
                    event.logical_key.as_ref(),
                    event.text.as_deref(),
                    event.physical_key,
                    self.modifiers,
                    modes,
                ) {
                    let opens =
                        matches!(action, Action::Panel | Action::Settings | Action::ClosePane);
                    if event.repeat && opens {
                        return Ok(false);
                    }
                    return self.action(action);
                }
            }
            WindowEvent::KeyboardInput { event, .. } if event.state == ElementState::Released => {
                self.modal_keys.release(event.physical_key);
            }
            WindowEvent::Ime(event) => {
                let modal = self.settings_cover() || self.menu.is_open();
                if let Some(text) = self.ime.update(event, modal) {
                    self.send_input(Input::Text(&text))?;
                }
                self.scheduler.invalidate();
            }
            WindowEvent::CursorMoved { position, .. } => {
                self.pointer = Some(position);
                if let Some(point) = self.pointer_source() {
                    let (window, cell) = (self.window_rect(), self.ui_cell());
                    if self.menu.hover(window, cell, point) {
                        self.scheduler.invalidate();
                    }
                }
                if !self.report_motion()? {
                    self.drag()?;
                }
            }
            WindowEvent::CursorLeft { .. } => self.pointer = None,
            WindowEvent::MouseInput { state, button, .. }
                if self.report_button(state, button)? => {}
            WindowEvent::MouseInput {
                button: WinitMouseButton::Left,
                state: ElementState::Pressed,
                ..
            } => {
                self.flush_resize()?;
                if self.menu.is_open() {
                    let action =
                        self.menu
                            .click(self.window_rect(), self.ui_cell(), self.pointer_source());
                    return self.menu_action(action);
                }
                self.press()?;
            }
            WindowEvent::MouseInput {
                button: WinitMouseButton::Right,
                state: ElementState::Pressed,
                ..
            } if !self.settings_cover() => {
                self.flush_resize()?;
                if let Some(id) = self.pane_under_pointer()
                    && id != self.tabs.focused()
                {
                    self.tabs.active_mut().layout.set_focus(id);
                    self.activate();
                }
                if let Some(anchor) = self.pointer_source() {
                    self.open_menu(Some(anchor))?;
                }
            }
            WindowEvent::MouseInput {
                button: WinitMouseButton::Left,
                state: ElementState::Released,
                ..
            } => {
                self.selection_start = None;
            }
            WindowEvent::MouseWheel { delta, .. } => {
                self.flush_resize()?;
                self.scroll(delta)?;
            }
            WindowEvent::RedrawRequested => self.draw(events)?,
            _ => {}
        }
        Ok(false)
    }

    fn send_input(&mut self, input: Input<'_>) -> AppResult<()> {
        self.send_input_to(self.tabs.focused(), input)
    }

    pub(super) fn send_input_to(&mut self, id: PaneId, input: Input<'_>) -> AppResult<()> {
        let Some(pane) = self.panes.get_mut(&id) else {
            return Ok(());
        };
        match pane.session.input(input) {
            Ok(()) => {
                if pane.session.scroll_to_bottom() {
                    self.scheduler.invalidate();
                }
                Ok(())
            }
            Err(SessionError::Closed) => Ok(()),
            Err(error) => Err(error.into()),
        }
    }

    /// Returns true when the action closed the last pane.
    pub(super) fn action(&mut self, action: Action) -> AppResult<bool> {
        self.flush_resize()?;
        let (area, limits) = (self.area(), self.limits());
        match action {
            Action::Bytes(bytes) => self.send_input(Input::Bytes(&bytes))?,
            Action::Copy => {
                let text = self.focused().and_then(|pane| pane.session.selected_text());
                match text.map(platform::copy_text) {
                    Some(Ok(())) => {}
                    Some(Err(error)) => self.show(format!("cannot copy: {error}")),
                    None => self.show("nothing to copy: select text first".into()),
                }
            }
            Action::Paste if !self.paste_pending => {
                let Some(session) = self.focused().map(|pane| pane.session.id()) else {
                    return Ok(false);
                };
                let proxy = self.proxy.clone();
                thread::Builder::new()
                    .name("terminal paste".into())
                    .spawn(move || {
                        let text = platform::paste_text().map_err(|error| error.to_string());
                        let _ = proxy.send_event(Event::Paste(session, text));
                    })?;
                self.paste_pending = true;
            }
            Action::Paste => {}
            Action::ReloadConfig => self.reload()?,
            Action::Settings => self.open_settings()?,
            Action::Panel => self.open_menu(None)?,
            Action::Zoom(zoom) => self.zoom(zoom)?,
            Action::CyclePane(forward) => {
                let layout = &mut self.tabs.active_mut().layout;
                let panes = layout.panes();
                if panes.len() > 1
                    && let Some(index) = panes.iter().position(|&pane| pane == layout.focus())
                {
                    let offset = if forward { 1 } else { panes.len() - 1 };
                    layout.set_focus(panes[(index + offset) % panes.len()]);
                    self.activate();
                }
            }
            Action::NewTab => {
                let adds_tab_bar = self.tabs.len() == 1;
                let previous = self.tabs.active_index();
                let pane = self.tabs.open();
                if !self.open_pane(pane) {
                    self.tabs.select(previous);
                } else if adds_tab_bar {
                    self.layout_panes(previous)?;
                }
                self.activate_tab()?;
            }
            Action::Split(axis) => match self.tabs.split(axis, area, limits) {
                Some(pane) => {
                    self.open_pane(pane);
                    self.activate_tab()?;
                }
                None => self.show("pane too small to split".into()),
            },
            Action::ClosePane => {
                self.menu.confirm_close(self.tabs.focused());
                self.menu_opened()?;
            }
            Action::CloseConfirmed(pane) => return self.close_pane(pane),
            Action::NextTab => {
                self.tabs.next();
                self.activate_tab()?;
            }
            Action::PreviousTab => {
                self.tabs.previous();
                self.activate_tab()?;
            }
            Action::Focus(direction) => {
                if self
                    .tabs
                    .active_mut()
                    .layout
                    .focus_toward(direction, area, limits)
                {
                    self.activate();
                }
            }
            Action::Resize(direction) => {
                if self
                    .tabs
                    .active_mut()
                    .layout
                    .resize(direction, area, limits)
                {
                    self.layout_active_tab()?;
                }
            }
        }
        Ok(false)
    }
}
