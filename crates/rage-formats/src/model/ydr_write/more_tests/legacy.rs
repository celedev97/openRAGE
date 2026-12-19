//! Writing onto a made-up drawable of GTA V Legacy.

use super::super::*;
use crate::drawable::VERSION_YDR_LEGACY;
use crate::openformats as of;

/// Position, normal, colour, two texture coordinates, tangent.
const FIXED: u32 = 0x40D9;
/// Position, blend weights and indices, normal, colour, texture coordinates.
const SKINNED: u32 = 0x005F;
/// Two-part texture coordinates are floats, the normal float3, as usual.
const TYPES: u64 = 0x7755_5555_5599_6996;

fn pointer_list(b: &mut Builder, to: &[BlockId]) -> BlockId {
    let list = b.add(Segment::System, vec![0u8; 8 * to.len()]);
    for (i, t) in to.iter().enumerate() {
        b.pointer(list, i * 8, *t, 0);
    }
    list
}

fn name(b: &mut Builder, s: &str) -> BlockId {
    b.add(Segment::System, format!("{s}\0").into_bytes())
}

/// Two shaders with a colour texture and a value: the first one's texture is
/// embedded, the second one's is somewhere else.
fn shader_group(b: &mut Builder) -> BlockId {
    let old = texture_from_rgba("old_tex", 4, 4, &[9u8; 64]).unwrap();
    let mut embedded = vec![0u8; DictLayout::Legacy.texture_size()];
    write_fields(DictLayout::Legacy, &mut embedded, &old, true).unwrap();
    let embedded = b.add(Segment::System, embedded);
    let (own, other) = (name(b, "old_tex"), name(b, "shared_tex"));
    let pixels = b.add(Segment::Graphics, old.data);
    b.pointer(embedded, 0x28, own, 0);
    b.pointer(embedded, 0x70, pixels, 0);
    let external = b.add(Segment::System, vec![0u8; TEXTURE_REF_SIZE]);
    b.pointer(external, 0x28, other, 0);

    let mut shaders = Vec::new();
    for (bucket, texture) in [(0u8, embedded), (3, external)] {
        // A value (one float4) and the texture, the value itself, the names.
        let mut params = vec![0u8; 96];
        params[0] = 1;
        put_f32(&mut params, 32, 0.5);
        put_u32(&mut params, 48, 0x1234);
        put_u32(&mut params, 52, param::DIFFUSE_SAMPLER);
        let params = b.add(Segment::System, params);
        b.pointer(params, 8, params, 32);
        b.pointer(params, 24, texture, 0);
        let mut shader = vec![0u8; 0x30];
        put_u32(&mut shader, 0x08, 0x1000 + u32::from(bucket));
        shader[0x10] = 2;
        shader[0x11] = bucket;
        put_u16(&mut shader, 0x14, 48);
        put_u16(&mut shader, 0x16, 96);
        let shader = b.add(Segment::System, shader);
        b.pointer(shader, 0, params, 0);
        shaders.push(shader);
    }
    let shaders = pointer_list(b, &shaders);

    let mut dictionary = vec![0u8; DICTIONARY_ROOT_SIZE];
    for at in [0x28, 0x2A, 0x38, 0x3A] {
        put_u16(&mut dictionary, at, 1);
    }
    let dictionary = b.add(Segment::System, dictionary);
    let hashes = b.add(Segment::System, name_hash("old_tex").to_le_bytes().to_vec());
    let textures = pointer_list(b, &[embedded]);
    b.pointer(dictionary, 0x20, hashes, 0);
    b.pointer(dictionary, 0x30, textures, 0);

    let mut group = vec![0u8; 0x40];
    put_u16(&mut group, 0x18, 2);
    put_u16(&mut group, 0x1A, 2);
    let group = b.add(Segment::System, group);
    b.pointer(group, 0x08, dictionary, 0);
    b.pointer(group, 0x10, shaders, 0);
    group
}

