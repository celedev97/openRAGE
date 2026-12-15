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

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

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
    /// Length of the physical segment when the file was read: the last original block ends there.
    p0: usize,
    ptrs: BTreeMap<usize, usize>,
    inc: HashMap<usize, Vec<usize>>,
    vt: Vec<usize>,
    pt: Vec<usize>,
    out: HashMap<usize, Vec<(usize, usize)>>,
    blocks: Option<(Vec<usize>, Vec<usize>)>,
    /// `(start, end)` of the blocks copied by the last [`Ypt::clone_blocks`], in the new addresses.
    pub last_spans: Vec<(usize, usize)>,
}

fn align(n: usize, to: usize) -> usize {
    n.div_ceil(to) * to
}

impl Ypt {
    pub fn new(res: &Resource) -> Result<Self> {
        if res.version != 81 {
            return err("not a Red Dead Redemption 2 resource (version 81)");
        }
        let mut y = Ypt {
            v: res.system.clone(),
            p: res.graphics.clone(),
            p0: res.graphics.len(),
            ptrs: BTreeMap::new(),
            inc: HashMap::new(),
            vt: Vec::new(),
            pt: Vec::new(),
            out: HashMap::new(),
            blocks: None,
            last_spans: Vec::new(),
        };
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
        self.inc.clear();
        for (&s, &t) in &self.ptrs {
            self.inc.entry(t).or_default().push(s);
        }
        let mut targets: Vec<usize> = self.inc.keys().copied().collect();
        targets.sort_unstable();
        self.vt = targets.iter().copied().filter(|&t| t < PH).collect();
        self.pt = targets.iter().copied().filter(|&t| t >= PH).collect();
        self.out.clear();
        let pairs: Vec<(usize, usize)> = self.ptrs.iter().map(|(&s, &t)| (s, t)).collect();
        for (s, t) in pairs {
            let r = self.region_start(s);
            self.out.entry(r).or_default().push((s, t));
        }
        self.blocks = None;
    }

    fn region_start(&self, off: usize) -> usize {
        let i = self.vt.partition_point(|&x| x <= off);
        if i == 0 { 0 } else { self.vt[i - 1] }
    }

    fn region(&self, t: usize) -> (usize, usize) {
        if t >= PH {
            let i = self.pt.partition_point(|&x| x < t);
            let end = if t - PH >= self.p0 { self.p.len() } else { self.p0 };
            return (t, self.pt.get(i + 1).copied().unwrap_or(PH + end));
        }
        let i = self.vt.partition_point(|&x| x < t);
        (t, self.vt.get(i + 1).copied().unwrap_or(self.v.len()))
    }

    fn reachable(&self) -> Vec<usize> {
        let mut seen: BTreeSet<usize> = BTreeSet::from([0]);
        let mut st = vec![0usize];
        while let Some(t) = st.pop() {
            for &(_, x) in self.out.get(&t).map(Vec::as_slice).unwrap_or(&[]) {
                if x < PH && seen.insert(x) {
                    st.push(x);
                }
            }
        }
        seen.into_iter().collect()
    }

    fn kids(&self, lo: usize, hi: usize) -> HashSet<usize> {
        let i = self.vt.partition_point(|&x| x < lo);
        let j = self.vt.partition_point(|&x| x < hi);
        let mut out = HashSet::new();
        for r in &self.vt[i..j] {
            for &(_, x) in self.out.get(r).map(Vec::as_slice).unwrap_or(&[]) {
                if x < PH {
                    out.insert(self.region_start(x));
                }
            }
        }
        out
    }

    fn build_blocks(&self) -> (Vec<usize>, Vec<usize>) {
        let rs = self.reachable();
        let (mut starts, mut ends, mut covered) = (Vec::new(), Vec::new(), 0usize);
        for (k, &a) in rs.iter().enumerate() {
            if a < covered {
                continue;
            }
            let mut e = rs.get(k + 1).copied().unwrap_or(self.v.len());
            let mut own = self.kids(a, e);
            while e < self.v.len() {
                let foreign = self
                    .inc
                    .get(&e)
                    .map(|slots| slots.iter().any(|&s| !((a..e).contains(&s) || own.contains(&self.region_start(s)))))
                    .unwrap_or(false);
                if foreign {
                    break;
                }
                let j = self.vt.partition_point(|&x| x <= e);
                let e2 = self.vt.get(j).copied().unwrap_or(self.v.len());
                own.extend(self.kids(e, e2));
                e = e2;
            }
            starts.push(a);
            ends.push(e);
            covered = e;
        }
        (starts, ends)
    }

