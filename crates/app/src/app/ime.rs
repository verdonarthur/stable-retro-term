use retro_renderer::{RenderMode, scene::Rect};
use retro_terminal::{GridSize, Position};
use winit::dpi::{PhysicalPosition, PhysicalSize};
use winit::event::Ime;
use winit::window::Window;

#[derive(Default)]
pub(super) struct InputMethod {
    preedit: String,
    previous_cursor: Option<ImeCursor>,
}

impl InputMethod {
    pub(super) fn preedit(&self) -> &str {
        &self.preedit
    }

    pub(super) fn clear_preedit(&mut self) {
        self.preedit.clear();
    }

    pub(super) fn reset_cursor(&mut self) {
        self.previous_cursor = None;
    }

    pub(super) fn update_cursor(
        &mut self,
        window: &Window,
        mode: RenderMode,
        cursor: Option<ImeCursor>,
    ) {
        if let Some(cursor) = cursor
            && Some(cursor) != self.previous_cursor
        {
            let area = cursor.area(mode);
            window.set_ime_cursor_area(
                PhysicalPosition::new(area.x, area.y),
                PhysicalSize::new(area.width, area.height),
            );
        }
        self.previous_cursor = cursor;
    }

    /// Returns the committed text. A menu or panel in front of the terminal gets no composition,
    /// also from an event that was sent before it opened.
    pub(super) fn update(&mut self, event: Ime, modal: bool) -> Option<String> {
        if modal {
            self.preedit.clear();
            return None;
        }
        match event {
            Ime::Preedit(text, _) => self.preedit = text,
            Ime::Disabled => self.preedit.clear(),
            Ime::Commit(text) => {
                self.preedit.clear();
                return Some(text);
            }
            Ime::Enabled => {}
        }
        None
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) struct ImeCursor {
    pub(super) grid: GridSize,
    pub(super) position: Position,
    pub(super) viewport: [u32; 2],
    pub(super) origin: [u32; 2],
}

impl ImeCursor {
    fn area(self, mode: RenderMode) -> Rect {
        let [left, top] = self.origin;
        let width = f64::from(self.grid.cell_width);
        let height = f64::from(self.grid.cell_height);
        let x = f64::from(left) + f64::from(self.position.column) * width;
        let y = f64::from(top) + f64::from(self.position.row) * height;
        let [left, top] = mode.display_point([x, y], self.viewport);
        let [right, bottom] = mode.display_point([x + width, y + height], self.viewport);
        Rect {
            x: left.floor() as u32,
            y: top.floor() as u32,
            width: (right.ceil() - left.floor()) as u32,
            height: (bottom.ceil() - top.floor()) as u32,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scene;

    #[test]
    fn a_late_event_does_not_restore_a_composition_behind_a_menu() {
        let mut ime = InputMethod::default();
        ime.update(Ime::Preedit("か".into(), None), false);
        ime.clear_preedit();
        assert_eq!(ime.update(Ime::Preedit("かな".into(), None), true), None);
        assert_eq!(ime.preedit(), "");
        assert_eq!(ime.update(Ime::Commit("仮名".into()), true), None);
    }

    #[test]
    fn composition_only_emits_committed_text() {
        let mut composition = InputMethod::default();
        assert_eq!(
            composition.update(Ime::Preedit("に".into(), Some((0, 3))), false),
            None
        );
        assert_eq!(composition.preedit, "に");
        assert_eq!(
            composition.update(Ime::Preedit(String::new(), None), false),
            None
        );
        assert_eq!(
            composition.update(Ime::Commit("日".into()), false),
            Some("日".into())
        );
        assert!(composition.preedit.is_empty());
    }

    #[test]
    fn split_pane_ime_and_pointer_use_the_physical_grid() {
        let origin = [103, 19];
        let grid = scene::grid_size([41, 47], 12, 20).unwrap();
        assert_eq!((grid.columns, grid.rows), (3, 2));
        let cursor = ImeCursor {
            grid,
            position: Position { column: 1, row: 1 },
            origin,
            viewport: [200, 100],
        };
        assert_eq!(
            cursor.area(RenderMode::Plain),
            Rect {
                x: 115,
                y: 39,
                width: 12,
                height: 20
            }
        );
        for mode in [RenderMode::Plain, RenderMode::StaticCrt] {
            let bounds = cursor.area(mode);
            let center = [
                f64::from(bounds.x) + f64::from(bounds.width) / 2.0,
                f64::from(bounds.y) + f64::from(bounds.height) / 2.0,
            ];
            assert_eq!(
                scene::pointer_cell(center, cursor.viewport, mode, origin, grid, false),
                Some(cursor.position)
            );
            for padding in [[140.0, 40.0], [117.0, 60.0]] {
                let display = mode.display_point(padding, cursor.viewport);
                assert_eq!(
                    scene::pointer_cell(display, cursor.viewport, mode, origin, grid, false),
                    None
                );
            }
        }
    }
}
