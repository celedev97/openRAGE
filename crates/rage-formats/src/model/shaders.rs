//! Names of GTA V shaders, so drawables (which only store name hashes) can
//! show which material is which, and friendly labels for the common ones.

use std::collections::HashMap;
use std::sync::{OnceLock, RwLock};

use rage_core::hash::joaat;

/// Shader names used by GTA V models (vehicles, peds, props, map objects).
const NAMES: &[&str] = &[
    // Vehicles
    "vehicle_badges",
    "vehicle_basic",
    "vehicle_blurredrotor",
    "vehicle_blurredrotor_emissive",
    "vehicle_cloth",
    "vehicle_cloth2",
    "vehicle_cutout",
    "vehicle_dash_emissive",
    "vehicle_dash_emissive_opaque",
    "vehicle_decal",
    "vehicle_decal2",
    "vehicle_detail",
    "vehicle_detail2",
    "vehicle_emissive_alpha",
    "vehicle_emissive_opaque",
    "vehicle_generic",
    "vehicle_interior",
    "vehicle_interior2",
    "vehicle_licenseplate",
    "vehicle_lights",
    "vehicle_lightsemissive",
    "vehicle_lightsemissive_siren",
    "vehicle_mesh",
    "vehicle_mesh2_enveff",
    "vehicle_mesh_enveff",
    "vehicle_nosplash",
    "vehicle_nowater",
    "vehicle_paint1",
    "vehicle_paint1_enveff",
    "vehicle_paint2",
    "vehicle_paint2_enveff",
    "vehicle_paint3",
    "vehicle_paint3_enveff",
    "vehicle_paint3_lvr",
    "vehicle_paint4",
    "vehicle_paint4_emissive",
    "vehicle_paint4_enveff",
    "vehicle_paint5_enveff",
    "vehicle_paint6",
    "vehicle_paint6_enveff",
    "vehicle_paint7",
    "vehicle_paint7_enveff",
    "vehicle_paint8",
    "vehicle_paint9",
    "vehicle_shuts",
    "vehicle_tire",
    "vehicle_tire_emissive",
    "vehicle_track",
    "vehicle_track_ammo",
    "vehicle_track_cutout",
    "vehicle_track_emissive",
    "vehicle_track_siren",
    "vehicle_track2",
    "vehicle_track2_emissive",
    "vehicle_vehglass",
    "vehicle_vehglass_inner",
    // Peds
    "ped",
    "ped_alpha",
    "ped_cloth",
    "ped_cloth_enveff",
    "ped_decal",
    "ped_decal_decoration",
    "ped_decal_expensive",
    "ped_decal_nodiff",
    "ped_default",
    "ped_default_cloth",
    "ped_default_enveff",
    "ped_default_mp",
    "ped_default_palette",
    "ped_emissive",
    "ped_enveff",
    "ped_fur",
    "ped_hair_cutout_alpha",
    "ped_hair_spiked",
    "ped_nopeddamagedecals",
    "ped_palette",
    "ped_wrinkle",
    "ped_wrinkle_cloth",
    "ped_wrinkle_cloth_enveff",
    "ped_wrinkle_cs",
    "ped_wrinkle_enveff",
    // General
    "cable",
    "cloth_default",
    "cloth_normal_spec",
    "cloth_normal_spec_alpha",
    "cloth_normal_spec_cutout",
    "cloth_normal_spec_tnt",
    "cloth_spec_alpha",
    "cloth_spec_cutout",
    "cutout_fence",
    "cutout_fence_normal",
    "decal",
    "decal_dirt",
    "decal_emissive_only",
    "decal_emissivenight_only",
    "decal_glue",
    "decal_normal_only",
    "decal_shadow_only",
    "decal_spec_only",
    "decal_tnt",
    "default",
    "default_detail",
    "default_noedge",
    "default_spec",
    "default_terrain_wet",
    "default_tnt",
    "default_um",
    "distance_map",
    "emissive",
    "emissive_additive_alpha",
    "emissive_additive_uv_alpha",
    "emissive_alpha",
    "emissive_alpha_tnt",
    "emissive_clip",
    "emissive_speclum",
    "emissive_tnt",
    "emissivenight",
    "emissivenight_alpha",
    "emissivenight_geomnightonly",
    "emissivestrong",
    "emissivestrong_alpha",
    "glass",
    "glass_breakable",
    "glass_breakable_screendooralpha",
    "glass_displacement",
    "glass_emissive",
    "glass_emissive_alpha",
    "glass_emissivenight",
    "glass_emissivenight_alpha",
    "glass_env",
    "glass_normal_spec_reflect",
    "glass_pv",
    "glass_pv_env",
    "glass_reflect",
    "glass_spec",
    "grass",
    "grass_batch",
    "grass_fur",
    "grass_fur_mask",
    "leaves",
    "minimap",
    "mirror_crack",
    "mirror_decal",
    "mirror_default",
    "normal",
    "normal_alpha",
    "normal_cubemap_reflect",
    "normal_decal",
    "normal_decal_pxm",
    "normal_decal_pxm_tnt",
    "normal_decal_tnt",
    "normal_detail",
    "normal_detail_dpm",
    "normal_detail_dpm_tnt",
    "normal_detail_dpm_wrap",
    "normal_diffspec",
    "normal_diffspec_detail",
    "normal_diffspec_detail_dpm",
    "normal_diffspec_detail_tnt",
    "normal_diffspec_tnt",
    "normal_pxm",
    "normal_pxm_tnt",
    "normal_reflect",
    "normal_reflect_alpha",
    "normal_reflect_decal",
    "normal_screendooralpha",
    "normal_spec",
    "normal_spec_alpha",
    "normal_spec_batch",
    "normal_spec_cubemap_reflect",
    "normal_spec_decal",
    "normal_spec_decal_detail",
    "normal_spec_decal_nopuddle",
    "normal_spec_decal_pxm",
    "normal_spec_decal_tnt",
    "normal_spec_detail",
    "normal_spec_detail_dpm",
    "normal_spec_detail_dpm_tnt",
    "normal_spec_detail_dpm_vertdecal_tnt",
    "normal_spec_detail_tnt",
    "normal_spec_dpm",
    "normal_spec_emissive",
    "normal_spec_pxm",
    "normal_spec_pxm_tnt",
    "normal_spec_reflect",
    "normal_spec_reflect_decal",
    "normal_spec_reflect_emissivenight",
    "normal_spec_reflect_emissivenight_alpha",
    "normal_spec_screendooralpha",
    "normal_spec_tnt",
    "normal_spec_twiddle",
    "normal_spec_um",
    "normal_spec_wrinkle",
    "normal_terrain_wet",
    "normal_tnt",
    "normal_tnt_alpha",
    "normal_um",
    "normal_um_tnt",
    "parallax",
    "parallax_specmap",
    "radar",
    "reflect",
    "reflect_alpha",
    "reflect_decal",
    "sky_system",
    "spec",
    "spec_alpha",
    "spec_const",
    "spec_decal",
    "spec_reflect",
    "spec_reflect_alpha",
    "spec_reflect_decal",
    "spec_screendooralpha",
    "spec_tnt",
    "spec_twiddle_tnt",
    "terrain_cb_4lyr",
    "terrain_cb_4lyr_2tex",
    "terrain_cb_4lyr_lod",
    "terrain_cb_w_4lyr",
    "terrain_cb_w_4lyr_2tex",
    "terrain_cb_w_4lyr_2tex_blend",
    "terrain_cb_w_4lyr_lod",
    "trees",
    "trees_camera_aligned",
    "trees_lod",
    "trees_lod2",
    "trees_lod_tnt",
    "trees_normal",
    "trees_normal_diffspec",
    "trees_normal_spec",
    "trees_tnt",
    "water_decal",
    "water_fountain",
    "water_mesh",
    "water_poolenv",
    "water_river",
    "water_riverfoam",
    "water_riverlod",
    "water_riverocean",
    "water_rivershallow",
    "water_shallow",
    "water_terrainfoam",
    "weapon_emissive_tnt",
    "weapon_emissivestrong_alpha",
    "weapon_normal_spec_alpha",
    "weapon_normal_spec_cutout_palette",
    "weapon_normal_spec_detail_palette",
    "weapon_normal_spec_detail_tnt",
    "weapon_normal_spec_palette",
    "weapon_normal_spec_tnt",
];

