//! Read-only model of a Red Dead Redemption 2 particle dictionary (`.ypt`, resource version 81).
//!
//! The dictionary holds three name-hash dictionaries (effects `0x28`, emitter rules `0x30`, particle rules `0x38`
//! of the root). An effect is a list of events (array at `0x38`, u16 count at `0x40`); each event points at an
//! emitter rule (`0x50`) and a particle rule (`0x58`) that live in the dictionaries. A particle rule keeps its
//! behaviours in lists at `0x198` (all), `0x1a8`/`0x1b8` (updaters) and `0x1d8` (drawables); a behaviour has its
//! class hash at `0x18` and keyframe properties inline after its `0x30` byte head. A keyframe property is
//! `[u32 name hash][..][u64 keys pointer at +8][u16 count at +0x10][u16 capacity]`; a key is 32 bytes:
//! `[time, 1/delta, 0, 0][x, y, z, w]`.

use rage_core::hash::joaat;
use rage_resource::{Resource, ResourceError};

const EFFECTS: u64 = 0x28;
const EMITTERS: u64 = 0x30;
const PARTICLES: u64 = 0x38;
const EVENTS: u64 = 0x38;
const EVENT_EMITTER: u64 = 0x50;
const EVENT_PARTICLE: u64 = 0x58;
const EMITTER_NAME: u64 = 0x20;
const PARTICLE_NAME: u64 = 0x190;
/// Size of the head of an emitter rule (its inline keyframe properties live inside).
const EMITTER_SIZE: u64 = 0x260;
/// How far into an object an emitter rule points at the emission domain properties are searched.
const DOMAIN_WINDOW: u64 = 0x300;
/// Behaviour lists of a particle rule: all, updaters, updaters, drawable.
pub const BEHAVIOUR_LISTS: [u64; 4] = [0x198, 0x1a8, 0x1b8, 0x1d8];
const BEHAVIOUR_CLASS: u64 = 0x18;
const BEHAVIOUR_HEAD: u64 = 0x30;
/// How far after its head a behaviour's properties are searched when no other behaviour follows.
const BEHAVIOUR_WINDOW: u64 = 0x400;

const SHADER_VARS: u64 = 0x220;
const SHADER_TECHNIQUE: u64 = 0x278;
const SHADER_NAME: u64 = 0x298;

/// Keyframe properties of the behaviours, by class (`ptxu_<class>:m_<prop>`).
pub const BEHAVIOUR_PROPS: &[(&str, &[&str])] = &[
    ("Colour", &["rgbaMinKFP", "rgbaMaxKFP", "emissiveIntensityKFP"]),
    ("Size", &["whdMinKFP", "whdMaxKFP", "tblrScalarKFP", "tblrVelScalarKFP"]),
    ("Acceleration", &["xyzMinKFP", "xyzMaxKFP"]),
    ("Velocity", &["radiusKFP"]),
    ("Dampening", &["xyzMinKFP", "xyzMaxKFP"]),
    (
        "Rotation",
        &[
            "initialAngleMinKFP",
            "initialAngleMaxKFP",
            "angleMinKFP",
            "angleMaxKFP",
            "initialSpeedMinKFP",
            "initialSpeedMaxKFP",
            "speedMinKFP",
            "speedMaxKFP",
        ],
    ),
];

/// Keyframe properties of an emitter rule (`ptxEmitterRule:m_<name>KFP`).
pub const EMITTER_PROPS: &[&str] = &[
    "spawnRateOverTime",
    "spawnRateOverDist",
    "particleLife",
    "playbackRateScalar",
    "speedScalar",
    "sizeScalar",
    "accnScalar",
    "dampeningScalar",
    "matrixWeightScalar",
    "inheritVelocity",
];

