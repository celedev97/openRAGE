use rage_formats::drawable::{Drawable, Mesh};

use super::*;
use crate::models::LoadedModel;

fn near(a: f32, b: f32) -> bool {
    (a - b).abs() < 1e-4
}

fn types(items: &str) -> String {
    format!("<CMapTypes><archetypes>{items}</archetypes></CMapTypes>")
}

#[test]
fn archetype_names_are_trimmed_and_lower_case_and_an_empty_dictionary_is_none() {
    let xml = types(
        "<Item type=\"CBaseArchetypeDef\"><name> Prop_Chair </name><textureDictionary> TX_Chair </textureDictionary></Item>\
         <Item type=\"CBaseArchetypeDef\"><name>prop_b</name><textureDictionary>  </textureDictionary></Item>",
    );
    let a = read_ytyp(&xml);
    assert_eq!(a[0].0, "prop_chair");
    assert_eq!(a[0].1.textures.as_deref(), Some("tx_chair"));
    assert_eq!((a[1].0.as_str(), a[1].1.textures.clone()), ("prop_b", None));
    assert!(a.iter().all(|(_, a)| a.interior.is_empty()));
}

#[test]
fn an_archetype_without_a_name_is_skipped() {
    let a = read_ytyp(&types("<Item><textureDictionary>x</textureDictionary></Item><Item><name>ok</name></Item>"));
    assert_eq!(a.len(), 1);
    assert_eq!(a[0].0, "ok");
}

#[test]
fn an_interior_holds_its_own_entities_and_those_of_its_entity_sets() {
    let entity = |name: &str, x: i32| {
        format!(
            "<Item><archetypeName>{name}</archetypeName><position x=\"{x}\" y=\"0\" z=\"0\" />\
             <rotation x=\"0\" y=\"0\" z=\"0\" w=\"1\" /></Item>"
        )
    };
    let xml = types(&format!(
        "<Item type=\"CMloArchetypeDef\"><name>int_a</name><entities>{}</entities>\
         <entitySets><Item><entities>{}{}</entities></Item><Item><entities>{}</entities></Item></entitySets></Item>",
        entity("wall", 1),
        entity("sofa", 2),
        "<Item><archetypeName>no_position</archetypeName></Item>",
        entity("lamp", 3),
    ));
    let a = read_ytyp(&xml);
    let inside: Vec<(&str, f32)> = a[0].1.interior.iter().map(|o| (o.archetype.as_str(), o.position[0])).collect();
    assert_eq!(inside, [("wall", 1.0), ("sofa", 2.0), ("lamp", 3.0)]);
    assert_eq!(a[0].1.interior[0].rotation, [0.0, 0.0, 0.0, 1.0]);
}

#[test]
fn only_interiors_have_objects_inside() {
    let xml = types(
        "<Item type=\"CBaseArchetypeDef\"><name>a</name><entities><Item><archetypeName>x</archetypeName>\
         <position x=\"0\" y=\"0\" z=\"0\" /><rotation x=\"0\" y=\"0\" z=\"0\" w=\"1\" /></Item></entities></Item>",
    );
    assert!(read_ytyp(&xml)[0].1.interior.is_empty());
}

#[test]
fn damaged_or_unexpected_type_files_have_no_archetypes() {
    assert!(read_ytyp("").is_empty());
    assert!(read_ytyp("<CMapTypes><archetypes><Item>").is_empty());
    assert!(read_ytyp("<CMapTypes />").is_empty());
    assert!(read_ytyp("<!DOCTYPE a [<!ENTITY b \"c\">]><a><archetypes /></a>").is_empty());
}

#[test]
fn map_extents_need_both_corners_with_numbers() {
    let min = "<streamingExtentsMin x=\"1\" y=\"2\" z=\"3\" />";
    assert!(ymap_extents(&format!("<CMapData>{min}</CMapData>")).is_none());
    let bad = "<streamingExtentsMax x=\"1\" y=\"two\" z=\"3\" />";
    assert!(ymap_extents(&format!("<CMapData>{min}{bad}</CMapData>")).is_none());
    assert!(ymap_extents("not xml").is_none());
}