fn table() -> &'static HashMap<u32, &'static str> {
    static TABLE: OnceLock<HashMap<u32, &'static str>> = OnceLock::new();
    TABLE.get_or_init(|| NAMES.iter().map(|n| (joaat(n), *n)).collect())
}

/// The shader's name, e.g. `vehicle_paint1`.
pub fn name(hash: u32) -> Option<&'static str> {
    table().get(&hash).copied()
}

/// Materials that are not game shaders (collision materials, path types, …):
/// a label and the colour to show them in.
type Registry = RwLock<HashMap<u32, (String, [f32; 4])>>;

fn registered() -> &'static Registry {
    static EXTRA: OnceLock<Registry> = OnceLock::new();
    EXTRA.get_or_init(Default::default)
}

/// Gives a material hash a label and a colour (e.g. `CONCRETE` for collisions).
pub fn register(hash: u32, label: impl Into<String>, color: [f32; 4]) {
    if let Ok(mut map) = registered().write() {
        map.insert(hash, (label.into(), color));
    }
}

/// The colour registered for a material, if any.
pub fn color(hash: u32) -> Option<[f32; 4]> {
    registered().read().ok()?.get(&hash).map(|(_, c)| *c)
}

/// Readable labels of the vehicle shaders, by technical name (without `_enveff`).
const FRIENDLY_LABELS: &[(&str, &str)] = &[
    ("vehicle_paint1", "Primary paint"),
    ("vehicle_paint2", "Secondary paint"),
    ("vehicle_paint3", "Paint 3 (pearl/livery)"),
    ("vehicle_paint3_lvr", "Paint 3 (pearl/livery)"),
    ("vehicle_paint4", "Paint 4"),
    ("vehicle_paint4_emissive", "Paint 4"),
    ("vehicle_paint5", "Paint 5"),
    ("vehicle_paint6", "Paint 6"),
    ("vehicle_paint7", "Paint 7"),
    ("vehicle_paint8", "Paint 8"),
    ("vehicle_paint9", "Paint 9"),
    ("vehicle_vehglass", "Glass"),
    ("vehicle_vehglass_inner", "Glass (inside)"),
    ("vehicle_tire", "Tyres"),
    ("vehicle_tire_emissive", "Tyres"),
    ("vehicle_interior", "Interior"),
    ("vehicle_interior2", "Interior"),
    ("vehicle_lightsemissive", "Lights"),
    ("vehicle_lights", "Lights"),
    ("vehicle_lightsemissive_siren", "Lights"),
    ("vehicle_badges", "Badges"),
    ("vehicle_licenseplate", "License plate"),
    ("vehicle_shuts", "Door shuts"),
    ("vehicle_dash_emissive", "Dashboard"),
    ("vehicle_dash_emissive_opaque", "Dashboard"),
    ("vehicle_mesh", "Body details"),
    ("vehicle_mesh2", "Body details"),
    ("vehicle_decal", "Decals"),
    ("vehicle_decal2", "Decals"),
];

