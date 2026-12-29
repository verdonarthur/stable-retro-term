use std::collections::{HashMap, hash_map::Entry};
use std::error::Error;
use std::io;
use std::mem;
use std::panic::catch_unwind;
use std::path::{Path, PathBuf};
use std::sync::{Arc, mpsc};
use std::thread;
use std::time::{Duration, Instant};

use retro_renderer::scene::FrameScene;
use retro_renderer::{FontError, Frame, SurfaceRenderer};
use retro_terminal::{
    Cell, CursorShape, ForegroundProcess, GridSize, Input, MouseAction, MouseButton, MouseEvent,
    Position, Program, Session, SessionError, SessionId, SessionOptions, Snapshot, TitleChange,
};
use winit::application::ApplicationHandler;
use winit::dpi::{LogicalSize, PhysicalPosition};
use winit::event::{ElementState, MouseButton as WinitMouseButton, MouseScrollDelta, WindowEvent};
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop, EventLoopProxy};
use winit::keyboard::ModifiersState;
use winit::platform::wayland::WindowAttributesExtWayland;
use winit::window::{Window, WindowId};

use crate::config::{self, Changes, Config, ConfigError, Font, Overrides, Source};
use crate::config_io::{self, Completion, Request};
use crate::input::{self, Action, ModalKeys, Zoom};
use crate::layout::{Limits, PaneId, Rect};
use crate::pane_cleanup::PaneCleanup;
use crate::platform;
use crate::scene;
use crate::scheduler::{HiddenResizes, Redraw, Scheduler, WindowGeometry};
use crate::settings::Key as SettingsKey;
use crate::tabs::Tabs;
use crate::ui;

mod ime;
mod menu;
mod quick_settings;

use ime::{ImeCursor, InputMethod};
use menu::Menu;
use quick_settings::QuickSettings;