fn entity(extra: &str, name: &str, lod: &str) -> String {
    format!(
        "<Item type=\"CEntityDef\"><archetypeName>{name}</archetypeName><lodLevel>{lod}</lodLevel>\
         <position x=\"1\" y=\"2\" z=\"3\" /><rotation x=\"0\" y=\"0\" z=\"0\" w=\"1\" />{extra}</Item>"
    )
}

fn map(items: &[String]) -> String {
    format!("<CMapData><entities>{}</entities></CMapData>", items.concat())
}

#[test]
fn an_entity_is_placed_with_its_scales_and_conjugated_rotation() {
    let item = "<Item type=\"CEntityDef\"><archetypeName>Rock</archetypeName><lodLevel>LODTYPES_DEPTH_HD</lodLevel>\
        <position x=\"5\" y=\"6\" z=\"7\" /><rotation x=\"0\" y=\"0\" z=\"0.70710677\" w=\"0.70710677\" />\
        <scaleXY value=\"2\" /><scaleZ value=\"3\" /></Item>";
    let all = map_entities(&World::default(), &map(&[item.to_owned()]));
    let t = all[0].placed.transform;
    assert_eq!(all[0].placed.archetype, "rock");
    assert_eq!((t[12], t[13], t[14]), (5.0, 6.0, 7.0));
    // The file's rotation is inverted: a quarter turn the other way round.
    assert!(near(t[0], 0.0) && near(t[1], -2.0), "{t:?}");
    assert!(near(t[4], 2.0) && near(t[5], 0.0), "{t:?}");
    assert!(near(t[10], 3.0));
}

#[test]
fn an_entity_without_scale_is_not_scaled() {
    let all = map_entities(&World::default(), &map(&[entity("", "a", "LODTYPES_DEPTH_HD")]));
    let t = all[0].placed.transform;
    assert!(near(t[0], 1.0) && near(t[5], 1.0) && near(t[10], 1.0));
}

#[test]
fn only_the_high_detail_levels_are_high_detail() {
    let levels = ["LODTYPES_DEPTH_HD", "LODTYPES_DEPTH_ORPHANHD", "LODTYPES_DEPTH_LOD", "LODTYPES_DEPTH_SLOD1", ""];
    let items: Vec<String> = levels.iter().map(|l| entity("", "a", l)).collect();
    let flags: Vec<bool> = map_entities(&World::default(), &map(&items)).iter().map(|e| e.high_detail).collect();
    assert_eq!(flags, [true, true, false, false, false]);
}

#[test]
fn entities_missing_a_name_position_or_rotation_are_skipped() {
    let items = [
        "<Item><lodLevel>LODTYPES_DEPTH_HD</lodLevel><position x=\"1\" y=\"1\" z=\"1\" />\
         <rotation x=\"0\" y=\"0\" z=\"0\" w=\"1\" /></Item>"
            .to_owned(),
        "<Item><archetypeName>a</archetypeName><rotation x=\"0\" y=\"0\" z=\"0\" w=\"1\" /></Item>".to_owned(),
        "<Item><archetypeName>b</archetypeName><position x=\"1\" y=\"1\" z=\"1\" /></Item>".to_owned(),
        entity("", "kept", "LODTYPES_DEPTH_HD"),
    ];
    let all = map_entities(&World::default(), &map(&items));
    assert_eq!(all.len(), 1);
    assert_eq!(all[0].placed.archetype, "kept");
}

#[test]
fn a_map_without_entities_or_with_damaged_xml_has_none() {
    assert!(map_entities(&World::default(), "<CMapData />").is_empty());
    assert!(map_entities(&World::default(), "<CMapData><entities>").is_empty());
    assert!(map_entities(&World::default(), "").is_empty());
}

fn room() -> World {
    let mut world = World::default();
    let object = InteriorObject { archetype: "wall".into(), position: [1.0, 0.0, 0.0], rotation: [0.0, 0.0, 0.0, 1.0] };
    world.archetypes.insert(
        "int_room".into(),
        Archetype { textures: None, drawables: None, shadow_proxy: false, interior: vec![object] },
    );
    world
}

