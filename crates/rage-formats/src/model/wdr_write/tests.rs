//! Models made up for these tests; nothing comes from the game's files.

use rage_resource::rsc5::{Pages, flags};

use super::*;
use crate::model::wdr::{TYPE_DRAWABLE, shader_name};
use crate::ydr_write::{Blend, texture_from_rgba};

const ROOT: u64 = Resource::ROOT;
/// Where drawables further in start (a fragment's, a dictionary's).
const FIRST: u64 = ROOT + 0x200;
const SECOND: u64 = ROOT + 0x300;

struct Maker(Rsc5Editor);

impl Maker {
    fn new(kind: u32) -> Self {
        let system = Pages { count: 4, shift: 0 };
        let res = Resource { version: kind, system: vec![0; system.size()], graphics: Vec::new() };
        Self(Rsc5Editor::new(&res, flags(system, Pages::default(), 0)).unwrap())
    }

    fn word(&mut self, at: u64, v: u32) {
        put_u32(self.0.resource.bytes_mut(at, 4).unwrap(), 0, v);
    }

    fn add(&mut self, size: usize, fields: &[(usize, u32)]) -> Block {
        let mut data = vec![0; size];
        fields.iter().for_each(|(at, v)| put_u32(&mut data, *at, *v));
        self.0.add_system(data)
    }

    /// A list of blocks and its header fields (pointer, count, capacity) at `at`.
    fn list(&mut self, at: At, blocks: &[Block]) {
        let list = self.add(blocks.len() * 4, &[]);
        blocks.iter().enumerate().for_each(|(i, b)| self.0.point(At::In(list, i * 4), *b));
        self.counts(at, list, blocks.len());
    }

    fn counts(&mut self, at: At, list: Block, count: usize) {
        self.0.point(at, list);
        let both = count as u32 * 0x1_0001;
        match at {
            At::Kept(a) => self.word(a + 4, both),
            At::In(b, o) => self.0.set_u32(b, o + 4, both),
        }
    }

    fn text(&mut self, s: &str) -> Block {
        self.0.add_system(format!("{s}\0").into_bytes())
    }

    fn texture(&mut self, name: &str) -> Block {
        let texture = self.add(0x20, &[(0x08, 0x0001_0002)]);
        let name = self.text(name);
        self.0.point(At::In(texture, 0x14), name);
        texture
    }

    /// A shader with a colour texture, a bump texture and a value.
    fn shader(&mut self, bucket: u32, colour: &str) -> Block {
        let shader = self.add(0x60, &[(0x08, 2 | bucket << 8 | 1 << 16), (0x1C, 3), (0x20, 0x40), (0x28, 0x1234)]);
        // Pointers at 0, types at 0x10, the value at 0x20, names at 0x30.
        let hashes = [(0x30, crate::drawable::param::TEXTURE_SAMPLER), (0x34, 0xB), (0x38, 0xC)];
        let block = self.add(0x40, &[(0x10, 0x0001_0000), (0x20, 7.5f32.to_bits()), hashes[0], hashes[1], hashes[2]]);
        for (field, offset) in [(0x14, 0), (0x24, 0x10), (0x34, 0x30)] {
            self.0.point_into(At::In(shader, field), block, offset);
        }
        for (k, name) in [colour, "bumps"].into_iter().enumerate() {
            let texture = self.texture(name);
            self.0.point(At::In(block, k * 4), texture);
        }
        self.0.point_into(At::In(block, 8), block, 0x20);
        for (field, name) in [(0x44, "gta_default"), (0x48, "gta_default.sps")] {
            let name = self.text(name);
            self.0.point(At::In(shader, field), name);
        }
        shader
    }

    fn group(&mut self, drawable: u64) {
        let group = self.add(0x50, &[]);
        let shaders = [self.shader(0, "wall"), self.shader(3, "paint")];
        self.list(At::In(group, 0x08), &shaders);
        for (field, numbers) in [(0x40, [0x40D9, 0x59]), (0x48, [0, 1])] {
            let list = self.add(8, &[(0, numbers[0]), (4, numbers[1])]);
            self.counts(At::In(group, field), list, 2);
        }
        self.0.point(At::Kept(drawable + 0x08), group);
    }