    /// `(start, end)` of the block holding `t`.
    pub fn block(&mut self, t: usize) -> (usize, usize) {
        if t >= PH {
            return self.region(t);
        }
        if self.blocks.is_none() {
            self.blocks = Some(self.build_blocks());
        }
        let (starts, ends) = self.blocks.as_ref().unwrap();
        let i = starts.partition_point(|&x| x <= t);
        if i == 0 { (0, ends.first().copied().unwrap_or(self.v.len())) } else { (starts[i - 1], ends[i - 1]) }
    }

    fn slots_in(&self, a: usize, b: usize) -> Vec<(usize, usize)> {
        self.ptrs.range(a..b).map(|(&s, &t)| (s, t)).collect()
    }

    /// Block starts reachable from `roots` without going through `stop`.
    pub fn closure(&mut self, roots: &[usize], stop: &HashSet<usize>) -> Vec<usize> {
        let mut st: Vec<usize> = roots.iter().map(|&r| self.block(r).0).collect();
        let stop: HashSet<usize> = stop.iter().map(|&x| self.block(x).0).collect();
        let (mut seen, mut done) = (Vec::new(), HashSet::new());
        while let Some(t) = st.pop() {
            if done.contains(&t) || stop.contains(&t) {
                continue;
            }
            done.insert(t);
            seen.push(t);
            if t >= PH {
                continue;
            }
            let (a, b) = self.block(t);
            for (_, x) in self.slots_in(a, b) {
                st.push(self.block(x).0);
            }
        }
        seen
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

    /// The addresses of the root, the dictionaries and the rules they hold: objects a copy shares.
    fn shared(&self) -> HashSet<usize> {
        let mut s = HashSet::from([0usize]);
        for kind in [Kind::Effects, Kind::Emitters, Kind::Particles] {
            if let Ok(d) = self.root_dict(kind) {
                s.insert(d);
                s.extend(self.dict_at(d).1);
            }
        }
        s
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

    /// Registers `name -> off` in a dictionary: same hash replaces, free capacity appends in place, otherwise the
    /// arrays are reallocated at the end (n+1). Hashes stay sorted.
    pub fn register(&mut self, kind: Kind, name: &str, off: usize) -> Result<()> {
        let d = self.root_dict(kind)?;
        let h = joaat(name);
        let (hs, vs, (_, _, hn, hc, vn, vc)) = self.dict_at(d);
        let mut pairs: Vec<(u32, usize)> = hs.iter().copied().zip(vs.iter().copied()).collect();
        let in_place = if let Some(p) = pairs.iter_mut().find(|(x, _)| *x == h) {
            p.1 = off;
            true
        } else {
            pairs.push((h, off));
            hn < hc && vn < vc
        };
        pairs.sort_unstable();
        self.write_dict(d, &pairs, in_place)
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

    // ---- cloning ----------------------------------------------------------------------------------------

    /// Copies the blocks reachable from `roots` (without `stop`, default the root, dictionaries and rules) to the end
    /// of both segments, repointing every pointer into the copies. Returns `{old block start -> new start}`.
    pub fn clone_blocks(&mut self, roots: &[usize], stop: Option<HashSet<usize>>) -> HashMap<usize, usize> {
        let roots: Vec<usize> = roots.iter().map(|&r| self.block(r).0).collect();
        let stop: HashSet<usize> = stop.unwrap_or_else(|| self.shared());
        let stop: HashSet<usize> = stop.iter().map(|&x| self.block(x).0).filter(|x| !roots.contains(x)).collect();
        let mut objs = self.closure(&roots, &stop);
        objs.sort_unstable();
        let (v0, p0) = (self.v.len(), self.p.len());
        let (mut newv, mut newp): (Vec<u8>, Vec<u8>) = (Vec::new(), Vec::new());
        let mut mapping: HashMap<usize, usize> = HashMap::new();
        let mut spans: Vec<(usize, usize, usize)> = Vec::new();
        let mut prev_end: Option<usize> = None;
        for t in objs {
            if t >= PH {
                let (a, b) = self.region(t);
                prev_end = None;
                let pos = align(p0 + newp.len(), 0x200) - p0;
                newp.resize(pos, 0);
                mapping.insert(t, PH + p0 + pos);
                newp.extend_from_slice(&self.p[a - PH..b - PH]);
            } else {
                let (a, b) = self.block(t);
                let contiguous = prev_end == Some(a);
                prev_end = Some(b);
                // same remainder modulo 16 as the original (SSE reads), no padding between adjacent blocks
                let pos = if contiguous { newv.len() } else { fix_mod(newv.len(), a, v0) };
                newv.resize(pos, 0);
                mapping.insert(t, v0 + pos);
                newv.extend_from_slice(&self.v[a..b]);
                spans.push((a, b, v0 + pos));
            }
        }
        let mut writes: Vec<(usize, u64)> = Vec::new();
        for &(a, b, na) in &spans {
            for (sl, t) in self.slots_in(a, b) {
                let blk = self.block(t).0;
                if let Some(&m) = mapping.get(&blk) {
                    let x = m + (t - blk);
                    let val = if x < PH { BASE + x as u64 } else { PBASE + (x - PH) as u64 };
                    writes.push((na - v0 + (sl - a), val));
                }
            }
        }
        for (at, val) in writes {
            newv[at..at + 8].copy_from_slice(&val.to_le_bytes());
        }
        newv.resize(align(newv.len(), 16), 0);
        newp.resize(align(p0 + newp.len(), 512) - p0, 0);
        self.v.extend(newv);
        self.p.extend(newp);
        self.last_spans = spans.iter().map(|&(a, b, na)| (na, na + (b - a))).collect();
        self.refresh();
        mapping.into_iter().filter(|&(k, _)| k < PH).collect()
    }

    /// In `[a, b)`: pointers to strings `old` get a new string `new` and hashes `joaat(old)` become `joaat(new)`.
    fn rename_in_span(&mut self, a: usize, b: usize, old: &str, new: &str) {
        for (s, t) in self.slots_in(a, b) {
            if self.string_at(t).as_deref() == Some(old) {
                let pos = self.new_string(new);
                self.put_ptr(s, pos);
            }
        }
        let (ho, hn) = (joaat(old), joaat(new));
        for i in (a..b.saturating_sub(3)).step_by(4) {
            if self.u32(i) == ho {
                self.put(i, &hn.to_le_bytes());
            }
        }
        self.refresh();
    }

    /// An independent copy of a rule under a new name, registered in its dictionary. Returns its address.
    pub fn clone_rule(&mut self, kind: Kind, src: &str, new: &str) -> Result<usize> {
        let off = self.find(kind, src)?;
        let start = self.block(off).0;
        let new_off = *self
            .clone_blocks(&[off], None)
            .get(&start)
            .ok_or_else(|| EditError(format!("cannot copy block {start:#x}")))?;
        let (a, b) = self.last_spans.iter().copied().find(|s| s.0 == new_off).unwrap_or((new_off, new_off + 0x400));
        self.rename_in_span(a, b, src, new);
        self.register(kind, new, new_off)?;
        Ok(new_off)
    }

    // ---- events -----------------------------------------------------------------------------------------

    /// The events of an effect (addresses).
    pub fn events(&self, effect: usize) -> Vec<usize> {
        let Some(arr) = self.ptr_at(effect + 0x38) else { return vec![] };
        (0..self.u16(effect + 0x40) as usize).filter_map(|i| self.ptr_at(arr + 8 * i)).collect()
    }

    /// Points an event at other emitter / particle rules (addresses of rules of the dictionaries).
    pub fn set_event_rules(&mut self, event: usize, emitter: Option<usize>, particle: Option<usize>) -> Result<()> {
        let (a, b) = self.block(event);
        let em: HashSet<usize> = self.dict_at(self.root_dict(Kind::Emitters)?).1.into_iter().collect();
        let pa: HashSet<usize> = self.dict_at(self.root_dict(Kind::Particles)?).1.into_iter().collect();
        for (s, t) in self.slots_in(a, b) {
            for (want, group) in [(emitter, &em), (particle, &pa)] {
                if let Some(w) = want
                    && group.contains(&t)
                {
                    self.put_ptr(s, w);
                }
            }
        }
        self.refresh();
        Ok(())
    }

    /// In the copied blocks `spans` of an effect, moves the references that enter the rule the event pointed to
    /// onto the new rule (same relative position).
    fn remap_interior(
        &mut self,
        spans: &[(usize, usize)],
        event: usize,
        emitter: Option<usize>,
        particle: Option<usize>,
    ) -> Result<()> {
        let (a, b) = self.block(event);
        let mut olds: HashMap<Kind, usize> = HashMap::new();
        for kind in [Kind::Emitters, Kind::Particles] {
            let set: HashSet<usize> = self.dict_at(self.root_dict(kind)?).1.into_iter().collect();
            for (s, t) in self.slots_in(a, b) {
                if set.contains(&t) {
                    olds.insert(kind, t);
                    let _ = s;
                }
            }
        }
        for (kind, new) in [(Kind::Emitters, emitter), (Kind::Particles, particle)] {
            let (Some(new), Some(&old)) = (new, olds.get(&kind)) else { continue };
            let end = old + kind.head();
            let slots: Vec<(usize, usize)> = spans.iter().flat_map(|&(lo, hi)| self.slots_in(lo, hi)).collect();
            for (s, t) in slots {
                if (old..end).contains(&t) && !(a..b).contains(&s) {
                    self.put_ptr(s, new + (t - old));
                }
            }
        }
        self.refresh();
        Ok(())
    }

    /// Replaces the event list of an effect (event addresses, at most the capacity).
    pub fn set_events(&mut self, effect: usize, events: &[usize]) -> Result<()> {
        let Some(arr) = self.ptr_at(effect + 0x38) else { return err("effect without event list") };
        let cap = self.u16(effect + 0x42) as usize;
        if events.len() > cap {
            return err(format!("at most {cap} events"));
        }
        for i in 0..cap {
            match events.get(i) {
                Some(&e) => self.put_ptr(arr + 8 * i, e),
                None => self.put(arr + 8 * i, &[0; 8]),
            }
        }
        self.put(effect + 0x40, &(events.len() as u16).to_le_bytes());
        self.refresh();
        Ok(())
    }

    /// A new effect `new` copied from `src` (events included, they belong to the effect). `events` may repoint
    /// events at other rules: `(event index, emitter name, particle name)`.
    pub fn clone_effect(
        &mut self,
        src: &str,
        new: &str,
        repoint: &[(usize, Option<String>, Option<String>)],
    ) -> Result<usize> {
        let eff = self.clone_rule(Kind::Effects, src, new)?;
        let spans = self.last_spans.clone();
        let events = self.events(eff);
        for (idx, em, pa) in repoint {
            let Some(&ev) = events.get(*idx) else { return err(format!("{new}: no event {idx}")) };
            let em = em.as_deref().map(|n| self.find(Kind::Emitters, n)).transpose()?;
            let pa = pa.as_deref().map(|n| self.find(Kind::Particles, n)).transpose()?;
            self.remap_interior(&spans, ev, em, pa)?;
            self.set_event_rules(ev, em, pa)?;
        }
        Ok(eff)
    }

    /// Adds `name` to the texture name table of the root (`0x78` buckets, `0x80` bucket count, `0x88` entries): a
    /// rule that names a texture the table does not know is not drawn.
    pub fn register_texture(&mut self, name: &str) -> Result<bool> {
        let h = joaat(name);
        let (Some(bk), nb, n) = (self.ptr_at(0x78), self.u64(0x80), self.u64(0x88)) else {
            return err("the root has no texture name table");
        };
        if nb == 0 {
            return err("empty texture name table");
        }
        let slot = bk + 8 * (h as u64 % nb) as usize;
        let mut p = self.u64(slot);
        while p != 0 {
            let Some(o) = self.target(p) else { break };
            if self.u32(o) == h {
                return Ok(false);
            }
            p = self.u64(o + 0x10);
        }
        let pos = align(self.v.len(), 16);
        self.v.resize(pos, 0);
        let mut ent = [0u8; 0x20];
        ent[..4].copy_from_slice(&h.to_le_bytes());
        ent[0x10..0x18].copy_from_slice(&self.u64(slot).to_le_bytes());
        self.v.extend(ent);
        self.put_ptr(slot, pos);
        self.put(0x88, &(n + 1).to_le_bytes());
        self.refresh();
        Ok(true)
    }

    // ---- behaviours -------------------------------------------------------------------------------------

    fn set_behaviour_list(&mut self, rule: usize, list: u64, blocks: &[usize]) {
        let pos = align(self.v.len(), 16);
        self.v.resize(pos, 0);
        for &b in blocks {
            self.v.extend((BASE + b as u64).to_le_bytes());
        }
        self.v.resize(align(self.v.len() + 16, 16), 0);
        self.put_ptr(rule + list as usize, pos);
        self.put_u16s(rule + list as usize + 8, blocks.len() as u16, blocks.len() as u16);
        self.refresh();
    }

    /// Removes the behaviours of class `class` (e.g. `ptxu_Rotation`) from all lists of a particle rule.
    pub fn remove_behaviour(&mut self, rule: usize, class: &str) -> Result<usize> {
        let h = joaat(class);
        let mut done = 0;
        for list in ypt_model::BEHAVIOUR_LISTS {
            let Some(arr) = self.ptr_at(rule + list as usize) else { continue };
            let n = self.u16(rule + list as usize + 8) as usize;
            let all: Vec<usize> = (0..n).filter_map(|i| self.ptr_at(arr + 8 * i)).collect();
            let keep: Vec<usize> = all.iter().copied().filter(|&b| self.u32(b + 0x18) != h).collect();
            if keep.len() != all.len() {
                done += all.len() - keep.len();
                self.set_behaviour_list(rule, list, &keep);
            }
        }
        if done == 0 {
            return err(format!("behaviour {class} not present"));
        }
        Ok(done)
    }

    // ---- shader -----------------------------------------------------------------------------------------

    /// Sets a shader variable of a particle rule (vector kinds 2..=5) by name.
    pub fn set_shader_var(&mut self, rule: usize, name: &str, value: &[f32]) -> Result<()> {
        let h = joaat(name);
        let Some(arr) = self.ptr_at(rule + 0x220) else { return err("the rule has no shader variables") };
        for i in 0..self.u16(rule + 0x228) as usize {
            let Some(var) = self.ptr_at(arr + 8 * i) else { continue };
            if self.u32(var + 0x10) == h {
                let kind = self.u32(var + 0x14);
                if !(2..=5).contains(&kind) || value.len() > 4 {
                    return err(format!("shader variable '{name}' is not a vector of at most 4 values"));
                }
                for (k, f) in value.iter().enumerate() {
                    self.put(var + 0x20 + 4 * k, &f.to_le_bytes());
                }
                return Ok(());
            }
        }
        err(format!("shader variable '{name}' not found"))
    }

    /// Sets the shader technique of a particle rule (joaat of the name at `0x278`).
    pub fn set_technique(&mut self, rule: usize, technique: &str) {
        self.put(rule + 0x278, &joaat(technique).to_le_bytes());
    }
}

/// Position in the new data for a block that was at `a` in the old data: keeps `a % 16` in the copy (the copy starts
/// at `base` + position).
fn fix_mod(len: usize, a: usize, base: usize) -> usize {
    let want = a % 16;
    let have = (base + len) % 16;
    len + (want + 16 - have) % 16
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

    #[test]
    fn a_copy_keeps_the_alignment_of_the_original() {
        // original at 0x1008 (8 mod 16), copies start at 0x2000: position 8 keeps 8 mod 16
        assert_eq!(fix_mod(0, 0x1008, 0x2000), 8);
        assert_eq!(fix_mod(8, 0x1008, 0x2000), 8);
        assert_eq!(fix_mod(9, 0x1008, 0x2000), 24);
    }
}
