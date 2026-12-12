//! Editing of Red Dead Redemption 2 particle dictionaries (`.ypt`, resource version 81).
//!
//! The file is a virtual segment (pointers `0x50000000 + offset`) followed by a physical one (`0x60000000 +
//! offset`, the GPU data of the `keyframeTexture` tables). Edits are made in place when the size allows it and by
//! appending to the end of the virtual segment otherwise, so offsets and pointers of everything else stay valid.
//!
//! Objects are delimited without knowing every structure: the *region* of an object runs from its address to the next
//! address any pointer refers to, and a *block* is a region reachable from the root plus the inline members after it
//! that nothing else points to (key lists inside a behaviour, arrays inside an effect). Copies are made block by block
//! (one owner per object, adjacent blocks stay adjacent, same alignment modulo 16): the game relocates every owned
//! object once, so anything else crashes it.

use std::collections::{BTreeMap, BTreeSet};

use rage_core::hash::joaat;
use rage_resource::{Resource, ResourceError};

use crate::world::ypt_model::{self, Key, KeyframeList};

const BASE: u64 = 0x5000_0000;
const PBASE: u64 = 0x6000_0000;
/// Graph address of the first byte of the physical segment.
const PH: usize = 0x8000_0000;

/// An error of an edit.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EditError(pub String);

impl std::fmt::Display for EditError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for EditError {}

impl From<ResourceError> for EditError {
    fn from(e: ResourceError) -> Self {
        EditError(e.to_string())
    }
}

type Result<T> = std::result::Result<T, EditError>;

fn err<T>(msg: impl Into<String>) -> Result<T> {
    Err(EditError(msg.into()))
}

/// The kinds of rules a dictionary holds.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Kind {
    Effects,
    Emitters,
    Particles,
}

impl Kind {
    fn root(self) -> usize {
        match self {
            Kind::Effects => 0x28,
            Kind::Emitters => 0x30,
            Kind::Particles => 0x38,
        }
    }
    fn name_at(self) -> usize {
        if self == Kind::Particles { 0x190 } else { 0x20 }
    }
    /// Size of the head of a rule, used when the inferred block of a rule is split by interior references.
    fn head(self) -> usize {
        match self {
            Kind::Effects => 0x210,
            Kind::Emitters => 0x260,
            Kind::Particles => 0x2c0,
        }
    }
}

/// An editable particle dictionary.
pub struct Ypt {
    pub v: Vec<u8>,
    pub p: Vec<u8>,
    ptrs: BTreeMap<usize, usize>,
}

fn align(n: usize, to: usize) -> usize {
    n.div_ceil(to) * to
}

impl Ypt {
    pub fn new(res: &Resource) -> Result<Self> {
        if res.version != 81 {
            return err("not a Red Dead Redemption 2 resource (version 81)");
        }
        let mut y = Ypt { v: res.system.clone(), p: res.graphics.clone(), ptrs: BTreeMap::new() };
        y.refresh();
        Ok(y)
    }

    /// The pages as a resource. The game refuses (a RAGE placement error) loose files whose virtual segment is
    /// not a whole number of 0x10000 bytes once it is larger than 0x8000; the physical one is padded to 0x1000.
    pub fn to_resource(&self) -> Resource {
        let mut v = self.v.clone();
        let mut p = self.p.clone();
        v.resize(align(v.len(), if v.len() > 0x8000 { 0x10000 } else { 0x1000 }), 0);
        p.resize(align(p.len(), 0x1000), 0);
        Resource { version: 81, system: v, graphics: p }
    }

    // ---- reading helpers -------------------------------------------------------------------------------

    pub fn u16(&self, at: usize) -> u16 {
        u16::from_le_bytes(self.v[at..at + 2].try_into().unwrap())
    }
    pub fn u32(&self, at: usize) -> u32 {
        u32::from_le_bytes(self.v[at..at + 4].try_into().unwrap())
    }
    pub fn u64(&self, at: usize) -> u64 {
        u64::from_le_bytes(self.v[at..at + 8].try_into().unwrap())
    }
    fn put(&mut self, at: usize, bytes: &[u8]) {
        self.v[at..at + bytes.len()].copy_from_slice(bytes);
    }
    fn put_ptr(&mut self, at: usize, target: usize) {
        self.put(at, &(BASE + target as u64).to_le_bytes());
    }
    fn put_u16s(&mut self, at: usize, a: u16, b: u16) {
        self.put(at, &a.to_le_bytes());
        self.put(at + 2, &b.to_le_bytes());
    }

