//! The life of panes and tabs: open, focus, poll, and close.

use std::collections::hash_map::Entry;
use std::io;
use std::path::PathBuf;
use std::sync::mpsc;
use std::time::Instant;

use retro_terminal::{GridSize, Program, Session, SessionError, SessionOptions, TitleChange};
use winit::event_loop::EventLoopProxy;

use super::{AppResult, Event, Pane, State, TITLE};
use crate::config::Config;
use crate::layout::PaneId;
use crate::scene;

impl State {
    pub(super) fn insert(&mut self, id: PaneId, session: Session, grid: GridSize) {
        self.sessions.insert(session.id(), id);
        self.panes.insert(
            id,
            Pane {
                session,
                grid,
                origin: None,
                title: None,
                running: None,
                working_directory: None,
                scroll_fraction: 0.0,
            },
        );
    }

    /// Starts the shell of a new pane in the active tab. Removes the pane on failure.
    pub(super) fn open_pane(&mut self, id: PaneId) -> bool {
        let (cell_width, line_height) = self.metrics.pane_cell;
        let grid = self
            .tabs
            .active()
            .layout
            .rects(self.area(), self.limits())
            .into_iter()
            .find(|(pane, _)| *pane == id)
            .and_then(|(_, rect)| {
                scene::grid_size([rect.width, rect.height], cell_width, line_height)
            });
        let session = match grid {
            Some(grid) => spawn(&self.proxy, &self.config, grid, program(&self.config))
                .map(|session| (session, grid))
                .map_err(|error| error.to_string()),
            None => Err("the window is too small".into()),
        };
        match session {
            Ok((session, grid)) => {
                self.insert(id, session, grid);
                true
            }
            Err(message) => {
                self.tabs.close(id);
                self.show(format!("cannot open a pane: {message}"));
                false
            }
        }
    }

    /// Closes the pane's shell and collapses its layout. Returns true when no tab is left.
    pub(super) fn close_pane(&mut self, id: PaneId) -> AppResult<bool> {
        self.flush_resize()?;
        if self.menu.pane_closed(id) {
            self.menu_closed()?;
        }
        let index = self.tabs.tab_of(id);
        let visible = index == Some(self.tabs.active_index());
        let previous_count = self.tabs.len();
        let tab = index.map(|index| self.tabs.get(index).id);
        if let Entry::Occupied(entry) = self.panes.entry(id) {
            let proxy = self.proxy.clone();
            let handoff = self.cleanup.start(move || {
                let _ = proxy.send_event(Event::PaneCleanup);
            })?;
            let mut pane = entry.remove();
            let session_id = pane.session.id();
            if let Err(mpsc::SendError(session)) = handoff.send(pane.session) {
                pane.session = session;
                self.panes.insert(id, pane);
                return Err(io::Error::other("pane cleanup worker stopped").into());
            }
            self.sessions.remove(&session_id);
        }
        if self.tabs.close(id) {
            return Ok(true);
        }
        let removed_tab = self.tabs.len() != previous_count;
        if removed_tab {
            if let Some(tab) = tab {
                self.hidden_resizes.remove(tab);
            }
            self.scheduler.invalidate();
        }
        if visible {
            self.activate_tab()?;
        } else if removed_tab && self.tabs.len() == 1 {
            self.layout_active_tab()?;
        } else if !removed_tab
            && let Some((index, tab)) = index.zip(tab)
            && !self.hidden_resizes.contains(tab)
        {
            self.layout_panes(index)?;
        }
        Ok(false)
    }

    pub(super) fn close_all(self) -> Option<SessionError> {
        let Self {
            renderer,
            window,
            mut panes,
            cleanup,
            stopped_worker,
            ..
        } = self;
        drop(renderer);
        drop(window);

        let stopped = stopped_worker.and_then(|id| panes.remove(&id));
        let mut error = stopped.map(|mut pane| {
            pane.session
                .close()
                .err()
                .unwrap_or(SessionError::WorkerStopped)
        });
        for (_, mut pane) in panes {
            if let Err(close_error) = pane.session.close() {
                error.get_or_insert(close_error);
            }
        }
        let cleanup_error = cleanup.finish();
        error.or(cleanup_error)
    }

    pub(super) fn activate_tab(&mut self) -> AppResult<()> {
        self.hidden_resizes.remove(self.tabs.active().id);
        self.layout_active_tab()?;
        self.activate();
        Ok(())
    }

    /// Resets per-view input state after the focused pane or active tab changed.
    pub(super) fn activate(&mut self) {
        self.selection_start = None;
        self.ime.clear_preedit();
        self.ime.reset_cursor();
        let title = self
            .panes
            .get(&self.tabs.focused())
            .and_then(|pane| pane.title.as_deref())
            .unwrap_or(TITLE);
        self.window.set_title(title);
        self.scheduler.invalidate();
    }

    pub(super) fn focused(&mut self) -> Option<&mut Pane> {
        self.panes.get_mut(&self.tabs.focused())
    }

    /// Polls every session, hidden ones too. Returns true when the last pane closed.
    pub(super) fn poll_pane(&mut self, id: PaneId) -> AppResult<bool> {
        let focused = self.tabs.focused() == id;
        let visible = self.tabs.is_visible(id);
        let uncovered = !self.settings_cover();
        let Some(pane) = self.panes.get_mut(&id) else {
            return Ok(false);
        };
        let Some(update) = pane.session.poll_unjoined()? else {
            self.stopped_worker = Some(id);
            return Ok(true);
        };
        if let Some(title) = update.title {
            pane.title = match title {
                TitleChange::Set(title) => Some(title),
                TitleChange::Reset => None,
            };
            if focused {
                self.window
                    .set_title(pane.title.as_deref().unwrap_or(TITLE));
            }
            if uncovered && self.tab_bar().is_some() {
                self.scheduler.invalidate();
            }
        }
        if update.view_changed && visible && uncovered {
            self.scheduler.invalidate();
        }
        if update.view_changed {
            self.process_check.output(Instant::now());
        }
        if update.exit_status.is_some() {
            return self.close_pane(id);
        }
        Ok(false)
    }
}

pub(super) fn spawn(
    proxy: &EventLoopProxy<Event>,
    config: &Config,
    grid: GridSize,
    program: Option<Program>,
) -> AppResult<Session> {
    let wake = proxy.clone();
    Ok(Session::spawn(
        SessionOptions {
            size: grid,
            program,
            working_directory: Some(&config.shell.working_directory)
                .filter(|directory| !directory.is_empty())
                .map(PathBuf::from),
            scrollback_lines: config.terminal.scrollback_lines,
            palette: config.colors.palette(),
        },
        move |id| {
            let _ = wake.send_event(Event::Terminal(id));
        },
    )?)
}

pub(super) fn program(config: &Config) -> Option<Program> {
    Some(&config.shell)
        .filter(|shell| !shell.program.is_empty())
        .map(|shell| Program {
            executable: shell.program.clone(),
            arguments: shell.args.clone(),
        })
}