/// Emission domains (`ptx<Creation|Target>Domain:m_<name>KFP`).
pub const DOMAIN_PROPS: &[&str] = &[
    "ptxCreationDomain:m_positionKFP",
    "ptxCreationDomain:m_rotationKFP",
    "ptxCreationDomain:m_sizeOuterKFP",
    "ptxCreationDomain:m_sizeInnerKFP",
    "ptxTargetDomain:m_positionKFP",
    "ptxTargetDomain:m_rotationKFP",
    "ptxTargetDomain:m_sizeOuterKFP",
    "ptxTargetDomain:m_sizeInnerKFP",
];

/// Behaviour classes seen in the game files (`ptxu_*` updaters, `ptxd_*` drawables).
pub const BEHAVIOUR_CLASSES: &[&str] = &[
    "ptxu_Age",
    "ptxu_Velocity",
    "ptxu_Size",
    "ptxu_Colour",
    "ptxu_Acceleration",
    "ptxu_MatrixWeight",
    "ptxu_Rotation",
    "ptxu_Dampening",
    "ptxu_AnimateTexture",
    "ptxu_Wind",
    "ptxu_Collision",
    "ptxu_Noise",
    "ptxu_ZCull",
    "ptxu_Light",
    "ptxu_Decal",
    "ptxu_Attractor",
    "ptxu_River",
    "ptxu_FogVolume",
    "ptxu_Liquid",
    "ptxu_Pause",
    "ptxd_Sprite",
    "ptxd_Model",
    "ptxd_Trail",
];

/// One key of a keyframe property.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Key {
    /// Position on the 0..1 axis (life of the particle or of the effect).
    pub time: f32,
    pub value: [f32; 4],
}

