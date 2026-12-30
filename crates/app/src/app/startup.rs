//! Creates the window, the renderer, and the first pane.

use std::collections::HashMap;
use std::io;
use std::sync::{Arc, mpsc};

use retro_renderer::FontError;
use retro_terminal::Program;
use winit::dpi::LogicalSize;
use winit::event_loop::{ActiveEventLoop, EventLoopProxy};
use winit::keyboard::ModifiersState;
use winit::platform::wayland::WindowAttributesExtWayland;
use winit::window::Window;

use super::draw::create_renderer;
use super::ime::InputMethod;
use super::menu::Menu;
use super::panes::{program, spawn};
use super::process_check::ProcessCheck;
use super::quick_settings::QuickSettings;
use super::reload::{config_message, font_error};
use super::resize::frame_metrics;
use super::{AppResult, Event, State, TITLE};
use crate::config::{self, Config, ConfigError, Overrides, Source};
use crate::config_io::Request;
use crate::input::ModalKeys;
use crate::pane_cleanup::PaneCleanup;
use crate::scene;
use crate::scheduler::{HiddenResizes, Scheduler, WindowGeometry};
use crate::tabs::Tabs;

const APP_ID: &str = "retro-term";
const INITIAL_SIZE: LogicalSize<u32> = LogicalSize::new(800, 500);

impl State {
    pub(super) fn new(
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
}

/// The defaults with the command-line overrides, used when the file is invalid at startup.
fn fallback(overrides: &Overrides) -> AppResult<Config> {
    Ok(Config::resolve(config::Layer::default(), overrides)?)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn desktop_file_declares_the_window_app_id() {
        let desktop = include_str!("../../../../packaging/appimage/retro-term.desktop");
        let expected = format!("StartupWMClass={APP_ID}");
        assert!(desktop.lines().any(|line| line == expected));
    }
}
