use rage_core::hash::joaat;
use rage_formats::drawable::Mesh;

use super::*;

/// One colour: its name, value (ABGR), layer and slot.
fn colour(name: &str, abgr: u32, layer: u8, slot: u8) -> String {
    format!(
        r#"<Item><hash_ACEC22BE value="{name}" /><hash_F4E53011 value="{abgr}" /><hash_3DBCF2F4 value="{layer}" /><hash_AADEB53E value="{slot}" /></Item>"#
    )
}

fn xml() -> String {
    let surface = "0xF574261B";
    let other = "0x6FDC43F9";
    let material = |key: &str, colours: &[String]| {
        format!(
            r#"<Item><key value="{key}" /><value><hash_FC24D9C5>{}</hash_FC24D9C5></value></Item>"#,
            colours.concat()
        )
    };
    let slots = ["steel", "wood", "steel", "none"].map(|m| format!(r#"<Item value="{m}" />"#)).concat();
    let set = format!(
        r#"<Item><key value="pistol" /><value><hash_4A1EBC36>{slots}</hash_4A1EBC36><hash_FC24D9C5>{}{}{}</hash_FC24D9C5></value></Item>"#,
        // Slot 2: its own colour, not the material's.
        colour(surface, 0xFF00_55C8, 0, 2),
        colour(surface, 0xFF11_1111, 1, 2),
        colour(other, 0xFF22_2222, 0, 0),
    );
    format!(
        "<R><hash_42FA4D39>{}{}</hash_42FA4D39><hash_FD540657>{set}</hash_FD540657></R>",
        material("steel", &[colour(other, 0xFFFF_FFFF, 255, 255), colour(surface, 0xFF30_2010, 0, 255)]),
        material("wood", &[colour(surface, 0xFF10_4080, 1, 255)]),
    )
}

#[test]
fn a_set_gives_each_slot_the_surface_colour_of_its_material_or_its_own() {
    let surfaces = Surfaces::parse(&xml());
    let slots = surfaces.slots(joaat("pistol")).unwrap();
    // Stored ABGR: 0xFF302010 is red 0x10, green 0x20, blue 0x30.
    assert_eq!(slots[0], Some([0x10, 0x20, 0x30]), "another colour of the set is not the surface");
    assert_eq!(slots[1], None, "the wood has none of layer 0");
    assert_eq!(slots[2], Some([0xC8, 0x55, 0x00]), "the set's own colour for this slot, of layer 0");
    assert_eq!(slots[3], None, "a material that is not there");
    assert_eq!(slots[4], None, "a set of four slots");
    assert!(surfaces.slots(joaat("rifle")).is_none());
}

fn slot_picture(width: u32, reds: &[u8]) -> Texture {
    let mut texture = super::super::models::plain_texture("slots", [0, 0, 0]);
    (texture.width, texture.height) = (width, reds.len() as u32 / width);
    texture.data = reds.iter().flat_map(|red| [*red, 0, 0, 255]).collect();
    texture
}

#[test]
fn each_pixel_gets_the_colour_of_its_slot() {
    let mut slots: Slots = [None; 8];
    (slots[0], slots[1], slots[7]) = (Some([1, 2, 3]), Some([4, 5, 6]), Some([7, 8, 9]));
    let made = picture("made", &slot_picture(2, &[2, 6, 30, 10]), &slots).unwrap();
    assert_eq!((made.name.as_str(), made.width, made.height), ("made", 2, 2));
    assert_eq!(made.data, [1, 2, 3, 255, 4, 5, 6, 255, 7, 8, 9, 255, 128, 128, 128, 255]);
}

#[test]
fn a_large_picture_is_made_smaller() {
    let made = picture("made", &slot_picture(1024, &vec![2; 1024 * 512]), &[Some([9, 9, 9]); 8]).unwrap();
    assert_eq!((made.width, made.height), (256, 128));
    assert!(made.data.chunks(4).all(|pixel| pixel == [9, 9, 9, 255]));
}

/// A drawable with two shaders: the first has meshes of `greens` (each the
/// green of a triangle's three vertices), the second one triangle.
fn drawable(greens: &[&[u8]]) -> Drawable {
    let triangle = |green: u8, shader: u16, at: f32| Mesh {
        positions: vec![[at, 0.0, 0.0], [at, 1.0, 0.0], [at, 0.0, 1.0]],
        uvs: vec![[0.0; 2]; 3],
        shading: vec![[255, green, 255, 255]; 3],
        indices: vec![0, 1, 2],
        shader,
        ..Mesh::default()
    };
    let mesh = |greens: &&[u8]| {
        let mut mesh = Mesh { shader: 0, ..Mesh::default() };
        for (k, green) in greens.iter().enumerate() {
            let one = triangle(*green, 0, k as f32);
            let first = mesh.positions.len() as u32;
            mesh.positions.extend(one.positions);
            mesh.uvs.extend(one.uvs);
            mesh.shading.extend(one.shading);
            mesh.indices.extend(one.indices.iter().map(|i| i + first));
        }
        mesh
    };
    let shader = |hash: u32| rage_formats::drawable::Shader { name_hash: hash, ..Default::default() };
    let mut meshes: Vec<Mesh> = greens.iter().map(mesh).collect();
    meshes.push(triangle(6, 1, 9.0));
    Drawable { shaders: vec![shader(1), shader(2)], meshes, ..Drawable::default() }
}

fn colours(drawable: &Drawable) -> Vec<(String, usize)> {
    let name = |mesh: &Mesh| drawable.shaders[usize::from(mesh.shader)].textures.first().cloned().unwrap_or_default();
    drawable.meshes.iter().map(|mesh| (name(mesh), mesh.indices.len() / 3)).collect()
}

#[test]
fn meshes_are_split_by_the_slots_of_their_vertices() {
    let mut slots: Slots = [None; 8];
    (slots[0], slots[1]) = (Some([1, 2, 3]), Some([0xAA, 0xBB, 0xCC]));
    let mut d = drawable(&[&[2, 6, 2], &[10]]);
    let mut made = Vec::new();
    colour_vertices(&mut d, 0, &slots, &mut made);
    let names: Vec<&str> = made.iter().map(|texture| texture.name.as_str()).collect();
    assert_eq!(names, ["010203 (material)", "aabbcc (material)", "808080 (material)"], "slot 2 has no colour");
    assert_eq!(
        colours(&d),
        [
            ("010203 (material)".to_owned(), 2),
            ("aabbcc (material)".to_owned(), 1),
            ("808080 (material)".to_owned(), 1),
            (String::new(), 1),
        ],
        "the other shader's mesh is left as it is"
    );
    assert_eq!(d.shaders.len(), 5, "one copy of the shader for each slot");
    assert_eq!((d.meshes[0].positions.len(), d.meshes[0].shading.len(), d.meshes[1].positions.len()), (6, 6, 3));
    assert_eq!(d.meshes[1].positions[0], [1.0, 0.0, 0.0], "the second triangle");
}

#[test]
fn a_mesh_without_slots_stays_as_it_is() {
    let mut d = drawable(&[&[2]]);
    d.meshes[0].shading.clear();
    let mut made = Vec::new();
    colour_vertices(&mut d, 0, &[Some([1, 2, 3]); 8], &mut made);
    assert!(made.is_empty() && d.shaders.len() == 2 && d.meshes[0].shader == 0);
}