/// A keyframe property as it sits in the file.
#[derive(Debug, Clone, PartialEq)]
pub struct KeyframeList {
    /// Full property name, e.g. `ptxu_Colour:m_rgbaMinKFP`.
    pub name: String,
    /// Address of the property structure (the hash field).
    pub field: u64,
    /// Address of the first key (0 when the list is empty).
    pub keys_ptr: u64,
    /// Capacity of the key array.
    pub capacity: u16,
    pub keys: Vec<Key>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Behaviour {
    pub ptr: u64,
    pub class_hash: u32,
    /// Class name when the hash is a known one.
    pub class: Option<&'static str>,
    pub keyframes: Vec<KeyframeList>,
}

/// A value of a particle rule's shader (colour factors, softness, textures, …).
#[derive(Debug, Clone, PartialEq)]
pub struct ShaderVar {
    pub ptr: u64,
    pub name_hash: u32,
    pub kind: u32,
    pub value: ShaderValue,
}

#[derive(Debug, Clone, PartialEq)]
pub enum ShaderValue {
    /// Kinds 2..=5: a float or vector (`+0x20`).
    Vector([f32; 4]),
    /// Kind 6: the name of a texture.
    Texture(String),
    /// Kind 7: a curve over the life of the particle.
    Curve(Vec<Key>),
    Other,
}

#[derive(Debug, Clone, PartialEq)]
pub struct EmitterRule {
    pub name: String,
    pub hash: u32,
    pub ptr: u64,
    pub keyframes: Vec<KeyframeList>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ParticleRule {
    pub name: String,
    pub hash: u32,
    pub ptr: u64,
    /// The behaviours of the "all" list (`0x198`).
    pub behaviours: Vec<Behaviour>,
    /// Joaat of the shader technique (`ptxsprite_litdiff_soft`, …).
    pub technique: u32,
    /// Joaat of the shader (`PTFX_Custom`).
    pub shader: u32,
    pub variables: Vec<ShaderVar>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Event {
    pub ptr: u64,
    /// Index into [`ParticleModel::emitters`].
    pub emitter: Option<usize>,
    /// Index into [`ParticleModel::particles`].
    pub particle: Option<usize>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Effect {
    pub name: String,
    pub hash: u32,
    pub ptr: u64,
    pub events: Vec<Event>,
}

/// The effects, emitter rules and particle rules of a dictionary, with the links between them.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ParticleModel {
    pub name: String,
    pub effects: Vec<Effect>,
    pub emitters: Vec<EmitterRule>,
    pub particles: Vec<ParticleRule>,
}

/// The hash dictionary at `dict`: `(hash, value pointer)` pairs.
fn dictionary(res: &Resource, dict: u64) -> Result<Vec<(u32, u64)>, ResourceError> {
    if dict == 0 {
        return Ok(Vec::new());
    }
    let hashes = res.u64(dict + 0x20)?;
    let hash_count = res.u16(dict + 0x28)? as u64;
    let values = res.u64(dict + 0x30)?;
    let count = res.u16(dict + 0x38)? as u64;
    let mut out = Vec::with_capacity(count as usize);
    for i in 0..count {
        let hash = if hashes != 0 && i < hash_count { res.u32(hashes + i * 4)? } else { 0 };
        out.push((hash, res.u64(values + i * 8)?));
    }
    Ok(out)
}

fn name(res: &Resource, rule: u64, at: u64) -> Result<String, ResourceError> {
    let ptr = res.u64(rule + at)?;
    if ptr == 0 { Ok(String::new()) } else { res.string(ptr) }
}

fn f32_at(res: &Resource, at: u64) -> Result<f32, ResourceError> {
    Ok(f32::from_bits(res.u32(at)?))
}

fn read_keys(res: &Resource, ptr: u64, count: u16) -> Result<Vec<Key>, ResourceError> {
    let mut keys = Vec::with_capacity(count as usize);
    for k in 0..count as u64 {
        let at = ptr + k * 32;
        keys.push(Key {
            time: f32_at(res, at)?,
            value: [f32_at(res, at + 16)?, f32_at(res, at + 20)?, f32_at(res, at + 24)?, f32_at(res, at + 28)?],
        });
    }
    Ok(keys)
}

/// Reads the property structure at `field` when its hash is `hash`'s name and its keys make sense.
fn read_property(res: &Resource, field: u64, name: &str) -> Result<Option<KeyframeList>, ResourceError> {
    let keys_ptr = res.u64(field + 8)?;
    let count = res.u16(field + 0x10)?;
    let capacity = res.u16(field + 0x12)?;
    if count > capacity || capacity > 4096 {
        return Ok(None);
    }
    let keys = if count == 0 {
        Vec::new()
    } else {
        match read_keys(res, keys_ptr, count) {
            // A hash seen by chance is not a list: key times are always within 0..=1.
            Ok(k) if k.iter().all(|k| (0.0..=1.0).contains(&k.time)) => k,
            _ => return Ok(None),
        }
    };
    Ok(Some(KeyframeList { name: name.to_owned(), field, keys_ptr, capacity, keys }))
}

fn behaviour_class(hash: u32) -> Option<&'static str> {
    BEHAVIOUR_CLASSES.iter().copied().find(|c| joaat(c) == hash)
}

fn behaviour(res: &Resource, ptr: u64, end: u64) -> Result<Behaviour, ResourceError> {
    let class_hash = res.u32(ptr + BEHAVIOUR_CLASS)?;
    let class = behaviour_class(class_hash);
    let mut keyframes = Vec::new();
    let props = class
        .and_then(|c| BEHAVIOUR_PROPS.iter().find(|(n, _)| c.strip_prefix("ptxu_") == Some(n)))
        .map(|(_, p)| *p)
        .unwrap_or(&[]);
    if let Some(class) = class {
        let wanted: Vec<(u32, String)> = props
            .iter()
            .map(|p| {
                let full = format!("{class}:m_{p}");
                (joaat(&full), full)
            })
            .collect();
        // The properties sit inline after the head, spaced by the members between them: find them by name hash,
        // up to the next behaviour (or a fixed window for the last one).
        let mut at = ptr + BEHAVIOUR_HEAD;
        let stop = end.min(ptr + BEHAVIOUR_WINDOW);
        while at + 0x18 <= stop {
            if let Ok(hash) = res.u32(at)
                && let Some((_, full)) = wanted.iter().find(|(h, _)| *h == hash)
                && !keyframes.iter().any(|k: &KeyframeList| k.name == *full)
                && let Some(list) = read_property(res, at, full)?
            {
                keyframes.push(list);
            }
            at += 8;
        }
    }
    Ok(Behaviour { ptr, class_hash, class, keyframes })
}

fn behaviours(res: &Resource, rule: u64) -> Result<Vec<Behaviour>, ResourceError> {
    let list = res.u64(rule + BEHAVIOUR_LISTS[0])?;
    if list == 0 {
        return Ok(Vec::new());
    }
    let count = res.u16(rule + BEHAVIOUR_LISTS[0] + 8)? as u64;
    let ptrs = (0..count).map(|i| res.u64(list + i * 8)).collect::<Result<Vec<_>, _>>()?;
    ptrs.iter().map(|&p| behaviour(res, p, ptrs.iter().copied().filter(|&o| o > p).min().unwrap_or(u64::MAX))).collect()
}

fn shader_vars(res: &Resource, rule: u64) -> Result<Vec<ShaderVar>, ResourceError> {
    let list = res.u64(rule + SHADER_VARS)?;
    if list == 0 {
        return Ok(Vec::new());
    }
    let count = res.u16(rule + SHADER_VARS + 8)? as u64;
    let mut out = Vec::with_capacity(count as usize);
    for i in 0..count {
        let ptr = res.u64(list + i * 8)?;
        if ptr == 0 {
            continue;
        }
        let name_hash = res.u32(ptr + 0x10)?;
        let kind = res.u32(ptr + 0x14)?;
        let value = match kind {
            2..=5 => ShaderValue::Vector([
                f32_at(res, ptr + 0x20)?,
                f32_at(res, ptr + 0x24)?,
                f32_at(res, ptr + 0x28)?,
                f32_at(res, ptr + 0x2c)?,
            ]),
            6 => {
                let n = res.u64(ptr + 0x28)?;
                ShaderValue::Texture(if n == 0 { String::new() } else { res.string(n)? })
            }
            7 => {
                let keys = res.u64(ptr + 0x20)?;
                let count = res.u16(ptr + 0x28)?;
                ShaderValue::Curve(if keys == 0 { Vec::new() } else { read_keys(res, keys, count.min(256))? })
            }
            _ => ShaderValue::Other,
        };
        out.push(ShaderVar { ptr, name_hash, kind, value });
    }
    Ok(out)
}

fn emitter_keyframes(res: &Resource, rule: u64) -> Result<Vec<KeyframeList>, ResourceError> {
    let own: Vec<(u32, String)> =
        EMITTER_PROPS.iter().map(|p| format!("ptxEmitterRule:m_{p}KFP")).map(|n| (joaat(&n), n)).collect();
    let domains: Vec<(u32, String)> = DOMAIN_PROPS.iter().map(|n| (joaat(n), (*n).to_owned())).collect();
    let mut out = Vec::new();
    let mut scan = |from: u64, len: u64, wanted: &[(u32, String)]| -> Result<(), ResourceError> {
        let mut at = from;
        while at + 0x18 <= from + len {
            if let Ok(hash) = res.u32(at)
                && let Some((_, full)) = wanted.iter().find(|(h, _)| *h == hash)
                && !out.iter().any(|k: &KeyframeList| k.name == *full)
                && let Some(list) = read_property(res, at, full)?
            {
                out.push(list);
            }
            at += 8;
        }
        Ok(())
    };
    scan(rule, EMITTER_SIZE, &own)?;
    // the domains are objects the rule points at
    let mut at = rule;
    while at + 8 <= rule + EMITTER_SIZE {
        if let Ok(ptr) = res.u64(at)
            && ptr >= Resource::ROOT
            && res.bytes(ptr, DOMAIN_WINDOW as usize).is_ok()
        {
            scan(ptr, DOMAIN_WINDOW, &domains)?;
        }
        at += 8;
    }
    Ok(out)
}

/// Reads the model of a Red Dead Redemption 2 `.ypt`.
pub fn parse(res: &Resource) -> Result<ParticleModel, ResourceError> {
    let root = Resource::ROOT;
    let name_ptr = res.u64(root + 0x10)?;
    let mut model =
        ParticleModel { name: if name_ptr != 0 { res.string(name_ptr)? } else { String::new() }, ..Default::default() };
    let mut emitter_at = std::collections::HashMap::new();
    for (i, (hash, ptr)) in dictionary(res, res.u64(root + EMITTERS)?)?.into_iter().enumerate() {
        emitter_at.insert(ptr, i);
        model.emitters.push(EmitterRule {
            name: name(res, ptr, EMITTER_NAME)?,
            hash,
            ptr,
            keyframes: emitter_keyframes(res, ptr)?,
        });
    }
    let mut particle_at = std::collections::HashMap::new();
    for (i, (hash, ptr)) in dictionary(res, res.u64(root + PARTICLES)?)?.into_iter().enumerate() {
        particle_at.insert(ptr, i);
        model.particles.push(ParticleRule {
            name: name(res, ptr, PARTICLE_NAME)?,
            hash,
            ptr,
            behaviours: behaviours(res, ptr)?,
            technique: res.u32(ptr + SHADER_TECHNIQUE)?,
            shader: res.u32(ptr + SHADER_NAME)?,
            variables: shader_vars(res, ptr)?,
        });
    }
    for (hash, ptr) in dictionary(res, res.u64(root + EFFECTS)?)? {
        let list = res.u64(ptr + EVENTS)?;
        let count = if list == 0 { 0 } else { res.u16(ptr + EVENTS + 8)? as u64 };
        let mut events = Vec::with_capacity(count as usize);
        for i in 0..count {
            let event = res.u64(list + i * 8)?;
            events.push(Event {
                ptr: event,
                emitter: emitter_at.get(&res.u64(event + EVENT_EMITTER)?).copied(),
                particle: particle_at.get(&res.u64(event + EVENT_PARTICLE)?).copied(),
            });
        }
        model.effects.push(Effect { name: name(res, ptr, EMITTER_NAME)?, hash, ptr, events });
    }
    Ok(model)
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    const BASE: u64 = 0x5000_0000;

    struct Mem(Vec<u8>);

    impl Mem {
        fn put(&mut self, at: usize, bytes: &[u8]) {
            self.0[at..at + bytes.len()].copy_from_slice(bytes);
        }
        fn ptr(&mut self, at: usize, to: usize) {
            self.put(at, &(BASE + to as u64).to_le_bytes());
        }
        fn u16(&mut self, at: usize, v: u16) {
            self.put(at, &v.to_le_bytes());
        }
        fn u32(&mut self, at: usize, v: u32) {
            self.put(at, &v.to_le_bytes());
        }
        fn f32s(&mut self, at: usize, v: &[f32]) {
            for (i, f) in v.iter().enumerate() {
                self.put(at + i * 4, &f.to_le_bytes());
            }
        }
        /// A dictionary at `at` with one value, hashes at `at + 0x60`, values at `at + 0x80`.
        fn dict(&mut self, at: usize, hash: u32, value: usize) {
            self.ptr(at + 0x20, at + 0x60);
            self.u16(at + 0x28, 1);
            self.ptr(at + 0x30, at + 0x80);
            self.u16(at + 0x38, 1);
            self.u32(at + 0x60, hash);
            self.ptr(at + 0x80, value);
        }
        /// A key property at `at`: hash, keys at `keys`, `n` keys.
        fn property(&mut self, at: usize, name: &str, keys: usize, n: u16) {
            self.u32(at, joaat(name));
            self.ptr(at + 8, keys);
            self.u16(at + 0x10, n);
            self.u16(at + 0x12, n);
        }
    }

    /// One effect with one event: emitter `emit` (spawn rate 12) and particle `part` (colour with two keys).
    pub(crate) fn sample() -> Resource {
        let mut m = Mem(vec![0; 0x2000]);
        m.put(0x1F00, b"asset\0fx\0emit\0part\0");
        m.ptr(0x10, 0x1F00);
        m.ptr(0x28, 0x100);
        m.ptr(0x30, 0x200);
        m.ptr(0x38, 0x300);
        m.dict(0x100, joaat("fx"), 0x400);
        m.dict(0x200, joaat("emit"), 0x600);
        m.dict(0x300, joaat("part"), 0x800);
        // effect -> events -> event -> rules
        m.ptr(0x420, 0x1F06);
        m.ptr(0x438, 0x480);
        m.u16(0x440, 1);
        m.ptr(0x480, 0x500);
        m.ptr(0x550, 0x600);
        m.ptr(0x558, 0x800);
        // emitter rule with one property
        m.ptr(0x620, 0x1F09);
        m.property(0x640, "ptxEmitterRule:m_spawnRateOverTimeKFP", 0x1000, 1);
        m.f32s(0x1000, &[0.0, 0.0, 0.0, 0.0, 12.0, 12.0, 0.0, 0.0]);
        // particle rule with one Colour behaviour
        m.ptr(0x990, 0x1F0E);
        m.ptr(0x998, 0xB00);
        m.u16(0x9A0, 1);
        m.ptr(0xB00, 0xC00);
        m.u32(0xC18, joaat("ptxu_Colour"));
        m.property(0xC40, "ptxu_Colour:m_rgbaMinKFP", 0x1100, 2);
        m.f32s(0x1100, &[0.0, 2.0, 0.0, 0.0, 1.0, 0.5, 0.25, 1.0]);
        m.f32s(0x1120, &[0.5, 0.0, 0.0, 0.0, 0.0, 0.5, 1.0, 1.0]);
        Resource { version: 81, system: m.0, graphics: Vec::new() }
    }

    #[test]
    fn effects_events_and_rules_are_linked() {
        let model = parse(&sample()).unwrap();
        assert_eq!(model.name, "asset");
        assert_eq!(model.effects.len(), 1);
        assert_eq!(model.effects[0].name, "fx");
        let ev = &model.effects[0].events;
        assert_eq!((ev.len(), ev[0].emitter, ev[0].particle), (1, Some(0), Some(0)));
        assert_eq!(model.emitters[0].name, "emit");
        assert_eq!(model.particles[0].name, "part");
    }

    #[test]
    fn emitter_and_behaviour_keyframes_are_read() {
        let model = parse(&sample()).unwrap();
        let rate = &model.emitters[0].keyframes[0];
        assert_eq!(rate.name, "ptxEmitterRule:m_spawnRateOverTimeKFP");
        assert_eq!(rate.keys, [Key { time: 0.0, value: [12.0, 12.0, 0.0, 0.0] }]);
        let colour = &model.particles[0].behaviours[0];
        assert_eq!(colour.class, Some("ptxu_Colour"));
        let min = &colour.keyframes[0];
        assert_eq!(min.name, "ptxu_Colour:m_rgbaMinKFP");
        assert_eq!(min.keys.len(), 2);
        assert_eq!(min.keys[1], Key { time: 0.5, value: [0.0, 0.5, 1.0, 1.0] });
        assert_eq!(min.keys_ptr, BASE + 0x1100);
    }

    #[test]
    fn a_hash_seen_by_chance_is_not_a_property() {
        let mut m = sample();
        // key time outside 0..=1: not a keyframe list
        m.system[0x1100..0x1104].copy_from_slice(&7.0f32.to_le_bytes());
        let model = parse(&m).unwrap();
        assert!(model.particles[0].behaviours[0].keyframes.is_empty());
    }

    #[test]
    fn a_pointer_outside_the_resource_is_an_error() {
        let mut m = sample();
        m.system[0x420..0x428].copy_from_slice(&0x1u64.to_le_bytes());
        assert!(parse(&m).is_err());
    }
}
