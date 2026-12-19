//! What GTA V vehicles take from elsewhere: textures of the dictionaries
//! they inherit from (`txdRelationships`) and, where their own livery layer
//! is empty, the first livery of their mod parts (`…_livery1`); and which
//! liveries a vehicle can show ([`find`]).

use std::path::Path;
use std::sync::Arc;

use rage_crypto::GtaVKeys;
use rage_formats::drawable::{Drawable, param};
use rage_formats::ytd::TextureDictionary;
use rage_rpf::vfs::Node;

/// Adds the dictionaries `vehicle` inherits textures from that are not
/// loaded yet.
pub(super) fn add_inherited_textures(
    game_dir: &Path,
    keys: Option<Arc<GtaVKeys>>,
    vehicle: &str,
    external: &mut Vec<(String, TextureDictionary)>,
) {
    for path in crate::vehicle_mods::inherited_dictionaries(game_dir, keys.clone(), vehicle) {
        let name = path.rsplit('/').next().unwrap_or(&path).to_owned();
        if external.iter().any(|(n, _)| n.eq_ignore_ascii_case(&name)) {
            continue;
        }
        let Ok((Node::ArchiveFile(rpf, id), _)) = rage_mods::resolve(game_dir, &path, keys.clone()) else { continue };
        if let Some(dict) = rpf.read_resource(id).ok().and_then(|r| rage_formats::ytd::parse(&r).ok()) {
            external.push((name, dict));
        }
    }
}

/// Whether a texture name stands for "no livery".
fn is_blank(name: &str) -> bool {
    name.eq_ignore_ascii_case("blank")
}

fn holds(dict: &TextureDictionary, name: &str) -> bool {
    dict.textures.iter().any(|t| t.name.eq_ignore_ascii_case(name))
}

/// Whether a drawable takes no livery: a livery mod part itself
/// (`polgreen_livery3`) or a wheel (`wheel_lf`), whose empty livery layer
/// stays empty in the game.
fn takes_no_livery(name: &str) -> bool {
    let name = name.to_ascii_lowercase();
    name.contains("_livery") || name.starts_with("wheel")
}

/// The livery layers that show nothing: `blank`, or a picture neither the
/// drawable nor `external` holds. Livery mod parts do not count.
pub(super) fn empty_liveries(
    drawables: &[(String, Drawable)],
    external: &[(String, TextureDictionary)],
) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for (_, d) in drawables.iter().filter(|(n, _)| !takes_no_livery(n)) {
        for name in d.shaders.iter().filter_map(|s| s.overlay_texture()) {
            let found =
                d.textures.as_ref().is_some_and(|t| holds(t, name)) || external.iter().any(|(_, t)| holds(t, name));
            if (is_blank(name) || !found) && !out.iter().any(|o| o == name) {
                out.push(name.to_owned());
            }
        }
    }
    out
}

/// The livery mod parts (`…_livery1`, `…_livery2`, …) by their number,
/// each with its livery picture and its own textures.
fn livery_parts(drawables: &[(String, Drawable)]) -> Vec<(u32, String, Option<TextureDictionary>)> {
    let mut out: Vec<_> = drawables
        .iter()
        .filter_map(|(n, part)| {
            let lower = n.to_ascii_lowercase();
            let (_, digits) = lower.rsplit_once("livery")?;
            let number = digits.parse::<u32>().ok().filter(|_| digits.bytes().all(|b| b.is_ascii_digit()))?;
            let texture = part.shaders.iter().filter_map(|s| s.overlay_texture()).find(|t| !is_blank(t))?;
            Some((number, texture.to_owned(), part.textures.clone()))
        })
        .collect();
    out.sort_by_key(|(number, ..)| *number);
    out
}

/// Puts the first livery on the empty livery layers (see [`empty_liveries`])
/// and keeps the textures of every livery mod part, so any of them can be
/// shown later ([`find`]).
pub(super) fn put_first_livery(drawables: &mut [(String, Drawable)], external: &mut Vec<(String, TextureDictionary)>) {
    let empty = empty_liveries(drawables, external);
    if empty.is_empty() {
        return;
    }
    let parts = livery_parts(drawables);
    let Some((_, first, _)) = parts.iter().find(|(number, ..)| *number == 1) else { return };
    set_livery(drawables, &empty, first);
    for (_, texture, own) in parts {
        let name = format!("{texture}.ytd");
        if let Some(dict) = own
            && !external.iter().any(|(n, _)| n.eq_ignore_ascii_case(&name))
        {
            external.push((name, dict));
        }
    }
}

