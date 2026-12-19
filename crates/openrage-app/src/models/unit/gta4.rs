use rage_core::hash::joaat;

use super::support::{dictionary, drawable, shader, texture, triangle};
use crate::models::{Part, gta4_mark_heads, show_whole_bodies};

fn shown(sizes: &[(&str, bool, usize)]) -> Vec<String> {
    let mut parts: Vec<Part> = sizes
        .iter()
        .enumerate()
        .map(|(drawable, (name, visible, _))| Part {
            name: (*name).to_owned(),
            group: String::new(),
            drawable,
            transform: rage_formats::math::IDENTITY,
            visible: *visible,
            bone: None,
        })
        .collect();
    show_whole_bodies(&mut parts, &sizes.iter().map(|s| s.2).collect::<Vec<_>>());
    parts.into_iter().filter(|p| p.visible).map(|p| p.name).collect()
}

#[test]
fn a_stand_in_gives_way_to_the_first_whole_variant_of_the_body() {
    let names = shown(&[
        ("uppr_002_u", false, 900),
        ("uppr_000_u", true, 12),
        ("uppr_001_u", false, 10),
        ("uppr_003_u", false, 800),
        ("lowr_000_u", true, 500),
        ("lowr_001_u", false, 600),
        ("feet_000_u", true, 4),
        ("suse_000_u", true, 4),
        ("suse_001_u", false, 300),
    ]);
    // Nothing better for the feet; glasses and the like stay off.
    assert_eq!(names, ["uppr_002_u", "lowr_000_u", "feet_000_u", "suse_000_u"]);
}

#[test]
fn heads_with_a_skins_texture_get_the_skin_shader() {
    let ped = joaat("gta_ped");
    let clear = texture("HEAD_DIFF_000", 2, 1, &[1, 1, 1, 0, 1, 1, 1, 9]);
    let solid = texture("head_diff_001", 2, 1, &[1, 1, 1, 255, 1, 1, 1, 0]);
    let hair = texture("hair_diff_000", 2, 1, &[0; 8]);
    let shaders = ["HEAD_DIFF_000", "head_diff_001", "hair_diff_000", "head_diff_missing"].map(|t| shader(ped, &[t]));
    let mut drawables = vec![("head_000_r".to_owned(), drawable(shaders.to_vec(), vec![triangle(0)]))];
    gta4_mark_heads(&mut drawables, &[("x.wtd".to_owned(), dictionary(vec![clear, solid, hair]))]);
    let hashes: Vec<u32> = drawables[0].1.shaders.iter().map(|s| s.name_hash).collect();
    assert_eq!(hashes, [joaat("gta_ped_skin"), ped, ped, ped]);
}
