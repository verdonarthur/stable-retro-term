//! The foreground job and working directory of a session's shell.

#[cfg(target_os = "linux")]
use std::fs::File;
use std::path::PathBuf;
#[cfg(target_os = "linux")]
use std::sync::Arc;

use alacritty_terminal::tty::Pty;

/// The job that owns the terminal while the shell waits for it.
#[derive(Debug, PartialEq, Eq)]
pub struct ForegroundProcess {
    /// The name of the group leader. `None` when the leader exited first, as in `cat file | less`.
    pub name: Option<String>,
}

/// Owned access to a session's process metadata for background sampling.
#[derive(Clone)]
pub struct ProcessProbe {
    #[cfg(target_os = "linux")]
    master: Option<Arc<File>>,
    #[cfg(target_os = "linux")]
    shell_pid: u32,
}

impl ProcessProbe {
    #[cfg(target_os = "linux")]
    pub(super) fn new(pty: &Pty) -> Self {
        Self {
            master: pty.file().try_clone().ok().map(Arc::new),
            shell_pid: pty.child().id(),
        }
    }

    #[cfg(target_os = "macos")]
    pub(super) fn new(_pty: &Pty) -> Self {
        Self {}
    }

    /// Read the foreground job and the shell's working directory. This can block.
    /// On macOS, both are always `None`.
    pub fn sample(&self) -> (Option<ForegroundProcess>, Option<PathBuf>) {
        (self.foreground_process(), self.working_directory())
    }

    #[cfg(target_os = "linux")]
    pub(super) fn foreground_process(&self) -> Option<ForegroundProcess> {
        let group = rustix::termios::tcgetpgrp(self.master.as_ref()?).ok()?;
        let group = u32::try_from(group.as_raw_pid()).ok()?;
        (group != self.shell_pid).then(|| ForegroundProcess {
            name: process_name(group),
        })
    }

    #[cfg(target_os = "linux")]
    pub(super) fn working_directory(&self) -> Option<PathBuf> {
        std::fs::read_link(format!("/proc/{}/cwd", self.shell_pid)).ok()
    }

    #[cfg(target_os = "macos")]
    pub(super) fn foreground_process(&self) -> Option<ForegroundProcess> {
        None
    }

    #[cfg(target_os = "macos")]
    pub(super) fn working_directory(&self) -> Option<PathBuf> {
        None
    }
}

#[cfg(target_os = "linux")]
fn process_name(pid: u32) -> Option<String> {
    let name = std::fs::read_to_string(format!("/proc/{pid}/comm")).ok()?;
    Some(name.trim_end().to_owned()).filter(|name| !name.is_empty())
}