/// A label for people: vehicle paints, glass, tyres, … get readable names;
/// other shaders their technical name.
pub fn label(hash: u32) -> String {
    if let Some((label, _)) = registered().read().ok().and_then(|m| m.get(&hash).cloned()) {
        return label;
    }
    let Some(name) = name(hash) else { return format!("Shader {hash:08x}") };
    let base = name.trim_end_matches("_enveff");
    FRIENDLY_LABELS
        .iter()
        .find(|(shader, _)| *shader == base)
        .map_or_else(|| name.to_owned(), |(_, friendly)| (*friendly).to_owned())
}

/// Whether the shader takes its colour from the car's paint (no colour texture).
pub fn is_paint(hash: u32) -> bool {
    name(hash).is_some_and(|n| n.starts_with("vehicle_paint"))
}

/// Shaders whose base texture keeps other data than opacity in its alpha
/// channel (GTA IV's skin shaders), so the texture is drawn opaque. Vehicle
/// paint is opaque too: its textures' alpha is a wear or dirt mask, and a
/// see-through one would cut holes into the body.
pub fn alpha_is_not_opacity(hash: u32) -> bool {
    static OPAQUE: OnceLock<[u32; 2]> = OnceLock::new();
    is_paint(hash) || OPAQUE.get_or_init(|| [joaat("gta_ped_skin"), joaat("gta_ped_skin_blendshape")]).contains(&hash)
}

