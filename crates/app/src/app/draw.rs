//! Builds the scene of the active view and presents it.

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Instant;
use std::{io, mem};

use retro_renderer::scene::FrameScene;
use retro_renderer::{Frame, SurfaceRenderer};
use retro_terminal::{CursorShape, Snapshot};
use winit::event_loop::ActiveEventLoop;
use winit::window::Window;

use super::ime::ImeCursor;
use super::reload::font_family;
use super::tab_label::{TabFacts, tab_label};
use super::{AppResult, State};
use crate::config::Config;
use crate::layout::PaneId;
use crate::scheduler::Redraw;
use crate::{platform, scene, ui};

impl State {
    pub(super) fn draw(&mut self, events: &ActiveEventLoop) -> AppResult<()> {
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
}

pub(super) fn create_renderer(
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