    fn skeleton(&mut self, drawable: u64, names: &[String]) {
        let bones = self.add(names.len() * 0xE0, &[]);
        for (i, name) in names.iter().enumerate() {
            let name = self.text(name);
            self.0.point(At::In(bones, i * 0xE0), name);
            if i > 0 {
                self.0.point(At::In(bones, i * 0xE0 + 0x10), bones);
            }
            self.0.set_u32(bones, i * 0xE0 + 0x14, (i as u32) << 16);
            // Every bone 10 m further along x than the first.
            self.0.set_u32(bones, i * 0xE0 + 0x20, if i > 0 { 10.0f32.to_bits() } else { 0 });
            self.0.set_u32(bones, i * 0xE0 + 0x4C, 1.0f32.to_bits());
        }
        let skeleton = self.add(0x40, &[(0x14, names.len() as u32)]);
        self.0.point(At::In(skeleton, 0), bones);
        self.0.point(At::Kept(drawable + 0x0C), skeleton);
    }

    /// A square of two triangles at height `z`: `shader` 0 or 1, on the bones of `table` if skinned.
    fn geometry(&mut self, z: f32, table: Option<&[u16]>) -> Block {
        let (components, stride) = if table.is_some() { (0x5F, 44) } else { (0x40D9, 60) };
        let mut data = Vec::new();
        for (i, [x, y]) in [[0.0f32, 0.0], [2.0, 0.0], [2.0, 2.0], [0.0, 2.0]].into_iter().enumerate() {
            [x, y, z].iter().for_each(|v| data.extend(v.to_le_bytes()));
            if table.is_some() {
                data.extend([0, 0, 255, 0, 0, 0, (i % 2) as u8, 0]);
            }
            [0.0f32, 0.0, 1.0].iter().for_each(|v| data.extend(v.to_le_bytes()));
            data.extend([10 * i as u8, 20, 30, 255]);
            [x / 2.0, y / 2.0].iter().for_each(|v| data.extend(v.to_le_bytes()));
            if table.is_none() {
                [x * 3.0, y * 3.0, 1.0, 0.0, 0.0, -1.0].iter().for_each(|v| data.extend(v.to_le_bytes()));
            }
        }
        let declaration = self.add(16, &[(0, components), (4, stride | 4 << 24), (8, 0x5599_6996), (12, 0x6755_5555)]);
        let vertices = self.0.add_graphics(data);
        let buffer = self.add(0x40, &[(0x04, 4), (0x0C, stride)]);
        self.0.point(At::In(buffer, 0x08), vertices);
        self.0.point(At::In(buffer, 0x18), vertices);
        self.0.point(At::In(buffer, 0x10), declaration);
        let indices = self.0.add_graphics([0u16, 1, 2, 0, 2, 3].iter().flat_map(|i| i.to_le_bytes()).collect());
        let index_buffer = self.add(0x30, &[(0x04, 6)]);
        self.0.point(At::In(index_buffer, 0x08), indices);
        let bones = table.map_or(0, |t| t.len() as u32);
        let geometry = self.add(0x50, &[(0x2C, 6), (0x30, 2), (0x34, 4 | 3 << 16), (0x3C, stride | bones << 16)]);
        self.0.point(At::In(geometry, 0x0C), buffer);
        self.0.point(At::In(geometry, 0x1C), index_buffer);
        if let Some(table) = table {
            let table = self.0.add_system(table.iter().flat_map(|b| b.to_le_bytes()).collect());
            self.0.point(At::In(geometry, 0x38), table);
        }
        geometry
    }

