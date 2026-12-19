//! Vehicle paint for preview pictures: the game's colour list (`<Colors>` of
//! `carcols.ymt`) and each vehicle's colour combinations (`carvariations`),
//! put on the model's paint materials.

use std::collections::HashMap;

use crate::models::{LoadedModel, Look};

/// The colours of a combination (RGB): paint, rims, interior trim and dashboard.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Paint {
    pub primary: [u8; 3],
    pub secondary: [u8; 3],
    pub wheels: Option<[u8; 3]>,
    pub interior: Option<[u8; 3]>,
    pub dashboard: Option<[u8; 3]>,
}

/// The colour list of a `carcols` file (`0xAARRGGBB` values in order); empty
/// for those without one (most DLC `carcols.meta`).
pub fn parse_palette(xml: &str) -> Vec<[u8; 3]> {
    let Ok(doc) = roxmltree::Document::parse(xml) else { return Vec::new() };
    let Some(colors) = doc.root_element().children().find(|c| c.has_tag_name("Colors")) else { return Vec::new() };
    colors
        .children()
        .filter(|c| c.has_tag_name("Item"))
        .map(|item| {
            let value = item.children().find(|c| c.has_tag_name("color")).and_then(|c| c.attribute("value"));
            let argb = value.and_then(|v| u32::from_str_radix(v.trim_start_matches("0x"), 16).ok()).unwrap_or(0);
            [(argb >> 16) as u8, (argb >> 8) as u8, argb as u8]
        })
        .collect()
}

/// Colour combinations by model name (lower case): palette indices of
/// primary, secondary, pearl, wheels, interior and dashboard.
pub fn parse_variations(xml: &str) -> HashMap<String, Vec<Vec<usize>>> {
    let Ok(doc) = roxmltree::Document::parse(xml) else { return HashMap::new() };
    let mut out = HashMap::new();
    let lists = doc.root_element().children().filter(|c| c.has_tag_name("variationData"));
    for item in lists.flat_map(|l| l.children().filter(|c| c.has_tag_name("Item"))) {
        let name = child_text(item, "modelName").unwrap_or_default().to_ascii_lowercase();
        let combos: Vec<Vec<usize>> = item
            .children()
            .filter(|c| c.has_tag_name("colors"))
            .flat_map(|c| c.children().filter(|i| i.has_tag_name("Item")))
            .filter_map(|i| child_text(i, "indices"))
            .map(|t| t.split_whitespace().filter_map(|n| n.parse().ok()).collect())
            .collect();
        if !name.is_empty() && !combos.is_empty() {
            out.insert(name, combos);
        }
    }
    out
}

fn child_text<'a>(node: roxmltree::Node<'a, 'a>, name: &str) -> Option<&'a str> {
    node.children().find(|c| c.has_tag_name(name)).and_then(|c| c.text()).map(str::trim)
}

/// Whether a colour is light enough to show the shape of a body.
fn shows_shape(c: [u8; 3]) -> bool {
    c.iter().any(|&v| v > 40)
}

/// Whether a colour is a colour, not white, grey or black.
fn colourful(c: [u8; 3]) -> bool {
    let (max, min) = (c.iter().max().copied().unwrap_or(0), c.iter().min().copied().unwrap_or(0));
    max - min >= 40
}

/// The vehicle's colour combinations with their colours from `palette`
/// (combinations naming no known colour are left out).
pub fn combinations(combos: &[Vec<usize>], palette: &[[u8; 3]]) -> Vec<Paint> {
    let colour = |i: Option<&usize>| i.and_then(|&i| palette.get(i)).copied();
    let mut out: Vec<Paint> = Vec::new();
    for c in combos {
        let Some(primary) = colour(c.first()) else { continue };
        let paint = Paint {
            primary,
            secondary: colour(c.get(1)).unwrap_or(primary),
            wheels: colour(c.get(3)),
            interior: colour(c.get(4)),
            dashboard: colour(c.get(5)),
        };
        if !out.contains(&paint) {
            out.push(paint);
        }
    }
    out
}