/// Shaders of what lies on other things and is blended over them (road
/// markings, dirt, tracks): those named so, and RDR2's and GTA VI's, whose
/// names are not known.
pub fn is_decal(hash: u32) -> bool {
    const UNNAMED: [u32; 7] = [
        // RDR2's, and GTA VI's too.
        0xe0b4_c573,
        0xd41d_dcc3,
        0xec8e_6107,
        // GTA VI's dust, rust and dirt over the ground: colour pictures whose alpha is the shape.
        0x7074_6df0,
        0x42c6_4b5e,
        0x0b3c_a885,
        0x5ee4_53cc,
    ];
    UNNAMED.contains(&hash) || crate::names::value(hash).contains("decal")
}

/// Vehicle glass (windows, lights' covers inside): drawn see-through, over
/// what lies behind it, like decals.
pub fn is_vehicle_glass(hash: u32) -> bool {
    name(hash).is_some_and(|n| n.starts_with("vehicle_vehglass"))
}

/// RDR2's decal of wet mud in wheel tracks: its colour texture is white,
/// only its alpha says where the ground is wet (and darker). GTA VI uses the
/// same shader for coloured dirt, which is not wetness.
pub fn is_wetness(hash: u32) -> bool {
    hash == 0xec8e_6107
}

/// Shaders that draw nothing of their own: RDR2's meshes that only cast
/// shadows.
pub fn is_unseen(hash: u32) -> bool {
    hash == 0xe5d7_af85
}

/// GTA V's shaders that only change how the surface they lie on takes the
/// light: `decal_normal_only` bends its normals (rivets, seams, cracks),
/// `mirror_decal` lays a reflection over it (polished floors, puddles).
/// Nothing of them shows where neither is drawn. Their `DiffuseSampler` is
/// needed only for its alpha and mostly holds a normal map, or any other picture.
pub fn only_changes_light(hash: u32) -> bool {
    static NAMES: OnceLock<[u32; 2]> = OnceLock::new();
    NAMES.get_or_init(|| ["decal_normal_only", "mirror_decal"].map(joaat)).contains(&hash)
}

