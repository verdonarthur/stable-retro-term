//! The window application: entry points, shared state, and the event loop.

use std::collections::HashMap;
use std::error::Error;
use std::path::PathBuf;
use std::sync::{Arc, mpsc};
use std::time::Instant;
use std::{io, thread};

use retro_renderer::SurfaceRenderer;
use retro_renderer::scene::FrameScene;
use retro_terminal::{
    Cell, ForegroundProcess, GridSize, Input, MouseButton, Position, Program, Session, SessionId,
};
use winit::application::ApplicationHandler;
use winit::dpi::PhysicalPosition;
use winit::event::WindowEvent;
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop, EventLoopProxy};
use winit::keyboard::ModifiersState;
use winit::window::{Window, WindowId};

use crate::config::{Config, Overrides, Source};
use crate::config_io::{self, Completion, Request};
use crate::input::ModalKeys;
use crate::layout::PaneId;
use crate::pane_cleanup::PaneCleanup;
use crate::scheduler::{HiddenResizes, Scheduler, WindowGeometry};
use crate::tabs::Tabs;
use crate::{platform, scene};

mod draw;
mod events;
mod ime;
mod menu;
mod mouse;
mod panes;
mod process_check;
mod quick_settings;
mod reload;
mod resize;
mod startup;
mod tab_label;

use ime::InputMethod;
use menu::Menu;
use process_check::{ProcessCheck, ProcessSample};
use quick_settings::QuickSettings;

const TITLE: &str = "Stable Retro Term";
type AppResult<T> = Result<T, Box<dyn Error>>;

enum Event {
    Terminal(SessionId),
    PaneCleanup,
    ProcessSample(io::Result<Vec<ProcessSample>>),
    Paste(SessionId, Result<String, String>),
    Config(Box<Completion>),
}

pub fn run(development: bool) -> AppResult<()> {
    run_with_program(development, None)
}

pub fn run_with_program(development: bool, program: Option<Program>) -> AppResult<()> {
    run_with_mode(development, false, program)
}

pub fn run_with_mode(development: bool, plain: bool, program: Option<Program>) -> AppResult<()> {
    let overrides = Overrides {
        plain,
        program: program.map(|program| (program.executable, program.arguments)),
    };
    run_with_config(
        development,
        Source::Default(platform::config_path()),
        overrides,
    )
}

/// An invalid file starts the defaults and shows the error in the window.
/// An explicit file that cannot be read is an error.
pub fn run_with_config(development: bool, source: Source, overrides: Overrides) -> AppResult<()> {
    use winit::platform::wayland::EventLoopBuilderExtWayland;
    let events = EventLoop::<Event>::with_user_event()
        .with_wayland()
        .build()?;
    let proxy = events.create_proxy();
    let (config_requests, requests) = mpsc::channel();
    let worker = {
        let proxy = proxy.clone();
        let source = source.clone();
        let overrides = Overrides {
            program: None,
            ..overrides.clone()
        };
        thread::Builder::new()
            .name("terminal config".into())
            .spawn(move || {
                config_io::run(requests, source, overrides, |completion| {
                    proxy
                        .send_event(Event::Config(Box::new(completion)))
                        .is_ok()
                });
            })?
    };
    let mut app = App {
        proxy,
        state: None,
        error: None,
        development,
        source,
        overrides,
        config_requests,
        closing: false,
    };
    let run = events.run_app(&mut app);
    let saving = app
        .state
        .as_ref()
        .is_some_and(|state| state.settings.save_pending());
    let state = app.state.take();
    let error = app.error.take();
    drop(app);
    let close_error = state.and_then(State::close_all);
    // Finish an accepted save after the window loop has stopped, including on window close.
    let save_error = (saving && worker.join().is_err())
        .then(|| io::Error::other("config worker stopped during save"));
    error
        .or_else(|| save_error.map(Into::into))
        .or_else(|| run.err().map(Into::into))
        .or_else(|| close_error.map(Into::into))
        .map_or(Ok(()), Err)
}

struct App {
    proxy: EventLoopProxy<Event>,
    state: Option<State>,
    error: Option<Box<dyn Error>>,
    development: bool,
    source: Source,
    overrides: Overrides,
    config_requests: mpsc::Sender<Request>,
    closing: bool,
}

impl App {
    fn close(&mut self, events: &ActiveEventLoop, error: Option<Box<dyn Error>>) {
        self.error = self.error.take().or(error);
        self.closing = true;
        events.exit();
    }
}

struct Pane {
    session: Session,
    grid: GridSize,
    /// `None` while the pane is too small to hold a grid; it is not drawn then.
    origin: Option<[u32; 2]>,
    title: Option<String>,
    /// The foreground command, `None` while the shell waits.
    running: Option<ForegroundProcess>,
    working_directory: Option<PathBuf>,
    scroll_fraction: f64,
}

