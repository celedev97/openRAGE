use super::support::*;
use crate::render::{Image, Materials};
use rage_formats::drawable::{MaskDecal, Mesh, Shader, param};
use std::sync::Arc;

const RED: [u8; 4] = [255, 0, 0, 255];
const GREEN_FAINT: [u8; 4] = [0, 255, 0, 77];
const BLUE_CUT: [u8; 4] = [0, 0, 255, 76];
const WHITE: [u8; 4] = [255, 255, 255, 255];

fn four_colours() -> rage_formats::texture::Texture {
    texture("tex", 2, 2, &[RED, GREEN_FAINT, BLUE_CUT, WHITE])
}

fn textured(hash: u32) -> crate::models::LoadedModel {
    model(vec![quad()], vec![shader(hash, &[(param::DIFFUSE_TEX, "tex")])], vec![four_colours()])
}

#[test]
fn the_texture_colours_the_pixels_they_are_mapped_to() {
    let model = textured(7);
    let image = draw(&model, &model.default_look(), &view());
    assert_eq!(pixel(&image, W, 8, 8), [LIT, 0, 0, 255]);
    assert_eq!(pixel(&image, W, 24, 24), [LIT, LIT, LIT, 255]);
}

#[test]
fn texels_below_the_alpha_threshold_are_cut_out_and_those_at_it_are_not() {
    let model = textured(7);
    let image = draw(&model, &model.default_look(), &view());
    assert_eq!(pixel(&image, W, 24, 8), [0, LIT, 0, 255]);
    assert_eq!(pixel(&image, W, 8, 24), [0, 0, 0, 0]);
}

#[test]
fn skin_shaders_draw_their_texture_opaque() {
    let model = textured(0x5fef7400);
    let image = draw(&model, &model.default_look(), &view());
    assert_eq!(pixel(&image, W, 8, 24), [0, 0, LIT, 255]);
}

#[test]
fn the_tint_multiplies_the_texture() {
    let model = textured(7);
    let mut look = model.default_look();
    look.materials[0].tint = [0.5, 1.0, 1.0, 1.0];
    let image = draw(&model, &look, &view());
    assert_eq!(pixel(&image, W, 8, 8), [114, 0, 0, 255]);
    assert_eq!(pixel(&image, W, 24, 24), [114, LIT, LIT, 255]);
}

#[test]
fn a_texture_that_is_not_found_leaves_the_plain_colour() {
    let model = model(vec![quad()], vec![shader(7, &[(param::DIFFUSE_TEX, "missing")])], vec![four_colours()]);
    let look = model.default_look();
    assert_eq!(look.materials[0].tint, crate::models::PLAIN);
    let image = draw(&model, &look, &view());
    assert_eq!(pixel(&image, W, 8, 8), [165, 165, 169, 255]);
    assert!(Materials::new(&model).pictures(0, 0).iter().all(Option::is_none));
}

#[test]
fn a_mesh_without_matching_uvs_is_drawn_without_its_texture() {
    let mut mesh = quad();
    mesh.uvs.pop();
    let model = model(vec![mesh], vec![shader(7, &[(param::DIFFUSE_TEX, "tex")])], vec![four_colours()]);
    let image = draw(&model, &model.default_look(), &view());
    assert_eq!(pixel(&image, W, 24, 24), [LIT, LIT, LIT, 255]);
    assert_eq!(pixel(&image, W, 8, 24), [LIT, LIT, LIT, 255]);
}

#[test]
fn vertex_normals_change_the_light_and_a_wrong_count_is_ignored() {
    let lit = |normal: [f32; 3], count: usize| {
        let mut mesh = triangle(0, 0.0);
        mesh.normals = vec![normal; count];
        let model = model(vec![mesh], vec![], vec![]);
        pixel(&draw(&model, &model.default_look(), &view()), W, 16, 16)[0]
    };
    assert_eq!(lit([0.0, -1.0, 0.0], 3), LIT);
    assert_eq!(lit([1.0, 0.0, 0.0], 3), 63);
    assert_eq!(lit([0.0, 0.0, 1.0], 3), 89);
    assert_eq!(lit([1.0, 0.0, 0.0], 2), LIT);
}