/// Which of `paints` to show by default, picked by `seed` (the vehicle
/// name's hash) so that vehicles vary. Colourful primaries come first, then
/// any that is not near black (a black body shows little of its shape),
/// then the rest.
pub fn default_index(paints: &[Paint], seed: u32) -> Option<usize> {
    let tiers: [&dyn Fn(&Paint) -> bool; 3] = [&|p| colourful(p.primary), &|p| shows_shape(p.primary), &|_| true];
    let from: Vec<usize> = tiers
        .iter()
        .map(|keep| (0..paints.len()).filter(|&i| keep(&paints[i])).collect::<Vec<_>>())
        .find(|t| !t.is_empty())?;
    from.get(seed as usize % from.len()).copied()
}

/// The paint shown by default (see [`default_index`]).
pub fn pick(combos: &[Vec<usize>], palette: &[[u8; 3]], seed: u32) -> Option<Paint> {
    let all = combinations(combos, palette);
    default_index(&all, seed).map(|i| all[i])
}

/// What a material shows as, for the renderer's studio light.
#[derive(Debug, Clone, Copy)]
pub struct Kinds {
    pub paint: f32,
    pub glass: f32,
}

fn unit(c: [u8; 3], kind: f32) -> [f32; 4] {
    [f32::from(c[0]) / 255.0, f32::from(c[1]) / 255.0, f32::from(c[2]) / 255.0, kind]
}

/// The colour of the combination a shader takes, if any: paint on
/// `vehicle_paint*` (secondary on `vehicle_paint2*`), the trim colour on the
/// interior's (grey) textures, the dashboard colour on the dashboard's.
/// GTA IV's paint is named after the colour it takes (see `rage_formats::wdr`).
pub fn colour_for(shader: &str, paint: &Paint) -> Option<[u8; 3]> {
    if let Some(colour) = shader.strip_prefix("gta_vehicle_paint") {
        return match colour {
            "1" => Some(paint.primary),
            "2" => Some(paint.secondary),
            _ => None,
        };
    }
    if shader.starts_with("vehicle_paint2") {
        Some(paint.secondary)
    } else if shader.starts_with("vehicle_paint") {
        Some(paint.primary)
    } else if shader.starts_with("vehicle_interior") {
        paint.interior
    } else if shader.starts_with("vehicle_dash") {
        paint.dashboard
    } else {
        None
    }
}

/// The name of a vehicle shader, empty for those that take nothing of a paint.
fn shader_name(hash: u32) -> &'static str {
    /// GTA IV's, which the list of GTA V's names does not have.
    const GTA4: [&str; 5] = [
        "gta_vehicle_paint1",
        "gta_vehicle_paint2",
        "gta_vehicle_paint3",
        "gta_vehicle_vehglass",
        "gta_vehicle_vehglass_inner",
    ];
    rage_formats::shaders::name(hash)
        .or_else(|| GTA4.into_iter().find(|n| rage_core::hash::joaat(n) == hash))
        .unwrap_or_default()
}

/// Puts the colours of `paint` on the model's materials (see [`colour_for`])
/// and marks paint and glass with `kinds` (in the colour's fourth value),
/// when given.
pub fn apply(model: &LoadedModel, look: &mut Look, paint: Option<Paint>, kinds: Option<Kinds>) {
    for (slot, m) in model.materials.iter().zip(look.materials.iter_mut()) {
        let name = shader_name(slot.name_hash);
        let colour = paint.as_ref().and_then(|p| if slot.wheel { p.wheels } else { colour_for(name, p) });
        if let Some(c) = colour {
            m.tint = unit(c, m.tint[3]);
        }
        let kind = kinds.and_then(|k| {
            if slot.paint || name.starts_with("gta_vehicle_paint") {
                Some(k.paint)
            } else if name.trim_start_matches("gta_").starts_with("vehicle_vehglass") {
                Some(k.glass)
            } else {
                None
            }
        });
        if let Some(k) = kind {
            m.tint[3] = k;
        }
    }
}