    /// A model with two squares, one per shader.
    fn model(&mut self, table: Option<&[u16]>) -> Block {
        let model = self.add(0x1C, &[(0x14, if table.is_some() { 1 << 8 } else { 0 }), (0x18, 2 << 16)]);
        let geometries = [self.geometry(0.0, table), self.geometry(1.0, table)];
        self.list(At::In(model, 0x04), &geometries);
        let mapping = self.add(4, &[(0, 1 << 16)]);
        self.0.point(At::In(model, 0x10), mapping);
        if table.is_none() {
            let r = 2f32.sqrt();
            let spheres = [[1.0, 1.0, 0.5, 1.5], [1.0, 1.0, 0.0, r], [1.0, 1.0, 1.0, r]];
            let spheres = self.0.add_system(spheres.iter().flatten().flat_map(|v: &f32| v.to_le_bytes()).collect());
            self.0.point(At::In(model, 0x0C), spheres);
        }
        model
    }

    fn drawable(&mut self, at: u64, levels: usize, table: Option<&[u16]>) {
        for (k, v) in [1.0, 1.0, 0.5, 0.0, 0.0, 0.0, 0.0, 0.0, 2.0, 2.0, 1.0, 0.0].into_iter().enumerate() {
            self.word(at + 0x10 + k as u64 * 4, f32::to_bits(v));
        }
        self.word(at + 0x70, 1.5f32.to_bits());
        for level in 0..4u64 {
            let there = level < levels as u64;
            self.word(at + 0x50 + level * 4, 9999f32.to_bits());
            self.word(at + 0x60 + level * 4, if there { 0b1001 } else { NO_LEVEL });
            if there {
                let header = self.add(8, &[]);
                let model = self.model(table);
                self.list(At::In(header, 0), &[model]);
                self.0.point(At::Kept(at + 0x40 + level * 4), header);
            }
        }
    }

    fn build(self) -> (Resource, u32) {
        let file = self.0.build().unwrap();
        (Resource::from_rsc5(&file).unwrap(), rage_resource::rsc5_header(&file).unwrap().1)
    }
}

fn wdr() -> (Resource, u32) {
    let mut m = Maker::new(TYPE_DRAWABLE);
    m.group(ROOT);
    m.drawable(ROOT, 1, None);
    m.build()
}

fn wdd() -> (Resource, u32) {
    let mut m = Maker::new(TYPE_DRAWABLE);
    let hashes = m.add(8, &[(0, 0xAAAA), (4, 0xBBBB)]);
    m.counts(At::Kept(ROOT + 0x10), hashes, 2);
    let list = m.add(8, &[(0, FIRST as u32), (4, SECOND as u32)]);
    m.counts(At::Kept(ROOT + 0x18), list, 2);
    for at in [FIRST, SECOND] {
        m.group(at);
        m.drawable(at, 2, None);
    }
    m.build()
}

/// A vehicle: a skinned body with three detail levels and a wheel on its last bone.
fn wft(bones: usize) -> (Resource, u32) {
    let mut m = Maker::new(TYPE_FRAGMENT);
    m.word(ROOT + 0xB4, FIRST as u32);
    m.word(ROOT + 0x1C, 1.5f32.to_bits());
    let child = m.add(0xA0, &[(0x0C, (bones as u32 - 1) << 16), (0x90, SECOND as u32)]);
    m.list(At::Kept(ROOT + 0xD4), &[child]);
    m.word(ROOT + 0x1F0, 1 << 24 | 1 << 16);
    let mut names: Vec<String> = (0..bones).map(|i| format!("misc_{i}")).collect();
    names[0] = "chassis".into();
    names[bones - 1] = "wheel_lf".into();
    m.skeleton(FIRST, &names);
    m.group(FIRST);
    m.drawable(FIRST, 3, Some(&[0, 1]));
    m.drawable(SECOND, 1, None);
    m.build()
}

/// A triangle of its own.
fn triangle(shader: u16) -> NewMesh {
    NewMesh {
        shader,
        positions: vec![[0.0, 0.0, 0.0], [4.0, 0.0, 0.0], [0.0, 6.0, 2.0]],
        uvs: vec![[0.0, 0.0], [1.0, 0.0], [0.0, 1.0]],
        indices: vec![0, 1, 2],
        ..Default::default()
    }
}