/// The instance of an interior `name` at `at`, turned by `q` (z and w) about the upright axis.
fn instance(name: &str, at: [f32; 3], q: [f32; 2]) -> String {
    format!(
        "<Item type=\"CMloInstanceDef\"><archetypeName>{name}</archetypeName><lodLevel>LODTYPES_DEPTH_HD</lodLevel>\
         <position x=\"{}\" y=\"{}\" z=\"{}\" /><rotation x=\"0\" y=\"0\" z=\"{}\" w=\"{}\" /></Item>",
        at[0], at[1], at[2], q[0], q[1]
    )
}

/// A quarter turn to the left about the upright axis (z and w).
const QUARTER: [f32; 2] = [std::f32::consts::FRAC_1_SQRT_2, std::f32::consts::FRAC_1_SQRT_2];

#[test]
fn interior_objects_turn_with_their_instance() {
    let all = map_entities(&room(), &map(&[instance("int_room", [10.0, 20.0, 30.0], QUARTER)]));
    assert_eq!(all.len(), 1);
    assert!(all[0].in_interior && all[0].high_detail);
    let t = all[0].placed.transform;
    // An instance is turned as its rotation says, not the other way round as entities are.
    assert!(near(t[12], 10.0) && near(t[13], 21.0) && near(t[14], 30.0), "{t:?}");
    assert!(near(t[0], 0.0) && near(t[1], 1.0), "{t:?}");
}

#[test]
fn an_object_inside_a_turned_interior_has_its_own_rotation_inverted() {
    let mut world = room();
    world.archetypes.get_mut("int_room").unwrap().interior[0].rotation = [0.0, 0.0, QUARTER[0], QUARTER[1]];
    let t = map_entities(&world, &map(&[instance("int_room", [0.0; 3], QUARTER)]))[0].placed.transform;
    assert!(near(t[0], 1.0) && near(t[5], 1.0), "the two quarter turns undo each other: {t:?}");
}

#[test]
fn pieces_of_a_tunnel_meet_at_their_ends() {
    // A bend from its place (0, 0) to its other end at (2, 3), and a straight piece of 5 going on to the left.
    let end = |position| InteriorObject { archetype: "end".into(), position, rotation: [0.0, 0.0, 0.0, 1.0] };
    let mut world = World::default();
    for (name, to) in [("bend", [2.0, 3.0, 0.0]), ("straight", [0.0, 5.0, 0.0])] {
        world
            .archetypes
            .insert(name.into(), Archetype { interior: vec![end([0.0; 3]), end(to)], ..Archetype::default() });
    }
    // Turned a quarter to the left the bend ends at (-3, 2): there the next piece starts.
    let items = [instance("bend", [0.0; 3], QUARTER), instance("straight", [-3.0, 2.0, 0.0], QUARTER)];
    let at: Vec<[f32; 2]> =
        map_entities(&world, &map(&items)).iter().map(|e| [e.placed.transform[12], e.placed.transform[13]]).collect();
    assert!((0..2).all(|k| near(at[1][k], at[2][k])), "{at:?}");
    assert!(near(at[3][0], -8.0) && near(at[3][1], 2.0), "{at:?}");
}

/// The flags of an entity as a map file writes them.
fn flags(bits: &[u32]) -> String {
    format!("<flags value=\"{}\" />", bits.iter().fold(0u32, |all, bit| all | 1 << bit))
}

/// What is there only for shadows, reflections, those in water and the mirror, and what is seen as itself:
/// the bits of their flags.
const HELPERS: [&[u32]; 5] = [&[19, 20, 23, 24], &[19, 20, 25], &[27], &[19, 20, 29], &[22, 27, 29]];
const SEEN: [&[u32]; 5] = [&[], &[19, 20], &[22, 24, 26, 28], &[19, 20, 24, 29], &[0, 1, 6]];

#[test]
fn copies_made_for_shadows_reflections_and_mirrors_are_not_placed() {
    for (bits, seen) in HELPERS.iter().map(|b| (b, 0)).chain(SEEN.iter().map(|b| (b, 1))) {
        for lod in ["LODTYPES_DEPTH_ORPHANHD", "LODTYPES_DEPTH_LOD"] {
            let all = map_entities(&World::default(), &map(&[entity(&flags(bits), "wall", lod)]));
            assert_eq!(all.len(), seen, "bits {bits:?} at {lod}");
        }
    }
}