/// The pictures a vehicle's livery layer can show: either those of its
/// livery mod parts (`…_livery1`, `…_livery2`, …) or, where its livery is a
/// sign of its own, the numbered signs next to it (`ambulance_sign_1`,
/// `ambulance_sign_2`, …).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Liveries {
    /// Texture names, in the game's order.
    pub names: Vec<String>,
    /// The one shown, an index into `names`.
    pub current: usize,
}

impl Liveries {
    /// Whether there is anything to choose: two liveries or more.
    pub fn has_choice(&self) -> bool {
        self.names.len() > 1
    }

    /// The texture name of the livery shown.
    pub fn current_name(&self) -> Option<&str> {
        self.names.get(self.current).map(String::as_str)
    }
}

/// `ambulance_sign_2` → (`ambulance_sign_`, 2).
fn sign_number(name: &str) -> Option<(&str, u32)> {
    let at = name.to_ascii_lowercase().rfind("_sign_")? + "_sign_".len();
    let digits = &name[at..];
    let number = digits.parse().ok().filter(|_| digits.bytes().all(|b| b.is_ascii_digit()))?;
    Some((&name[..at], number))
}

/// The liveries the shown livery layers can switch between (see
/// [`Liveries`]); none when there is only one.
pub(super) fn find(drawables: &[(String, Drawable)], external: &[(String, TextureDictionary)]) -> Liveries {
    let bodies = || drawables.iter().filter(|(n, _)| !takes_no_livery(n));
    let shown: Vec<&str> = bodies()
        .flat_map(|(_, d)| d.shaders.iter().filter_map(|s| s.overlay_texture()))
        .filter(|t| !is_blank(t))
        .collect();
    let dicts: Vec<&TextureDictionary> =
        bodies().filter_map(|(_, d)| d.textures.as_ref()).chain(external.iter().map(|(_, t)| t)).collect();
    // Livery mod parts, when the body shows one of them; else numbered signs.
    let found = part_liveries(drawables, &shown)
        .or_else(|| shown.iter().find_map(|sign| sign_liveries(sign, &dicts).filter(Liveries::has_choice)));
    found.filter(Liveries::has_choice).unwrap_or_default()
}

/// The livery mod parts' pictures, when one of them is among `shown`.
fn part_liveries(drawables: &[(String, Drawable)], shown: &[&str]) -> Option<Liveries> {
    let names: Vec<String> = livery_parts(drawables).into_iter().map(|(_, texture, _)| texture).collect();
    let current = names.iter().position(|p| shown.iter().any(|s| s.eq_ignore_ascii_case(p)))?;
    Some(Liveries { names, current })
}

/// The numbered signs in `dicts` next to `sign` (`ambulance_sign_1`), in
/// number order; `None` when `sign` is no numbered sign.
fn sign_liveries(sign: &str, dicts: &[&TextureDictionary]) -> Option<Liveries> {
    let (prefix, _) = sign_number(sign)?;
    let mut found: Vec<(u32, String)> = Vec::new();
    for t in dicts.iter().flat_map(|d| &d.textures) {
        let Some((_, number)) = sign_number(&t.name).filter(|(p, _)| p.eq_ignore_ascii_case(prefix)) else { continue };
        if !found.iter().any(|(n, _)| *n == number) {
            // The shown one keeps its spelling, so it is found on the layers again.
            let name = if t.name.eq_ignore_ascii_case(sign) { sign.to_owned() } else { t.name.clone() };
            found.push((number, name));
        }
    }
    found.sort_by_key(|(number, _)| *number);
    let names: Vec<String> = found.into_iter().map(|(_, name)| name).collect();
    let current = names.iter().position(|n| n == sign)?;
    Some(Liveries { names, current })
}