const TITLE: &str = "Stable Retro Term";
const APP_ID: &str = "retro-term";
const INITIAL_SIZE: LogicalSize<u32> = LogicalSize::new(800, 500);
const MIN_PANE_CELLS: [u32; 2] = [10, 3];
/// Two halves at scale 1: one can mark the focused pane.
const DIVIDER_WIDTH: f64 = 4.0;
/// Points.
const ZOOM_STEP: f32 = 1.0;
/// How long after terminal output the tabs check which commands run.
const PROCESS_CHECK_DELAY: Duration = Duration::from_millis(500);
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
    fn new(
        events: &ActiveEventLoop,
        proxy: EventLoopProxy<Event>,
        development: bool,
        source: Source,
        mut overrides: Overrides,
        config_requests: mpsc::Sender<Request>,
    ) -> AppResult<Self> {
        // Only the first pane runs the program after `--`; new panes use the configured shell.
        let first_program = overrides
            .program
            .take()
            .map(|(executable, arguments)| Program {
                executable,
                arguments,
            });
        let (mut config, mut startup_error) = match config::load(&source, &overrides) {
            Ok(config) => (config, None),
            Err(error @ ConfigError::Io(_)) if matches!(source, Source::Explicit(_)) => {
                return Err(config_message(&source, &error).into());
            }
            Err(error) => (fallback(&overrides)?, Some(error)),
        };
        let window = Arc::new(
            events.create_window(
                Window::default_attributes()
                    .with_title(TITLE)
                    .with_name(APP_ID, "")
                    .with_inner_size(INITIAL_SIZE)
                    .with_min_inner_size(LogicalSize::new(80, 48)),
            )?,
        );
        window.set_ime_allowed(true);
        let mut renderer = match create_renderer(events, &window, development, &config) {
            Err(error) if error.is::<FontError>() => {
                startup_error = Some(font_error(&config));
                config = fallback(&overrides)?;
                create_renderer(events, &window, development, &config)?
            }
            result => result?,
        };
        let metrics = frame_metrics(window.scale_factor(), &config.font, &mut renderer);
        let (cell_width, line_height) = metrics.pane_cell;
        let fallback = INITIAL_SIZE.to_physical::<u32>(window.scale_factor());
        let grid = scene::grid_size(window.inner_size().into(), cell_width, line_height)
            .or_else(|| scene::grid_size(fallback.into(), cell_width, line_height))
            .ok_or_else(|| io::Error::other("cannot calculate the initial terminal grid"))?;
        let first_program = first_program.or_else(|| program(&config));
        let session = spawn(&proxy, &config, grid, first_program)?;
        let (tabs, pane) = Tabs::new();
        let geometry = WindowGeometry {
            size: window.inner_size(),
            scale: window.scale_factor(),
        };
        let mut state = Self {
            renderer,
            window,
            tabs,
            panes: HashMap::new(),
            sessions: HashMap::new(),
            cleanup: PaneCleanup::new(),
            stopped_worker: None,
            proxy,
            scheduler: Scheduler::default(),
            frame_scene: None,
            focused_cells: Vec::new(),
            split_cells: Vec::new(),
            hidden_resizes: HiddenResizes::default(),
            modifiers: ModifiersState::empty(),
            pointer: None,
            selection_start: None,
            mouse_held: Vec::new(),
            mouse_cell: None,
            ime: InputMethod::default(),
            metrics,
            geometry,
            occluded: false,
            paste_pending: false,
            gpu_recovered: false,
            development,
            config,
            zoom: 0.0,
            source,
            config_requests,
            reloads_pending: 0,
            banner: String::new(),
            animation_frame: 0,
            settings: QuickSettings::default(),
            menu: Menu::default(),
            modal_keys: ModalKeys::default(),
            wheel_fraction: 0.0,
            process_check: ProcessCheck::default(),
        };
        state.insert(pane, session, grid);
        if let Some(error) = startup_error {
            state.show(config_message(&state.source, &error));
        }
        state.apply_resize(geometry)?;
        Ok(state)
    }

    fn resize_current(&mut self) -> AppResult<()> {
        let geometry = self
            .scheduler
            .take_resize()
            .unwrap_or_else(|| WindowGeometry {
                size: self.window.inner_size(),
                scale: self.window.scale_factor(),
            });
        self.apply_resize(geometry)
    }

    fn flush_resize(&mut self) -> AppResult<()> {
        if let Some(geometry) = self.scheduler.take_resize() {
            self.apply_resize(geometry)?;
        }
        Ok(())
    }

    fn apply_resize(&mut self, geometry: WindowGeometry) -> AppResult<()> {
        let geometry_changed = geometry != self.geometry;
        self.geometry = geometry;
        let (_, layout_changed) = self.resize_surface()?;
        if geometry_changed {
            self.layout_active_tab()?;
            self.queue_hidden_tabs();
        } else if layout_changed {
            self.layout_active_tab()?;
        }
        Ok(())
    }

    /// Lays out the hidden tabs later; activation lays out a queued tab before its first frame.
    fn queue_hidden_tabs(&mut self) {
        let active = self.tabs.active().id;
        self.hidden_resizes.replace(
            self.tabs
                .iter()
                .map(|tab| tab.id)
                .filter(|&tab| tab != active),
            Instant::now(),
        );
    }

    /// The tab bar moved or changed size: lay out the active tab now and the others later.
    fn layout_all_tabs(&mut self) -> AppResult<()> {
        self.selection_start = None;
        self.ime.reset_cursor();
        self.layout_active_tab()?;
        self.queue_hidden_tabs();
        self.scheduler.invalidate();
        Ok(())
    }

    fn resize_for_font(&mut self) -> AppResult<()> {
        self.selection_start = None;
        let (has_grid, layout_changed) = self.resize_surface()?;
        if layout_changed {
            self.ime.reset_cursor();
            self.layout_active_tab()?;
            let active = self.tabs.active().id;
            self.hidden_resizes.replace(
                self.tabs
                    .iter()
                    .map(|tab| tab.id)
                    .filter(|&tab| has_grid && tab != active),
                Instant::now(),
            );
        }
        Ok(())
    }

    fn resize_surface(&mut self) -> AppResult<(bool, bool)> {
        let metrics = self.zoomed_metrics(self.zoom);
        let (cell_width, line_height) = metrics.pane_cell;
        let size = self.geometry.size;
        let grid = scene::grid_size(size.into(), cell_width, line_height);
        let covered = self.settings_cover() || self.menu.is_open();
        let drawable = grid.is_some() || (covered && size.width > 0 && size.height > 0);
        self.scheduler.set_presentable(drawable && !self.occluded);
        let viewport = if drawable { size.into() } else { [0, 0] };
        let old_bar = self.tab_bar();
        let mut layout_changed =
            self.renderer.size() != viewport || self.metrics.pane_cell != metrics.pane_cell;
        self.renderer.resize(viewport)?;
        self.metrics = metrics;
        layout_changed |= self.tab_bar() != old_bar;
        Ok((grid.is_some(), layout_changed))
    }

    fn zoomed_metrics(&mut self, zoom: f32) -> scene::FrameMetrics {
        let font = self.config.font.zoomed(zoom);
        frame_metrics(self.geometry.scale, &font, &mut self.renderer)
    }

    fn zoom(&mut self, zoom: Zoom) -> AppResult<()> {
        let font = self.config.font.clone();
        let mut step = |points| {
            font.zoom_target(self.zoom, points, |zoom| {
                self.zoomed_metrics(zoom).native_scale()
            })
        };
        let target = match zoom {
            Zoom::In => step(ZOOM_STEP),
            Zoom::Out => step(-ZOOM_STEP),
            Zoom::Reset => 0.0,
        };
        if target != self.zoom {
            self.zoom = target;
            self.resize_for_font()?;
            self.ime.reset_cursor();
            self.scheduler.invalidate();
        }
        Ok(())
    }

    fn window_rect(&self) -> retro_renderer::scene::Rect {
        let [width, height] = self.renderer.size();
        retro_renderer::scene::Rect {
            x: 0,
            y: 0,
            width,
            height,
        }
    }

    fn layout_active_tab(&mut self) -> AppResult<()> {
        self.layout_panes(self.tabs.active_index())
    }

    fn resize_hidden_tab(&mut self, now: Instant) -> AppResult<()> {
        if self
            .hidden_resizes
            .deadline()
            .is_some_and(|deadline| deadline <= now)
        {
            self.flush_resize()?;
        }
        if let Some(tab) = self.hidden_resizes.take_due(now)
            && let Some(index) = self.tabs.index_of(tab)
        {
            self.layout_panes(index)?;
        }
        Ok(())
    }

    /// Gives each pane in one tab the grid of its current layout rect.
    fn layout_panes(&mut self, index: usize) -> AppResult<()> {
        let (area, limits) = (self.area(), self.limits());
        let (cell_width, line_height) = self.metrics.pane_cell;
        let mut changed = false;
        let tab = self.tabs.get(index);
        for (id, rect) in tab.layout.rects(area, limits) {
            let Some(pane) = self.panes.get_mut(&id) else {
                continue;
            };
            let grid = scene::grid_size([rect.width, rect.height], cell_width, line_height);
            let mut origin = grid.map(|_| [rect.x, rect.y]);
            if let Some(grid) = grid.filter(|grid| *grid != pane.grid) {
                match pane.session.resize(grid) {
                    Ok(()) => {
                        changed = true;
                        pane.grid = grid;
                        if self.selection_start.is_some_and(|(pane, _)| pane == id) {
                            self.selection_start = None;
                        }
                    }
                    Err(SessionError::Closed) => {
                        origin = None;
                    }
                    Err(error) => return Err(error.into()),
                }
            }
            changed |= origin != pane.origin;
            pane.origin = origin;
        }
        if changed && index == self.tabs.active_index() {
            self.scheduler.invalidate();
        }
        Ok(())
    }

    /// The window without the tab bar.
    fn area(&self) -> Rect {
        let area = self.tab_bar().map_or(self.window_rect(), |(_, area)| area);
        Rect {
            x: area.x,
            y: area.y,
            width: area.width,
            height: area.height,
        }
    }

    /// The tab bar and the rest of the window, or `None` while the bar is hidden.
    fn tab_bar(&self) -> Option<(retro_renderer::scene::Rect, retro_renderer::scene::Rect)> {
        let tabs = &self.config.tabs;
        if !tabs.always_show && self.tabs.len() < 2 {
            return None;
        }
        let [cell_width, cell_height] = self.ui_cell();
        let thickness = if tabs.position.is_vertical() {
            u32::from(tabs.width) * cell_width
        } else {
            u32::from(tabs.height) * cell_height
        };
        Some(ui::split_tab_bar(
            self.window_rect(),
            tabs.position,
            thickness,
        ))
    }

    fn ui_cell(&self) -> [u32; 2] {
        [
            u32::from(self.metrics.window_cell.0),
            u32::from(self.metrics.window_cell.1),
        ]
    }

    fn limits(&self) -> Limits {
        Limits {
            cell: [
                u32::from(self.metrics.pane_cell.0),
                u32::from(self.metrics.pane_cell.1),
            ],
            divider: (DIVIDER_WIDTH * self.geometry.scale).round().max(2.0) as u32,
            min_cells: MIN_PANE_CELLS,
        }
    }

    fn insert(&mut self, id: PaneId, session: Session, grid: GridSize) {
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
    fn open_pane(&mut self, id: PaneId) -> bool {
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
    fn close_pane(&mut self, id: PaneId) -> AppResult<bool> {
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

    fn close_all(self) -> Option<SessionError> {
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

    fn activate_tab(&mut self) -> AppResult<()> {
        self.hidden_resizes.remove(self.tabs.active().id);
        self.layout_active_tab()?;
        self.activate();
        Ok(())
    }

    /// Resets per-view input state after the focused pane or active tab changed.
    fn activate(&mut self) {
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

    /// Starts a sample for every pane once the check is due.
    fn check_processes(&mut self, now: Instant) -> AppResult<()> {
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

    fn processes_sampled(&mut self, samples: io::Result<Vec<ProcessSample>>) -> AppResult<()> {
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

    fn focused(&mut self) -> Option<&mut Pane> {
        self.panes.get_mut(&self.tabs.focused())
    }

    fn show(&mut self, message: String) {
        eprintln!("retro-term: {message}");
        self.banner = message;
        self.scheduler.invalidate();
    }

    fn apply_settings_config(&mut self, candidate: Config) -> AppResult<Option<ConfigError>> {
        self.flush_resize()?;
        let mode = self.renderer.mode();
        let next_mode = candidate.render_mode();
        let family = font_family(&candidate);
        let family_changed = font_family(&self.config) != family;
        if (mode != next_mode || family_changed)
            && self.renderer.reconfigure(next_mode, family).is_err()
        {
            return Ok(Some(font_error(&candidate)));
        }
        let font_changed = self.config.font != candidate.font;
        let colors_changed = self.config.colors != candidate.colors;
        let tabs_changed = self.config.tabs != candidate.tabs;
        self.config = candidate;
        if colors_changed {
            let palette = self.config.colors.palette();
            for pane in self.panes.values_mut() {
                pane.session.set_palette(palette);
            }
        }
        if mode != next_mode && !mode.has_same_geometry(next_mode) {
            self.ime.reset_cursor();
        }
        if font_changed {
            self.resize_for_font()?;
        } else if tabs_changed {
            self.layout_all_tabs()?;
        }
        Ok(None)
    }

    fn reload(&mut self) -> AppResult<()> {
        // Keep one follow-up read when the shortcut repeats during a reload.
        if self.reloads_pending < 2 {
            self.config_requests.send(Request::Reload)?;
            self.reloads_pending += 1;
        }
        Ok(())
    }

    /// Applies a valid file. An invalid file keeps the running state and shows the error.
    fn finish_reload(&mut self, candidate: Result<Config, ConfigError>) -> AppResult<()> {
        let candidate = match candidate {
            Ok(candidate) => candidate,
            Err(error) => {
                self.show(config_message(&self.source, &error));
                return Ok(());
            }
        };
        let changes = Changes::between(&self.config, &candidate);
        if let Some(error) = self.apply_settings_config(candidate)? {
            self.show(config_message(&self.source, &error));
            return Ok(());
        }
        self.banner.clear();
        self.scheduler.invalidate();
        if changes.new_sessions {
            self.show(
                "configuration reloaded; shell and scrollback settings apply to new panes and tabs"
                    .into(),
            );
        }
        Ok(())
    }

    fn send_input(&mut self, input: Input<'_>) -> AppResult<()> {
        self.send_input_to(self.tabs.focused(), input)
    }

    fn send_input_to(&mut self, id: PaneId, input: Input<'_>) -> AppResult<()> {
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
    fn action(&mut self, action: Action) -> AppResult<bool> {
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

    /// The pointer in window pixels before the CRT warp.
    fn pointer_source(&self) -> Option<[f64; 2]> {
        let point = self.pointer?;
        Some(
            self.renderer
                .mode()
                .source_point([point.x, point.y], self.renderer.size()),
        )
    }

    fn pane_under_pointer(&self) -> Option<PaneId> {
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

    fn open_menu(&mut self, anchor: Option<[f64; 2]>) -> AppResult<()> {
        self.menu.open(anchor);
        self.menu_opened()
    }

    fn menu_opened(&mut self) -> AppResult<()> {
        self.release_mouse()?;
        self.selection_start = None;
        self.wheel_fraction = 0.0;
        self.scheduler.invalidate();
        // An unfinished composition would keep the menu keys.
        self.ime.clear_preedit();
        self.window.set_ime_allowed(false);
        // A menu also draws in a window that is too small for a terminal.
        self.resize_current()
    }

    fn menu_closed(&mut self) -> AppResult<()> {
        self.ime.reset_cursor();
        self.window.set_ime_allowed(true);
        self.scheduler.invalidate();
        self.resize_current()
    }

    /// Runs what a menu row or key asked for.
    fn menu_action(&mut self, action: Option<Action>) -> AppResult<bool> {
        self.scheduler.invalidate();
        if !self.menu.is_open() {
            self.menu_closed()?;
        }
        action.map_or(Ok(false), |action| self.action(action))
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

    fn press(&mut self) -> AppResult<()> {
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

    fn drag(&mut self) -> AppResult<()> {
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
    fn report_button(&mut self, state: ElementState, button: WinitMouseButton) -> AppResult<bool> {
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
    fn release_mouse(&mut self) -> AppResult<()> {
        for (id, button) in mem::take(&mut self.mouse_held) {
            self.report_mouse(id, MouseAction::Release(button))?;
        }
        Ok(())
    }

    /// Send pointer motion to the program. Returns true when the program owns the pointer.
    fn report_motion(&mut self) -> AppResult<bool> {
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

    fn scroll(&mut self, delta: MouseScrollDelta) -> AppResult<()> {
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

    fn draw(&mut self, events: &ActiveEventLoop) -> AppResult<()> {
        self.flush_resize()?;
        let now = Instant::now();
        if self.scheduler.can_begin_frame()
            && self
                .settings
                .deadline()
                .is_some_and(|deadline| deadline <= now)
        {
            self.apply_settings_preview()?;
            self.scheduler.invalidate();
        }
        let Some(redraw) = self.scheduler.begin_frame() else {
            return Ok(());
        };
        let effect_frames = self.renderer.mode().needs_effect_frames();
        self.renderer.set_animation_frame(self.animation_frame);
        let result = if effect_frames {
            if redraw == Redraw::Scene
                || self.frame_scene.is_none()
                || self.has_pending_scene_update()
            {
                self.frame_scene = self.build_scene(now).map(Arc::new);
            }
            let Some(scene) = &self.frame_scene else {
                return Ok(());
            };
            self.renderer
                .draw_retained_frame(scene, || self.window.pre_present_notify())?
        } else {
            self.frame_scene = None;
            let Some(scene) = self.build_scene(now) else {
                return Ok(());
            };
            self.renderer
                .draw_frame(&scene, || self.window.pre_present_notify())?
        };
        match result {
            Frame::Presented => {
                self.scheduler.schedule_effect(now, effect_frames);
                self.animation_frame = self.animation_frame.wrapping_add(1);
                self.gpu_recovered = false;
                if self.development {
                    eprintln!("frame presented");
                }
            }
            Frame::Retry => self.scheduler.retry(now),
            Frame::Occluded => self.scheduler.surface_occluded(),
            Frame::RecreateSurface => {
                self.renderer.recreate_surface(self.window.clone())?;
                self.scheduler.retry(now);
            }
            Frame::RecreateDevice if !self.gpu_recovered => {
                self.renderer =
                    create_renderer(events, &self.window, self.development, &self.config)?;
                self.gpu_recovered = true;
                self.resize_current()?;
                self.scheduler.retry(now);
            }
            Frame::RecreateDevice => {
                return Err(io::Error::other("GPU device lost again during recovery").into());
            }
        }
        Ok(())
    }

    fn build_scene(&mut self, now: Instant) -> Option<FrameScene> {
        if self.settings_cover() {
            self.scheduler.cursor_visible(now, false);
            Some(FrameScene::new(ui::quick_settings_scene(
                self.window_rect(),
                self.metrics.window_font_size,
                self.metrics.window_cell,
                self.settings.panel(),
            )))
        } else {
            self.terminal_scene(now)
        }
    }

    fn has_pending_scene_update(&self) -> bool {
        if self.settings_cover() {
            return false;
        }
        // Check updates queued before the event loop delivers the PTY wake.
        // A wake issued after this check will invalidate the next draw.
        let visible = &self.tabs.active().layout;
        self.panes.iter().any(|(&id, pane)| {
            pane.session
                .has_pending_display_update(visible.contains(id))
        })
    }

    fn terminal_scene(&mut self, now: Instant) -> Option<FrameScene> {
        let focused = self.tabs.focused();
        let pane = self.panes.get(&focused)?;
        let mut snapshot = pane
            .session
            .snapshot_with_cells(mem::take(&mut self.focused_cells));
        let cursor_position = snapshot.cursor.position;
        let viewport = self.renderer.size();
        let ime_cursor = cursor_position
            .zip(pane.origin)
            .map(|(position, origin)| ImeCursor {
                grid: snapshot.size,
                position,
                viewport,
                origin,
            });
        self.ime
            .update_cursor(&self.window, self.renderer.mode(), ime_cursor);
        let blinking = snapshot.cursor.blinking
            && cursor_position.is_some()
            && snapshot.cursor.shape != CursorShape::Hidden
            && self.ime.preedit().is_empty();
        let visible = self.scheduler.cursor_visible(now, blinking);
        let frame = self.compose(focused, &snapshot, visible);
        snapshot.cells.clear();
        self.focused_cells = snapshot.cells;
        Some(frame)
    }

    /// Builds the active tab. Hidden tabs cost nothing.
    fn compose(
        &mut self,
        focused: PaneId,
        snapshot: &Snapshot,
        cursor_visible: bool,
    ) -> FrameScene {
        let mut frame = self.metrics.frame(snapshot);
        let layout = &self.tabs.active().layout;
        for id in layout.panes() {
            let Some(pane) = self.panes.get(&id) else {
                continue;
            };
            let Some(origin) = pane.origin else { continue };
            if id == focused {
                let normal_cell_width = self
                    .metrics
                    .native
                    .map_or(self.metrics.window_cell.0, |native| native.cell.0);
                self.metrics.add_pane(
                    &mut frame,
                    snapshot,
                    origin,
                    cursor_visible,
                    Some(scene::Overlays {
                        preedit: self.ime.preedit(),
                        banner: &self.banner,
                        normal_cell_width,
                    }),
                );
            } else {
                let mut snapshot = pane
                    .session
                    .snapshot_with_cells(mem::take(&mut self.split_cells));
                self.metrics
                    .add_pane(&mut frame, &snapshot, origin, cursor_visible, None);
                snapshot.cells.clear();
                self.split_cells = snapshot.cells;
            }
        }
        let scene = &mut frame.chrome;
        let (area, limits) = (self.area(), self.limits());
        let dividers = layout.dividers(area, limits);
        ui::dividers(scene, &dividers, layout.rect_of(focused, area, limits));
        if let Some((bar, _)) = self.tab_bar() {
            let style = ui::TabStyle::new(&self.config.tabs);
            let tabs = ui::tab_rects(
                bar,
                self.tabs.len(),
                self.tabs.active_index(),
                &style,
                self.ui_cell(),
            );
            let home = std::env::var_os("HOME").map(PathBuf::from);
            let labels = self
                .tabs
                .iter()
                .enumerate()
                .skip(tabs.first)
                .map(|(index, tab)| {
                    let focused = self.panes.get(&tab.layout.focus());
                    let running = tab.layout.panes().iter().any(|id| {
                        self.panes
                            .get(id)
                            .is_some_and(|pane| pane.running.is_some())
                    });
                    tab_label(
                        &self.config.tabs.label,
                        TabFacts {
                            index,
                            title: focused.and_then(|pane| pane.title.as_deref()),
                            command: focused
                                .and_then(|pane| pane.running.as_ref()?.name.as_deref()),
                            running,
                            directory: focused.and_then(|pane| pane.working_directory.as_deref()),
                            home: home.as_deref(),
                        },
                        index == self.tabs.active_index(),
                    )
                });
            ui::tab_bar(scene, bar, &tabs, labels, &style, self.ui_cell());
        }
        self.menu.draw(scene, self.window_rect(), self.ui_cell());
        frame
    }

    fn window_event(&mut self, events: &ActiveEventLoop, event: WindowEvent) -> AppResult<bool> {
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
                let committed = self.ime.update(event);
                if let Some(text) =
                    committed.filter(|_| !self.settings_cover() && !self.menu.is_open())
                {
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

    /// Polls every session, hidden ones too. Returns true when the last pane closed.
    fn poll_pane(&mut self, id: PaneId) -> AppResult<bool> {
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

struct ProcessSample {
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
struct ProcessCheck {
    due: Option<Instant>,
    in_flight: bool,
    /// Output came while a check waited. The echo of a command line can come before the shell
    /// starts the command, so one more check follows.
    again: bool,
}

impl ProcessCheck {
    fn output(&mut self, now: Instant) {
        match self.due {
            Some(_) => self.again = true,
            None => self.due = Some(now + PROCESS_CHECK_DELAY),
        }
    }

    /// True when a check is due.
    fn start(&mut self, now: Instant) -> bool {
        if self.deadline().is_none_or(|due| due > now) {
            return false;
        }
        self.due = std::mem::take(&mut self.again).then_some(now + PROCESS_CHECK_DELAY);
        self.in_flight = true;
        true
    }

    fn deadline(&self) -> Option<Instant> {
        self.due.filter(|_| !self.in_flight)
    }
}

/// What a tab label can show.
struct TabFacts<'a> {
    index: usize,
    title: Option<&'a str>,
    command: Option<&'a str>,
    running: bool,
    directory: Option<&'a Path>,
    home: Option<&'a Path>,
}

/// Fills `format` (validated by the config). `{title}` falls back to the command of the focused
/// pane, then to the window title.
fn tab_label(format: &str, facts: TabFacts<'_>, active: bool) -> ui::TabLabel {
    let directory = facts.directory;
    let text = config::format_tab_label(format, |name| match name {
        "index" => (facts.index + 1).to_string(),
        "title" => facts.title.or(facts.command).unwrap_or(TITLE).into(),
        "command" => facts.command.unwrap_or_default().into(),
        "cwd" => directory.map_or_else(String::new, |path| match facts.home {
            Some(home) if path == home => "~".into(),
            Some(home) if path.starts_with(home) => {
                format!("~/{}", path.strip_prefix(home).unwrap_or(path).display())
            }
            _ => path.display().to_string(),
        }),
        "cwd_name" => directory.map_or_else(String::new, |path| {
            path.file_name().map_or_else(
                || path.display().to_string(),
                |name| name.to_string_lossy().into(),
            )
        }),
        _ => String::new(),
    })
    .unwrap_or_default();
    ui::TabLabel {
        text,
        active,
        running: facts.running,
    }
}

fn create_renderer(
    events: &ActiveEventLoop,
    window: &Arc<Window>,
    development: bool,
    config: &Config,
) -> AppResult<SurfaceRenderer> {
    let renderer = pollster::block_on(SurfaceRenderer::with_family(
        platform::graphics(events),
        window.clone(),
        config.render_mode(),
        font_family(config),
    ))?;
    if development {
        let adapter = renderer.adapter_info();
        eprintln!(
            "Wayland GPU adapter: {} ({:?}, {:?}); {} {}",
            adapter.name, adapter.backend, adapter.device_type, adapter.driver, adapter.driver_info
        );
    }
    Ok(renderer)
}

fn frame_metrics(scale: f64, font: &Font, renderer: &mut SurfaceRenderer) -> scene::FrameMetrics {
    scene::frame_metrics(scale, font, renderer.native_font_size(), |size, line| {
        renderer.cell_width(size, line)
    })
}

fn font_family(config: &Config) -> Option<&str> {
    Some(config.font.normal.family.as_str()).filter(|family| !family.is_empty())
}

fn font_error(config: &Config) -> ConfigError {
    ConfigError::Font {
        family: config.font.normal.family.clone(),
    }
}

fn spawn(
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

fn program(config: &Config) -> Option<Program> {
    Some(&config.shell)
        .filter(|shell| !shell.program.is_empty())
        .map(|shell| Program {
            executable: shell.program.clone(),
            arguments: shell.args.clone(),
        })
}

/// The defaults with the command-line overrides, used when the file is invalid at startup.
fn fallback(overrides: &Overrides) -> AppResult<Config> {
    Ok(Config::resolve(config::Layer::default(), overrides)?)
}

fn config_message(source: &Source, error: &ConfigError) -> String {
    match source.path() {
        Some(path) => format!("config {}: {error}", path.display()),
        None => format!("config: {error}"),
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

#[cfg(test)]
mod tests {
    use retro_renderer::RenderMode;

    use super::*;

    #[test]
    fn desktop_file_declares_the_window_app_id() {
        let desktop = include_str!("../../../packaging/appimage/retro-term.desktop");
        let expected = format!("StartupWMClass={APP_ID}");
        assert!(desktop.lines().any(|line| line == expected));
    }

    #[test]
    fn render_mode_follows_crt_and_animation() {
        let mode = |crt, animation| {
            let mut config = Config::default();
            config.effects.crt = crt;
            config.effects.animation = animation;
            config.render_mode()
        };
        assert_eq!(mode(false, false), RenderMode::Plain);
        assert_eq!(mode(false, true), RenderMode::Plain);
        assert_eq!(mode(true, false), RenderMode::StaticCrt);
        assert_eq!(mode(true, true), RenderMode::AnimatedCrt);
    }

    #[test]
    fn tab_label_keeps_the_title_and_marks_a_running_command() {
        let label = |title, command, running| {
            let facts = TabFacts {
                index: 1,
                title,
                command,
                running,
                directory: None,
                home: None,
            };
            tab_label("{index}: {title} [{command}]", facts, false)
        };
        assert_eq!(
            label(Some("~/src"), Some("cargo"), true).text,
            "2: ~/src [cargo]"
        );
        assert_eq!(label(None, Some("cargo"), true).text, "2: cargo [cargo]");
        // Only an unfocused pane runs a command: the marker shows, the text stays idle.
        let other_pane = label(None, None, true);
        assert!(other_pane.running);
        assert_eq!(other_pane.text, format!("2: {TITLE} []"));
        assert!(!label(None, None, false).running);
    }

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

    #[test]
    fn tab_label_fills_every_placeholder() {
        let label = |directory: &str| {
            let facts = TabFacts {
                index: 0,
                title: None,
                command: Some("cargo"),
                running: true,
                directory: Some(Path::new(directory)),
                home: Some(Path::new("/home/a")),
            };
            tab_label("{index} {command} {cwd} [{cwd_name}] {{x}}", facts, true).text
        };
        assert_eq!(label("/home/a/src/app"), "1 cargo ~/src/app [app] {x}");
        assert_eq!(label("/home/a"), "1 cargo ~ [a] {x}");
        assert_eq!(label("/home/ab"), "1 cargo /home/ab [ab] {x}");
        assert_eq!(label("/"), "1 cargo / [/] {x}");
    }
}
