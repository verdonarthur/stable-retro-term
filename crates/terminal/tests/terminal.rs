#![cfg(any(target_os = "linux", target_os = "macos"))]

mod common;

use retro_terminal::{
    CellWidth, CursorShape, GridSize, Input, Position, Rgb, Session, Snapshot, Underline,
};

#[test]
fn snapshots_preserve_cells_colors_and_cursor() {
    const OUTPUT: &str = "\x1b]4;1;#123456\x07\x1b[2;3H\x1b[1;4;31;48;2;1;2;3m界e\u{301}\x1b[5 q";
    let (mut session, wake) = common::spawn(common::options(r#"printf '%s' "$1""#, &[OUTPUT]));
    common::wait_for(&mut session, &wake, |_, update| update.exit_status);

    let view = session.snapshot();
    let cell = &view.cells[82];
    assert_eq!(cell.position, Position { row: 1, column: 2 });
    assert_eq!(cell.character, '界');
    assert_eq!(cell.width, CellWidth::Wide);
    assert_eq!(cell.foreground, Rgb(0x12, 0x34, 0x56));
    assert_eq!(cell.background, Rgb(1, 2, 3));
    assert!(cell.attributes.bold);
    assert_eq!(cell.attributes.underline, Some(Underline::Single));
    assert_eq!(view.cells[83].width, CellWidth::WideSpacer);
    assert_eq!(view.cells[84].character, 'e');
    assert_eq!(&*view.cells[84].combining, &['\u{301}']);
    assert_eq!(view.cursor.position, Some(Position { row: 1, column: 5 }));
    assert_eq!(view.cursor.shape, CursorShape::Beam);
    assert!(view.cursor.blinking);
    let cells = Vec::with_capacity(view.cells.len());
    let capacity = cells.capacity();
    let refilled = session.snapshot_with_cells(cells);
    assert_eq!(refilled, view);
    assert_eq!(refilled.cells.capacity(), capacity);
}

#[test]
fn leaving_alternate_screen_restores_the_main_screen() {
    const ALTERNATE: &str = "main\x1b[?1049h\x1b[Hother\x1b[?25l";
    let (mut session, wake) = common::spawn(common::options(
        r#"
            stty -echo
            printf '%s' "$1"
            IFS= read -r -t 5 || exit 1
            printf '\033[?1049l'
        "#,
        &[ALTERNATE],
    ));
    common::wait_for(&mut session, &wake, |session, _| {
        let view = session.snapshot();
        (view.alternate_screen
            && view.cursor.shape == CursorShape::Hidden
            && view.cells[0].character == 'o')
            .then_some(())
    });
    session.input(Input::Text("\r")).unwrap();
    let status = common::wait_for(&mut session, &wake, |_, update| update.exit_status);
    assert!(status.success());
    let view = session.snapshot();
    assert!(!view.alternate_screen);
    let text: String = view.cells[..4].iter().map(|cell| cell.character).collect();
    assert_eq!(text, "main");
}

#[test]
fn scrollback_is_bounded_and_selection_uses_the_visible_rows() {
    let mut options = common::options("printf 'AAA\\nBBB\\nCCC\\nDDD\\nEEE'", &[]);
    options.size = GridSize {
        rows: 2,
        columns: 4,
        ..options.size
    };
    options.scrollback_lines = 2;
    let (mut session, wake) = common::spawn(options);
    common::wait_for(&mut session, &wake, |_, update| update.exit_status);

    let live = session.snapshot();
    assert_eq!(live.cells[0].character, 'D');
    assert_eq!(live.cells[4].character, 'E');
    session.scroll(i32::MAX);
    let history = session.snapshot_with_cells(live.cells.clone());
    assert_eq!(history, session.snapshot());
    assert_eq!(history.display_offset, 2);
    assert_eq!(history.cells.len(), 8);
    assert_eq!(history.cells[0].character, 'B');
    assert_eq!(history.cells[4].character, 'C');
    assert_eq!(history.cursor.position, None);
    assert!(session.select(
        Position { row: 0, column: 2 },
        Position { row: 0, column: 1 }
    ));
    assert!(session.has_pending_display_update(true));
    assert!(!session.has_pending_display_update(false));
    assert!(session.poll().unwrap().view_changed);
    assert!(!session.has_pending_display_update(true));
    assert_eq!(session.selected_text().as_deref(), Some("BB"));
    assert!(session.snapshot().cells[1].selected);
    assert!(session.snapshot().cells[2].selected);
    session.clear_selection();
    assert_eq!(session.selected_text(), None);
    session.scroll(i32::MIN);
    assert_eq!(session.snapshot(), live);
}

/// A 20x40 pixel image: 3x3 cells of 8x16 pixels. The last column and row are partial.
fn image_command() -> String {
    format!("\x1b_Ga=T,f=32,s=20,v=40,m=1;{}\x1b\\", "A".repeat(4000))
        + &format!("\x1b_Gm=0;{}\x1b\\", "A".repeat(267))
}

/// The row and column on screen, and the image row, of each strip.
fn strips(view: &Snapshot) -> Vec<(u16, u16, u16)> {
    view.images
        .iter()
        .map(|strip| (strip.position.row, strip.position.column, strip.row))
        .collect()
}

#[test]
fn an_image_covers_cells_and_moves_the_cursor_like_kitty() {
    let output = format!("\r\n  {}x", image_command());
    let (mut session, wake) = common::spawn(common::options(r#"printf '%s' "$1""#, &[&output]));
    common::wait_for(&mut session, &wake, |_, update| update.exit_status);

    let view = session.snapshot();
    assert_eq!(strips(&view), [(1, 2, 0), (2, 2, 1), (3, 2, 2)]);
    let image = &view.images[0].image;
    assert_eq!((image.width, image.height), (20, 40));
    assert_eq!((image.cell_width, image.cell_height), (8, 16));
    assert_eq!(image.pixels.len(), 20 * 40 * 4);
    let marker = &view.cells[82];
    assert_eq!((marker.character, marker.combining.len()), (' ', 0));
    assert_eq!(view.cells[3 * 80 + 5].character, 'x');
    assert_eq!(view.cursor.position, Some(Position { row: 3, column: 6 }));

    assert!(session.select(
        Position { row: 3, column: 0 },
        Position { row: 3, column: 5 }
    ));
    assert_eq!(session.selected_text().as_deref(), Some("     x"));
}

#[test]
fn an_image_scrolls_into_history_and_clears_with_the_text() {
    let script = r#"
        stty -echo
        printf '%s' "$1"
        read -r -t 5 || exit 1
        printf '\033[H\033[2J'
        read -r -t 5 || exit 1
    "#;
    let output = format!("\r\n\r\n\r\n{}\r\nend", image_command());
    let mut options = common::options(script, &[&output]);
    options.size.rows = 4;
    let (mut session, wake) = common::spawn(options);
    let shows = |character| {
        move |session: &mut Session, _| {
            let view = session.snapshot();
            let found = view.cells.iter().any(|cell| cell.character == character);
            found.then_some(view)
        }
    };
    let view = common::wait_for(&mut session, &wake, shows('e'));
    assert_eq!(strips(&view), [(0, 0, 0), (1, 0, 1), (2, 0, 2)]);

    session
        .resize(GridSize {
            rows: 3,
            columns: 2,
            ..view.size
        })
        .unwrap();
    let narrow = session.snapshot();
    assert!(!narrow.images.is_empty());
    assert!(narrow.images.iter().all(|strip| strip.position.column == 0));
    session.resize(view.size).unwrap();

    session.input(Input::Text("\r")).unwrap();
    common::wait_for(&mut session, &wake, |session, _| {
        session.snapshot().images.is_empty().then_some(())
    });
    session.scroll(i32::MAX);
    assert!(!session.snapshot().images.is_empty());
}

#[test]
fn the_alternate_screen_hides_images() {
    let output = format!("{}\x1b[?1049h", image_command());
    let script = r#"
        stty -echo
        printf '%s' "$1"
        read -r -t 5 || exit 1
        printf '\033[?1049l'
    "#;
    let (mut session, wake) = common::spawn(common::options(script, &[&output]));
    let view = common::wait_for(&mut session, &wake, |session, _| {
        Some(session.snapshot()).filter(|view| view.alternate_screen)
    });
    assert_eq!(strips(&view), []);
    session.input(Input::Text("\r")).unwrap();
    common::wait_for(&mut session, &wake, |_, update| update.exit_status);
    assert_eq!(
        strips(&session.snapshot()),
        [(0, 0, 0), (1, 0, 1), (2, 0, 2)]
    );
}

#[test]
fn an_image_wider_than_the_pane_does_not_wrap() {
    let mut options = common::options(r#"printf '%s' "$1""#, &[&image_command()]);
    options.size.columns = 2;
    let (mut session, wake) = common::spawn(options);
    common::wait_for(&mut session, &wake, |_, update| update.exit_status);
    let view = session.snapshot();
    assert_eq!(strips(&view), [(0, 0, 0), (1, 0, 1), (2, 0, 2)]);
    assert_eq!(view.cursor.position, Some(Position { row: 2, column: 1 }));
}

#[test]
fn programs_can_identify_the_terminal() {
    let (mut session, wake) = common::spawn(common::options(r#"printf '%s' "$TERM_PROGRAM""#, &[]));
    common::wait_for(&mut session, &wake, |_, update| update.exit_status);
    let view = session.snapshot();
    let text: String = view.cells[..10].iter().map(|cell| cell.character).collect();
    assert_eq!(text, "retro-term");
}