#[test]
fn a_copy_left_out_keeps_its_number_among_the_entities() {
    let items = [entity(&flags(&[25]), "copy", "LODTYPES_DEPTH_LOD"), entity("", "wall", "LODTYPES_DEPTH_LOD")];
    let (entities, links) = map_file(&World::default(), &map(&items));
    assert_eq!((entities.len(), entities[0].index, links.entities.len()), (1, 1, 2));
}

#[test]
fn interiors_hold_no_copies_made_for_reflections() {
    let object = |name: &str, bits: &[u32]| entity(&flags(bits), name, "LODTYPES_DEPTH_ORPHANHD");
    let xml = types(&format!(
        "<Item type=\"CMloArchetypeDef\"><name>tunnel</name><entities>{}{}{}</entities>\
         <entitySets><Item><entities>{}</entities></Item></entitySets></Item>",
        object("tunnel_shell", &[19, 20]),
        object("tunnel_reflect", &[19, 20, 25]),
        object("barber_shell", &[19, 20, 24, 29]),
        object("tunnel_shadowbox", &[23, 24]),
    ));
    let a = read_ytyp(&xml);
    let inside: Vec<&str> = a[0].1.interior.iter().map(|o| o.archetype.as_str()).collect();
    assert_eq!(inside, ["tunnel_shell", "barber_shell"]);
}

/// Archetypes as a file writes them: a hull marked as a shadow proxy, and a wall with every other flag.
fn hull_and_wall() -> World {
    let archetype = |name: &str, flags: u32| {
        format!("<Item type=\"CBaseArchetypeDef\"><flags value=\"{flags}\" /><name>{name}</name></Item>")
    };
    let list = archetype("hull", 1 << 11 | 1 << 29) + &archetype("wall", !(1 << 11));
    World { archetypes: read_ytyp(&types(&list)).into_iter().collect(), ..World::default() }
}

#[test]
fn hulls_that_only_cast_shadows_are_not_placed() {
    let mut world = hull_and_wall();
    let object =
        |name: &str| InteriorObject { archetype: name.into(), position: [0.0; 3], rotation: [0.0, 0.0, 0.0, 1.0] };
    world
        .archetypes
        .insert("tunnel".into(), Archetype { interior: vec![object("hull"), object("wall")], ..Archetype::default() });
    // On the map as inside an interior, though nothing in the entities tells them apart.
    let items = [
        entity("", "hull", "LODTYPES_DEPTH_HD"),
        entity("", "wall", "LODTYPES_DEPTH_HD"),
        instance("tunnel", [5.0; 3], QUARTER),
    ];
    let all = map_entities(&world, &map(&items));
    let names: Vec<(&str, bool)> = all.iter().map(|e| (e.placed.archetype.as_str(), e.in_interior)).collect();
    assert_eq!(names, [("wall", false), ("wall", true)]);
}

#[test]
fn the_cache_keeps_which_archetypes_are_shadow_hulls() {
    let read = read_cache(&cache_text(&hull_and_wall(), None), Some(None)).unwrap();
    assert!(read.archetypes["hull"].shadow_proxy && !read.archetypes["wall"].shadow_proxy);
}

#[test]
fn flags_written_as_a_negative_number_are_read_too() {
    let all = map_entities(
        &World::default(),
        &map(&[entity("<flags value=\"-1\" />", "a", "LODTYPES_DEPTH_HD"), entity("<flags value=\"?\" />", "b", "")]),
    );
    assert_eq!(all.iter().map(|e| e.placed.archetype.as_str()).collect::<Vec<_>>(), ["b"]);
}

#[test]
fn an_instance_of_an_interior_nobody_described_places_nothing() {
    let item = entity("", "unknown_room", "LODTYPES_DEPTH_HD").replace("CEntityDef", "CMloInstanceDef");
    assert!(map_entities(&room(), &map(&[item])).is_empty());
}