fn overlaid(overlay: [u8; 4], uvs1: usize) -> Vec<u8> {
    let mut mesh = quad();
    mesh.uvs1 = vec![[0.5, 0.5]; uvs1];
    let sh = shader(7, &[(param::DIFFUSE_TEX, "tex"), (param::DIFFUSE_TEX2, "over")]);
    let model = model(vec![mesh], vec![sh], vec![four_colours(), texture("over", 1, 1, &[overlay])]);
    draw(&model, &model.default_look(), &view())
}

#[test]
fn an_opaque_overlay_replaces_the_base_colour() {
    assert_eq!(pixel(&overlaid([0, 0, 255, 255], 4), W, 8, 8), [0, 0, LIT, 255]);
}

#[test]
fn a_transparent_overlay_leaves_the_base_colour() {
    assert_eq!(pixel(&overlaid([0, 0, 255, 0], 4), W, 8, 8), [LIT, 0, 0, 255]);
}

#[test]
fn a_half_transparent_overlay_mixes_with_the_base() {
    let mixed = pixel(&overlaid([0, 0, 255, 128], 4), W, 8, 8);
    assert_eq!(mixed[3], 255);
    assert!(mixed[0] > 100 && mixed[0] < 130, "{mixed:?}");
    assert!(mixed[2] > 100 && mixed[2] < 130, "{mixed:?}");
}

#[test]
fn an_overlay_needs_a_second_uv_set_for_every_vertex() {
    assert_eq!(pixel(&overlaid([0, 0, 255, 255], 3), W, 8, 8), [LIT, 0, 0, 255]);
    assert_eq!(pixel(&overlaid([0, 0, 255, 255], 0), W, 8, 8), [LIT, 0, 0, 255]);
}

#[test]
fn the_pictures_of_a_shader_are_its_four_textures() {
    let sh = shader(
        7,
        &[
            (param::DIFFUSE_TEX, "tex"),
            (param::DIFFUSE_TEX2, "over"),
            (param::BUMP_TEX, "norm"),
            (param::SPECULAR_TEX, "spec"),
        ],
    );
    let textures = vec![
        four_colours(),
        texture("over", 1, 1, &[RED]),
        texture("norm", 4, 2, &[WHITE; 8]),
        texture("spec", 1, 1, &[RED]),
    ];
    let model = model(vec![quad()], vec![sh], textures);
    let materials = Materials::new(&model);
    let pictures = materials.pictures(0, 0);
    let sizes: Vec<_> = pictures.iter().map(|p| p.map(|p| p.size())).collect();
    assert_eq!(sizes, [Some((2, 2)), Some((1, 1)), Some((4, 2)), Some((1, 1))]);
    assert_eq!(pictures[1].unwrap().rgba(), Some(&RED[..]));
    assert!(materials.pictures(0, 5).iter().all(Option::is_none));
    assert!(materials.pictures(3, 0).iter().all(Option::is_none));
}

#[test]
fn a_texture_used_twice_is_decoded_once() {
    let sh = shader(7, &[(param::DIFFUSE_TEX, "tex"), (param::BUMP_TEX, "TEX")]);
    let model = model(vec![quad()], vec![sh], vec![four_colours()]);
    let pictures = Materials::new(&model).pictures(0, 0).map(|p| p.cloned());
    assert!(Arc::ptr_eq(pictures[0].as_ref().unwrap(), pictures[2].as_ref().unwrap()));
}

#[test]
fn shared_textures_are_one_image_that_lets_go_of_its_source() {
    let mut model = model(vec![quad()], vec![shader(7, &[(param::DIFFUSE_TEX, "tex")])], vec![]);
    let shared = Arc::new(four_colours());
    model.set_shared(vec![Arc::clone(&shared)]);
    assert!(model.materials[0].textured);
    let (first, second) = (Materials::new(&model), Materials::new(&model));
    let (a, b) = (first.pictures(0, 0)[0].unwrap(), second.pictures(0, 0)[0].unwrap());
    assert!(Arc::ptr_eq(a, b));
    assert!(Arc::ptr_eq(&a.source().unwrap(), &shared));
    assert_eq!(a.size(), (2, 2));
    assert_eq!(&a.rgba().unwrap()[..4], &RED);
    first.release();
    assert!(a.source().is_none());
    assert_eq!(&a.rgba().unwrap()[..4], &RED, "what was decoded stays");
    let image = draw(&model, &model.default_look(), &view());
    assert_eq!(pixel(&image, W, 8, 8), [LIT, 0, 0, 255]);
}