    fn target(&self, val: u64) -> Option<usize> {
        if (BASE..BASE + self.v.len() as u64).contains(&val) {
            Some((val - BASE) as usize)
        } else if (PBASE..PBASE + self.p.len() as u64).contains(&val) {
            Some(PH + (val - PBASE) as usize)
        } else {
            None
        }
    }

    /// The pointer stored at `at`, as a graph address.
    pub fn ptr_at(&self, at: usize) -> Option<usize> {
        self.ptrs.get(&at).copied()
    }

    fn string_at(&self, t: usize) -> Option<String> {
        let end = self.v.get(t..)?.iter().take(160).position(|&b| b == 0)?;
        let s = &self.v[t..t + end];
        (end >= 1 && s.iter().all(|c| (32..127).contains(c))).then(|| String::from_utf8_lossy(s).into_owned())
    }

    // ---- graph ------------------------------------------------------------------------------------------

    /// Recomputes pointers and regions after the bytes changed.
    pub fn refresh(&mut self) {
        self.ptrs.clear();
        for i in (0..self.v.len().saturating_sub(7)).step_by(8) {
            if let Some(t) = self.target(self.u64(i)) {
                self.ptrs.insert(i, t);
            }
        }
    }

    fn slots_in(&self, a: usize, b: usize) -> Vec<(usize, usize)> {
        self.ptrs.range(a..b).map(|(&s, &t)| (s, t)).collect()
    }

    // ---- dictionaries -----------------------------------------------------------------------------------

    fn root_dict(&self, kind: Kind) -> Result<usize> {
        self.ptr_at(kind.root()).ok_or_else(|| EditError(format!("{kind:?}: no dictionary in the root")))
    }

    /// `(hashes, values, (hash array, value array, hash n, hash cap, value n, value cap))`.
    #[allow(clippy::type_complexity)]
    fn dict_at(&self, d: usize) -> (Vec<u32>, Vec<usize>, (usize, usize, usize, usize, usize, usize)) {
        let (Some(hp), Some(vp)) = (self.ptr_at(d + 0x20), self.ptr_at(d + 0x30)) else {
            return (vec![], vec![], (0, 0, 0, 0, 0, 0));
        };
        let (hn, hc, vn, vc) = (
            self.u16(d + 0x28) as usize,
            self.u16(d + 0x2a) as usize,
            self.u16(d + 0x38) as usize,
            self.u16(d + 0x3a) as usize,
        );
        let hashes = (0..hn).map(|i| self.u32(hp + 4 * i)).collect();
        let values = (0..vn).filter_map(|i| self.ptr_at(vp + 8 * i)).collect();
        (hashes, values, (hp, vp, hn, hc, vn, vc))
    }

    /// Rules of a kind: `(hash, name, address)`.
    pub fn rules(&self, kind: Kind) -> Result<Vec<(u32, String, usize)>> {
        let (hs, vs, _) = self.dict_at(self.root_dict(kind)?);
        Ok(hs
            .into_iter()
            .zip(vs)
            .map(|(h, v)| (h, self.ptr_at(v + kind.name_at()).and_then(|n| self.string_at(n)).unwrap_or_default(), v))
            .collect())
    }

    pub fn find(&self, kind: Kind, name: &str) -> Result<usize> {
        let h = joaat(name);
        self.rules(kind)?
            .into_iter()
            .find(|(hash, n, _)| n == name || *hash == h)
            .map(|(_, _, o)| o)
            .ok_or_else(|| EditError(format!("{kind:?}: '{name}' not found")))
    }

