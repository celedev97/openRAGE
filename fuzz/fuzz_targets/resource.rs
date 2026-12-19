//! The parsers that read a resource's memory pages: textures, models,
//! collision, animation, scripts, metadata, map paths and more, for GTA IV,
//! GTA V and RDR2. The first input byte picks the parser.
#![no_main]

use libfuzzer_sys::fuzz_target;
use openrage_fuzz::resource;
use rage_formats::{anim, collision, meta, model, openformats, script, text, texture, world};
use rage_resource::Resource;

/// Decodes the first few textures, the step that turns their data into pixels.
fn decode(textures: &[rage_formats::texture::Texture]) {
    for t in textures.iter().take(4) {
        let _ = t.to_rgba();
    }
}

fn run(selector: u8, res: &Resource) {
    match selector % 46 {
        0 => {
            if let Ok(dict) = texture::ytd::parse(res) {
                decode(&dict.textures);
            }
        }
        1 => drop(model::drawable::parse_ydr(res)),
        2 => drop(model::drawable::parse_yft(res)),
        3 => drop(model::drawable::parse_fragment(res)),
        4 => drop(model::drawable::parse_ydd(res)),
        5 => drop(collision::ybn::parse(res)),
        6 => drop(collision::ybn::parse_embedded(res, true)),
        7 => drop(anim::clip::parse_ycd(res)),
        8 => drop(anim::clip::parse_ycd_rdr2(res)),
        9 => drop(meta::parse(res)),
        10 => drop(script::ysc::parse(res)),
        11 => drop(text::ldb::parse(res)),
        12 => drop(world::paths::parse(res, "ynd")),
        13 => drop(world::paths::parse(res, "yvr")),
        14 => drop(world::paths::parse(res, "ywr")),
        15 => drop(world::paths::parse(res, "ynv")),
        16 => drop(anim::expression::parse(res)),
        17 => drop(world::wpfl::parse(res)),
        18 => drop(world::pt6::parse(res)),
        19 => drop(model::wdr::parse_wdr(res)),
        20 => drop(model::wdr::parse_wdd(res)),
        21 => drop(model::wdr::parse_wft(res)),
        22 => drop(collision::wbn::parse_wbn(res)),
        23 => drop(collision::wbn::parse_wbd(res)),
        24 => drop(anim::wad::parse_wad(res)),
        25 => drop(anim::motion6::parse(res)),
        26 => drop(anim::compute_graph6::parse(res)),
        27 => drop(anim::fid6::parse(res)),
        28 => drop(anim::compute_scheme6::parse(res)),
        29 => drop(anim::clip6::parse(res)),
        30 => drop(anim::clip6::parse_animations(res)),
        31 => drop(anim::matcher6::parse(res)),
        32 => drop(anim::rig6::parse(res)),
        33 => drop(anim::secondary6::parse_map(res)),
        34 => drop(anim::secondary6::parse_motion(res)),
        35 => drop(anim::filter6::parse(res)),
        36 => drop(model::vertex6::parse(res)),
        37 => drop(model::tangent_lut6::parse(res)),
        38 => drop(script::script6::parse(res)),
        39 => drop(openformats::read_ydr(res, "fuzz")),
        40 => drop(openformats::read_yft(res, "fuzz")),
        41 => drop(openformats::read_ydd(res)),
        42 => drop(openformats::read_ytd(res)),
        43 => drop(model::drawable6::parse(&res.system, &res.graphics)),
        44 => {
            if let Ok(dict) = texture::td6::parse(&res.system, &res.graphics) {
                decode(&dict.textures);
            }
        }
        _ => drop(collision::bn6::parse(&res.system)),
    }
}

fuzz_target!(|data: &[u8]| {
    if let Some((selector, res)) = resource(data) {
        run(selector, &res);
    }
});