/// `glass_displacement`: glass that shifts what is seen through it.
pub(crate) fn is_displacement(hash: u32) -> bool {
    static DISPLACEMENT: OnceLock<u32> = OnceLock::new();
    *DISPLACEMENT.get_or_init(|| joaat("glass_displacement")) == hash
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decals_are_known_by_their_name_or_as_those_of_rdr2() {
        assert!(is_decal(0xec8e_6107) && !is_decal(joaat("default")));
        assert!(is_decal(0x7074_6df0) && is_decal(0x5ee4_53cc), "GTA VI's ground dirt");
        assert!(is_unseen(0xe5d7_af85) && !is_unseen(joaat("default")));
        assert!(is_vehicle_glass(joaat("vehicle_vehglass")) && is_vehicle_glass(joaat("vehicle_vehglass_inner")));
        assert!(!is_vehicle_glass(joaat("vehicle_paint1")));
        assert!(is_wetness(0xec8e_6107) && is_decal(0xec8e_6107) && !is_wetness(0xe0b4_c573));
    }

    #[test]
    fn shaders_that_only_change_the_light_are_known() {
        for name in ["decal_normal_only", "mirror_decal"] {
            assert!(only_changes_light(joaat(name)), "{name}");
        }
        // A frosted pane is there itself, only its picture is no colour.
        assert!(is_displacement(joaat("glass_displacement")));
        let others = ["decal", "normal_decal", "decal_dirt", "mirror_default", "glass", "emissive", "terrain_cb_4lyr"];
        for name in others.into_iter().chain(["glass_displacement"]) {
            assert!(!only_changes_light(joaat(name)), "{name}");
        }
        assert!(others.iter().all(|n| !is_displacement(joaat(n))));
    }

    #[test]
    fn gta4_skin_shaders_are_opaque() {
        assert!(alpha_is_not_opacity(0x5fef7400)); // gta_ped_skin_blendshape
        assert!(!alpha_is_not_opacity(0x8f1b78e6)); // gta_ped
    }

    #[test]
    fn known_names() {
        assert_eq!(name(0xf9fb7331), Some("vehicle_paint1"));
        assert_eq!(label(0x7c98d207), "Glass");
        assert!(is_paint(joaat("vehicle_paint2_enveff")));
        assert_eq!(label(1), "Shader 00000001");
    }

    #[test]
    fn the_name_table_has_one_entry_per_name() {
        assert_eq!(table().len(), NAMES.len());
    }

    #[test]
    fn unknown_hashes_have_no_name() {
        assert_eq!(name(0), None);
        assert!(!is_paint(0));
        assert!(!is_paint(joaat("vehicle_vehglass")));
    }

    #[test]
    fn labels_ignore_the_environment_suffix() {
        assert_eq!(label(joaat("vehicle_paint1_enveff")), "Primary paint");
        assert_eq!(label(joaat("vehicle_mesh_enveff")), "Body details");
        assert_eq!(label(joaat("vehicle_mesh2_enveff")), "Body details");
        assert_eq!(label(joaat("vehicle_vehglass_inner")), "Glass (inside)");
    }

    #[test]
    fn shaders_without_a_friendly_label_use_their_name() {
        assert_eq!(label(joaat("ped_fur")), "ped_fur");
        assert_eq!(label(joaat("vehicle_basic")), "vehicle_basic");
        assert_eq!(label(joaat("vehicle_paint3_enveff")), "Paint 3 (pearl/livery)");
        assert_eq!(label(joaat("vehicle_paint5_enveff")), "Paint 5");
    }

    #[test]
    fn registered_materials_get_a_label_and_a_colour() {
        let hash = 0xC0DE_0001;
        assert_eq!(color(hash), None);
        assert_eq!(label(hash), "Shader c0de0001");
        register(hash, "CONCRETE", [0.5, 0.5, 0.5, 1.0]);
        assert_eq!(label(hash), "CONCRETE");
        assert_eq!(color(hash), Some([0.5, 0.5, 0.5, 1.0]));
        register(hash, String::from("ASPHALT"), [0.1, 0.1, 0.1, 1.0]);
        assert_eq!(label(hash), "ASPHALT");
        assert_eq!(color(hash), Some([0.1, 0.1, 0.1, 1.0]));
    }

    #[test]
    fn a_game_shader_has_a_label_but_no_colour() {
        let hash = joaat("vehicle_decal2");
        assert_eq!(label(hash), "Decals");
        assert_eq!(color(hash), None, "a game shader has no colour of its own");
    }

    #[test]
    fn gta4_skin_shaders_are_found_by_name() {
        assert!(alpha_is_not_opacity(joaat("gta_ped_skin")));
        assert!(alpha_is_not_opacity(joaat("gta_ped_skin_blendshape")));
        assert!(!alpha_is_not_opacity(joaat("gta_ped")));
        // Paint is opaque, whatever its texture's alpha holds.
        assert!(alpha_is_not_opacity(joaat("vehicle_paint6_enveff")));
        assert!(!alpha_is_not_opacity(joaat("vehicle_decal")));
    }
}