/// Binds `texture` to the livery layers that name one of `empty`.
pub(super) fn set_livery(drawables: &mut [(String, Drawable)], empty: &[String], texture: &str) {
    let is_empty = |n: &str| empty.iter().any(|e| e.eq_ignore_ascii_case(n));
    let bodies = drawables.iter_mut().filter(|(n, _)| !takes_no_livery(n));
    for s in bodies.flat_map(|(_, d)| &mut d.shaders) {
        let mut changed = false;
        for (h, name) in &mut s.samplers {
            if (*h == param::DIFFUSE_TEX2 || *h == param::DIFFUSE_SAMPLER2) && is_empty(name) {
                *name = texture.to_owned();
                changed = true;
            }
        }
        if changed {
            s.textures.iter_mut().filter(|n| is_empty(n)).for_each(|n| *n = texture.to_owned());
        }
    }
}

#[cfg(test)]
mod tests {
    use rage_formats::drawable::Shader;

    use super::*;

    fn drawable(overlay: &str) -> Drawable {
        let shader = Shader {
            samplers: vec![
                (param::DIFFUSE_SAMPLER, "vehicle_generic_smallspecmap".into()),
                (param::DIFFUSE_SAMPLER2, overlay.into()),
            ],
            textures: vec!["vehicle_generic_smallspecmap".into(), overlay.into()],
            ..Shader::default()
        };
        Drawable { shaders: vec![shader], ..Drawable::default() }
    }

    #[test]
    fn an_empty_livery_layer_takes_the_first_livery() {
        let mut drawables = vec![
            ("polgreenwood".to_owned(), drawable("BLANK")),
            ("wheel_lf".to_owned(), drawable("BLANK")),
            ("polgreen_livery2".to_owned(), drawable("polgreenwood_livery2")),
            ("polgreen_livery1".to_owned(), drawable("polgreenwood_livery1")),
        ];
        let mut external = Vec::new();
        assert_eq!(empty_liveries(&drawables, &external).first().map(String::as_str), Some("BLANK"));
        put_first_livery(&mut drawables, &mut external);
        assert_eq!(drawables[0].1.shaders[0].overlay_texture(), Some("polgreenwood_livery1"));
        assert_eq!(drawables[0].1.shaders[0].textures[1], "polgreenwood_livery1");
        // Wheels stay without; the other livery parts keep theirs.
        assert_eq!(drawables[1].1.shaders[0].overlay_texture(), Some("BLANK"));
        assert_eq!(drawables[2].1.shaders[0].overlay_texture(), Some("polgreenwood_livery2"));
    }

    fn picture(name: &str) -> rage_formats::texture::Texture {
        rage_formats::texture::Texture {
            name: name.into(),
            width: 1,
            height: 1,
            depth: 1,
            levels: 1,
            format: rage_formats::texture::Format::R8G8B8A8_UNORM,
            dimension: rage_formats::texture::Dimension::Texture2D,
            usage: 0,
            data: vec![255; 4],
        }
    }

    fn dictionary(names: &[&str]) -> TextureDictionary {
        crate::gta6::textures::dictionary(names.iter().map(|n| picture(n)).collect())
    }

    #[test]
    fn a_livery_that_is_there_stays() {
        let mut drawables = vec![("ambulance".to_owned(), drawable("ambulance_sign_1"))];
        let mut external = vec![("ambulance.ytd".to_owned(), dictionary(&["ambulance_sign_1"]))];
        assert!(empty_liveries(&drawables, &external).is_empty());
        put_first_livery(&mut drawables, &mut external);
        assert_eq!(drawables[0].1.shaders[0].overlay_texture(), Some("ambulance_sign_1"));
    }

    #[test]
    fn the_numbered_signs_next_to_the_shown_one_are_its_liveries() {
        let drawables = vec![("ambulance".to_owned(), drawable("ambulance_sign_1"))];
        let signs = ["ambulance_sign_3", "Ambulance_Sign_1", "ambulance_sign_2", "ambulance_sign_x", "police_sign_2"];
        let external = vec![("ambulance.ytd".to_owned(), dictionary(&signs))];
        let liveries = find(&drawables, &external);
        // In number order; the shown one spelt as the layer names it.
        assert_eq!(liveries.names, ["ambulance_sign_1", "ambulance_sign_2", "ambulance_sign_3"]);
        assert_eq!(liveries.current, 0);
        assert!(liveries.has_choice());
    }

    #[test]
    fn signs_embedded_in_the_model_count_as_well() {
        let mut body = drawable("taxi_sign_2");
        body.textures = Some(dictionary(&["taxi_sign_1", "taxi_sign_2"]));
        let liveries = find(&[("taxi".to_owned(), body)], &[]);
        assert_eq!(liveries.names, ["taxi_sign_1", "taxi_sign_2"]);
        assert_eq!(liveries.current_name(), Some("taxi_sign_2"));
    }