fn write_one(template: &(Resource, u32), place: Place, meshes: &[NewMesh]) -> Resource {
    let written = replace_parts(&template.0, template.1, &[Part { place, lods: &[meshes], materials: None }]).unwrap();
    Resource::from_rsc5(&written.file).unwrap()
}

fn refused(template: &(Resource, u32), part: Part) -> String {
    replace_parts(&template.0, template.1, &[part]).unwrap_err().to_string()
}

#[test]
fn models_with_their_own_meshes_read_back_the_same() {
    let cases = [
        (wdr(), vec![Place::Main], 2),
        (wdd(), vec![Place::Entry(0), Place::Entry(1)], 4),
        (wft(3), vec![Place::Main], 6),
        (wft(3), vec![Place::Child(0)], 2),
    ];
    for ((res, flags), places, meshes) in cases {
        for place in places {
            let checked = check_place(&res, flags, place).unwrap();
            assert_eq!((checked.meshes, checked.guessed), (meshes, 0), "{place:?}");
        }
    }
}

#[test]
fn a_new_mesh_is_read_back_with_its_bounds_and_mask() {
    let template = wdr();
    let back = write_one(&template, Place::Main, &[triangle(1)]);
    let d = read_at(&back, Place::Main).unwrap();
    assert_eq!(d.meshes.len(), 1);
    let m = &d.meshes[0];
    let new = triangle(1);
    assert_eq!((&m.positions, &m.uvs, &m.indices, m.shader), (&new.positions, &new.uvs, &new.indices, 1));
    assert!(m.normals[0][2] > 0.9, "computed from the face: {:?}", m.normals[0]);
    assert_eq!((d.bounds_min, d.bounds_max), ([0.0; 3], [4.0, 6.0, 2.0]));
    let centre: [f32; 3] = crate::drawable::floats(&back, ROOT + 0x10).unwrap();
    assert_eq!(centre, [2.0, 3.0, 1.0]);
    let [radius] = crate::drawable::floats(&back, ROOT + 0x70).unwrap();
    assert!((radius - 14f32.sqrt()).abs() < 1e-5);
    assert_eq!(back.u32(ROOT + 0x60).unwrap(), 0b1000, "only the bucket of the shader in use");
    // Colours come from the nearest vertex of the same shader.
    assert_eq!(m.colors[0].map(|c| (c * 255.0).round() as u8), [0, 20, 30, 255]);
    assert_eq!(m.colors[1].map(|c| (c * 255.0).round() as u8), [10, 20, 30, 255]);
    // The second texture coordinates have nothing to go by away from the original.
    assert_eq!(m.uvs1[2], [0.0, 1.0]);
}

