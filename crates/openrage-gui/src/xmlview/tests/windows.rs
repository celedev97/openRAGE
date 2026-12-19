use openrage_app::metadata::Encoding;
use slint::Model;

use super::support::{MAP, xml};
use crate::test_env::{Scratch, main_window};
use crate::xmlview::*;
use crate::{AppWindow, XmlWindow, with_app};

const ROOT: &str = "CMapData · test map";
const ROOT_AND_ITEMS: [&str; 4] = [ROOT, "Entities (2)", "#1 · alpha", "#2 · beta"];

fn opened(ui: &AppWindow, vpath: &str, x: openrage_app::metadata::Xml) -> XmlWindow {
    open(ui, vpath.into(), x);
    newest().expect("an XML window")
}

fn node_labels(win: &XmlWindow) -> Vec<String> {
    let nodes = win.get_nodes();
    (0..nodes.row_count()).filter_map(|i| nodes.row_data(i)).map(|r| r.label.to_string()).collect()
}

fn field_keys(win: &XmlWindow) -> Vec<String> {
    let fields = win.get_fields();
    (0..fields.row_count()).filter_map(|i| fields.row_data(i)).map(|r| r.key.to_string()).collect()
}

#[test]
fn opening_xml_describes_the_file_and_lists_the_root_and_its_children() {
    let ui = main_window();
    let win = opened(&ui, "common/data/map.meta", xml(MAP, Encoding::Text));
    assert_eq!(win.get_heading(), "map.meta");
    assert_eq!(win.get_path(), "common/data/map.meta");
    assert_eq!(win.get_summary(), "XML text · common/data/map.meta");
    assert_eq!(win.get_status(), "4 structures · 12 lines of XML");
    assert_eq!(win.get_cutscene_summary(), "Metadata · stored as XML text · 4 structures · 12 lines of XML");
    assert_eq!(node_labels(&win), ROOT_AND_ITEMS);
    assert_eq!(win.get_lines().row_count(), 12);
    assert!(win.get_plain_text());
    assert!(!win.get_is_map() && !win.get_is_cutscene());
}

#[test]
fn the_root_node_is_selected_and_its_fields_are_shown() {
    let ui = main_window();
    let win = opened(&ui, "map.meta", xml(MAP, Encoding::Text));
    assert_eq!(win.get_selected_node(), 0);
    assert_eq!(win.get_node_title(), ROOT);
    assert_eq!(field_keys(&win), ["Name"]);
    assert_eq!(win.get_fields().row_data(0).map(|r| r.value.to_string()), Some("test map".to_owned()));
}

#[test]
fn unreadable_parts_are_counted_in_the_summaries() {
    let ui = main_window();
    let mut x = xml(MAP, Encoding::Pso);
    x.errors = vec!["a".into(), "b".into()];
    x.root = Some("CMapData".into());
    let win = opened(&ui, "map.ymt", x);
    assert_eq!(win.get_summary(), "2 unreadable parts · PSO · map.ymt");
    assert_eq!(
        win.get_cutscene_summary(),
        "CMapData · stored as PSO · 4 structures · 12 lines of XML · 2 unreadable parts"
    );
    assert!(!win.get_plain_text());
}

#[test]
fn xml_that_cannot_be_parsed_shows_an_error_and_opens_no_window() {
    let ui = main_window();
    open(&ui, "bad.xml".into(), xml("<a><b></a>", Encoding::Text));
    assert!(ui.get_status().starts_with("Cannot read the XML of bad.xml: "), "{}", ui.get_status());
    assert_eq!(ui.get_status_error(), ui.get_status());
    assert!(newest().is_none());
}

#[test]
fn selecting_a_row_shows_the_fields_of_its_node() {
    let ui = main_window();
    let win = opened(&ui, "map.meta", xml(MAP, Encoding::Text));
    assert_eq!(node_labels(&win), ROOT_AND_ITEMS);
    win.invoke_select(2);
    assert_eq!(win.get_selected_node(), 2);
    assert_eq!(win.get_node_title(), "#1 · alpha");
    assert_eq!(field_keys(&win), ["Archetype name", "Flags"]);
    win.invoke_select(99);
    assert_eq!(win.get_node_title(), "#1 · alpha");
}

#[test]
fn toggling_a_row_collapses_it_and_toggling_again_opens_it_and_a_hidden_selection_is_dropped() {
    let ui = main_window();
    let win = opened(&ui, "map.meta", xml(MAP, Encoding::Text));
    win.invoke_select(3);
    win.invoke_toggle(1);
    assert_eq!(node_labels(&win), [ROOT, "Entities (2)"]);
    assert_eq!(win.get_selected_node(), -1);
    win.invoke_toggle(1);
    assert_eq!(node_labels(&win), ROOT_AND_ITEMS);
    assert_eq!(win.get_selected_node(), -1);
    win.invoke_toggle(40);
    assert_eq!(node_labels(&win).len(), 4);
}

#[test]
fn expand_all_opens_every_branch_and_collapse_leaves_the_root_open() {
    let ui = main_window();
    let win = opened(&ui, "map.meta", xml(MAP, Encoding::Text));
    win.invoke_expand_all(false);
    assert_eq!(node_labels(&win), [ROOT, "Entities (2)"]);
    win.invoke_expand_all(true);
    assert_eq!(node_labels(&win), ROOT_AND_ITEMS);
}

