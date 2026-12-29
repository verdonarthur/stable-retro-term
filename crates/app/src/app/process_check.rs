//! Samples which commands run in the panes, off the window thread.

use std::collections::HashMap;
use std::panic::catch_unwind;
use std::path::PathBuf;
use std::time::{Duration, Instant};
use std::{io, thread};

use retro_terminal::{ForegroundProcess, SessionId};

use super::{AppResult, Event, Pane, State};
use crate::layout::PaneId;

/// How long after terminal output the tabs check which commands run.
const PROCESS_CHECK_DELAY: Duration = Duration::from_millis(500);

pub(super) struct ProcessSample {
    id: SessionId,
    running: Option<ForegroundProcess>,
    directory: Option<PathBuf>,
}

impl ProcessSample {
    fn apply(
        self,
        sessions: &HashMap<SessionId, PaneId>,
        panes: &mut HashMap<PaneId, Pane>,
    ) -> bool {
        let Some(pane) = sessions.get(&self.id).and_then(|id| panes.get_mut(id)) else {
            return false;
        };
        let changed = self.running != pane.running || self.directory != pane.working_directory;
        pane.running = self.running;
        pane.working_directory = self.directory;
        changed
    }
}

/// Plans the foreground job checks. A check runs `PROCESS_CHECK_DELAY` after terminal output.
#[derive(Default)]
pub(super) struct ProcessCheck {
    due: Option<Instant>,
    in_flight: bool,
    /// Output came while a check waited. The echo of a command line can come before the shell
    /// starts the command, so one more check follows.
    again: bool,
}

impl ProcessCheck {
    pub(super) fn output(&mut self, now: Instant) {
        match self.due {
            Some(_) => self.again = true,
            None => self.due = Some(now + PROCESS_CHECK_DELAY),
        }
    }

    /// True when a check is due.
    pub(super) fn start(&mut self, now: Instant) -> bool {
        if self.deadline().is_none_or(|due| due > now) {
            return false;
        }
        self.due = std::mem::take(&mut self.again).then_some(now + PROCESS_CHECK_DELAY);
        self.in_flight = true;
        true
    }

    pub(super) fn deadline(&self) -> Option<Instant> {
        self.due.filter(|_| !self.in_flight)
    }
}

impl State {
    /// Starts a sample for every pane once the check is due.
    pub(super) fn check_processes(&mut self, now: Instant) -> AppResult<()> {
        if !self.process_check.start(now) {
            return Ok(());
        }
        let probes: Vec<_> = self
            .panes
            .values()
            .map(|pane| (pane.session.id(), pane.session.process_probe()))
            .collect();
        let proxy = self.proxy.clone();
        thread::Builder::new()
            .name("terminal process check".into())
            .spawn(move || {
                let samples = catch_unwind(move || {
                    probes
                        .into_iter()
                        .map(|(id, probe)| {
                            let (running, directory) =
                                probe.map_or((None, None), |probe| probe.sample());
                            ProcessSample {
                                id,
                                running,
                                directory,
                            }
                        })
                        .collect()
                })
                .map_err(|_| io::Error::other("terminal process check panicked"));
                let _ = proxy.send_event(Event::ProcessSample(samples));
            })?;
        Ok(())
    }

    pub(super) fn processes_sampled(
        &mut self,
        samples: io::Result<Vec<ProcessSample>>,
    ) -> AppResult<()> {
        self.process_check.in_flight = false;
        let mut changed = false;
        for sample in samples? {
            changed |= sample.apply(&self.sessions, &mut self.panes);
        }
        if changed && self.tab_bar().is_some() {
            self.scheduler.invalidate();
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use retro_terminal::{GridSize, Program, Session, SessionOptions};

    use super::*;

    #[test]
    fn output_while_a_process_check_waits_asks_for_one_more_check() {
        let now = Instant::now();
        let after = |delays: u32| now + PROCESS_CHECK_DELAY * delays;
        let mut check = ProcessCheck::default();
        assert!(!check.start(now));
        check.output(now);
        assert!(!check.start(now));
        assert!(check.start(after(1)));
        assert_eq!(check.due, None);
        check.in_flight = false;

        check.output(after(2));
        // The echo of a command line, before the shell starts the command.
        check.output(after(2));
        assert!(check.start(after(3)));
        assert_eq!(check.due, Some(after(4)));
        assert_eq!(check.deadline(), None);
        assert!(!check.start(after(4)));
        check.in_flight = false;
        assert!(check.start(after(4)));
        assert_eq!(check.due, None);
    }

    #[test]
    fn process_sample_for_removed_session_is_ignored() {
        let grid = GridSize {
            rows: 24,
            columns: 80,
            cell_width: 8,
            cell_height: 16,
        };
        let session = Session::spawn(
            SessionOptions {
                size: grid,
                program: Some(Program {
                    executable: "/bin/true".into(),
                    arguments: Vec::new(),
                }),
                working_directory: None,
                scrollback_lines: 0,
                palette: Default::default(),
            },
            |_| {},
        )
        .unwrap();
        let pane_id = PaneId(1);
        let id = session.id();
        let mut sessions = HashMap::from([(id, pane_id)]);
        let mut panes = HashMap::from([(
            pane_id,
            Pane {
                session,
                grid,
                origin: None,
                title: None,
                running: None,
                working_directory: None,
                scroll_fraction: 0.0,
            },
        )]);
        let sample = |directory: &str| ProcessSample {
            id,
            running: None,
            directory: Some(PathBuf::from(directory)),
        };
        assert!(sample("/").apply(&sessions, &mut panes));
        assert!(!sample("/").apply(&sessions, &mut panes));
        sessions.remove(&id);
        assert!(!sample("/tmp").apply(&sessions, &mut panes));
        assert_eq!(
            panes[&pane_id].working_directory.as_deref(),
            Some(Path::new("/"))
        );
    }
}