/// A triangle with the vertex components `flags`.
fn geometry(b: &mut Builder, flags: u32) -> BlockId {
    let skinned = flags == SKINNED;
    let stride = if skinned { 12 + 4 + 4 + 12 + 4 + 8 } else { 12 + 12 + 4 + 8 + 8 + 16 };
    let mut decl = vec![0u8; 16];
    put_u32(&mut decl, 0, flags);
    put_u16(&mut decl, 4, stride as u16);
    decl[7] = flags.count_ones() as u8;
    decl[8..].copy_from_slice(&TYPES.to_le_bytes());
    let decl = b.add(Segment::System, decl);
    let vertices = b.add(Segment::System, vec![0u8; 3 * stride]);
    let indices = b.add(Segment::System, [0u16, 1, 2].iter().flat_map(|i| i.to_le_bytes()).collect());
    let mut vb = vec![0u8; 0x80];
    put_u16(&mut vb, 0x08, stride as u16);
    put_u32(&mut vb, 0x18, 3);
    let vb = b.add(Segment::System, vb);
    b.pointer(vb, 0x10, vertices, 0);
    b.pointer(vb, 0x20, vertices, 0);
    b.pointer(vb, 0x30, decl, 0);
    let mut ib = vec![0u8; 0x60];
    put_u32(&mut ib, 0x08, 3);
    let ib = b.add(Segment::System, ib);
    b.pointer(ib, 0x10, indices, 0);
    let mut g = vec![0u8; 0x98];
    put_u32(&mut g, 0x58, 3);
    put_u32(&mut g, 0x5C, 1);
    put_u16(&mut g, 0x60, 3);
    put_u16(&mut g, 0x62, 3);
    put_u16(&mut g, 0x70, stride as u16);
    put_u16(&mut g, 0x72, if skinned { 2 } else { 0 });
    let g = b.add(Segment::System, g);
    b.pointer(g, 0x18, vb, 0);
    b.pointer(g, 0x38, ib, 0);
    b.pointer(g, 0x78, vertices, 0);
    if skinned {
        let table = b.add(Segment::System, [4u16, 7].iter().flat_map(|k| k.to_le_bytes()).collect());
        b.pointer(g, 0x68, table, 0);
    }
    g
}

/// A drawable with one level of one model: a triangle per shader.
fn template(flags: u32) -> Resource {
    let mut b = Builder::new();
    let root = b.add(Segment::System, vec![0u8; 0xD0]);
    b.add_pages_info(root, 0x08);
    let group = shader_group(&mut b);
    b.pointer(root, 0x10, group, 0);
    let geometries = [geometry(&mut b, flags), geometry(&mut b, flags)];
    let geometries = pointer_list(&mut b, &geometries);
    let shaders = b.add(Segment::System, [0u16, 1].iter().flat_map(|i| i.to_le_bytes()).collect());
    let boxes = b.add(Segment::System, vec![0u8; 96]);
    let mut model = vec![0u8; MODEL_SIZE];
    for at in [0x10, 0x12, 0x2E] {
        put_u16(&mut model, at, 2);
    }
    model[0x28] = u8::from(flags == SKINNED) * 9;
    model[0x29] = u8::from(flags == SKINNED);
    model[0x2C] = 0xFF;
    model[0x2D] = u8::from(flags == SKINNED);
    let model = b.add(Segment::System, model);
    b.pointer(model, 0x08, geometries, 0);
    b.pointer(model, 0x18, boxes, 0);
    b.pointer(model, 0x20, shaders, 0);
    let models = pointer_list(&mut b, &[model]);
    let mut list = vec![0u8; 16];
    put_u16(&mut list, 8, 1);
    put_u16(&mut list, 10, 1);
    let list = b.add(Segment::System, list);
    b.pointer(list, 0, models, 0);
    b.pointer(root, 0x50, list, 0);
    b.pointer(root, 0xA0, list, 0);
    let d = b.data_mut(root);
    for (k, v) in [80.0f32, 9998.0, 9998.0, 9998.0].into_iter().enumerate() {
        put_f32(d, 0x70 + k * 4, v);
    }
    put_u32(d, 0x80, 0xFF09);
    Resource::from_rsc7(&b.build(VERSION_YDR_LEGACY).unwrap()).unwrap()
}