#[test]
fn filtering_trims_and_ignores_case_and_clearing_shows_the_tree_again() {
    let ui = main_window();
    let win = opened(&ui, "map.meta", xml(MAP, Encoding::Text));
    win.invoke_filter_edited("  ALPHA ".into());
    assert_eq!(node_labels(&win), [ROOT, "Entities (2)", "#1 · alpha"]);
    assert_eq!(win.get_node_title(), ROOT);
    let nodes = win.get_nodes();
    let hits: Vec<bool> = (0..nodes.row_count()).filter_map(|i| nodes.row_data(i)).map(|r| r.hit).collect();
    assert_eq!(hits, [false, false, true]);
    win.invoke_filter_edited("".into());
    assert_eq!(node_labels(&win), ROOT_AND_ITEMS);
}

#[test]
fn a_filter_without_a_match_empties_the_list() {
    let ui = main_window();
    let win = opened(&ui, "map.meta", xml(MAP, Encoding::Text));
    win.invoke_filter_edited("nothing like this".into());
    assert_eq!(win.get_nodes().row_count(), 0);
    assert_eq!(win.get_selected_node(), -1);
}

#[test]
fn a_map_file_offers_the_3d_view_unless_the_game_is_rdr2() {
    let ui = main_window();
    assert!(opened(&ui, "a/b.ymap", xml(MAP, Encoding::Text)).get_is_map());
    assert!(opened(&ui, "a/b.#MAP", xml(MAP, Encoding::Text)).get_is_map());
    assert!(!opened(&ui, "a/b.ytyp", xml(MAP, Encoding::Text)).get_is_map());
    let dir = Scratch::new("xmlview-rdr2");
    dir.write("RDR2.exe", b"MZ");
    with_app(|a| a.game_dir = Some(dir.path().to_path_buf()));
    assert!(!opened(&ui, "a/c.ymap", xml(MAP, Encoding::Text)).get_is_map());
}

#[test]
fn a_line_action_that_is_unknown_changes_nothing() {
    let ui = main_window();
    let win = opened(&ui, "map.meta", xml(MAP, Encoding::Text));
    let status = win.get_status();
    win.invoke_line_action(0, "unknown".into());
    assert_eq!(win.get_status(), status);
    win.invoke_node_action(0, "unknown".into());
    win.invoke_node_action(99, "copy-xml".into());
    assert_eq!(win.get_status(), status);
}

#[test]
fn the_theme_of_the_main_window_reaches_open_xml_windows() {
    let ui = main_window();
    let win = opened(&ui, "map.meta", xml(MAP, Encoding::Text));
    set_theme(1);
    assert_eq!(win.get_theme_mode(), 1);
    set_accent();
}

#[test]
fn opening_converted_xml_as_text_opens_a_read_only_editor() {
    let ui = main_window();
    let win = opened(&ui, "m/scene.ymt", xml(MAP, Encoding::Pso));
    win.invoke_open_text();
    let editor = crate::editor::newest().expect("an editor window");
    assert_eq!(editor.get_heading(), "scene.ymt (XML)");
    assert_eq!(editor.get_text(), MAP);
    assert_eq!(editor.get_status(), "12 lines · XML converted from PSO");
}

#[test]
fn opening_plain_xml_as_text_reads_the_file_itself() {
    let dir = Scratch::new("xmlview-plain");
    dir.write("plain.xml", MAP.as_bytes());
    let ui = main_window();
    with_app(|a| a.game_dir = Some(dir.path().to_path_buf()));
    let win = opened(&ui, "plain.xml", xml(MAP, Encoding::Text));
    win.invoke_open_text();
    let editor = crate::editor::newest().expect("an editor window");
    assert_eq!(editor.get_path(), "plain.xml");
    assert_eq!(editor.get_text(), MAP);
}

/// A PSO file as Red Dead Redemption 2 has them: a structure with the number 2.5.
fn rdr2_pso() -> Vec<u8> {
    let word = |text: &[u8; 4]| u32::from_be_bytes(*text);
    let fill = word(b"pppp");
    let data = [word(b"PSIN"), 32, fill, fill, 2.5f32.to_bits(), 0, 0, 0];
    let map = [word(b"PMAP"), 40, 1, 0, 0x0001_7070, fill, 0x1234_5678, 16, 0, 16];
    let schema = [word(b"PSCH"), 44, 1, 0x1234_5678, 20, 1, 16, 0, 0x2345_6789, 0x0700_0000, 0];
    [&data[..], &map, &schema].concat().iter().flat_map(|v| v.to_be_bytes()).collect()
}

#[test]
fn rdr2_metadata_opens_as_text_that_can_be_saved() {
    let dir = Scratch::new("xmlview-rdr2");
    dir.write("RDR2.exe", b"");
    dir.write("a.ymt", &rdr2_pso());
    let ui = main_window();
    with_app(|a| a.game_dir = Some(dir.path().to_path_buf()));
    let win = opened(&ui, "a.ymt", crate::read_xml(&ui, "a.ymt").unwrap());
    assert!(win.get_plain_text());
    win.invoke_open_text();
    let editor = crate::editor::newest().expect("an editor window");
    assert_eq!(editor.get_locked_reason(), "");
    assert!(
        editor.get_status().ends_with("XML of a PSO file, saved back in its own format"),
        "{}",
        editor.get_status()
    );
    let doc = as_document("a.ymt".into(), crate::read_xml(&ui, "a.ymt").unwrap()).unwrap();
    let saved = doc.save_bytes(&doc.text.replace("2.5", "7")).unwrap();
    assert_eq!(saved[16..20], 7f32.to_be_bytes());
}