#[test]
fn an_ordinary_entity_of_an_interior_archetype_is_expanded_too() {
    let all = map_entities(&room(), &map(&[entity("", "int_room", "LODTYPES_DEPTH_HD")]));
    assert_eq!(all.len(), 1);
    assert_eq!(all[0].placed.archetype, "wall");
    assert!(all[0].in_interior);
}

#[test]
fn scenes_leave_out_proxies_stand_ins_and_unnamed_archetypes() {
    assert!(shown_in_scenes("prop_chair"));
    assert!(!shown_in_scenes("dt1_proxy_01"));
    assert!(!shown_in_scenes("dt1_01_lod"));
    assert!(!shown_in_scenes("hash_1234ABCD"));
}

#[test]
fn a_scene_of_stand_ins_only_keeps_the_named_ones() {
    let xml = map(&[entity("", "dt1_lod_a", "LODTYPES_DEPTH_LOD"), entity("", "hash_00000001", "LODTYPES_DEPTH_LOD")]);
    let shown: Vec<String> = scene_entities(&World::default(), &xml).into_iter().map(|p| p.archetype).collect();
    assert_eq!(shown, ["dt1_lod_a"]);
}

#[test]
fn a_detailed_scene_leaves_out_unnamed_proxies_and_stand_ins() {
    let xml = map(&[
        entity("", "tree", "LODTYPES_DEPTH_HD"),
        entity("", "tree_proxy", "LODTYPES_DEPTH_HD"),
        entity("", "hash_00000001", "LODTYPES_DEPTH_ORPHANHD"),
        entity("", "tree_lod", "LODTYPES_DEPTH_LOD"),
    ]);
    let shown: Vec<String> = scene_entities(&World::default(), &xml).into_iter().map(|p| p.archetype).collect();
    assert_eq!(shown, ["tree"]);
}

#[test]
fn cache_lines_hold_space_separated_numbers() {
    assert_eq!(floats::<3>("1 2.5 -3"), Some([1.0, 2.5, -3.0]));
    assert_eq!(floats::<4>("0 0 0 1"), Some([0.0, 0.0, 0.0, 1.0]));
    assert_eq!(floats::<3>("1 2"), None);
    assert_eq!(floats::<3>("1 2 3 4"), None);
    assert_eq!(floats::<3>(""), None);
}

#[test]
fn the_cache_header_names_the_format_and_the_index_state() {
    assert_eq!(cache_header(Some(1234)), "openrage-world 8\t1234");
    assert_eq!(cache_header(None), "openrage-world 8\t0");
}

fn model_with_triangle() -> LoadedModel {
    let mesh = Mesh {
        positions: vec![[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 2.0, 0.0]],
        indices: vec![0, 1, 2],
        ..Default::default()
    };
    LoadedModel::from_drawables(vec![("t".into(), Drawable { meshes: vec![mesh], ..Default::default() })])
}

fn at(x: f32) -> Mat4 {
    math::from_trs([x, 0.0, 0.0], [0.0, 0.0, 0.0, 1.0], [1.0; 3])
}

#[test]
fn scene_bounds_cover_every_placement_of_every_shown_model() {
    let model = model_with_triangle();
    let look = model.default_look();
    let placements = [at(10.0), at(20.0)];
    let bounds = scene_bounds(&[(&model, &look, &placements)]).unwrap();
    assert_eq!(bounds, ([10.0, 0.0, 0.0], [21.0, 2.0, 0.0]));
}

#[test]
fn scene_bounds_ignore_hidden_models_and_empty_scenes() {
    let model = model_with_triangle();
    let mut hidden = model.default_look();
    hidden.parts = vec![false];
    assert!(scene_bounds(&[(&model, &hidden, &[at(0.0)])]).is_none());
    assert!(scene_bounds(&[]).is_none());
    let look = model.default_look();
    assert!(scene_bounds(&[(&model, &look, &[])]).is_none());
}