fn quad(shader: u16) -> NewMesh {
    NewMesh {
        shader,
        positions: vec![[0.0, 0.0, 0.0], [2.0, 0.0, 0.0], [2.0, 3.0, 0.0], [0.0, 3.0, 0.0]],
        uvs: vec![[0.0, 1.0], [1.0, 1.0], [1.0, 0.0], [0.0, 0.0]],
        indices: vec![0, 1, 2, 0, 2, 3],
        ..Default::default()
    }
}

fn written(file: &[u8]) -> (Resource, of::OfDrawable) {
    let res = Resource::from_rsc7(file).unwrap();
    let d = of::read_ydr(&res, "test").unwrap();
    (res, d)
}

/// The models of level `level`.
fn models(res: &Resource, level: u64) -> Vec<u64> {
    models_of(res, res.u64(SYS + 0x50 + level * 8).unwrap()).unwrap()
}

#[test]
fn meshes_are_read_back_by_both_readers() {
    let t = template(FIXED);
    assert_eq!(usable_shaders(&t).unwrap(), [0, 1]);
    let mut mesh = quad(1);
    let second: Vec<[f32; 4]> = (0..4).map(|i| [i as f32, 0.5, 0.0, 0.0]).collect();
    mesh.components = vec![(vertex_slot(of::component::TEXCOORD0 + 1), second.clone())];
    let file = replace_meshes(&t, &[mesh.clone(), quad(0)]).unwrap();
    let d = read_back(&file).unwrap();
    assert_eq!(d.meshes.len(), 2);
    assert_eq!(
        (&d.meshes[0].positions, &d.meshes[0].uvs, &d.meshes[0].indices),
        (&mesh.positions, &mesh.uvs, &mesh.indices)
    );
    assert_eq!((d.bounds_min, d.bounds_max), ([0.0; 3], [2.0, 3.0, 0.0]));
    let (res, d) = written(&file);
    let g = &d.lods[0].models[0].geometries[0];
    assert_eq!(g.attribute(of::component::TEXCOORD0 + 1).unwrap(), second);
    let tangent = g.attribute(of::component::TANGENT).unwrap()[0];
    assert!((tangent[0] - 1.0).abs() < 1e-5, "computed along u: {tangent:?}");
    // What Legacy has and Enhanced has not.
    assert_eq!(res.u64(SYS + 0xA0).unwrap(), res.u64(SYS + 0x50).unwrap(), "the first level's list again");
    let model = models(&res, 0)[0];
    assert_eq!(res.u16(model + 0x2E).unwrap(), 2);
    let geometry = res.u64(res.u64(model + 0x08).unwrap()).unwrap();
    let vb = res.u64(geometry + 0x18).unwrap();
    assert_eq!(res.u64(vb + 0x10).unwrap(), res.u64(vb + 0x20).unwrap());
    assert_eq!((res.u32(vb + 0x18).unwrap(), res.u16(geometry + 0x60).unwrap()), (4, 4));
    // Written onto again.
    assert_eq!(read_back(&replace_meshes(&res, &[quad(0)]).unwrap()).unwrap().meshes.len(), 1);
}

#[test]
fn the_mask_of_a_level_names_the_buckets_of_its_shaders() {
    let t = template(FIXED);
    let mask = |meshes: &[NewMesh]| {
        let file = replace_meshes(&t, meshes).unwrap();
        Resource::from_rsc7(&file).unwrap().u32(SYS + 0x80).unwrap()
    };
    assert_eq!(mask(&[quad(0)]), 0xFF01);
    assert_eq!(mask(&[quad(1)]), 0xFF08);
    assert_eq!(mask(&[quad(0), quad(1)]), 0xFF09);
}