#[test]
fn an_image_released_before_it_was_decoded_has_no_pixels() {
    let mut model = model(vec![quad()], vec![shader(7, &[(param::DIFFUSE_TEX, "tex")])], vec![]);
    model.set_shared(vec![Arc::new(four_colours())]);
    let materials = Materials::new(&model);
    materials.release();
    assert!(materials.pictures(0, 0)[0].unwrap().rgba().is_none());
}

#[test]
fn a_texture_of_the_shared_set_is_not_used_when_the_model_has_its_own() {
    let mut model = textured(7);
    model.set_shared(vec![Arc::new(texture("tex", 1, 1, &[WHITE]))]);
    let materials = Materials::new(&model);
    assert_eq!(materials.pictures(0, 0)[0].unwrap().size(), (2, 2));
}

#[test]
fn texture_coordinates_wrap_around() {
    let rgba = [RED, WHITE].concat();
    let image = Image::decoded(2, 1, rgba.clone());
    assert_eq!(image.sample(&rgba, 0.25, 0.5), RED);
    assert_eq!(image.sample(&rgba, 1.25, 7.5), RED);
    assert_eq!(image.sample(&rgba, -0.25, 0.0), WHITE);
    assert_eq!(image.sample(&rgba, 0.75, -3.1), WHITE);
}

#[test]
fn terrain_in_four_layers_hands_its_layers_to_the_graphics_card() {
    use rage_formats::drawable::param::{DIFFUSE_TEX, TERRAIN_ATLAS};
    let atlas = rage_formats::drawable::terrain_atlas_name(["a", "b", "c", "d"]);
    let samplers = [(DIFFUSE_TEX, "a"), (TERRAIN_ATLAS, atlas.as_str())];
    let textures = ["a", atlas.as_str()].map(|n| texture(n, 1, 1, &[[9, 9, 9, 0]]));
    let model = model(vec![quad()], vec![shader(1, &samplers)], textures.into());
    let materials = Materials::new(&model);
    assert!(materials.terrain(0, 0) && materials.ground(0, 0));
    let [base, layers, normal, specular] = materials.pictures(0, 0);
    assert!(base.is_some() && layers.is_some() && normal.is_none() && specular.is_none());
    // Its first layer, as the colour where the layers are not mixed: opaque.
    assert_eq!(base.unwrap().rgba().unwrap(), [9, 9, 9, 255]);
    // Without the picture of its layers it is drawn as other ground.
    let model = super::support::model(vec![quad()], vec![shader(1, &samplers)], vec![texture("a", 1, 1, &[WHITE])]);
    assert!(!Materials::new(&model).terrain(0, 0));
}

#[test]
fn near_terrain_of_gta6_hands_its_cell_from_afar_to_the_graphics_card() {
    use rage_formats::drawable::param::{DIFFUSE_TEX, TERRAIN_ATLAS, TERRAIN_FAR};
    let atlas = rage_formats::drawable::terrain_atlas_name(["a", "b", "c", "d"]);
    let samplers = [(DIFFUSE_TEX, "a"), (TERRAIN_ATLAS, atlas.as_str()), (TERRAIN_FAR, "cell")];
    let textures = |names: &[&str]| names.iter().map(|n| texture(n, 1, 1, &[RED])).collect::<Vec<_>>();
    let with = Materials::new(&model(vec![quad()], vec![shader(1, &samplers)], textures(&["a", &atlas, "cell"])));
    assert!(with.terrain(0, 0) && with.far(0, 0) && !with.tinted(0, 0));
    // The third picture, where other models have their normal map.
    assert_eq!(with.pictures(0, 0)[2].and_then(|p| p.rgba()), Some(&RED[..]));
    // A cell without the picture is drawn by its layers alone.
    let without = Materials::new(&model(vec![quad()], vec![shader(1, &samplers)], textures(&["a", &atlas])));
    assert!(without.terrain(0, 0) && !without.far(0, 0) && without.pictures(0, 0)[2].is_none());
}