#[test]
fn lists_of_instances_place_their_model_once_for_each() {
    let xml = r#"<CMapData>
 <entities>
  <Item type="CEntityDef">
   <archetypeName>house</archetypeName>
   <position x="1" y="2" z="3" />
   <rotation x="0" y="0" z="0" w="1" />
   <lodLevel>LODTYPES_DEPTH_ORPHANHD</lodLevel>
  </Item>
 </entities>
 <instancedData>
  <PropInstanceList itemType="rage__fwPropInstanceListDef">
   <Item>
    <archetypeName>p_tree</archetypeName>
    <lodDist value="600" />
    <InstanceList itemType="rage__fwPropInstanceListDef__InstanceData">
     <Item>
      <InstMat>
       0, 2, 0, 10
       -2, 0, 0, 20
       0, 0, 2, 30
      </InstMat>
     </Item>
     <Item>
      <InstMat>
       1, 0, 0, 11
       0, 1, 0, 21
      </InstMat>
     </Item>
     <Item>
      <InstMat>
       1, 0, 0, 12
       0, 1, 0, 22
       0, 0, 1, 32
      </InstMat>
     </Item>
    </InstanceList>
   </Item>
  </PropInstanceList>
 </instancedData>
</CMapData>"#;
    let (entities, links) = map_file(&World::default(), xml);
    // Only the entity is one that others can name as their parent.
    assert_eq!(links.entities.len(), 1);
    let trees: Vec<&MapEntity> = entities.iter().filter(|e| e.placed.archetype == "p_tree").collect();
    // The one with a row missing is left out.
    assert_eq!(trees.len(), 2);
    assert!(trees.iter().all(|t| t.high_detail && !t.has_parent && t.lod_dist == 600.0));
    assert!(trees.iter().all(|t| links.entities.get(t.index).is_none()));
    // A row is an axis of the model, twice as large here, then a coordinate.
    let m = trees[0].placed.transform;
    assert_eq!((m[..4].to_vec(), m[4..8].to_vec()), (vec![0.0, 2.0, 0.0, 0.0], vec![-2.0, 0.0, 0.0, 0.0]));
    assert_eq!(m[12..], [10.0, 20.0, 30.0, 1.0]);
    assert_eq!(trees[1].placed.transform[12..15], [12.0, 22.0, 32.0]);
}

/// An index of its own in memory: each test's, whatever the others do.
fn index_in_memory() -> rage_index::Index {
    rage_index::Index::open(Path::new(":memory:")).unwrap()
}

/// Indexes a folder of this crate's source as the game's: its files are loose
/// files, named by their stems.
fn update(index: &mut rage_index::Index, folder: &str) {
    let game = Path::new(env!("CARGO_MANIFEST_DIR")).join("src").join(folder);
    let cancel = std::sync::atomic::AtomicBool::new(false);
    index.update(&game, None, &cancel, &mut |_| {}).unwrap();
}

#[test]
fn a_world_read_while_the_index_is_first_built_is_not_cached() {
    let mut index = index_in_memory();
    // Opened, but its first update has not run to its end.
    assert_eq!(index_state_of(&index), IndexState::Building);
    assert_eq!(IndexState::Building.cache_stamp(), None);
    update(&mut index, "world");
    let IndexState::Built(changed) = index_state_of(&index) else { panic!("the index is built") };
    assert!(changed.is_some());
    assert_eq!(IndexState::Built(changed).cache_stamp(), Some(changed));
    // Without an index the world is cached as one of no index, which a built one replaces.
    assert_eq!(IndexState::Missing.cache_stamp(), Some(None));
    // Built while the world was read: the world has the names of before.
    assert_eq!(IndexState::Building.stamp_until(IndexState::Built(changed)), None);
    assert_eq!(IndexState::Built(Some(1)).stamp_until(IndexState::Built(Some(2))), None);
    assert_eq!(IndexState::Built(changed).stamp_until(IndexState::Built(changed)), Some(changed));
}

#[test]
fn the_names_of_the_index_are_read_again_as_it_grows_even_when_others_are_known() {
    // The only test that makes names known from an index: they would share its key.
    let mut index = index_in_memory();
    rage_formats::names::register(["zz_openrage_known_elsewhere"]);
    register_names_from(&index);
    // It grows (here: a whole update), and its names are read again.
    update(&mut index, "gta6");
    register_names_from(&index);
    let hash = rage_core::hash::joaat("skins");
    assert_eq!(rage_formats::names::value(hash), "skins");
}
