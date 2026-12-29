//! PTY sessions on Linux and macOS with owned snapshots of the visible terminal grid.
//!
//! The session owner should call [`Session::poll`] after each wakeup, including for
//! hidden sessions. Polling forwards protocol replies and reports view changes.
//! Call [`Session::snapshot`] when a view needs drawing.

#![cfg(any(target_os = "linux", target_os = "macos"))]

mod engine;
mod graphics;
mod input;
mod pty;
mod session;
mod snapshot;

pub use graphics::Image;
pub use input::{Input, MouseAction, MouseButton, MouseEvent};
pub use session::{
    ForegroundProcess, KeyboardModes, MouseModes, ProcessProbe, Program, Session, SessionError,
    SessionId, SessionOptions, SessionUpdate, TitleChange,
};
pub use snapshot::{
    Cell, CellAttributes, CellWidth, Cursor, CursorShape, GridSize, ImageStrip, Palette, Position,
    Rgb, Snapshot, Underline,
};