    fn write_dict(&mut self, d: usize, pairs: &[(u32, usize)], in_place: bool) -> Result<()> {
        let (_, _, (hp, vp, hn, hc, vn, vc)) = self.dict_at(d);
        let n = pairs.len();
        let (hpos, vpos) = if in_place {
            if n > hn
                && (self.v[hp + 4 * hn..hp + 4 * n].iter().any(|&b| b != 0)
                    || self.v[vp + 8 * vn..vp + 8 * n].iter().any(|&b| b != 0))
            {
                return err("no free space after the dictionary arrays");
            }
            (hp, vp)
        } else {
            let hpos = align(self.v.len(), 16);
            self.v.resize(hpos + align(4 * n, 16), 0);
            let vpos = self.v.len();
            self.v.resize(vpos + 8 * n + 16, 0);
            self.put_ptr(d + 0x20, hpos);
            self.put_ptr(d + 0x30, vpos);
            (hpos, vpos)
        };
        for (i, &(h, o)) in pairs.iter().enumerate() {
            self.put(hpos + 4 * i, &h.to_le_bytes());
            self.put_ptr(vpos + 8 * i, o);
        }
        if in_place {
            for i in n..hn {
                self.put(hp + 4 * i, &[0; 4]);
            }
            for i in n..vn {
                self.put(vp + 8 * i, &[0; 8]);
            }
        }
        let (hcap, vcap) = if in_place { (n.max(hc), n.max(vc)) } else { (n, n) };
        self.put_u16s(d + 0x28, n as u16, hcap as u16);
        self.put_u16s(d + 0x38, n as u16, vcap as u16);
        self.refresh();
        Ok(())
    }

    /// Sorts the three root dictionaries by hash (after a rename changed hashes).
    fn resort_dicts(&mut self) -> Result<()> {
        for kind in [Kind::Effects, Kind::Emitters, Kind::Particles] {
            let d = self.root_dict(kind)?;
            let (hs, vs, _) = self.dict_at(d);
            let mut pairs: Vec<(u32, usize)> = hs.into_iter().zip(vs).collect();
            pairs.sort_unstable();
            self.write_dict(d, &pairs, true)?;
        }
        Ok(())
    }

    // ---- keyframes --------------------------------------------------------------------------------------

    /// Writes a keyframe list at `field` (a property structure): in place when the count is unchanged, otherwise
    /// as a new array at the end of the virtual segment.
    pub fn write_keys(&mut self, field: usize, keys: &[Key]) -> Result<()> {
        let raw = |keys: &[Key]| -> Vec<u8> {
            let mut b = Vec::with_capacity(keys.len() * 32);
            for (i, k) in keys.iter().enumerate() {
                let step = keys.get(i + 1).map(|n| n.time - k.time).unwrap_or(0.0);
                let inv = if step != 0.0 { 1.0 / step } else { 0.0 };
                for f in [k.time, inv, 0.0, 0.0, k.value[0], k.value[1], k.value[2], k.value[3]] {
                    b.extend(f.to_le_bytes());
                }
            }
            b
        };
        let (n, cap) = (self.u16(field + 0x10) as usize, self.u16(field + 0x12) as usize);
        let ptr = self.ptr_at(field + 8);
        match ptr {
            Some(at) if n == keys.len() && n > 0 => {
                // only the values move: times and steps stay as the game's tools wrote them unless they changed
                let data = raw(keys);
                self.put(at, &data);
            }
            Some(at) if keys.len() <= cap && keys.len() <= n.max(1) && n > 0 => {
                let data = raw(keys);
                self.put(at, &data);
                self.put_u16s(field + 0x10, keys.len() as u16, cap as u16);
            }
            _ => {
                let pos = align(self.v.len(), 16);
                self.v.resize(pos, 0);
                self.v.extend(raw(keys));
                self.put_ptr(field + 8, pos);
                self.put_u16s(field + 0x10, keys.len() as u16, keys.len() as u16);
            }
        }
        self.refresh();
        Ok(())
    }

    /// The baked `keyframeTexture` table (16 columns x 28 rows of half floats) of a particle rule, as its offset in
    /// the physical segment: the head of the rule points at the texture object (`+0x1f8` in the files seen). Rules
    /// without one (e.g. the dust of `scr_winter4`) have no baked table.
    pub fn baked_tables(&mut self, rule: usize) -> Vec<usize> {
        const VFT: [u8; 8] = [0xb0, 0x00, 0x91, 0x40, 0x01, 0, 0, 0];
        let mut out = Vec::new();
        for (_, t) in self.slots_in(rule, rule + Kind::Particles.head()) {
            if t >= PH || t + 0x40 > self.v.len() || self.v[t..t + 8] != VFT {
                continue;
            }
            let (w, h, depth) = (self.u16(t + 0x18), self.u16(t + 0x1a), self.u16(t + 0x1c));
            let name = self.ptr_at(t + 0x28).and_then(|n| self.string_at(n));
            let data = self.u64(t + 0x38);
            if (w, h, depth) == (16, 28, 1) && name.as_deref() == Some("keyframeTexture") && data >= PBASE {
                let off = (data - PBASE) as usize;
                if off + 16 * 28 * 8 <= self.p.len() && !out.contains(&off) {
                    out.push(off);
                }
            }
        }
        out
    }

