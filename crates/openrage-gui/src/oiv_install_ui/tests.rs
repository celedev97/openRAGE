use i_slint_backend_testing::ElementHandle;
use openrage_app::oiv::install::Step;
use slint::Model as _;

use super::*;
use crate::util::test_support::*;

fn step(action: &'static str, target: &str) -> Step {
    Step { action, target: target.to_owned(), detail: String::new() }
}

fn metadata() -> Metadata {
    Metadata { name: " Forests ".into(), version: "5.7".into(), author: "Someone".into(), ..Metadata::default() }
}

fn report() -> Report {
    Report {
        steps: vec![
            step("Add", "x64e.rpf/levels/a.ymap"),
            step("Replace", "update/update.rpf/common/data/x.meta"),
            step("Add", "x64e.rpf/levels/b.ymap"),
            step("Create", "readme.txt"),
        ],
        warnings: vec!["defragmentation of x64e.rpf skipped (only saves disk space)".into()],
        blockers: vec!["archive x64a.rpf does not exist".into()],
    }
}

#[test]
fn a_target_is_split_at_its_top_level_archive() {
    assert_eq!(split_target("x64e.rpf/levels/a.ymap"), ("x64e.rpf".into(), "levels/a.ymap".into()));
    assert_eq!(split_target("update\\update.rpf/common/x.meta"), ("update/update.rpf".into(), "common/x.meta".into()));
    assert_eq!(split_target("readme.txt"), (String::new(), "readme.txt".into()));
    assert_eq!(split_target("x64e.rpf"), ("x64e.rpf".into(), String::new()));
}

#[test]
fn what_the_tool_complains_about_is_sorted_into_cases() {
    let kind = |t: &str, b: bool| {
        let p = classify(t, b);
        (p.kind, p.subject, p.blocker)
    };
    assert_eq!(kind("the package lacks content file \"a/b.dat\"", true), (1, "a/b.dat".into(), true));
    assert_eq!(kind("archive type RPF8 is not supported for GTA V", true), (2, "RPF8".into(), true));
    assert_eq!(kind("archive x64e.rpf does not exist", true), (3, "x64e.rpf".into(), true));
    assert_eq!(kind("text file common/x.txt does not exist", true), (4, "common/x.txt".into(), true));
    assert_eq!(kind("XML file common/x.meta does not exist", true), (5, "common/x.meta".into(), true));
    assert_eq!(kind("x64e.rpf/a.xml: XPath /A/B[@x='1'] selects nothing", true), (6, "x64e.rpf/a.xml".into(), true));
    assert_eq!(kind("defragmentation of x64e.rpf skipped (only saves disk space)", false).0, 10);
    assert_eq!(kind("a.rpf/b does not exist; nothing to delete", false), (11, "a.rpf/b".into(), false));
    assert_eq!(kind("x.dll: game files are never deleted; skipped", false), (12, "x.dll".into(), false));
    let other = classify("something new", true);
    assert_eq!((other.kind, other.technical.as_str()), (0, "something new"));
}

#[test]
fn the_changes_are_grouped_by_archive_and_the_problems_keep_their_order() {
    let o = offer(&metadata(), &report());
    assert_eq!((o.name.as_str(), o.version.as_str()), ("Forests", "5.7"));
    let archives: Vec<_> = o.groups.iter().map(|g| (g.archive.as_str(), g.changes.len())).collect();
    assert_eq!(archives, [("x64e.rpf", 2), ("update/update.rpf", 1), ("", 1)]);
    assert_eq!(o.changes(), 4);
    assert_eq!(o.kinds(), [2, 1, 0, 0, 1, 0]);
    assert_eq!(o.blockers(), 1);
    assert_eq!(o.problems.iter().map(|p| (p.blocker, p.kind)).collect::<Vec<_>>(), [(true, 3), (false, 10)]);
}

#[test]
fn archives_start_folded_unless_there_is_only_one() {
    let many = State::new(offer(&metadata(), &report()));
    let rows: Vec<_> = view(&many).rows.iter().map(|r| (r.heading, r.count)).collect();
    assert_eq!(rows, [(true, 2), (true, 1), (true, 1)]);
    let mut one = State::new(offer(
        &metadata(),
        &Report { steps: vec![step("Add", "x64e.rpf/a"), step("Add", "x64e.rpf/b")], ..Report::default() },
    ));
    assert_eq!(view(&one).rows.row_count(), 3, "the archive and its two changes");
    one.toggle(0);
    assert_eq!(view(&one).rows.row_count(), 1);
}

#[test]
fn the_stages_map_to_the_views_stage() {
    let mut s = State::new(offer(&metadata(), &Report::default()));
    assert_eq!(view(&s).stage, 0);
    s.stage = Stage::Installing;
    assert_eq!(view(&s).stage, 1);
    s.stage = Stage::Done { seconds: "1.5".into() };
    let v = view(&s);
    assert_eq!((v.stage, v.seconds.as_str()), (2, "1.5"));
    s.stage = Stage::Failed { error: "disk full".into(), kept: 3 };
    let v = view(&s);
    assert_eq!((v.stage, v.error.as_str(), v.kept), (3, "disk full", 3));
}

/// The window with `state` shown at `size`, and where the Install button and the window's bottom are.
fn button_in_window(stage: Stage, size: (f32, f32), scale: f32) -> (f32, f32, f32) {
    install_app(None);
    let ui = headless();
    let mut state = State::new(offer(&metadata(), &report()));
    state.offer.problems.clear();
    state.stage = stage;
    show(&ui, state.offer.clone());
    with_state(|s| s.stage = state.stage.clone());
    refresh();
    let win = window().expect("the install window");
    win.global::<Theme>().set_text_scale(scale);
    win.window().set_size(slint::LogicalSize::new(size.0, size.1));
    let found = ElementHandle::find_by_element_id(&win, "OivInstallWindow::install-button").next();
    let button = found.expect("the Install button");
    let bottom = button.absolute_position().y + button.size().height;
    let result = (button.absolute_position().x + button.size().width, bottom, size.1);
    let _ = win.hide();
    result
}

#[test]
fn the_buttons_stay_inside_a_small_window_and_with_larger_text() {
    for (size, scale) in [((560.0, 440.0), 1.0), ((560.0, 440.0), 1.15), ((900.0, 700.0), 1.15)] {
        let (right, bottom, height) = button_in_window(Stage::Preview, size, scale);
        assert!(bottom <= height, "the Install button ends at {bottom} in a window {height} high");
        assert!(right <= size.0, "and at {right} of {}", size.0);
    }
}

#[test]
fn showing_a_package_opens_the_window_on_its_overview() {
    install_app(None);
    let ui = headless();
    show(&ui, offer(&metadata(), &report()));
    let win = window().expect("the window");
    assert_eq!(win.get_tab(), 0);
    let v = win.get_view();
    assert_eq!((v.stage, v.blockers, v.changes, v.archives), (0, 1, 4, 3));
    set_result(Stage::Failed { error: "nope".into(), kept: 0 });
    assert_eq!(win.get_view().stage, 3);
    action(&ui, "again", 0);
    assert_eq!(win.get_view().stage, 0);
    action(&ui, "close", 0);
    assert!(with_state(|_| ()).is_none());
}
