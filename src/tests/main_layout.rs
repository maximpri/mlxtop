// SPDX-License-Identifier: MIT
//! Arranging the Overview: dragging borders, nudging with Ctrl/Alt+arrows,
//! resetting, saving the shares, and the layout at every terminal size.
use super::*;
use crate::overview_layout::{Arrangement, COLUMN_MIN, ROW_MIN};
use crate::test_support::TempDir;
use crossterm::event::{KeyCode, KeyEvent, KeyModifiers, MouseButton, MouseEvent, MouseEventKind};

/// A loaded Overview, with GPU power under the GPU and runtime disk under
/// the KV cache, saving its layout to a scratch config.
fn arranged_app(dir: &TempDir) -> App {
    let mut app = test_app(0);
    populate_dashboard_fixture(&mut app);
    app.collector.gpu_power_history = (0..30)
        .map(|second| ChartPoint::new(Some(20_000 + second * 500), Tone::Blue))
        .collect();
    app.settings = crate::settings::Settings::new(dir.0.join("mlxtop/config.json"));
    app
}

fn mouse(app: &mut App, kind: MouseEventKind, column: u16, row: u16) {
    app.handle_mouse(MouseEvent {
        kind,
        column,
        row,
        modifiers: KeyModifiers::NONE,
    });
}

fn drag(app: &mut App, from: (u16, u16), to: (u16, u16)) {
    mouse(app, MouseEventKind::Down(MouseButton::Left), from.0, from.1);
    mouse(app, MouseEventKind::Drag(MouseButton::Left), to.0, to.1);
    mouse(app, MouseEventKind::Up(MouseButton::Left), to.0, to.1);
}

fn rows(app: &App) -> [Rect; 4] {
    app.charts
        .geometry
        .get()
        .rows
        .expect("the full layout was drawn")
}

fn region(app: &App, chart: Chart) -> Rect {
    app.charts
        .regions
        .borrow()
        .iter()
        .find(|(id, _)| *id == chart)
        .map(|(_, area)| *area)
        .unwrap_or_else(|| panic!("{chart:?} was not drawn"))
}

fn saved(dir: &TempDir) -> serde_json::Value {
    let text = std::fs::read_to_string(dir.0.join("mlxtop/config.json")).unwrap();
    serde_json::from_str(&text).unwrap()
}