    #[test]
    fn a_single_livery_is_no_choice() {
        let drawables = vec![("ambulance".to_owned(), drawable("ambulance_sign_1"))];
        let external = vec![("ambulance.ytd".to_owned(), dictionary(&["ambulance_sign_1"]))];
        assert_eq!(find(&drawables, &external), Liveries::default());
        // Nor is an overlay that is no numbered sign.
        let drawables = vec![("bus".to_owned(), drawable("bus_decals"))];
        let external = vec![("bus.ytd".to_owned(), dictionary(&["bus_decals", "bus_sign_1", "bus_sign_2"]))];
        assert!(!find(&drawables, &external).has_choice());
    }

    #[test]
    fn livery_mod_parts_are_the_liveries_of_an_empty_layer() {
        let mut second = drawable("polgreenwood_livery2");
        second.textures = Some(dictionary(&["polgreenwood_livery2"]));
        let mut drawables = vec![
            ("polgreenwood".to_owned(), drawable("BLANK")),
            ("wheel_lf".to_owned(), drawable("BLANK")),
            ("polgreen_livery2".to_owned(), second),
            ("polgreen_livery1".to_owned(), drawable("polgreenwood_livery1")),
            ("polgreen_livery10".to_owned(), drawable("polgreenwood_livery10")),
        ];
        let mut external = Vec::new();
        put_first_livery(&mut drawables, &mut external);
        let liveries = find(&drawables, &external);
        assert_eq!(liveries.names, ["polgreenwood_livery1", "polgreenwood_livery2", "polgreenwood_livery10"]);
        assert_eq!(liveries.current, 0);
        // The textures of every part are kept for later.
        assert!(external.iter().any(|(n, d)| n == "polgreenwood_livery2.ytd" && holds(d, "polgreenwood_livery2")));
    }

    #[test]
    fn choosing_a_livery_swaps_only_the_livery_layers() {
        let drawables = vec![
            ("ambulance".to_owned(), drawable("ambulance_sign_1")),
            ("wheel_lf".to_owned(), drawable("ambulance_sign_1")),
        ];
        let external = vec![("ambulance.ytd".to_owned(), dictionary(&["ambulance_sign_1", "ambulance_sign_2"]))];
        let mut model = crate::models::LoadedModel::from_drawables(drawables);
        model.add_dictionaries(external);
        model.liveries = find(&model.drawables, &model.external);
        assert!(model.choose_livery(1));
        let body = &model.drawables[0].1.shaders[0];
        assert_eq!(body.overlay_texture(), Some("ambulance_sign_2"));
        assert_eq!(body.textures, ["vehicle_generic_smallspecmap", "ambulance_sign_2"]);
        assert_eq!(model.drawables[1].1.shaders[0].overlay_texture(), Some("ambulance_sign_1"));
        assert_eq!(model.liveries.current, 1);
        // The shown one, or one there is not, changes nothing.
        assert!(!model.choose_livery(1));
        assert!(!model.choose_livery(7));
        assert!(model.choose_livery(0));
        assert_eq!(model.drawables[0].1.shaders[0].overlay_texture(), Some("ambulance_sign_1"));
    }

    #[test]
    fn another_livery_decodes_only_its_own_picture() {
        let drawables = vec![("ambulance".to_owned(), drawable("ambulance_sign_1"))];
        let signs = ["vehicle_generic_smallspecmap", "ambulance_sign_1", "ambulance_sign_2"];
        let mut model = crate::models::LoadedModel::from_drawables(drawables);
        model.add_dictionaries([("ambulance.ytd".to_owned(), dictionary(&signs))]);
        model.liveries = find(&model.drawables, &model.external);
        let before = crate::render::Materials::new(&model);
        assert!(model.choose_livery(1));
        let after = before.retextured(&model);
        let [old_base, old_livery, ..] = before.pictures(0, 0);
        let [new_base, new_livery, ..] = after.pictures(0, 0);
        // The base picture is the one decoded before; the livery a new one.
        assert!(std::sync::Arc::ptr_eq(old_base.unwrap(), new_base.unwrap()));
        assert!(!std::sync::Arc::ptr_eq(old_livery.unwrap(), new_livery.unwrap()));
    }
}