#[test]
fn a_texture_goes_into_a_drawable_and_onto_a_copy_of_the_shader() {
    let (res, flags) = wdr();
    let texture = |v| texture_from_rgba("sign", 8, 8, &[v; 256]).unwrap();
    let materials =
        |v| [NewMaterial { shader: 1, texture: Some(texture(v)) }, NewMaterial { shader: 0, texture: None }];
    let meshes = [triangle(0), triangle(1)];
    let first = materials(200);
    let part = Part { place: Place::Main, lods: &[&meshes], materials: Some(&first) };
    let written = replace_parts(&res, flags, &[part]).unwrap();
    assert!(written.outside.is_empty());
    let back = Resource::from_rsc5(&written.file).unwrap();
    let d = read_at(&back, Place::Main).unwrap();
    assert_eq!(d.meshes.iter().map(|m| m.shader).collect::<Vec<_>>(), [2, 0], "the copy, and the original's own");
    assert_eq!(d.shaders.len(), 3);
    assert_eq!(d.shaders[2].base_texture(), Some("sign"));
    assert_eq!(d.shaders[2].textures, ["sign", "bumps"]);
    assert_eq!(d.shaders[1].base_texture(), Some("paint"), "the copied shader is unchanged");
    let textures = d.textures.unwrap();
    assert_eq!(textures.textures[0].data, texture(200).data);
    assert_eq!(back.u32(ROOT + 0x60).unwrap(), 0b1001);

    let group = ptr(&back, ROOT + 0x08).unwrap();
    let inside = texture_inside(&back, "SIGN").unwrap();
    assert_eq!(back.u16(inside + 0x0A).unwrap(), 2, "the dictionary and one shader");
    let copy = pointer_list(&back, group + 0x08).unwrap()[2];
    assert_eq!(shader_name(&back, copy).as_deref(), Some("gta_default"));
    let value = ptr(&back, ptr(&back, copy + 0x14).unwrap() + 8).unwrap();
    assert_eq!(back.u32(value).unwrap(), 7.5f32.to_bits());
    let numbers = |field| pointer_list(&back, group + field).unwrap();
    assert_eq!((numbers(0x40), numbers(0x48)), (vec![0x40D9, 0x59, 0x59], vec![0, 1, 1]));

    // Again with a changed texture: the shader that shows it is used as it is.
    let flags = rage_resource::rsc5_header(&written.file).unwrap().1;
    let again = [NewMaterial { shader: 2, texture: Some(texture(90)) }, NewMaterial { shader: 0, texture: None }];
    let part = Part { place: Place::Main, lods: &[&meshes], materials: Some(&again) };
    let back = Resource::from_rsc5(&replace_parts(&back, flags, &[part]).unwrap().file).unwrap();
    let d = read_at(&back, Place::Main).unwrap();
    assert_eq!((d.shaders.len(), d.meshes[0].shader), (3, 2));
    assert_eq!(d.textures.unwrap().textures[0].data, texture(90).data);
}

#[test]
fn a_fragment_names_its_textures_and_keeps_its_levels() {
    let (res, flags) = wft(3);
    let texture = texture_from_rgba("stripes", 4, 4, &[9; 64]).unwrap();
    let materials = [NewMaterial { shader: 1, texture: Some(texture.clone()) }];
    let body = NewMesh { bones: vec![1, 1, 0], ..triangle(0) };
    let (body, wheel) = ([body], [triangle(0)]);
    let parts = [
        Part { place: Place::Main, lods: &[&body], materials: Some(&materials) },
        Part { place: Place::Child(0), lods: &[&wheel], materials: Some(&materials) },
    ];
    let written = replace_parts(&res, flags, &parts).unwrap();
    assert_eq!(written.outside.iter().map(|t| t.name.as_str()).collect::<Vec<_>>(), ["stripes"]);
    let back = Resource::from_rsc5(&written.file).unwrap();
    let fragment = crate::wdr::parse_wft(&back).unwrap();
    assert_eq!(fragment.drawable.shaders.len(), 3, "body and wheel share the copy");
    assert_eq!(fragment.drawable.shaders[2].base_texture(), Some("stripes"));
    assert!(fragment.drawable.textures.is_none());
    assert_eq!(fragment.children[0].drawable.meshes[0].shader, 2);
    assert_eq!(fragment.drawable.meshes[0].bone_indices[0][2], 1);

    // Each of the three levels has buffers of its own.
    let all = originals_at(&back, Place::Main).unwrap();
    assert_eq!(all.iter().map(|o| o.level).collect::<Vec<_>>(), [0, 1, 2]);
    assert!(all.iter().all(|o| o.positions == body[0].positions));
    assert!(all[0].vertex_buffer != all[1].vertex_buffer && all[0].declaration != all[1].declaration);
    // The sphere around the pieces grows: the wheel is 10 m along x.
    let [radius] = crate::drawable::floats::<1>(&back, ROOT + 0x1C).unwrap();
    assert!((radius - 14.0).abs() < 1e-4, "{radius}");
    assert_eq!(child_models(&back)[0].bone, "wheel_lf");
}

