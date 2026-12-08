use std::io;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::mpsc;
use std::thread::{self, JoinHandle};

use retro_terminal::{Session, SessionError};

pub(crate) struct PaneCleanup {
    workers: Vec<JoinHandle<()>>,
    report: mpsc::Sender<SessionError>,
    errors: mpsc::Receiver<SessionError>,
}

impl PaneCleanup {
    pub(crate) fn new() -> Self {
        let (report, errors) = mpsc::channel();
        Self {
            workers: Vec::new(),
            report,
            errors,
        }
    }

    /// Start the job before taking ownership of a session.
    pub(crate) fn start(
        &mut self,
        wake: impl FnOnce() + Send + 'static,
    ) -> io::Result<mpsc::Sender<Session>> {
        let (send, receive) = mpsc::channel::<Session>();
        let report = self.report.clone();
        let worker = thread::Builder::new()
            .name("terminal cleanup".into())
            .spawn(move || {
                let result = catch_unwind(AssertUnwindSafe(|| {
                    if let Ok(mut session) = receive.recv() {
                        session.close()?;
                    }
                    Ok(())
                }));
                if let Err(error) = result.unwrap_or(Err(SessionError::WorkerPanicked)) {
                    let _ = report.send(error);
                }
                wake();
            })?;
        self.workers.push(worker);
        Ok(send)
    }

    pub(crate) fn poll(&mut self) -> Option<SessionError> {
        let mut error = self.errors.try_recv().ok();
        for worker in self.workers.extract_if(.., |worker| worker.is_finished()) {
            if worker.join().is_err() {
                error.get_or_insert(SessionError::WorkerPanicked);
            }
        }
        error
    }

    pub(crate) fn finish(self) -> Option<SessionError> {
        let mut panicked = false;
        for worker in self.workers {
            panicked |= worker.join().is_err();
        }
        self.errors
            .try_recv()
            .ok()
            .or_else(|| panicked.then_some(SessionError::WorkerPanicked))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use retro_terminal::{GridSize, Program, SessionOptions};

    #[test]
    fn finish_joins_cleanup_after_session_handoff() {
        let session = Session::spawn(
            SessionOptions {
                size: GridSize {
                    rows: 24,
                    columns: 80,
                    cell_width: 8,
                    cell_height: 16,
                },
                program: Some(Program {
                    executable: "/bin/cat".into(),
                    arguments: Vec::new(),
                }),
                working_directory: None,
                scrollback_lines: 0,
                palette: Default::default(),
            },
            |_| {},
        )
        .unwrap();
        let mut cleanup = PaneCleanup::new();
        let (wake, woke) = mpsc::channel();
        let handoff = cleanup.start(move || wake.send(()).unwrap()).unwrap();
        handoff.send(session).unwrap();
        assert!(cleanup.finish().is_none());
        assert_eq!(woke.try_recv(), Ok(()));
    }

    #[test]
    fn finish_reports_errors_when_the_event_loop_has_stopped() {
        let cleanup = PaneCleanup::new();
        cleanup.report.send(SessionError::WorkerPanicked).unwrap();
        assert!(matches!(
            cleanup.finish(),
            Some(SessionError::WorkerPanicked)
        ));
    }
}