#[test]
fn rdr2_terrain_is_tinted_and_mixed_by_its_mask_alone() {
    use rage_formats::drawable::param::{DIFFUSE_TEX, LOOKUP_TEX, TERRAIN_ATLAS, TERRAIN_TINT};
    let atlas = rage_formats::drawable::terrain_atlas_name(["a", "b", "c", "d"]);
    let gta5 = [(DIFFUSE_TEX, "t"), (TERRAIN_ATLAS, atlas.as_str()), (LOOKUP_TEX, "mask")];
    let rdr2 = [gta5[0], gta5[1], gta5[2], (TERRAIN_TINT, "t")];
    // Red all over: the second layer.
    let textures = || ["t", atlas.as_str(), "mask"].map(|n| texture(n, 1, 1, &[RED])).into();
    let tinted = Materials::new(&model(vec![quad()], vec![shader(1, &rdr2)], textures()));
    assert!(tinted.terrain(0, 0) && tinted.tinted(0, 0));
    // Its mask goes to the graphics card as the fourth picture, as GTA V's does.
    let [base, layers, normal, mask] = tinted.pictures(0, 0);
    assert!(base.is_some() && layers.is_some() && normal.is_none());
    assert_eq!(mask.and_then(|m| m.rgba()), Some(&RED[..]));
    // GTA V's has the same pictures, but is not tinted: its vertices mix it with the mask.
    let plain = Materials::new(&model(vec![quad()], vec![shader(1, &gta5)], textures()));
    assert!(plain.terrain(0, 0) && !plain.tinted(0, 0));
    assert!(plain.pictures(0, 0)[2].is_none() && plain.pictures(0, 0)[3].is_some());
    // Without its mask it is not mixed so: drawn as GTA V's.
    let two = vec![texture("t", 1, 1, &[RED]), texture(&atlas, 1, 1, &[RED])];
    let bare = Materials::new(&model(vec![quad()], vec![shader(1, &[rdr2[0], rdr2[1], rdr2[3]])], two));
    assert!(bare.terrain(0, 0) && !bare.tinted(0, 0));
}

/// A square with a picture whose corners are red, green, blue and white.
fn decal(decal: MaskDecal, colour: [f32; 4]) -> crate::models::LoadedModel {
    let shader = Shader { decal: Some(decal), ..shader(7, &[(param::DIFFUSE_TEX, "tex")]) };
    let channels = [RED, [0, 255, 0, 255], [0, 0, 255, 255], WHITE];
    let mesh = Mesh { colors: vec![colour; 4], ..quad() };
    model(vec![mesh], vec![shader], vec![texture("tex", 2, 2, &channels)])
}

#[test]
fn dirt_shows_the_vertices_colour_where_the_channel_of_its_mask_is() {
    let corners = |m: &crate::models::LoadedModel| {
        let image = draw(m, &m.default_look(), &view());
        [(8, 8), (24, 8), (8, 24), (24, 24)].map(|(x, y)| pixel(&image, W, x, y))
    };
    let (dark, none) = ([0, 0, 0, 255], [0; 4]);
    let black = [0.0, 0.0, 0.0, 1.0];
    assert_eq!(corners(&decal(MaskDecal::Dirt([1.0, 0.0, 0.0]), black)), [dark, none, none, dark]);
    assert_eq!(corners(&decal(MaskDecal::Dirt([0.0, 1.0, 0.0]), black)), [none, dark, none, dark]);
    assert_eq!(corners(&decal(MaskDecal::Dirt([0.0, 0.0, 1.0]), black)), [none, none, dark, dark]);
    let coloured = corners(&decal(MaskDecal::Dirt([1.0, 0.0, 0.0]), [0.0, 1.0, 0.0, 1.0]));
    assert_eq!(coloured, [[0, LIT, 0, 255], none, none, [0, LIT, 0, 255]]);
    let faded = corners(&decal(MaskDecal::Dirt([1.0, 0.0, 0.0]), [0.0, 0.0, 0.0, 0.1]));
    assert_eq!(faded, [none; 4], "the vertices' alpha fades it");
}

#[test]
fn neither_shadows_for_afar_nor_dirt_without_its_picture_are_drawn() {
    let shadow = decal(MaskDecal::FarShadow, [1.0; 4]);
    assert_eq!(covered(&draw(&shadow, &shadow.default_look(), &view())), 0);
    let mut dirt = decal(MaskDecal::Dirt([1.0, 0.0, 0.0]), [1.0; 4]);
    dirt.drawables[0].1.textures = None;
    assert_eq!(covered(&draw(&dirt, &dirt.default_look(), &view())), 0);
}