#[test]
fn bones_and_weights_come_from_the_mesh_or_the_nearest_vertex() {
    let template = wft(3);
    let bones = |m: NewMesh| {
        let back = write_one(&template, Place::Main, &[m]);
        let m = read_at(&back, Place::Main).unwrap().meshes.swap_remove(0);
        (m.bone_indices[0], m.bone_weights[0])
    };
    // Nothing said: the vertex at (0, 0, 0) moves with bone 0.
    assert_eq!(bones(triangle(0)).0[2], 0);
    let blend = Blend { bones: [1, 2, 0, 0], weights: [0.3333, 0.6667, 0.0, 0.0] };
    let (bones, weights) = bones(NewMesh { blend: vec![blend; 3], ..triangle(0) });
    assert_eq!(bones[..2], [1, 2]);
    assert_eq!(weights.map(|w| (w * 255.0).round() as u32).iter().sum::<u32>(), 255);
}

#[test]
fn a_mesh_with_many_bones_is_split() {
    let template = wft(100);
    // 100 triangles, each on a bone of its own.
    let mut mesh = NewMesh::default();
    for i in 0..100u16 {
        mesh.positions.extend([[f32::from(i), 0.0, 0.0], [f32::from(i), 1.0, 0.0], [f32::from(i), 0.0, 1.0]]);
        mesh.bones.extend([i; 3]);
        mesh.indices.extend((0..3).map(|k| u32::from(i) * 3 + k));
    }
    let back = write_one(&template, Place::Main, std::slice::from_ref(&mesh));
    let all = originals_at(&back, Place::Main).unwrap();
    let pieces: Vec<&Original> = all.iter().filter(|o| o.level == 0).collect();
    assert_eq!(pieces.iter().map(|o| o.bones.as_ref().unwrap().len()).collect::<Vec<_>>(), [48, 48, 4]);
    let d = read_at(&back, Place::Main).unwrap();
    assert_eq!(d.triangle_count(), 100);
    for m in &d.meshes {
        assert!(
            m.positions.iter().zip(&m.bone_indices).all(|(p, b)| p[0] == f32::from(b[2])),
            "bones stay with vertices"
        );
    }
}

