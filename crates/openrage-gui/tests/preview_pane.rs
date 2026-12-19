//! UI tests with Slint's testing backend (no display needed): the pane on the right with what is selected.

use openrage_ui::AppWindow;

use i_slint_backend_testing::ElementHandle;
use slint::platform::{PointerEventButton, WindowEvent};
use slint::{ComponentHandle, LogicalPosition, LogicalSize};

const SIZE: LogicalSize = LogicalSize::new(1400.0, 900.0);
const TIME: &str = "0:00.0 / 0:00.1";

fn window() -> AppWindow {
    i_slint_backend_testing::init_no_event_loop();
    let ui = AppWindow::new().expect("the main window builds");
    slint::select_bundled_translation("en").expect("English source language");
    ui.window().set_size(SIZE);
    ui.show().expect("the window shows");
    ui
}

fn labelled(ui: &AppWindow, label: &str) -> ElementHandle {
    let mut found = ElementHandle::find_by_accessible_label(ui, label);
    found.next().unwrap_or_else(|| panic!("no element {label:?}"))
}

/// Left and right edge, top and bottom edge.
fn edges(e: &ElementHandle) -> [f32; 4] {
    let (pos, size) = (e.absolute_position(), e.size());
    [pos.x, pos.x + size.width, pos.y, pos.y + size.height]
}

#[test]
fn hiding_the_pane_leaves_the_status_bar_in_the_window() {
    let ui = window();
    ui.set_status("Ready".into());
    ui.set_info_path("x64e.rpf/models/cdimages/componentpeds_a_c.rpf/a_c_coyote.ydd".repeat(3).into());
    for shown in [true, false] {
        ui.set_preview_visible(shown);
        let [_, _, _, bottom] = edges(&labelled(&ui, "Ready"));
        assert!(bottom <= SIZE.height, "pane shown: {shown}, the status bar ends at {bottom}");
    }
}

#[test]
fn the_player_fits_the_pane_however_narrow_it_is() {
    let ui = window();
    ui.set_audio_mode(true);
    ui.set_audio_time(TIME.into());
    // The splitter between the list and the pane is the last one.
    let splitter = || ElementHandle::find_by_element_type_name(&ui, "Splitter").last().expect("the pane's splitter");
    for _ in 0..8 {
        let ([_, save_end, ..], [_, _, time_top, _]) =
            (edges(&labelled(&ui, "Save WAV…")), edges(&labelled(&ui, TIME)));
        assert!(save_end <= SIZE.width - 8.0, "the last button ends at {save_end}");
        let stop = edges(&labelled(&ui, "Stop"));
        let [time_start, time_end, ..] = edges(&labelled(&ui, TIME));
        let beside = time_start >= stop[1] && time_end <= edges(&labelled(&ui, "Save WAV…"))[0];
        assert!(beside || time_top >= stop[3], "the time lies over the buttons: {time_start}–{time_end}, {time_top}");

        let [left, right, top, bottom] = edges(&splitter());
        let at = LogicalPosition::new((left + right) / 2.0, (top + bottom) / 2.0);
        let to = LogicalPosition::new(at.x + 25.0, at.y);
        ui.window().dispatch_event(WindowEvent::PointerMoved { position: at });
        ui.window().dispatch_event(WindowEvent::PointerPressed { position: at, button: PointerEventButton::Left });
        ui.window().dispatch_event(WindowEvent::PointerMoved { position: to });
        ui.window().dispatch_event(WindowEvent::PointerReleased { position: to, button: PointerEventButton::Left });
    }
    let [left, right, ..] = edges(&splitter());
    assert!((left + right) / 2.0 > SIZE.width - 300.0, "the pane was made narrow");
}
