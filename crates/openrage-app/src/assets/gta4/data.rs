//! GTA IV's text data: `handling.dat`, the colours of `carcols.dat`, the
//! components of `pedVariations.dat` and the display names of the `.gxt`.

use std::collections::HashMap;

use super::super::vehicles::Fields;
use super::Files;

/// The columns of `handling.dat` after the vehicle's name, as its comments name them.
const HANDLING: [&str; 36] = [
    "fMass",
    "fDragMult",
    "nPercentSubmerged",
    "CentreOfMass.x",
    "CentreOfMass.y",
    "CentreOfMass.z",
    "nDriveBias",
    "nDriveGears",
    "fDriveForce",
    "fDriveInertia",
    "fV",
    "fBrakeForce",
    "fBrakeBias",
    "fHandBrakeForce",
    "fSteeringLock",
    "fTractionCurveMax",
    "fTractionCurveMin",
    "fTractionCurveLateral",
    "fTractionSpringDeltaMax",
    "fTractionBias",
    "fSuspensionForce",
    "fSuspensionCompDamp",
    "fSuspensionReboundDamp",
    "fSuspensionUpperLimit",
    "fSuspensionLowerLimit",
    "fSuspensionRaise",
    "fSuspensionBias",
    "fCollisionDamageMult",
    "fWeaponDamageMult",
    "fDeformationDamageMult",
    "fEngineDamageMult",
    "fSeatOffsetDist",
    "nMonetaryValue",
    "mFlags",
    "hFlags",
    "nAnimGroup",
];

/// The columns of the rows marked `%`: boats.
const BOAT: [&str; 19] = [
    "BBoxFwd",
    "BBoxBack",
    "BBoxSide",
    "SampleTop",
    "SampleBottom",
    "AqPlaneForce",
    "AqPlaneWfMult",
    "AqPlaneWfCap",
    "AqPlaneWfApp",
    "RudderF",
    "RudderOSet",
    "WaveAudioMult",
    "MoveResXY",
    "MoveResZUp",
    "MoveResZDown",
    "TurnResX",
    "TurnResY",
    "TurnResZ",
    "Look_L_R_BehindCamHeight",
];

/// The columns of the rows marked `!`: bikes.
const BIKE: [&str; 15] = [
    "LeanFwdCOM",
    "LeanFwdForce",
    "LeanBakCOM",
    "LeanBackForce",
    "MaxLean",
    "FullAnimLean",
    "DesLean",
    "StickLean",
    "BrakeStabil",
    "InAirSteer",
    "WheelieAng",
    "StoppieAng",
    "WheelieSteer",
    "WheelieStabMult",
    "StoppieStabMult",
];

/// The columns of the rows marked `$`: helicopters and planes.
const FLYING: [&str; 22] = [
    "Thrust",
    "ThrustFallOff",
    "ThrustVec",
    "Yaw",
    "YawStab",
    "SideSlip",
    "Roll",
    "RollStab",
    "Pitch",
    "PitchStab",
    "FormLift",
    "AttackLift",
    "GearUpR",
    "GearDownL",
    "WindMult",
    "MoveRes",
    "TurnRes.x",
    "TurnRes.y",
    "TurnRes.z",
    "SpeedRes.x",
    "SpeedRes.y",
    "SpeedRes.z",
];

/// The fields of every vehicle in a `handling.dat` by its name there (upper
/// case); those of boats, bikes and aircraft follow the common ones.
pub fn parse_handling(text: &str) -> HashMap<String, Fields> {
    let mut out: HashMap<String, Fields> = HashMap::new();
    for line in text.lines().map(str::trim) {
        let (columns, row): (&[&str], &str) = match line.chars().next() {
            Some('%') => (&BOAT, &line[1..]),
            Some('!') => (&BIKE, &line[1..]),
            Some('$') => (&FLYING, &line[1..]),
            Some(c) if c.is_ascii_alphanumeric() => (&HANDLING, line),
            _ => continue,
        };
        let mut words = row.split_whitespace();
        let Some(name) = words.next() else { continue };
        let fields = columns.iter().zip(words).map(|(k, v)| ((*k).to_owned(), v.to_owned()));
        out.entry(name.to_ascii_uppercase()).or_default().extend(fields);
    }
    out
}

/// The colour combinations of `carcols.dat` by vehicle (lower case): numbers
/// of the colour list. The section `car3` has three to a combination (the
/// body's two colours and the shine), `car4` four.
pub fn parse_combinations(text: &str) -> HashMap<String, Vec<Vec<usize>>> {
    let mut out = HashMap::new();
    let mut size = 0;
    for line in text.lines().map(|l| l.split('#').next().unwrap_or_default().trim()) {
        match line.to_ascii_lowercase().as_str() {
            "" => continue,
            "car3" => size = 3,
            "car4" => size = 4,
            "end" => size = 0,
            _ if size == 0 => {}
            _ => {
                // The game's own file writes one comma as a dot.
                let mut words = line.split([',', '.', ' ', '\t']).filter(|w| !w.is_empty());
                let Some(name) = words.next() else { continue };
                let numbers: Vec<usize> = words.filter_map(|w| w.parse().ok()).collect();
                let combos = numbers.chunks_exact(size).map(<[usize]>::to_vec).collect();
                out.insert(name.to_ascii_lowercase(), combos);
            }
        }
    }
    out
}

/// The body parts of every ped (lower case) in `pedVariations.dat` with the
/// number of models to choose from: `uppr` → 3.
pub fn parse_ped_parts(text: &str) -> HashMap<String, Vec<(String, usize)>> {
    let mut out: HashMap<String, Vec<(String, usize)>> = HashMap::new();
    let mut ped: Option<String> = None;
    for line in text.lines().map(str::trim).filter(|l| !l.is_empty() && !l.starts_with('#')) {
        let first = line.split([',', ' ', '\t']).next().unwrap_or_default().to_ascii_lowercase();
        match &ped {
            _ if first == "end" => ped = None,
            None => ped = Some(first),
            Some(name) => {
                let parts = out.entry(name.clone()).or_default();
                match parts.iter_mut().find(|(p, _)| *p == first) {
                    Some((_, n)) => *n += 1,
                    None => parts.push((first, 1)),
                }
            }
        }
    }
    out
}

/// The English texts an episode shows: its own, then the base game's.
pub fn texts(files: &Files, episode: &str) -> HashMap<u32, String> {
    let mut out = HashMap::new();
    for from in ["", episode] {
        let rel = format!("{from}common/text/american.gxt");
        let tables = rage_rpf::vfs::find_case_insensitive(files.dir, &rel)
            .and_then(|p| std::fs::read(p).ok())
            .and_then(|d| rage_formats::gxt::parse(&d).ok())
            .unwrap_or_default();
        // The table all of the game uses; the others belong to missions.
        out.extend(tables.into_iter().filter(|t| t.name.eq_ignore_ascii_case("MAIN")).flat_map(|t| t.entries));
    }
    out
}

/// Names the `values` of a row after its columns.
pub fn named(columns: &[&str], values: &[&str]) -> Fields {
    columns.iter().zip(values).map(|(k, v)| ((*k).to_owned(), (*v).to_owned())).collect()
}