#[test]
fn dragging_a_row_border_moves_it_saves_the_shares_and_keeps_the_rest_of_the_file() {
    let dir = TempDir::new("layout-rows");
    dir.write("mlxtop/config.json", r#"{"interval": 2, "custom": "kept"}"#);
    let mut app = arranged_app(&dir);
    render_app(&app, 180, 50);
    let before = rows(&app);
    let edge = before[0].bottom() - 1;
    drag(&mut app, (40, edge), (40, edge - 3));
    let screen = render_app(&app, 180, 50);
    let after = rows(&app);
    assert_eq!(after[0].height, before[0].height - 3, "{screen}");
    assert_eq!(after[1].height, before[1].height + 3, "{screen}");
    assert_eq!(after[2].height, before[2].height, "{screen}");
    assert_eq!(after[3].height, before[3].height, "{screen}");
    let file = saved(&dir);
    assert_eq!(file["interval"], 2);
    assert_eq!(file["custom"], "kept");
    assert_eq!(file["layout"]["rows"].as_array().unwrap().len(), 4);
    // The saved shares come back in a new session, at another size too.
    let mut again = arranged_app(&dir);
    again.load_layout();
    let saved = again.charts.arrangement.get().rows.unwrap();
    for (a, b) in saved
        .into_iter()
        .zip(app.charts.arrangement.get().rows.unwrap())
    {
        assert!((a - b).abs() < f64::EPSILON);
    }
    render_app(&again, 180, 50);
    assert_eq!(rows(&again), after);
    render_app(&again, 250, 70);
    assert!(rows(&again)[0].height > before[0].height);
}

#[test]
fn a_border_stops_where_a_panel_reaches_its_minimum() {
    let dir = TempDir::new("layout-clamp");
    let mut app = arranged_app(&dir);
    render_app(&app, 180, 50);
    let edge = rows(&app)[0].bottom() - 1;
    drag(&mut app, (40, edge), (40, edge + 30));
    render_app(&app, 180, 50);
    assert_eq!(rows(&app)[1].height, ROW_MIN[1]);
    let edge = rows(&app)[0].bottom() - 1;
    drag(&mut app, (40, edge), (40, 0));
    render_app(&app, 180, 50);
    assert_eq!(rows(&app)[0].height, ROW_MIN[0]);
}

#[test]
fn dragging_a_column_border_moves_it_in_every_row_that_shares_it() {
    let dir = TempDir::new("layout-columns");
    let mut app = arranged_app(&dir);
    render_app(&app, 180, 50);
    let memory = region(&app, Chart::Memory);
    let start_width = memory.width;
    let border = memory.right() - 1;
    drag(
        &mut app,
        (border, memory.y + 3),
        (border - 15, memory.y + 3),
    );
    let screen = render_app(&app, 180, 50);
    let (memory, generation) = (region(&app, Chart::Memory), region(&app, Chart::Generation));
    assert_eq!(memory.width, start_width - 15, "{screen}");
    // Generation below shares the column; the unified requests card spans full width.
    assert_eq!(generation.width, memory.width, "{screen}");
    assert_eq!(region(&app, Chart::Cache).x, memory.right(), "{screen}");
    assert_eq!(
        region(&app, Chart::Prompt).width,
        rows(&app)[1].width,
        "{screen}"
    );
    // No column narrower than its minimum, however far it is dragged.
    let border = region(&app, Chart::Memory).right() - 1;
    drag(&mut app, (border, memory.y + 3), (0, memory.y + 3));
    render_app(&app, 180, 50);
    assert_eq!(region(&app, Chart::Memory).width, COLUMN_MIN);
}

#[test]
fn requests_divider_moves_and_saves_without_resizing_the_grid() {
    let dir = TempDir::new("layout-requests");
    let mut app = arranged_app(&dir);
    let screen = render_app(&app, 166, 42);
    let y = rows(&app)[2].y + 2;
    let divider = |screen: &str| {
        screen
            .lines()
            .nth(usize::from(y))
            .unwrap()
            .chars()
            .enumerate()
            .find(|(x, c)| *x > 0 && *x < 165 && *c == '│')
            .expect("live/history divider")
            .0 as u16
    };
    let x = divider(&screen);
    let grid = app.charts.geometry.get().columns.unwrap();
    let old_edge = grid[2].x;
    assert_eq!(
        app.target_at(old_edge, y),
        crate::overview_layout::Target::Chart
    );
    mouse(&mut app, MouseEventKind::Moved, x, y);
    assert!(render_app(&app, 166, 42).contains("drag ◀▶"));
    drag(&mut app, (x, y), (x + 9, y));
    mouse(&mut app, MouseEventKind::Moved, 10, y);
    assert_eq!(divider(&render_app(&app, 166, 42)), x + 9);
    assert_eq!(app.charts.geometry.get().columns.unwrap(), grid);

    let mut again = arranged_app(&dir);
    again.load_layout();
    assert_eq!(divider(&render_app(&again, 166, 42)), x + 9);
    again.charts.focused = Chart::Prompt;
    again.handle_key(KeyEvent::new(KeyCode::Left, KeyModifiers::ALT));
    assert_eq!(divider(&render_app(&again, 166, 42)), x + 8);
    for _ in 0..2 {
        mouse(
            &mut again,
            MouseEventKind::Down(MouseButton::Left),
            x + 8,
            y,
        );
        mouse(&mut again, MouseEventKind::Up(MouseButton::Left), x + 8, y);
    }
    mouse(&mut again, MouseEventKind::Moved, 10, y);
    assert_eq!(divider(&render_app(&again, 166, 42)), x);
    assert!(saved(&dir).get("layout").is_none());
}

#[test]
fn text_selection_releases_the_border_and_ignores_queued_mouse_events() {
    let dir = TempDir::new("layout-selection");
    let mut app = arranged_app(&dir);
    render_app(&app, 166, 42);
    let edge = rows(&app)[0].bottom() - 1;
    mouse(&mut app, MouseEventKind::Down(MouseButton::Left), 10, edge);
    app.handle_key(KeyEvent::new(KeyCode::Char('m'), KeyModifiers::NONE));
    assert!(app.resizing().is_empty());
    drag(&mut app, (10, edge), (10, edge - 2));
    assert!(app.charts.arrangement.get().is_default());
    app.handle_key(KeyEvent::new(KeyCode::Char('m'), KeyModifiers::NONE));
    drag(&mut app, (10, edge), (10, edge - 2));
    render_app(&app, 166, 42);
    assert_eq!(rows(&app)[0].bottom() - 1, edge - 2);
}

#[test]
fn the_stacked_charts_split_where_they_are_dragged() {
    let dir = TempDir::new("layout-stacks");
    let mut app = arranged_app(&dir);
    // Unidentified sensors still use the standalone GPU charts.
    app.collector.current.metal = Default::default();
    render_app(&app, 180, 50);
    let (load, power) = (region(&app, Chart::Gpu), region(&app, Chart::GpuPower));
    drag(
        &mut app,
        (load.x + 10, load.bottom() - 1),
        (load.x + 10, load.bottom() + 1),
    );
    let screen = render_app(&app, 180, 50);
    assert_eq!(region(&app, Chart::Gpu).height, load.height + 2, "{screen}");
    assert_eq!(
        region(&app, Chart::GpuPower).height,
        power.height - 2,
        "{screen}"
    );
    assert!(app.charts.arrangement.get().gpu_split.is_some());
}

#[test]
fn a_double_click_on_a_border_resets_it_and_l_resets_all() {
    let dir = TempDir::new("layout-reset");
    let mut app = arranged_app(&dir);
    render_app(&app, 180, 50);
    let default_rows = rows(&app);
    let edge = default_rows[0].bottom() - 1;
    drag(&mut app, (40, edge), (40, edge + 2));
    let memory = {
        render_app(&app, 180, 50);
        region(&app, Chart::Memory)
    };
    drag(
        &mut app,
        (memory.right() - 1, memory.y + 2),
        (memory.right() + 9, memory.y + 2),
    );
    render_app(&app, 180, 50);
    assert_ne!(rows(&app), default_rows);
    // Double click the row border: rows back, columns kept.
    let edge = rows(&app)[0].bottom() - 1;
    mouse(&mut app, MouseEventKind::Down(MouseButton::Left), 40, edge);
    mouse(&mut app, MouseEventKind::Up(MouseButton::Left), 40, edge);
    mouse(&mut app, MouseEventKind::Down(MouseButton::Left), 40, edge);
    render_app(&app, 180, 50);
    assert_eq!(rows(&app), default_rows);
    assert!(
        !app.charts.expanded,
        "a double click on a border does not enlarge"
    );
    assert!(app.charts.arrangement.get().columns.is_some());
    assert!(saved(&dir)["layout"].get("rows").is_none());
    // While the panels are arranged by hand, the footer names the key that
    // puts them back.
    mouse(&mut app, MouseEventKind::Moved, 40, 2);
    let footer = |app: &App| -> String {
        render_app(app, 180, 50)
            .lines()
            .last()
            .unwrap_or_default()
            .to_owned()
    };
    assert!(footer(&app).contains("L reset layout"), "{}", footer(&app));
    // L: everything back, and the key leaves the file.
    app.handle_key(KeyEvent::new(KeyCode::Char('L'), KeyModifiers::SHIFT));
    assert_eq!(app.charts.arrangement.get(), Arrangement::default());
    assert!(saved(&dir).get("layout").is_none());
    // The key stays on the footer whatever the layout is: a key you have to
    // remember is a key that is not there when you need it.
    assert!(footer(&app).contains("L reset layout"), "{}", footer(&app));
    // Lowercase works too, without Shift.
    let edge = rows(&app)[0].bottom() - 1;
    drag(&mut app, (40, edge), (40, edge + 2));
    render_app(&app, 180, 50);
    assert_ne!(rows(&app), default_rows);
    app.handle_key(KeyEvent::new(KeyCode::Char('l'), KeyModifiers::NONE));
    render_app(&app, 180, 50);
    assert_eq!(rows(&app), default_rows);
    assert!(saved(&dir).get("layout").is_none());
}

#[test]
fn a_click_on_a_border_still_selects_and_a_click_inside_does_not_drag() {
    let dir = TempDir::new("layout-click");
    let mut app = arranged_app(&dir);
    render_app(&app, 180, 50);
    let memory = region(&app, Chart::Memory);
    mouse(
        &mut app,
        MouseEventKind::Down(MouseButton::Left),
        20,
        memory.bottom() - 1,
    );
    mouse(
        &mut app,
        MouseEventKind::Up(MouseButton::Left),
        20,
        memory.bottom() - 1,
    );
    assert_eq!(app.charts.focused, Chart::Memory);
    assert_eq!(app.charts.arrangement.get(), Arrangement::default());
    // Inside a panel a drag moves nothing.
    drag(&mut app, (20, memory.y + 3), (20, memory.y + 6));
    assert_eq!(app.charts.arrangement.get(), Arrangement::default());
    assert!(
        !dir.0.join("mlxtop/config.json").exists(),
        "nothing to save"
    );
}

#[test]
fn ctrl_or_alt_arrows_resize_the_selected_chart_by_a_cell() {
    let dir = TempDir::new("layout-keys");
    let mut app = arranged_app(&dir);
    render_app(&app, 180, 50);
    let generation = region(&app, Chart::Generation);
    app.charts.focused = Chart::Generation;
    app.handle_key(KeyEvent::new(KeyCode::Right, KeyModifiers::CONTROL));
    render_app(&app, 180, 50);
    assert_eq!(region(&app, Chart::Generation).width, generation.width + 1);
    app.handle_key(KeyEvent::new(KeyCode::Down, KeyModifiers::ALT));
    render_app(&app, 180, 50);
    assert_eq!(
        region(&app, Chart::Generation).height,
        generation.height + 1
    );
    // A plain arrow still moves the selection.
    app.handle_key(KeyEvent::new(KeyCode::Right, KeyModifiers::NONE));
    assert_ne!(app.charts.focused, Chart::Generation);
    assert!(saved(&dir)["layout"].get("columns").is_some());
}

#[test]
fn resize_handles_stay_on_the_border_and_preserve_chart_captions() {
    let dir = TempDir::new("layout-highlight");
    let mut app = arranged_app(&dir);
    render_app(&app, 180, 50);
    let white = app.theme.color(ratatui::style::Color::White, false);
    let cyan = app.theme.color(crate::theme::CYAN, false);
    let draw = |app: &App| {
        let mut terminal = Terminal::new(ratatui::backend::TestBackend::new(180, 50)).unwrap();
        terminal.draw(|frame| app.draw(frame)).unwrap();
        terminal.backend().buffer().clone()
    };
    let footer = |buffer: &ratatui::buffer::Buffer| -> String {
        (0..180)
            .map(|x| buffer[(x, 49)].symbol().to_owned())
            .collect()
    };
    // At rest: rounded borders, and the selected chart marked with a cyan border.
    let selected = region(&app, app.charts.focused);
    let buffer = draw(&app);
    assert_eq!(buffer[(selected.x, selected.y)].symbol(), "╭");
    assert_eq!(buffer[(selected.x, selected.y)].fg, cyan);
    assert_ne!(buffer[(selected.x + 1, selected.y)].symbol(), "▸");
    let edge = rows(&app)[2].bottom() - 1;
    let line = |b: &ratatui::buffer::Buffer, y| (0..180u16).find(|&x| b[(x, y)].symbol() == "↕");
    assert!(footer(&buffer).contains("Enter expand"));

    // Hover directly over a footer word. The handle moves to the nearest stroke.
    let base = buffer;
    let point = (1..179u16)
        .find(|&x| base[(x, edge)].symbol().chars().any(char::is_alphanumeric))
        .unwrap();
    mouse(&mut app, MouseEventKind::Moved, point, edge);
    let buffer = draw(&app);
    let handle = line(&buffer, edge).unwrap();
    assert_eq!(buffer[(handle, edge)].fg, white);
    for x in 0..180u16 {
        if base[(x, edge)].symbol() != buffer[(x, edge)].symbol() {
            assert_eq!(base[(x, edge)].symbol(), "─");
            assert!(x.abs_diff(handle) <= 2);
        }
    }
    assert_ne!(buffer[(handle, edge + 1)].symbol(), "━");
    assert_ne!(buffer[(selected.x + 1, selected.y)].symbol(), "▸");
    assert!(
        footer(&buffer).contains("drag ↕ to resize rows · double-click resets"),
        "{}",
        footer(&buffer)
    );

    // Dragging moves the handle along with the border.
    mouse(
        &mut app,
        MouseEventKind::Down(MouseButton::Left),
        point,
        edge,
    );
    mouse(
        &mut app,
        MouseEventKind::Drag(MouseButton::Left),
        point,
        edge + 1,
    );
    let buffer = draw(&app);
    let moved = rows(&app)[2].bottom() - 1;
    assert_eq!(moved, edge + 1);
    let handle = line(&buffer, moved).unwrap();
    assert_eq!(buffer[(handle, moved)].fg, white);
    mouse(
        &mut app,
        MouseEventKind::Up(MouseButton::Left),
        point,
        moved,
    );

    // The column arrows mark just one row.
    let memory = region(&app, Chart::Memory);
    let (x, y) = (memory.right() - 1, memory.y + 3);
    mouse(&mut app, MouseEventKind::Moved, x, y);
    let buffer = draw(&app);
    assert_eq!(buffer[(x, y)].symbol(), "◀");
    assert_eq!(buffer[(x + 1, y)].symbol(), "▶");
    assert_eq!(buffer[(x, y + 1)].symbol(), "│");
    assert_eq!(buffer[(x + 1, y + 1)].symbol(), "│");
    assert_eq!(buffer[(x, y)].fg, white);
    assert!(
        footer(&buffer).contains("drag ◀▶ to resize columns · double-click resets"),
        "{}",
        footer(&buffer)
    );

    // A corner: both, and the footer says so.
    let corner = memory.bottom() - 1;
    mouse(&mut app, MouseEventKind::Moved, x, corner);
    let buffer = draw(&app);
    assert!(line(&buffer, corner).is_some());
    assert!(
        footer(&buffer).contains("drag to resize rows and columns"),
        "{}",
        footer(&buffer)
    );

    // Away from every border: plain again, the selection back, the usual keys.
    mouse(&mut app, MouseEventKind::Moved, 40, moved - 4);
    let buffer = draw(&app);
    assert_eq!(buffer[(handle, moved)].symbol(), "─");
    assert_ne!(buffer[(handle, moved)].fg, white);
    // (The press on the border selected the chart under it.)
    let selected = region(&app, app.charts.focused);
    assert_eq!(buffer[(selected.x, selected.y)].symbol(), "╭");
    assert_eq!(buffer[(selected.x, selected.y)].fg, cyan);
    assert!(footer(&buffer).contains("Enter expand"));
}

#[test]
fn the_pointer_takes_the_shape_of_what_it_is_over_and_is_asked_only_on_change() {
    use crate::overview_layout::Target;
    let dir = TempDir::new("layout-pointer");
    let mut app = arranged_app(&dir);
    render_app(&app, 180, 50);
    let host = rows(&app)[0];
    let memory = region(&app, Chart::Memory);
    let request = |name: &str| format!("\x1b]22;{name}\x1b\\");
    // Nothing asked before the pointer moves.
    assert_eq!(app.pointer_update(), None);
    for ((x, y), shape) in [
        ((40, host.bottom() - 1), "ns-resize"),
        ((memory.right() - 1, memory.y + 3), "ew-resize"),
        ((memory.right() - 1, host.bottom() - 1), "move"),
        ((20, memory.y + 3), "pointer"),
        ((20, 0), "default"),
    ] {
        mouse(&mut app, MouseEventKind::Moved, x, y);
        assert_eq!(app.charts.hover.get().shape(), shape, "at {x},{y}");
        let asked = app.pointer_update();
        if shape == "default" {
            assert_eq!(asked, Some(request("default")));
        } else {
            assert_eq!(asked, Some(request(shape)), "at {x},{y}");
        }
        // The same place again: nothing new to ask.
        mouse(&mut app, MouseEventKind::Moved, x, y);
        assert_eq!(app.pointer_update(), None);
    }
    // Another view, or an overlay: the default, once.
    mouse(&mut app, MouseEventKind::Moved, 20, memory.y + 3);
    assert_eq!(app.pointer_update(), Some(request("pointer")));
    app.help = true;
    assert_eq!(app.pointer_update(), Some(request("default")));
    assert_eq!(app.pointer_update(), None);
    app.help = false;
    // On leaving, the terminal's own pointer back, if it was changed.
    assert_eq!(app.pointer_update(), Some(request("pointer")));
    assert_eq!(app.pointer_reset(), Some(request("default")));
    assert_eq!(app.pointer_reset(), None);
    assert_eq!(Target::Elsewhere.shape(), "default");
}

#[test]
fn pointer_shapes_off_asks_the_terminal_for_nothing() {
    let dir = TempDir::new("layout-pointer-off");
    let mut app = arranged_app(&dir);
    render_app(&app, 180, 50);
    let host = rows(&app)[0];
    app.charts.pointer_shapes.set(false);
    mouse(&mut app, MouseEventKind::Moved, 40, host.bottom() - 1);
    assert_eq!(app.pointer_update(), None);
    assert_eq!(app.pointer_reset(), None);
    // Turned off while a shape is shown: one request back to the default.
    app.charts.pointer_shapes.set(true);
    assert!(app.pointer_update().is_some());
    app.charts.pointer_shapes.set(false);
    assert!(app.pointer_update().is_some());
    assert_eq!(app.pointer_update(), None);
    // The highlight stays: it works in every terminal.
    let screen = render_app(&app, 180, 50);
    assert!(screen.contains("to resize rows"), "{screen}");
}

#[test]
fn dragging_a_corner_moves_its_row_and_column_borders_together() {
    let dir = TempDir::new("layout-corner");
    let mut app = arranged_app(&dir);
    render_app(&app, 180, 50);
    let before = rows(&app);
    let memory = region(&app, Chart::Memory);
    let corner = (memory.right() - 1, before[0].bottom() - 1);
    drag(&mut app, corner, (corner.0 + 6, corner.1 - 2));
    let screen = render_app(&app, 180, 50);
    assert_eq!(rows(&app)[0].height, before[0].height - 2, "{screen}");
    assert_eq!(
        region(&app, Chart::Memory).width,
        memory.width + 6,
        "{screen}"
    );
    let saved = saved(&dir);
    assert!(saved["layout"].get("rows").is_some() && saved["layout"].get("columns").is_some());
}

/// The Overview at every common terminal size, as it comes and as arranged
/// to extremes: no panel off screen or overlapping another, and on the full
/// layout every chart big enough to read.
#[test]
fn the_overview_fits_every_terminal_size_arranged_or_not() {
    let dir = TempDir::new("layout-sizes");
    let extreme = Arrangement {
        rows: Some([0.01, 0.01, 0.97, 0.01]),
        columns: Some([0.9, 0.05, 0.05]),
        gpu_split: Some(0.99),
        cache_split: Some(0.01),
        paging_split: Some(0.99),
        requests_split: Some(0.99),
    };
    for arrangement in [Arrangement::default(), extreme] {
        for (width, height) in [
            (72, 32),
            (76, 32),
            (80, 24),
            (100, 30),
            (120, 40),
            (166, 42),
            (150, 45),
            (180, 50),
            (250, 70),
        ] {
            let app = arranged_app(&dir);
            app.charts.arrangement.set(arrangement);
            let screen = render_app(&app, width, height);
            if let Some(out) = std::env::var_os("MLXTOP_RENDER_DIR") {
                if arrangement.is_default() {
                    let path =
                        std::path::Path::new(&out).join(format!("overview_{width}x{height}.txt"));
                    std::fs::write(path, &screen).unwrap();
                }
            }
            let regions = app.charts.regions.borrow().clone();
            assert!(!regions.is_empty(), "{width}x{height}\n{screen}");
            for (chart, area) in &regions {
                assert!(
                    area.right() <= width && area.bottom() <= height,
                    "{chart:?} {area:?} at {width}x{height}"
                );
                for (other, next) in &regions {
                    if other != chart {
                        assert!(
                            area.intersection(*next).is_empty(),
                            "{chart:?} {area:?} overlaps {other:?} {next:?} at {width}x{height}\n{screen}"
                        );
                    }
                }
                if height >= 30 {
                    assert!(
                        area.height
                            >= if matches!(chart, Chart::Prompt | Chart::Queue) {
                                3
                            } else {
                                4
                            }
                            && area.width >= 20,
                        "{chart:?} {area:?} too small at {width}x{height}\n{screen}"
                    );
                }
            }
        }
    }
}

#[test]
fn x_hides_the_selected_dashboards_panel_and_capital_x_shows_them_all() {
    let dir = TempDir::new("panels-x");
    let mut app = arranged_app(&dir);
    app.charts.focused = Chart::Gpu;
    render_app(&app, 160, 42);
    assert!(region(&app, Chart::Gpu).width > 20);
    let whole = region(&app, Chart::Gpu);

    app.handle_key(KeyEvent::new(KeyCode::Char('x'), KeyModifiers::NONE));
    let screen = render_app(&app, 160, 42);
    assert!(
        !app.charts
            .regions
            .borrow()
            .iter()
            .any(|(chart, _)| *chart == Chart::Gpu),
        "{screen}"
    );
    // Its charts are no longer focusable, and the selection moved off one.
    assert_ne!(app.charts.focused, Chart::Gpu);
    assert_ne!(app.charts.focused, Chart::GpuPower);
    // The row's other charts take the width the GPU left.
    let prefill = region(&app, Chart::Prefill);
    assert!(prefill.width > whole.width / 2, "{whole:?} {prefill:?}");
    assert_eq!(saved(&dir)["panels"], serde_json::json!({"gpu": false}));

    // Hiding another leaves the file with both.
    app.charts.focused = Chart::Prefill;
    app.handle_key(KeyEvent::new(KeyCode::Char('x'), KeyModifiers::NONE));
    assert_eq!(
        saved(&dir)["panels"],
        serde_json::json!({"gpu": false, "prefill": false})
    );

    // Capital X shows every dashboard again, and the key goes away.
    app.handle_key(KeyEvent::new(KeyCode::Char('X'), KeyModifiers::SHIFT));
    let screen = render_app(&app, 160, 42);
    assert!(
        app.charts
            .regions
            .borrow()
            .iter()
            .any(|(chart, _)| *chart == Chart::Gpu),
        "{screen}"
    );
    assert!(saved(&dir).get("panels").is_none(), "{}", saved(&dir));
    // And again, with nothing hidden, writes nothing.
    app.handle_key(KeyEvent::new(KeyCode::Char('X'), KeyModifiers::SHIFT));
    assert!(saved(&dir).get("panels").is_none());
}

/// Every dashboard gets the mark: pointing at one, its top-right border corner
/// carries a subtle `×`, whichever panel it is. A panel whose title runs into
/// the corner would leave none, and the marks would be uneven.
#[test]
fn every_dashboard_shows_its_close_mark_when_pointed_at() {
    let dir = TempDir::new("panels-marks");
    let mut app = arranged_app(&dir);
    render_app(&app, 160, 42);
    let panels = app.charts.close.borrow().clone();
    let ids: Vec<&str> = panels.iter().map(|(d, _)| d.id()).collect();
    // Every dashboard visible on Overview carries a close mark; Sessions is
    // unified into the PromptLoad (`requests`) card when both are enabled.
    for dashboard in crate::panels::ALL {
        if *dashboard == crate::panels::Dashboard::Sessions {
            continue;
        }
        assert!(ids.contains(&dashboard.id()), "{ids:?}");
    }
    let at_rest = render_app(&app, 160, 42).matches('×').count();
    for (dashboard, panel) in &panels {
        // Pointing inside the panel shows the subtle muted `×`; pointing at the
        // mark itself highlights it in red.
        let inside = (panel.x + 1, panel.y + 1.min(panel.height.saturating_sub(1)));
        mouse(&mut app, MouseEventKind::Moved, inside.0, inside.1);
        let screen = render_app(&app, 160, 42);
        assert_eq!(
            screen.matches('×').count(),
            at_rest + 1,
            "{} has no mark when hovering panel\n{screen}",
            dashboard.id()
        );
        let mark = (panel.right() - 2, panel.y);
        mouse(&mut app, MouseEventKind::Moved, mark.0, mark.1);
        let screen = render_app(&app, 160, 42);
        assert_eq!(
            screen.matches('×').count(),
            at_rest + 1,
            "{} has no mark when hovering corner\n{screen}",
            dashboard.id()
        );
    }
}

/// A dashboard's close mark: a subtle `×` in its top-right border corner while
/// the pointer is over it, and a press on it hides that dashboard.
#[test]
fn pointing_at_a_dashboard_shows_its_close_mark_and_pressing_it_hides_it() {
    let dir = TempDir::new("panels-close");
    let mut app = arranged_app(&dir);
    render_app(&app, 160, 42);
    // Nothing marked at rest: a mark always there would sit against the
    // titles that run to the corner.
    let at_rest = render_app(&app, 160, 42).matches('×').count();

    let panels = app.charts.close.borrow().clone();
    let (_, requests) = panels
        .iter()
        .find(|(dashboard, _)| *dashboard == crate::panels::Dashboard::PromptLoad)
        .expect("the unified requests panel");
    let mark = (requests.right() - 2, requests.y);
    mouse(&mut app, MouseEventKind::Moved, mark.0, mark.1);
    let screen = render_app(&app, 160, 42);
    // That dashboard's corner only, and not its neighbours'.
    assert_eq!(screen.matches('×').count(), at_rest + 1, "{screen}");

    mouse(
        &mut app,
        MouseEventKind::Down(MouseButton::Left),
        mark.0,
        mark.1,
    );
    let screen = render_app(&app, 160, 42);
    assert!(!screen.contains("requests  0–"), "{screen}");
    assert!(!app.panels().shown(crate::panels::Dashboard::PromptLoad));
    assert_eq!(
        saved(&dir)["panels"],
        serde_json::json!({"prompt_load": false})
    );

    // A press inside a panel but off its corner selects the chart under it
    // and hides nothing.
    let (_, memory) = panels
        .iter()
        .find(|(dashboard, _)| *dashboard == crate::panels::Dashboard::Memory)
        .expect("the memory panel");
    mouse(
        &mut app,
        MouseEventKind::Down(MouseButton::Left),
        memory.x + 3,
        memory.y + 3,
    );
    assert!(app.panels().shown(crate::panels::Dashboard::Memory));
    assert_eq!(
        saved(&dir)["panels"],
        serde_json::json!({"prompt_load": false})
    );
}

#[test]
fn a_row_with_no_dashboard_left_takes_no_rows_and_the_rest_grow() {
    let mut app = test_app(0);
    populate_dashboard_fixture(&mut app);
    render_app(&app, 160, 42);
    let before = rows(&app);
    // The whole throughput row off: generation, prefill and the GPU.
    app.settings.doc.insert(
        "panels".into(),
        serde_json::json!({"generation": false, "prefill": false, "gpu": false}),
    );
    let screen = render_app(&app, 160, 42);
    for panel in ["┌ generation", "┌ prefill", "┌ GPU "] {
        assert!(!screen.contains(panel), "{panel} is still drawn\n{screen}");
    }
    let after = rows(&app);
    assert_eq!(after[1].height, 0, "{after:?}");
    // What it had went to the rows that do have dashboards.
    let kept: u16 = before.iter().map(|row| row.height).sum::<u16>() - before[1].height;
    let grown: u16 = [after[0], after[2], after[3]]
        .iter()
        .map(|row| row.height)
        .sum();
    assert!(grown > kept, "{before:?} {after:?}");
    // The host row's three panels still fill it.
    assert!(region(&app, Chart::Memory).width > 20);
    assert!(region(&app, Chart::Cache).width > 20);
}

#[test]
fn a_hidden_dashboard_leaves_the_rest_of_its_row_to_fill_the_columns() {
    let mut app = test_app(0);
    populate_dashboard_fixture(&mut app);
    app.settings
        .doc
        .insert("panels".into(), serde_json::json!({"prompt_load": false}));
    // As a change to the file does: the selection moves off a chart that is
    // no longer drawn, so the footer names what is on screen.
    app.focus_a_shown_chart();
    let screen = render_app(&app, 160, 42);
    assert!(!screen.contains("prompt load ·"), "{screen}");
    // The queue panel takes the whole row, not a third of it.
    let sessions = region(&app, Chart::Queue);
    assert!(sessions.width > 100, "{sessions:?}");
    assert!(
        screen.contains("queue") || screen.contains("now"),
        "{screen}"
    );
}

#[test]
fn paging_and_compression_resize_without_moving_the_host_row() {
    let dir = TempDir::new("layout-paging");
    let mut app = arranged_app(&dir);
    render_app(&app, 166, 42);
    let paging = region(&app, Chart::Paging);
    let before = rows(&app);
    let x = paging.x + 4;
    drag(&mut app, (x, paging.bottom() - 1), (x, paging.bottom() - 2));
    render_app(&app, 166, 42);
    assert_eq!(region(&app, Chart::Paging).height, paging.height - 1);
    assert_eq!(region(&app, Chart::Compression).y, paging.bottom() - 1);
    assert_eq!(rows(&app), before);
    assert!(saved(&dir)["layout"]["paging_split"].is_number());
}

#[test]
fn short_terminals_keep_column_drags_and_show_how_to_restore_mouse_capture() {
    let dir = TempDir::new("layout-compact");
    let mut app = arranged_app(&dir);
    let screen = render_app(&app, 80, 24);
    assert!(!screen.contains("memory not tigh╮"), "{screen}");
    let memory = region(&app, Chart::Memory);
    let x = memory.right();
    let y = memory.y + 2;
    drag(&mut app, (x, y), (x - 3, y));
    let screen = render_app(&app, 80, 24);
    assert_eq!(region(&app, Chart::Memory).right(), x - 3);
    assert!(
        screen
            .lines()
            .nth(region(&app, Chart::Generation).y as usize)
            .unwrap()
            .contains("35.5 tok/s"),
        "{screen}"
    );
    app.handle_key(KeyEvent::new(KeyCode::Char('m'), KeyModifiers::NONE));
    assert!(render_app(&app, 80, 24).contains("m enable mouse"));
}

#[test]
fn narrow_prefill_cards_keep_the_rate_and_unit_together() {
    let dir = TempDir::new("layout-prefill");
    let mut app = arranged_app(&dir);
    for (width, rate, label) in [
        (23, 6502, "650.2/s"),
        (20, 16502, "1650.2/s"),
        (32, 6502, "650.2 tok/s"),
    ] {
        app.collector
            .prefill_history
            .push_back(ChartPoint::new(Some(rate), Tone::Green));
        let screen = render_view(width, 5, |frame| {
            app.render_indicator_chart(
                frame,
                frame.area(),
                "prefill",
                &app.collector.prefill_history,
                ChartMetric::Prefill,
            );
        });
        assert!(screen.lines().next().unwrap().contains(label), "{screen}");
    }
}

#[test]
fn saved_request_height_only_changes_when_resized() {
    let dir = TempDir::new("layout-idle");
    let mut app = arranged_app(&dir);
    let arrangement = Arrangement {
        rows: Some([12., 11., 8., 6.]),
        requests_split: Some(0.35),
        ..Default::default()
    };
    app.charts.arrangement.set(arrangement);
    let heights = |app: &App| rows(app).map(|r| r.height);
    render_app(&app, 166, 46);
    assert_eq!(heights(&app), [12, 11, 8, 6]);
    app.collector.operator_history = Default::default();
    let sample = &mut app.collector.current;
    sample.llm_status = "idle".into();
    sample.llm_requests.clear();
    sample.llm_active_requests = Some(0);
    render_app(&app, 166, 46);
    assert_eq!(heights(&app), [12, 11, 8, 6]);
    assert_eq!(app.charts.arrangement.get(), arrangement);
    assert!(app.charts.geometry.get().requests.is_some());
    let edge = rows(&app)[2].bottom() - 1;
    drag(&mut app, (10, edge), (10, edge - 5));
    render_app(&app, 166, 46);
    assert_eq!(heights(&app), [12, 11, 3, 11]);
    assert!(app.charts.geometry.get().requests.is_none());
    for active in [1, 4, 0] {
        app.collector.current.llm_active_requests = Some(active);
        render_app(&app, 166, 46);
        assert_eq!(heights(&app), [12, 11, 3, 11]);
    }
    let mut restored = arranged_app(&dir);
    restored.load_layout();
    render_app(&restored, 166, 46);
    assert_eq!(heights(&restored), [12, 11, 3, 11]);
    let edge = rows(&app)[2].bottom() - 1;
    drag(&mut app, (10, edge), (10, edge + 5));
    render_app(&app, 166, 46);
    assert_eq!(heights(&app), [12, 11, 8, 6]);
    assert_eq!(app.charts.arrangement.get().requests_split, Some(0.35));
}

#[test]
fn unidentified_gpu_keeps_three_aligned_plots_and_the_saved_requests_height() {
    let dir = TempDir::new("gpu-column");
    let mut app = arranged_app(&dir);
    app.collector.current.metal = Default::default();
    app.charts.arrangement.set(Arrangement {
        rows: Some([12., 11., 8., 6.]),
        ..Default::default()
    });
    app.collector.gpu_temperature_seen = true;
    app.collector.gpu_temperature_history = (60..=84)
        .map(|v| ChartPoint::new(Some(v), Tone::Green))
        .collect();
    let screen = render_app(&app, 166, 42);
    if let Some(out) = std::env::var_os("MLXTOP_RENDER_DIR") {
        std::fs::write(std::path::Path::new(&out).join("gpu_stack.txt"), &screen).unwrap();
    }
    let load = region(&app, Chart::Gpu);
    let sensors = region(&app, Chart::GpuPower);
    let requests = region(&app, Chart::Prompt);
    assert_eq!(load.top(), region(&app, Chart::Memory).top(), "{screen}");
    assert_eq!(requests.height, 8);
    assert_eq!(requests.right(), load.left());
    assert_eq!(sensors.left(), load.left());
    assert_eq!(sensors.bottom(), requests.bottom());
    assert_eq!(load.right(), 166);
    let y = |name: &str| screen.lines().position(|s| s.contains(name)).unwrap() as u16;
    assert_eq!(y("GPU power"), sensors.y);
    assert!(y("GPU temperature") > sensors.y);
    assert_eq!(
        app.charts.at(164, y("GPU temperature") + 1),
        Some(Chart::GpuPower)
    );
    for range in [
        load.y..sensors.y,
        sensors.y..y("GPU temperature"),
        y("GPU temperature")..sensors.bottom(),
    ] {
        assert!(
            range.into_iter().any(|r| screen
                .lines()
                .nth(usize::from(r))
                .unwrap()
                .chars()
                .skip(usize::from(load.x))
                .any(|ch| ('\u{2801}'..='\u{28ff}').contains(&ch))),
            "{screen}"
        );
    }
    for p in &mut app.collector.gpu_temperature_history {
        p.value = None;
    }
    let idle = render_app(&app, 166, 42);
    assert!(idle.contains("No reading"), "{idle}");
    assert_eq!(requests, region(&app, Chart::Prompt));
    render_app(&app, 100, 30);
    assert_eq!(region(&app, Chart::Prompt).width, 100);
}

#[test]
fn fresh_overview_and_reset_match_the_reference_layout() {
    let dir = TempDir::new("default-overview");
    let mut app = arranged_app(&dir);
    let check = |app: &App| {
        render_app(app, 166, 42);
        let geometry = app.charts.geometry.get();
        assert_eq!(rows(app).map(|r| r.height), [10, 9, 9, 5]);
        assert_eq!(geometry.columns.unwrap().map(|r| r.width), [67, 46, 53]);
        assert_eq!(geometry.requests.unwrap().map(|r| r.width), [65, 97]);
        let table = region(app, Chart::Gpu);
        assert_eq!(table.width, 166);
        assert_eq!(table.bottom(), region(app, Chart::Memory).top());
        assert_eq!(region(app, Chart::Prompt).width, table.width);
    };
    check(&app);
    app.charts.arrangement.set(Arrangement {
        rows: Some([12., 11., 8., 6.]),
        columns: Some([1., 1., 1.]),
        requests_split: Some(0.5),
        ..Default::default()
    });
    render_app(&app, 166, 42);
    assert_eq!(rows(&app)[2].height, 7);
    app.handle_key(KeyEvent::new(KeyCode::Char('L'), KeyModifiers::SHIFT));
    check(&app);
}
