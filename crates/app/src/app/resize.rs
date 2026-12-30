//! Window and font size changes: the surface, the tab bar area, and the pane grids.

use std::time::Instant;

use retro_renderer::SurfaceRenderer;
use retro_terminal::SessionError;

use super::{AppResult, State};
use crate::config::Font;
use crate::input::Zoom;
use crate::layout::{Limits, Rect};
use crate::scheduler::WindowGeometry;
use crate::{scene, ui};

const MIN_PANE_CELLS: [u32; 2] = [10, 3];
/// Two halves at scale 1: one can mark the focused pane.
const DIVIDER_WIDTH: f64 = 4.0;
/// Points.
const ZOOM_STEP: f32 = 1.0;

impl State {
    pub(super) fn resize_current(&mut self) -> AppResult<()> {
        let geometry = self
            .scheduler
            .take_resize()
            .unwrap_or_else(|| WindowGeometry {
                size: self.window.inner_size(),
                scale: self.window.scale_factor(),
            });
        self.apply_resize(geometry)
    }

    pub(super) fn flush_resize(&mut self) -> AppResult<()> {
        if let Some(geometry) = self.scheduler.take_resize() {
            self.apply_resize(geometry)?;
        }
        Ok(())
    }

    pub(super) fn apply_resize(&mut self, geometry: WindowGeometry) -> AppResult<()> {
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
    pub(super) fn layout_all_tabs(&mut self) -> AppResult<()> {
        self.selection_start = None;
        self.ime.reset_cursor();
        self.layout_active_tab()?;
        self.queue_hidden_tabs();
        self.scheduler.invalidate();
        Ok(())
    }

    pub(super) fn resize_for_font(&mut self) -> AppResult<()> {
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

    pub(super) fn zoom(&mut self, zoom: Zoom) -> AppResult<()> {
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

    pub(super) fn window_rect(&self) -> retro_renderer::scene::Rect {
        let [width, height] = self.renderer.size();
        retro_renderer::scene::Rect {
            x: 0,
            y: 0,
            width,
            height,
        }
    }

    pub(super) fn layout_active_tab(&mut self) -> AppResult<()> {
        self.layout_panes(self.tabs.active_index())
    }

    pub(super) fn resize_hidden_tab(&mut self, now: Instant) -> AppResult<()> {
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
    pub(super) fn layout_panes(&mut self, index: usize) -> AppResult<()> {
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
    pub(super) fn area(&self) -> Rect {
        let area = self.tab_bar().map_or(self.window_rect(), |(_, area)| area);
        Rect {
            x: area.x,
            y: area.y,
            width: area.width,
            height: area.height,
        }
    }

    /// The tab bar and the rest of the window, or `None` while the bar is hidden.
    pub(super) fn tab_bar(
        &self,
    ) -> Option<(retro_renderer::scene::Rect, retro_renderer::scene::Rect)> {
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

    pub(super) fn ui_cell(&self) -> [u32; 2] {
        [
            u32::from(self.metrics.window_cell.0),
            u32::from(self.metrics.window_cell.1),
        ]
    }

    pub(super) fn limits(&self) -> Limits {
        Limits {
            cell: [
                u32::from(self.metrics.pane_cell.0),
                u32::from(self.metrics.pane_cell.1),
            ],
            divider: (DIVIDER_WIDTH * self.geometry.scale).round().max(2.0) as u32,
            min_cells: MIN_PANE_CELLS,
        }
    }
}

pub(super) fn frame_metrics(
    scale: f64,
    font: &Font,
    renderer: &mut SurfaceRenderer,
) -> scene::FrameMetrics {
    scene::frame_metrics(scale, font, renderer.native_font_size(), |size, line| {
        renderer.cell_width(size, line)
    })
}