#[test]
fn blend_indices_are_places_in_the_bone_table() {
    let t = template(SKINNED);
    assert!(is_skinned_at(&t, Place::Main).unwrap());
    let blend = |a, b| Blend { bones: [a, b, a, a], weights: [0.2, 0.8, 0.0, 0.0] };
    let mesh = NewMesh { blend: vec![blend(4, 7); 4], ..quad(0) };
    let d = read_back(&replace_meshes(&t, std::slice::from_ref(&mesh)).unwrap()).unwrap();
    assert_eq!(d.meshes[0].bone_indices[0], [4, 7, 4, 4]);
    assert!((d.meshes[0].bone_weights[0][1] - 0.8).abs() < 0.01);
    // Bones the template's table lacks: a table of its own.
    let mesh = NewMesh { blend: vec![blend(300, 7); 4], ..quad(0) };
    let d = read_back(&replace_meshes(&t, &[mesh]).unwrap()).unwrap();
    assert_eq!(d.meshes[0].bone_indices[0], [300, 7, 300, 300]);
}

#[test]
fn material_copies_point_at_their_embedded_textures() {
    let t = template(FIXED);
    let texture = |name: &str, v| Some(texture_from_rgba(name, 8, 8, &vec![v; 256]).unwrap());
    let materials = [
        NewMaterial { shader: 1, texture: texture("brick", 200) },
        NewMaterial { shader: 0, texture: None },
        NewMaterial { shader: 1, texture: texture("Brick", 200) },
    ];
    let (res, d) = written(&replace_with_materials(&t, &[quad(0), quad(1), quad(2)], &materials, None).unwrap());
    assert_eq!(d.lods[0].models[0].geometries.iter().map(|g| g.shader).collect::<Vec<_>>(), [2, 3, 4]);
    let read = read_at(&res, Place::Main).unwrap();
    let textures: Vec<&str> = read.shaders.iter().map(|s| s.textures[0].as_str()).collect();
    assert_eq!(textures, ["old_tex", "shared_tex", "brick", "old_tex", "brick"]);
    assert_eq!(d.textures.len(), 2, "materials of one texture share it");
    // The value of a copied shader lies in the copy.
    let list = res.u64(res.u64(SYS + 0x10).unwrap() + 0x10).unwrap();
    let params = |i: u64| res.u64(res.u64(list + i * 8).unwrap()).unwrap();
    assert_eq!(res.u64(params(2) + 8).unwrap(), params(2) + 32);
    assert_ne!(params(2), params(1));
    assert_eq!(res.bytes(params(2) + 32, 4).unwrap(), 0.5f32.to_le_bytes());
}

#[test]
fn a_replaced_texture_keeps_its_place_so_shaders_show_it() {
    let t = template(FIXED);
    let new = |name: &str| texture_from_rgba(name, 16, 8, &[77; 512]).unwrap();
    let (res, d) = written(&replace_embedded_textures(&t, &[new("OLD_TEX"), new("extra")]).unwrap());
    let mut shapes: Vec<_> = d.textures.iter().map(|t| (t.texture.name.as_str(), t.texture.width)).collect();
    shapes.sort_unstable();
    assert_eq!(shapes, [("extra", 16), ("old_tex", 16)]);
    let bound = |r: &Resource| {
        let list = r.u64(r.u64(SYS + 0x10).unwrap() + 0x10).unwrap();
        r.u64(r.u64(r.u64(list).unwrap()).unwrap() + 24).unwrap()
    };
    assert_eq!(bound(&res), bound(&t));
    assert_eq!(res.u16(bound(&res) + 0x50).unwrap(), 16, "the shader's texture is the new one");
    // A material with the name of an embedded texture replaces that one.
    let materials = [NewMaterial { shader: 1, texture: Some(new("old_tex")) }];
    let (_, d) = written(&replace_with_materials(&t, &[quad(0)], &materials, None).unwrap());
    assert_eq!((d.textures.len(), d.textures[0].texture.width), (1, 16));
}