#[test]
fn what_cannot_be_written_is_refused() {
    let template = wdr();
    fn part<'a>(lods: &'a [&'a [NewMesh]]) -> Part<'a> {
        Part { place: Place::Main, lods, materials: None }
    }
    let mesh = [triangle(0)];
    assert!(refused(&template, part(&[&mesh, &mesh])).contains("the model has 1"));
    assert!(refused(&template, part(&[&[triangle(7)]])).contains("shader 7"));
    let broken = [NewMesh { indices: vec![0, 1, 9], ..triangle(0) }];
    assert!(refused(&template, part(&[&broken])).contains("missing vertices"));
    let broken = [NewMesh { uvs: vec![[f32::NAN; 2]; 3], ..triangle(0) }];
    assert!(refused(&template, part(&[&broken])).contains("not numbers"));
    assert!(replace_parts(&template.0, template.1, &[]).is_err());
    assert!(replace_parts(&template.0, template.1, &[part(&[&mesh]), part(&[&mesh])]).is_err());

    // Vertex components of a kind the game's files do not have.
    let mut odd = template.clone();
    let declaration = originals_at(&odd.0, Place::Main).unwrap()[0].declaration;
    put_u32(odd.0.bytes_mut(declaration + 8, 4).unwrap(), 0, 0x5599_6993);
    assert!(refused(&odd, part(&[&mesh])).contains("unknown kind"));
}

#[test]
fn shaders_and_places_are_listed() {
    let (res, _) = wdd();
    assert_eq!(entry_hashes(&res).unwrap(), [0xAAAA, 0xBBBB]);
    assert_eq!(levels_at(&res, Place::Entry(1)).unwrap(), 2);
    assert!(read_at(&res, Place::Entry(2)).is_err());
    let infos = shader_infos_at(&res, Place::Entry(1)).unwrap();
    assert_eq!(infos.iter().map(|i| i.texture.as_deref()).collect::<Vec<_>>(), [Some("wall"), Some("paint")]);
    assert!(infos.iter().all(|i| i.takes_texture));
    let (res, _) = wft(3);
    assert!(is_skinned_at(&res, Place::Main).unwrap());
    assert!(!is_skinned_at(&res, Place::Child(0)).unwrap());
    assert_eq!(child_models(&res)[0].transform[12], 10.0);
}

/// A scaffold: planks on bones 1 and 2, the first 10 m along x, the second 20 m.
fn with_pieces() -> (Resource, u32) {
    let mut m = Maker::new(TYPE_DRAWABLE);
    m.skeleton(ROOT, &["scaffold", "plank_a", "plank_b"].map(String::from));
    m.group(ROOT);
    m.drawable(ROOT, 1, None);
    let header = m.add(8, &[]);
    let pieces: Vec<Block> = (1..3)
        .map(|bone| {
            let model = m.model(None);
            m.0.set_u32(model, 0x14, bone << 24);
            model
        })
        .collect();
    m.list(At::In(header, 0), &pieces);
    m.0.point(At::Kept(ROOT + 0x40), header);
    m.build()
}

#[test]
fn rigid_pieces_are_read_and_written_on_their_bones() {
    let (res, flags) = with_pieces();
    let checked = check_place(&res, flags, Place::Main).unwrap();
    assert_eq!((checked.meshes, checked.guessed), (4, 0));
    let names: Vec<(u16, String)> = rigid_pieces_at(&res, Place::Main).unwrap();
    assert_eq!(names, [(1, "plank_a".to_owned()), (2, "plank_b".to_owned())]);
    let d = read_at(&res, Place::Main).unwrap();
    assert_eq!(d.meshes.iter().map(|m| m.positions[0][0]).collect::<Vec<_>>(), [10.0; 4]);
    assert_eq!((d.meshes[0].bone_indices[0][0], d.meshes[2].bone_indices[0][0]), (1, 2));

    // One mesh over both planks: each gets its triangle, in its own space.
    let (one, two) = (triangle(0), triangle(0));
    let mesh = NewMesh {
        positions: one.positions.iter().chain(&two.positions).map(|p| [p[0] + 10.0, p[1], p[2]]).collect(),
        uvs: [one.uvs, two.uvs].concat(),
        indices: (0..6).collect(),
        bones: vec![2, 2, 2, 1, 1, 1],
        ..Default::default()
    };
    let back = write_one(&(res.clone(), flags), Place::Main, std::slice::from_ref(&mesh));
    let all = originals_at(&back, Place::Main).unwrap();
    assert_eq!(all.iter().map(|o| o.site.number).collect::<Vec<_>>(), [2, 1]);
    assert!(all.iter().all(|o| o.positions == triangle(0).positions), "in the bone's space");
    let d = read_at(&back, Place::Main).unwrap();
    assert_eq!(d.meshes.iter().map(|m| m.positions.clone()).collect::<Vec<_>>().concat(), mesh.positions);
    assert_eq!(d.bounds_max, [4.0, 6.0, 2.0], "the box is around the pieces as they are stored");

    let elsewhere = [NewMesh { bones: vec![0; 3], ..triangle(0) }];
    let part = Part { place: Place::Main, lods: &[&elsewhere], materials: None };
    assert!(refused(&(res, flags), part).contains("no piece"));
}

#[test]
fn a_skinned_mesh_is_not_split_into_pieces() {
    // Like a helicopter's still and turning rotor: two skinned models on one level.
    let mut m = Maker::new(TYPE_DRAWABLE);
    m.skeleton(ROOT, &["body", "rotor", "tail"].map(String::from));
    m.group(ROOT);
    m.drawable(ROOT, 1, Some(&[0, 1, 2]));
    let header = m.add(8, &[]);
    let models: Vec<Block> = (0..2)
        .map(|number| {
            let model = m.model(Some(&[0, 1, 2]));
            m.0.set_u32(model, 0x14, 1 << 8 | number << 24);
            model
        })
        .collect();
    m.list(At::In(header, 0), &models);
    m.0.point(At::Kept(ROOT + 0x40), header);
    let template = m.build();
    assert_eq!(rigid::sites(&originals_at(&template.0, Place::Main).unwrap(), 0).len(), 2);

    // The bones are those of the skin: the mesh stays whole, in the first model.
    for bones in [[1, 1, 0], [2, 2, 2]] {
        let mesh = NewMesh { bones: bones.to_vec(), ..triangle(0) };
        let back = write_one(&template, Place::Main, &[mesh]);
        let all = originals_at(&back, Place::Main).unwrap();
        assert!(all.iter().all(|o| o.site.number == 0), "{bones:?}");
        let d = read_at(&back, Place::Main).unwrap();
        assert_eq!(d.triangle_count(), 1);
        assert_eq!(d.meshes[0].bone_indices.iter().map(|b| b[0]).collect::<Vec<_>>(), bones.map(u16::from));
    }
    // Bones the skeleton does not have are refused.
    let beyond = [NewMesh { bones: vec![0, 3, 0], ..triangle(0) }];
    let part = Part { place: Place::Main, lods: &[&beyond], materials: None };
    assert!(refused(&template, part).contains("is on bone 3, the skeleton has 3"));
    let blend = Blend { bones: [1, 7, 0, 0], weights: [0.5, 0.5, 0.0, 0.0] };
    let beyond = [NewMesh { blend: vec![blend; 3], ..triangle(0) }];
    let part = Part { place: Place::Main, lods: &[&beyond], materials: None };
    assert!(refused(&template, part).contains("is on bone 7"));
}

#[test]
fn damaged_models_are_written_like_the_others() {
    let mut m = Maker::new(TYPE_FRAGMENT);
    m.word(ROOT + 0xB4, FIRST as u32);
    m.word(ROOT + 0x1C, 1.5f32.to_bits());
    let child = m.add(0xA0, &[(0x90, SECOND as u32), (0x94, (ROOT + 0x380) as u32)]);
    m.list(At::Kept(ROOT + 0xD4), &[child]);
    m.word(ROOT + 0x1F0, 1 << 24 | 1 << 16);
    m.skeleton(FIRST, &["can", "can_dam"].map(String::from));
    m.group(FIRST);
    m.drawable(SECOND, 1, None);
    m.drawable(ROOT + 0x380, 1, None);
    let template = m.build();
    let names: Vec<String> = child_models(&template.0).into_iter().map(|c| c.bone).collect();
    assert_eq!(names, ["can", "can_damaged"]);
    check_place(&template.0, template.1, Place::Child(1)).unwrap();
    let back = write_one(&template, Place::Child(1), &[triangle(1)]);
    let main = crate::wdr::parse_wft(&back).unwrap();
    assert_eq!(main.children[0].drawable.triangle_count(), 4, "the whole one stays");
    let damaged = crate::wdr::parse_wft_damaged(&back, &main.drawable).unwrap();
    assert_eq!(damaged[0].drawable.meshes[0].positions, triangle(1).positions);
}

#[test]
fn a_wheel_keeps_its_number_and_its_space() {
    let (mut res, flags) = wft(3);
    let header = ptr(&res, SECOND + 0x40).unwrap();
    let first = ptr(&res, ptr(&res, header).unwrap()).unwrap();
    res.bytes_mut(first + 0x17, 1).unwrap()[0] = 1;
    // A vehicle's numbers are no bones: the wheel is in the space of its own.
    assert_eq!(read_at(&res, Place::Child(0)).unwrap().meshes[0].positions[0], [0.0; 3]);
    let back = write_one(&(res, flags), Place::Child(0), &[triangle(0)]);
    let all = originals_at(&back, Place::Child(0)).unwrap();
    assert_eq!((all[0].site.number, all[0].positions[1]), (1, [4.0, 0.0, 0.0]));
}
