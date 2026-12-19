use openrage_app::xmltree::explain::LinkKind;
use slint::Model;

use super::support::*;
use crate::test_env::main_window;
use crate::xmlview::LinkAction;

const ENTITY_ROW: i32 = 3;

fn row(key: &str, value: &str, note: &str, link: &str) -> (String, String, String, String) {
    (key.into(), value.into(), note.into(), link.into())
}

#[test]
fn the_summary_of_a_map_counts_its_entities_and_names_its_parent_and_collisions() {
    let ui = main_window();
    let (services, _) = stubs();
    let win = opened_with(&ui, "x/test.ymap", HASHED_MAP, services);
    assert_eq!(win.get_overview_title(), "Map · test map");
    assert_eq!(
        facts(&win),
        [
            ("Entities".to_owned(), "2 (1 high detail, 1 LOD)".to_owned()),
            ("Extents".to_owned(), "6 × 2 × 3 m, from -5, 0, 0 to 1, 2, 3".to_owned()),
            ("Parent map".to_owned(), "parent_map (hash_0000BEEF)".to_owned()),
            ("Physics dictionaries".to_owned(), "test_col".to_owned()),
        ]
    );
}

#[test]
fn the_summary_of_an_archetype_file_counts_its_kinds_and_texture_dictionaries() {
    let ui = main_window();
    let (services, _) = stubs();
    let types = r#"<CMapTypes><name>types</name><archetypes>
        <Item type="CBaseArchetypeDef"><name>a</name><textureDictionary>shared</textureDictionary></Item>
        <Item type="CMloArchetypeDef"><name>shop</name><textureDictionary>shared</textureDictionary></Item>
        <Item type="CTimeArchetypeDef"><name>lamp</name><textureDictionary>lamp_txd</textureDictionary></Item>
    </archetypes></CMapTypes>"#;
    let win = opened_with(&ui, "x/types.ytyp", types, services);
    assert_eq!(win.get_overview_title(), "Archetype file · types");
    assert_eq!(
        facts(&win),
        [
            ("Archetypes".to_owned(), "3 (1 interiors (MLO), 1 time-dependent)".to_owned()),
            ("Texture dictionaries (2)".to_owned(), "shared, lamp_txd".to_owned()),
        ]
    );
}

#[test]
fn hashes_in_tree_labels_show_their_names_with_the_hash() {
    let ui = main_window();
    let (services, _) = stubs();
    let win = opened_with(&ui, "x/test.ymap", HASHED_MAP, services);
    assert_eq!(
        labels(&win),
        [
            "CMapData · test map",
            "Physics dictionaries (1)",
            "Entities (2)",
            "CEntityDef #1 · alpha_tree (hash_0000F00D)",
            "CEntityDef #2 · beta"
        ]
    );
    win.invoke_select(ENTITY_ROW);
    assert_eq!(win.get_node_title(), "CEntityDef #1 · alpha_tree (hash_0000F00D)");
}

#[test]
fn field_rows_explain_hashes_flags_units_and_links() {
    let ui = main_window();
    let (services, _) = stubs();
    let win = opened_with(&ui, "x/test.ymap", HASHED_MAP, services);
    assert_eq!(
        fields(&win),
        [
            row("Name", "test map", "", ""),
            row("Parent", "parent_map", "name of hash_0000BEEF · map", "map"),
            row("Flags", "1572864  (0x180000)", "bits 0x80000 + 0x100000 (no names for them in this file)", ""),
            row("Entities extents min", "-5, 0, 0", "x, y, z in metres", ""),
            row("Entities extents max", "1, 2, 3", "x, y, z in metres", ""),
        ]
    );
    win.invoke_select(ENTITY_ROW);
    assert_eq!(
        fields(&win),
        [
            row("Archetype name", "alpha_tree", "name of hash_0000F00D · model", "model"),
            row("Flags", "16  (0x10)", "bit 0x10 (no names for it in this file)", ""),
            row("Lod dist", "150", "metres", ""),
            row("Lod level", "LODTYPES_DEPTH_HD", "", ""),
            row("Position", "1, 2, 3", "x, y, z in metres", ""),
        ]
    );
    assert!(win.get_fields().iter().next().is_some_and(|f| f.can_open));
}

#[test]
fn flags_given_as_names_are_listed_one_per_line() {
    let ui = main_window();
    let (services, _) = stubs();
    let win = opened_with(&ui, "x/a.ymt", "<CThing><flags>FLAG_A, FLAG_B</flags></CThing>", services);
    assert_eq!(fields(&win), [row("Flags", "FLAG_A\nFLAG_B", "2 flags set", "")]);
}

#[test]
fn a_link_row_hands_its_name_and_kind_to_the_opener() {
    let ui = main_window();
    let (services, calls) = stubs();
    let win = opened_with(&ui, "x/test.ymap", HASHED_MAP, services);
    win.invoke_select(ENTITY_ROW);
    win.invoke_field_action(0, "open".into());
    win.invoke_field_action(0, "show-in-folder".into());
    win.invoke_field_action(0, "search".into());
    let expected = [LinkAction::Open, LinkAction::ShowInFolder, LinkAction::Search]
        .map(|a| (LinkKind::Model, "alpha_tree".to_owned(), a));
    assert_eq!(*calls.borrow(), expected);
    win.invoke_select(1);
    win.invoke_field_action(0, "open".into());
    assert_eq!(calls.borrow().last(), Some(&(LinkKind::PhysicsDictionary, "test_col".to_owned(), LinkAction::Open)));
}

#[test]
fn values_that_name_no_file_and_unknown_actions_open_nothing() {
    let ui = main_window();
    let (services, calls) = stubs();
    let win = opened_with(&ui, "x/test.ymap", HASHED_MAP, services);
    win.invoke_field_action(0, "open".into());
    assert_eq!(win.get_status(), "This value does not name a file.");
    win.invoke_field_action(1, "bogus".into());
    win.invoke_field_action(99, "open".into());
    assert!(calls.borrow().is_empty());
}

#[test]
fn the_tree_filter_finds_a_name_where_only_its_hash_is_written() {
    let ui = main_window();
    let (services, _) = stubs();
    let hash = rage_core::hash::joaat("prop_bench");
    let text = format!(
        "<CMapData><entities><Item type=\"CEntityDef\"><archetypeName>hash_{hash:08X}</archetypeName></Item>\
         <Item type=\"CEntityDef\"><archetypeName>other</archetypeName></Item></entities></CMapData>"
    );
    let win = opened_with(&ui, "x/f.ymap", &text, services);
    win.invoke_filter_edited("PROP_BENCH".into());
    assert_eq!(labels(&win).len(), 3, "{:?}", labels(&win));
}

#[test]
#[cfg_attr(feature = "live-ui", ignore = "windows read at run time copy every row")]
fn names_are_resolved_only_for_what_is_shown() {
    let ui = main_window();
    let (services, count) = counting();
    let items: String = (0..5_000)
        .map(|i| {
            format!(
                "<Item type=\"CEntityDef\"><archetypeName>hash_{i:08X}</archetypeName><lodDist value=\"{i}\" /></Item>"
            )
        })
        .collect();
    let win = opened_with(&ui, "x/big.ymap", &format!("<CMapData><entities>{items}</entities></CMapData>"), services);
    assert_eq!(win.get_nodes().row_count(), 5_002);
    assert!(count.get() < 50, "{} lookups when opening", count.get());
    let before = count.get();
    let nodes = win.get_nodes();
    (0..10).for_each(|i| drop(nodes.row_data(i)));
    assert!(count.get() - before <= 10);
}