    /// Sets a baked row (16 columns = life of the particle) to the curve `keys` (or multiplies it).
    pub fn write_baked_row(&mut self, table: usize, row: usize, keys: &[Key], mul: bool) {
        for col in 0..16 {
            let at = table + (row * 16 + col) * 8;
            let old: [f32; 4] =
                std::array::from_fn(|i| f16_to_f32(u16::from_le_bytes([self.p[at + 2 * i], self.p[at + 2 * i + 1]])));
            let new = sample(keys, col as f32 / 15.0);
            for i in 0..4 {
                let v = if i < new.len() { if mul { old[i] * new[i] } else { new[i] } } else { old[i] };
                self.p[at + 2 * i..at + 2 * i + 2].copy_from_slice(&f32_to_f16(v).to_le_bytes());
            }
        }
    }

    // ---- names ------------------------------------------------------------------------------------------

    /// Renames the asset (root name pointer at `0x10`), in place when it fits.
    pub fn rename_asset(&mut self, new: &str) -> Result<()> {
        let Some(at) = self.ptr_at(0x10) else { return err("the root has no name") };
        let old = self.string_at(at).unwrap_or_default();
        if new.len() <= old.len() {
            self.v[at..at + old.len()].fill(0);
            self.v[at..at + new.len()].copy_from_slice(new.as_bytes());
        } else {
            let pos = self.new_string(new);
            self.put_ptr(0x10, pos);
        }
        self.refresh();
        Ok(())
    }

    fn new_string(&mut self, text: &str) -> usize {
        let pos = align(self.v.len(), 16);
        self.v.resize(pos, 0);
        self.v.extend(text.as_bytes());
        self.v.push(0);
        self.v.resize(align(self.v.len(), 16), 0);
        pos
    }

    /// Renames every string `old` to `new` (in place, `new` no longer than `old`) and every hash `joaat(old)` to
    /// `joaat(new)`, then keeps the dictionaries sorted. Returns `(strings, hashes)` changed.
    pub fn rename(&mut self, old: &str, new: &str) -> Result<(usize, usize)> {
        if new.len() > old.len() {
            return err(format!("'{new}' is longer than '{old}' ({} > {})", new.len(), old.len()));
        }
        let mut offs: BTreeSet<usize> = BTreeSet::new();
        for &t in self.ptrs.values() {
            if t < PH && self.string_at(t).as_deref() == Some(old) {
                offs.insert(t);
            }
        }
        if offs.is_empty() {
            return err(format!("string '{old}' not found"));
        }
        for &o in &offs {
            self.v[o..o + old.len()].fill(0);
            self.v[o..o + new.len()].copy_from_slice(new.as_bytes());
        }
        let (ho, hn) = (joaat(old), joaat(new));
        let mut n = 0;
        for i in (0..self.v.len().saturating_sub(3)).step_by(4) {
            if self.u32(i) == ho {
                self.put(i, &hn.to_le_bytes());
                n += 1;
            }
        }
        self.refresh();
        self.resort_dicts()?;
        Ok((offs.len(), n))
    }
}

fn f16_to_f32(h: u16) -> f32 {
    let (s, e, m) = ((h >> 15) as u32, ((h >> 10) & 0x1f) as i32, (h & 0x3ff) as u32);
    let v = match e {
        0 => (m as f32) * 2f32.powi(-24),
        31 => {
            if m == 0 {
                f32::INFINITY
            } else {
                f32::NAN
            }
        }
        _ => (1.0 + m as f32 / 1024.0) * 2f32.powi(e - 15),
    };
    if s == 1 { -v } else { v }
}