#[test]
fn models_of_a_level_stay_apart_with_their_bones() {
    let t = template(FIXED);
    let on = |index, bone, shader| NewMesh {
        model: Some(MeshModel { index, skinned: false, bone, bone_count: 0, render_mask: Some(1 << index) }),
        ..quad(shader)
    };
    let m: &[NewMesh] = &[on(1, 5, 1), on(0, 2, 0), on(1, 5, 0)];
    let part =
        Part { place: Place::Main, lods: &[m], materials: None, distances: Some([30.0, 9998.0, 9998.0, 9998.0]) };
    let (res, d) = written(&replace_parts(&t, &[part], None).unwrap());
    let got: Vec<_> = d.lods[0].models.iter().map(|m| (m.bone, m.geometries.len())).collect();
    assert_eq!(got, [(2, 1), (5, 2)]);
    assert_eq!(d.lods[0].distance, 30.0);
    let masks: Vec<u8> = models(&res, 0).into_iter().map(|m| res.u8(m + 0x2C).unwrap()).collect();
    assert_eq!(masks, [1, 2]);
    assert_eq!(res.u32(SYS + 0x80).unwrap(), 0x0309);
}

#[test]
fn a_level_in_between_may_be_empty() {
    let m: &[NewMesh] = &[quad(0)];
    let part = Part { place: Place::Main, lods: &[m, &[], m], materials: None, distances: None };
    let (res, d) = written(&replace_parts(&template(FIXED), &[part], None).unwrap());
    assert_eq!(d.lods.iter().map(|l| l.models.len()).collect::<Vec<_>>(), [1, 0, 1, 0]);
    let level = |k: u64| (res.u64(SYS + 0x50 + k * 8).unwrap() != 0, res.u32(SYS + 0x80 + k * 4).unwrap());
    assert_eq!([0, 1, 2, 3].map(level), [(true, 0xFF01), (false, 0), (true, 0xFF01), (false, 0)]);
}

#[test]
fn a_mesh_of_the_kind_its_shader_is_not_there_for_is_refused() {
    let skinned = MeshModel { index: 0, skinned: true, bone: 0, bone_count: 1, render_mask: None };
    let mesh = NewMesh { model: Some(skinned), ..quad(0) };
    let err = replace_meshes(&template(FIXED), &[mesh]).unwrap_err().to_string();
    assert_eq!(err, "level 0, mesh 0 uses shader 0, the template only has []");
}

#[test]
fn a_component_type_the_writer_does_not_know_is_refused() {
    let mut t = template(FIXED);
    let types = TYPES.to_le_bytes();
    let at = t.system.windows(8).position(|w| w == types).unwrap();
    t.system[at..at + 8].copy_from_slice(&0x7755_5555_5599_6996u64.wrapping_add(0x8000).to_le_bytes());
    let err = replace_meshes(&t, &[quad(0)]).unwrap_err().to_string();
    assert!(err.contains("cannot be written"), "{err}");
}

#[test]
fn an_enhanced_texture_structure_is_no_donor_for_legacy() {
    let mut t = template(FIXED);
    // Without its dictionary.
    let group = (t.u64(SYS + 0x10).unwrap() - SYS) as usize;
    t.system[group + 8..group + 16].fill(0);
    let materials = [NewMaterial { shader: 1, texture: Some(texture_from_rgba("x", 4, 4, &[1; 64]).unwrap()) }];
    let write = |donor: &Resource| replace_with_materials(&t, &[quad(0)], &materials, Some(donor));
    assert!(write(&super::super::tests::template_with(1, true)).is_err());
    let d = read_back(&write(&template(FIXED)).unwrap()).unwrap();
    assert_eq!(d.textures.unwrap().textures[0].name, "x");
}
