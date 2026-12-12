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
    m.property(0xC38, "ptxu_Colour:m_rgbaMinKFP", 0x1100, 2);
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
fn a_domain_gives_only_its_own_values() {
    let mut m = Mem(sample().system);
    // creation and target domain of the emitter rule, the target's right behind the creation's
    m.ptr(0x630, 0x1200);
    m.ptr(0x638, 0x1380);
    m.property(0x1210, "ptxCreationDomain:m_positionKFP", 0x1800, 1);
    m.property(0x1390, "ptxTargetDomain:m_positionKFP", 0x1820, 1);
    m.f32s(0x1810, &[1.0; 4]);
    m.f32s(0x1830, &[2.0; 4]);
    // another rule's target domain follows the creation domain: not this emitter's
    m.ptr(0x638, 0);
    let model = parse(&Resource { version: 81, system: m.0, graphics: Vec::new() }).unwrap();
    let names: Vec<_> = model.emitters[0].keyframes.iter().map(|k| k.name.as_str()).collect();
    assert_eq!(names, ["ptxEmitterRule:m_spawnRateOverTimeKFP", "ptxCreationDomain:m_positionKFP"]);
}

#[test]
fn pointers_shared_too_often_are_an_error() {
    let mut m = Mem(sample().system);
    m.0.resize(0x90000, 0);
    // one behaviour with 4096 keys, listed 2000 times
    m.ptr(0x998, 0x2000);
    m.u16(0x9A0, 2000);
    for i in 0..2000 {
        m.ptr(0x2000 + i * 8, 0xC00);
    }
    m.property(0xC38, "ptxu_Colour:m_rgbaMinKFP", 0x10000, 4096);
    let err = parse(&Resource { version: 81, system: m.0, graphics: Vec::new() }).unwrap_err();
    assert!(err.to_string().contains("too much data"), "{err}");
}

#[test]
fn shared_lists_without_keys_count_too() {
    let mut m = Mem(sample().system);
    m.0.resize(0x90000, 0);
    // two particle rules, both with one behaviour listed 65535 times; its 8 lists have no keys
    m.u16(0x300 + 0x38, 2);
    m.ptr(0x300 + 0x88, 0x800);
    m.ptr(0x998, 0x2000);
    m.u16(0x9A0, u16::MAX);
    for i in 0..usize::from(u16::MAX) {
        m.ptr(0x2000 + i * 8, 0xC00);
    }
    m.u32(0xC18, joaat("ptxu_Rotation"));
    for (i, p) in BEHAVIOUR_PROPS.iter().find(|(c, _)| *c == "Rotation").unwrap().1.iter().enumerate() {
        m.property(0xC38 + i * 0x30, &format!("ptxu_Rotation:m_{p}"), 0, 0);
    }
    let err = parse(&Resource { version: 81, system: m.0, graphics: Vec::new() }).unwrap_err();
    assert!(err.to_string().contains("too much data"), "{err}");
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