fn f32_to_f16(f: f32) -> u16 {
    let b = f.to_bits();
    let s = ((b >> 16) & 0x8000) as u16;
    let e = ((b >> 23) & 0xff) as i32 - 127 + 15;
    let m = b & 0x7f_ffff;
    if f.is_nan() {
        return s | 0x7e00;
    }
    if e >= 31 {
        return s | 0x7c00;
    }
    if e <= 0 {
        if e < -10 {
            return s;
        }
        let m = (m | 0x80_0000) >> (1 - e);
        return s | ((m + 0x1000) >> 13) as u16;
    }
    let r = s | ((e as u16) << 10) | (m >> 13) as u16;
    // round to nearest
    if m & 0x1000 != 0 { r + 1 } else { r }
}

/// A curve sampled at `t`.
fn sample(keys: &[Key], t: f32) -> Vec<f32> {
    let Some(first) = keys.first() else { return vec![] };
    if t <= first.time {
        return first.value.to_vec();
    }
    for w in keys.windows(2) {
        if t <= w[1].time {
            let f = if w[1].time > w[0].time { (t - w[0].time) / (w[1].time - w[0].time) } else { 0.0 };
            return (0..4).map(|i| w[0].value[i] + (w[1].value[i] - w[0].value[i]) * f).collect();
        }
    }
    keys.last().unwrap().value.to_vec()
}

/// A keyframe edit: `prop[#N]=v,v,v,v` | `prop=0:v,v;0.5:v,v;1:v,v` (curve) | `prop*=m,m,m,m`.
#[derive(Debug, Clone, PartialEq)]
pub struct KeyEdit {
    pub property: String,
    pub index: Option<usize>,
    pub mul: bool,
    pub keys: Vec<(f32, Vec<f32>)>,
}

impl KeyEdit {
    pub fn parse(spec: &str) -> Result<Self> {
        let mul = spec.contains("*=");
        let Some((target, text)) = spec.split_once(if mul { "*=" } else { "=" }) else {
            return err(format!("no '=' in '{spec}'"));
        };
        let (property, index) = match target.split_once('#') {
            Some((p, i)) => (p, Some(i.parse::<usize>().map_err(|_| EditError(format!("bad index in '{spec}'")))?)),
            None => (target, None),
        };
        let mut keys = Vec::new();
        for part in text.split(';') {
            let (t, vals) = match part.rsplit_once(':') {
                Some((t, v)) => (t.parse::<f32>().map_err(|_| EditError(format!("bad time in '{spec}'")))?, v),
                None => (0.0, part),
            };
            let vals: std::result::Result<Vec<f32>, _> = vals.split(',').map(|x| x.trim().parse::<f32>()).collect();
            keys.push((t, vals.map_err(|_| EditError(format!("bad value in '{spec}'")))?));
        }
        let ordered = keys.windows(2).all(|w| w[0].0 < w[1].0);
        if keys.iter().any(|(_, v)| !(1..=4).contains(&v.len()))
            || !ordered
            || !(0.0..=1.0).contains(&keys[0].0)
            || keys.last().unwrap().0 > 1.0
        {
            return err(format!("1-4 values and rising times between 0 and 1 expected: {spec}"));
        }
        if mul && keys.len() > 1 {
            return err(format!("'*=' takes a single group of values: {spec}"));
        }
        Ok(KeyEdit { property: property.to_owned(), index, mul, keys })
    }

    /// The edit applied to old values (values not given stay as they were).
    fn apply(&self, old: [f32; 4], values: &[f32]) -> [f32; 4] {
        std::array::from_fn(|i| match values.get(i) {
            Some(&v) if self.mul => old[i] * v,
            Some(&v) => v,
            None => old[i],
        })
    }
}

/// Baked row of a property (`keyframeTexture`): colour and size, the ones the GPU reads.
fn baked_row(property: &str) -> Option<usize> {
    Some(match property {
        "ptxu_Size:m_whdMinKFP" => 9,
        "ptxu_Size:m_whdMaxKFP" => 10,
        "ptxu_Colour:m_rgbaMinKFP" => 13,
        "ptxu_Colour:m_rgbaMaxKFP" => 14,
        "ptxu_Colour:m_emissiveIntensityKFP" => 15,
        _ => return None,
    })
}

