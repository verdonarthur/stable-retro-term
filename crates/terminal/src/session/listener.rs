//! Collects terminal engine events until the session owner polls.

use std::collections::VecDeque;
use std::process::ExitStatus;
use std::sync::{Arc, Mutex, MutexGuard};

use alacritty_terminal::event::{Event, EventListener};

use super::{SessionId, SessionUpdate, TitleChange};

// Leave room for three 256-color palette sweeps and other startup queries.
const MAX_PENDING_REPLIES: usize = 1024;

#[derive(Default)]
pub(super) struct Pending {
    pub(super) update: SessionUpdate,
    pub(super) notified: bool,
    pub(super) exit_status: Option<ExitStatus>,
    pub(super) exited: bool,
    pub(super) replies: VecDeque<Event>,
    pub(super) overflow: bool,
}

struct Notifications {
    id: SessionId,
    wake: Box<dyn Fn(SessionId) + Send + Sync>,
    pending: Mutex<Pending>,
}

#[derive(Clone)]
pub(super) struct Listener {
    shared: Arc<Notifications>,
}

impl Listener {
    pub(super) fn new(id: SessionId, wake: impl Fn(SessionId) + Send + Sync + 'static) -> Self {
        Self {
            shared: Arc::new(Notifications {
                id,
                wake: Box::new(wake),
                pending: Mutex::default(),
            }),
        }
    }

    pub(super) fn pending(&self) -> MutexGuard<'_, Pending> {
        self.shared.pending.lock().expect("notification lock")
    }

    pub(super) fn update(&self, update: impl FnOnce(&mut Pending)) {
        let wake = {
            let mut pending = self.pending();
            update(&mut pending);
            !std::mem::replace(&mut pending.notified, true)
        };
        if wake {
            (self.shared.wake)(self.shared.id);
        }
    }
}

impl EventListener for Listener {
    fn send_event(&self, event: Event) {
        match event {
            Event::ChildExit(status) => {
                self.pending().exit_status = Some(status);
            }
            Event::Exit => self.update(|pending| pending.exited = true),
            Event::Wakeup | Event::CursorBlinkingChange | Event::MouseCursorDirty => {
                self.update(|pending| pending.update.view_changed = true);
            }
            Event::Title(title) => {
                self.update(|pending| pending.update.title = Some(TitleChange::Set(title)));
            }
            Event::ResetTitle => {
                self.update(|pending| pending.update.title = Some(TitleChange::Reset));
            }
            Event::Bell => self.update(|pending| pending.update.bell = true),
            Event::PtyWrite(_) | Event::ColorRequest(..) | Event::TextAreaSizeRequest(_) => {
                self.update(|pending| {
                    if pending.replies.len() == MAX_PENDING_REPLIES {
                        pending.overflow = true;
                        pending.replies.clear();
                    }
                    if !pending.overflow {
                        pending.replies.push_back(event);
                    }
                });
            }
            Event::ClipboardLoad(..) | Event::ClipboardStore(..) => {}
        }
    }
}