struct State {
    renderer: SurfaceRenderer,
    window: Arc<Window>,
    tabs: Tabs,
    panes: HashMap<PaneId, Pane>,
    sessions: HashMap<SessionId, PaneId>,
    cleanup: PaneCleanup,
    stopped_worker: Option<PaneId>,
    proxy: EventLoopProxy<Event>,
    scheduler: Scheduler,
    frame_scene: Option<Arc<FrameScene>>,
    focused_cells: Vec<Cell>,
    split_cells: Vec<Cell>,
    hidden_resizes: HiddenResizes,
    modifiers: ModifiersState,
    pointer: Option<PhysicalPosition<f64>>,
    selection_start: Option<(PaneId, Position)>,
    /// Buttons reported as pressed, in press order, with the pane that owns them.
    mouse_held: Vec<(PaneId, MouseButton)>,
    mouse_cell: Option<(PaneId, Position)>,
    ime: InputMethod,
    metrics: scene::FrameMetrics,
    geometry: WindowGeometry,
    occluded: bool,
    paste_pending: bool,
    gpu_recovered: bool,
    development: bool,
    config: Config,
    /// Points added to the configured font size. It is never saved.
    zoom: f32,
    source: Source,
    config_requests: mpsc::Sender<Request>,
    reloads_pending: u8,
    banner: String,
    /// Counts presented frames for the CRT shader.
    animation_frame: u32,
    settings: QuickSettings,
    menu: Menu,
    modal_keys: ModalKeys,
    /// Wheel motion over the tab bar, a menu, or Quick Settings that is less than one step.
    wheel_fraction: f64,
    process_check: ProcessCheck,
}

impl State {
    fn show(&mut self, message: String) {
        eprintln!("retro-term: {message}");
        self.banner = message;
        self.scheduler.invalidate();
    }
}

impl ApplicationHandler<Event> for App {
    fn resumed(&mut self, events: &ActiveEventLoop) {
        if self.closing {
            return;
        }
        let result = match &mut self.state {
            Some(state) => state.resize_current(),
            None => State::new(
                events,
                self.proxy.clone(),
                self.development,
                self.source.clone(),
                self.overrides.clone(),
                self.config_requests.clone(),
            )
            .map(|state| self.state = Some(state)),
        };
        if let Err(error) = result {
            self.close(events, Some(error));
        }
    }

    fn suspended(&mut self, events: &ActiveEventLoop) {
        if let Some(state) = &mut self.state {
            if let Err(error) = state.flush_resize() {
                self.close(events, Some(error));
                return;
            }
            state.scheduler.set_presentable(false);
        }
    }

    fn user_event(&mut self, events: &ActiveEventLoop, event: Event) {
        if self.closing {
            return;
        }
        let Some(state) = &mut self.state else { return };
        let result = match event {
            Event::Terminal(id) => match state.sessions.get(&id) {
                Some(&pane) => state.poll_pane(pane),
                None => return,
            },
            Event::PaneCleanup => state
                .cleanup
                .poll()
                .map_or(Ok(false), |error| Err(error.into())),
            Event::ProcessSample(samples) => state.processes_sampled(samples).map(|()| false),
            Event::Paste(session, text) => {
                state.paste_pending = false;
                match (text, state.sessions.get(&session)) {
                    (Ok(text), Some(&pane)) => state
                        .send_input_to(pane, Input::Paste(&text))
                        .map(|()| false),
                    // The pane that asked for the text is closed.
                    (Ok(_), None) => Ok(false),
                    (Err(error), _) => {
                        state.show(format!("cannot paste: {error}"));
                        Ok(false)
                    }
                }
            }
            Event::Config(completion) => state.config_completed(*completion).map(|()| false),
        };
        match result {
            Ok(true) => self.close(events, None),
            Ok(false) => {}
            Err(error) => self.close(events, Some(error)),
        }
    }

    fn window_event(&mut self, events: &ActiveEventLoop, id: WindowId, event: WindowEvent) {
        if self.closing {
            return;
        }
        let Some(state) = &mut self.state else { return };
        if state.window.id() != id {
            return;
        }
        if matches!(event, WindowEvent::CloseRequested | WindowEvent::Destroyed) {
            self.close(events, None);
            return;
        }
        match state.window_event(events, event) {
            Ok(false) => {}
            Ok(true) => self.close(events, None),
            Err(error) => self.close(events, Some(error)),
        }
    }

    fn about_to_wait(&mut self, events: &ActiveEventLoop) {
        if self.closing {
            return;
        }
        let Some(state) = &mut self.state else { return };
        if let Some(geometry) = state.scheduler.take_resize_before_wait()
            && let Err(error) = state.apply_resize(geometry)
        {
            self.close(events, Some(error));
            return;
        }
        let now = Instant::now();
        let settings_wake = state
            .settings
            .deadline()
            .filter(|_| state.scheduler.can_request_frame());
        if settings_wake.is_some_and(|deadline| deadline <= now) {
            state.scheduler.invalidate();
        }
        if let Err(error) = state.check_processes(now) {
            self.close(events, Some(error));
            return;
        }
        if state.scheduler.request_frame(now) {
            state.window.request_redraw();
        }
        // A queued preview supersedes any hidden work that has yet to run.
        let hidden_deadline = if settings_wake.is_none() {
            if let Err(error) = state.resize_hidden_tab(Instant::now()) {
                self.close(events, Some(error));
                return;
            }
            state.hidden_resizes.deadline()
        } else {
            None
        };
        events.set_control_flow(
            state
                .scheduler
                .deadline()
                .into_iter()
                .chain(settings_wake.filter(|deadline| *deadline > now))
                .chain(hidden_deadline)
                .chain(state.process_check.deadline())
                .min()
                .map_or(ControlFlow::Wait, ControlFlow::WaitUntil),
        );
    }
}