impl Ypt {
    fn rule_lists(&self, kind: Kind, rule: usize) -> Result<Vec<KeyframeList>> {
        let res = self.to_resource();
        let model = ypt_model::parse(&res)?;
        let all = match kind {
            Kind::Emitters => model.emitters.into_iter().find(|e| e.ptr == BASE + rule as u64).map(|e| e.keyframes),
            Kind::Particles => model
                .particles
                .into_iter()
                .find(|p| p.ptr == BASE + rule as u64)
                .map(|p| p.behaviours.into_iter().flat_map(|b| b.keyframes).collect()),
            Kind::Effects => None,
        };
        all.ok_or_else(|| EditError("rule not found in the model".into()))
    }

    /// Applies a keyframe edit to a rule (emitter or particle): the key lists and, for colour and size, the baked
    /// rows the GPU uses. Returns the number of keys written.
    pub fn edit_keys(&mut self, kind: Kind, rule: usize, edit: &KeyEdit) -> Result<usize> {
        let prop = if edit.property.contains(':') {
            edit.property.clone()
        } else {
            return err(format!(
                "use the full property name (class:m_prop), e.g. ptxu_Colour:m_rgbaMinKFP: '{}'",
                edit.property
            ));
        };
        // baked rows first: they are in the physical segment and need the table addresses of the unchanged graph
        if kind == Kind::Particles
            && let Some(row) = baked_row(&prop)
        {
            let keys: Vec<Key> = edit
                .keys
                .iter()
                .map(|(t, v)| Key { time: *t, value: std::array::from_fn(|i| v.get(i).copied().unwrap_or(0.0)) })
                .collect();
            let given = edit.keys.iter().map(|(_, v)| v.len()).max().unwrap_or(0);
            let tables = self.baked_tables(rule);
            if std::env::var_os("YPT_DEBUG").is_some() {
                eprintln!("baked tables for {prop}: {tables:?}");
            }
            for table in tables {
                for col in 0..16 {
                    let at = table + (row * 16 + col) * 8;
                    let old: [f32; 4] = std::array::from_fn(|i| {
                        f16_to_f32(u16::from_le_bytes([self.p[at + 2 * i], self.p[at + 2 * i + 1]]))
                    });
                    let s = sample(&keys, col as f32 / 15.0);
                    let new: [f32; 4] = std::array::from_fn(|i| {
                        if i < given { if edit.mul { old[i] * s[i] } else { s[i] } } else { old[i] }
                    });
                    for (i, v) in new.iter().enumerate() {
                        self.p[at + 2 * i..at + 2 * i + 2].copy_from_slice(&f32_to_f16(*v).to_le_bytes());
                    }
                }
            }
        }
        let lists: Vec<KeyframeList> = self.rule_lists(kind, rule)?.into_iter().filter(|l| l.name == prop).collect();
        let lists: Vec<KeyframeList> = match edit.index {
            Some(i) => lists.into_iter().nth(i).into_iter().collect(),
            None => lists,
        };
        if lists.is_empty() {
            return err(format!("no keyframe list for '{prop}'"));
        }
        let mut written = 0;
        for l in lists {
            let field = (l.field - BASE) as usize;
            let base = l.keys.first().map(|k| k.value).unwrap_or([0.0; 4]);
            let keys: Vec<Key> = if edit.keys.len() == 1 && !l.keys.is_empty() {
                l.keys.iter().map(|k| Key { time: k.time, value: edit.apply(k.value, &edit.keys[0].1) }).collect()
            } else {
                edit.keys.iter().map(|(t, v)| Key { time: *t, value: edit.apply(base, v) }).collect()
            };
            written += keys.len();
            self.write_keys(field, &keys)?;
        }
        Ok(written)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    use crate::world::ypt_model::tests::sample as sample_file;

    fn edited() -> (Ypt, Resource) {
        let res = sample_file();
        (Ypt::new(&res).unwrap(), res)
    }

    #[test]
    fn without_edits_the_pages_are_unchanged_but_padded() {
        let (y, res) = edited();
        let out = y.to_resource();
        assert_eq!(&out.system[..res.system.len()], &res.system[..]);
        assert!(
            out.system.len() % 0x1000 == 0
                && out.graphics.len() % 0x1000 == 0
                && out.system[res.system.len()..].iter().all(|&b| b == 0)
        );
    }

    #[test]
    fn a_colour_edit_changes_only_the_key_values() {
        let (mut y, res) = edited();
        let rule = y.find(Kind::Particles, "part").unwrap();
        let n =
            y.edit_keys(Kind::Particles, rule, &KeyEdit::parse("ptxu_Colour:m_rgbaMinKFP*=0,2,1,1").unwrap()).unwrap();
        assert_eq!(n, 2);
        let model = ypt_model::parse(&y.to_resource()).unwrap();
        let keys = &model.particles[0].behaviours[0].keyframes[0].keys;
        assert_eq!(keys[0].value, [0.0, 1.0, 0.25, 1.0]);
        assert_eq!(keys[1].value, [0.0, 1.0, 1.0, 1.0]);
        let out = y.to_resource();
        let changed: Vec<usize> = (0..res.system.len()).filter(|&i| out.system[i] != res.system[i]).collect();
        assert!(changed.iter().all(|&i| (0x1100..0x1140).contains(&i)), "{changed:x?}");
    }

    #[test]
    fn a_longer_list_is_appended_and_the_property_follows_it() {
        let (mut y, res) = edited();
        let rule = y.find(Kind::Emitters, "emit").unwrap();
        let e = KeyEdit::parse("ptxEmitterRule:m_spawnRateOverTimeKFP=0:1,1;0.5:2,2;1:3,3").unwrap();
        assert_eq!(y.edit_keys(Kind::Emitters, rule, &e).unwrap(), 3);
        let model = ypt_model::parse(&y.to_resource()).unwrap();
        let list = &model.emitters[0].keyframes[0];
        assert_eq!(list.keys.len(), 3);
        assert_eq!(list.keys[1], Key { time: 0.5, value: [2.0, 2.0, 0.0, 0.0] });
        assert!(list.keys_ptr >= BASE + res.system.len() as u64, "new keys go to the end");
    }

    #[test]
    fn a_rename_keeps_the_dictionary_sorted_and_findable() {
        let (mut y, _) = edited();
        let (s, h) = y.rename("emit", "emix").unwrap();
        assert_eq!((s, h), (1, 1));
        assert!(y.find(Kind::Emitters, "emix").is_ok() && y.find(Kind::Emitters, "emit").is_err());
        assert!(y.rename("emix", "much_longer").is_err());
    }

    #[test]
    fn half_floats_round_trip_the_values_the_game_uses() {
        for v in [0.0f32, 1.0, 0.5, 0.25, 3.0, -2.0, 100.0, 0.001] {
            let back = f16_to_f32(f32_to_f16(v));
            assert!((back - v).abs() <= v.abs() * 0.001 + 1e-6, "{v} -> {back}");
        }
    }

    #[test]
    fn key_edits_parse_values_curves_and_multipliers() {
        let e = KeyEdit::parse("ptxu_Size:m_whdMinKFP=3,3,3,0").unwrap();
        assert_eq!((e.property.as_str(), e.index, e.mul, e.keys.len()), ("ptxu_Size:m_whdMinKFP", None, false, 1));
        let e = KeyEdit::parse("a:m_bKFP#2*=1,1,-1,1").unwrap();
        assert_eq!((e.index, e.mul), (Some(2), true));
        let e = KeyEdit::parse("a:m_bKFP=0:1,0,0,1;0.5:0,1,0,1;1:0,0,1,1").unwrap();
        assert_eq!(e.keys.len(), 3);
        assert!(KeyEdit::parse("a:m_bKFP=1:1;0:1").is_err());
        assert!(KeyEdit::parse("a:m_bKFP=1,2,3,4,5").is_err());
        assert!(KeyEdit::parse("nothing").is_err());
    }

    #[test]
    fn a_curve_is_sampled_between_its_keys() {
        let keys = [Key { time: 0.0, value: [0.0; 4] }, Key { time: 1.0, value: [1.0, 2.0, 0.0, 0.0] }];
        assert_eq!(sample(&keys, 0.5), vec![0.5, 1.0, 0.0, 0.0]);
        assert_eq!(sample(&keys, 2.0), vec![1.0, 2.0, 0.0, 0.0]);
    }
}
