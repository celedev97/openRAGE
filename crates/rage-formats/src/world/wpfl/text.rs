//! Effect lists as text, and changed values put back into the file.
//!
//! ```text
//! emitter muz_smoke
//!   duration 0.5
//!   spawn_rate
//!     0 12 12 0 0
//!     1 3 3 0 0
//! ```
//!
//! A section per effect, emitter rule and particle rule; a curve has a line
//! per key: its time and four values. The file is changed in place: a value
//! is written where it is, a changed curve gets a new list of keys. The slope
//! stored with every key is the change of the values until the next key by
//! the time between them, zero for the last one (as in the game's files).

use std::collections::HashMap;
use std::fmt::Write;

use rage_resource::rsc5::{At, Rsc5Editor};

use super::*;

const KEY_SIZE: usize = 0x30;
/// What the game's files have in memory that is not used.
const UNUSED: u32 = 0xCDCD_CDCD;

const EMITTER_CURVES: [&str; 10] = [
    "spawn_rate",
    "spawn_per_metre",
    "playback_rate",
    "life",
    "speed",
    "size_scale",
    "property_6",
    "property_7",
    "property_8",
    "property_9",
];
const DOMAIN_CURVES: [&str; 4] = ["position", "rotation", "size", "inner_size"];

const PROPERTIES: [(u32, &str); 11] = [
    (prop::COLOUR_MIN, "colour_min"),
    (prop::COLOUR_MAX, "colour_max"),
    (prop::SIZE, "size"),
    (prop::ROTATION, "rotation"),
    (prop::SPIN, "spin"),
    (prop::ACCELERATION_MIN, "acceleration_min"),
    (prop::ACCELERATION_MAX, "acceleration_max"),
    (prop::DAMPING_MIN, "damping_min"),
    (prop::DAMPING_MAX, "damping_max"),
    (prop::FRAME_RATE, "frame_rate"),
    (prop::ALPHA, "alpha"),
];

/// What is stored at an address.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Field {
    Floats(u64, usize),
    Numbers(u64, usize),
    /// 32 bits, as hexadecimal digits.
    Colours(u64, usize),
    /// The lowest bit of a byte.
    Flag(u64),
    /// A keyframe property.
    Curve(u64),
}

/// An effect, emitter rule or particle rule with its fields.
struct Section {
    /// `effect`, `emitter` or `particle`.
    kind: &'static str,
    name: String,
    /// Names of fields; those of an effect's events start with their number.
    fields: Vec<(String, Field)>,
}

fn domain_fields(res: &Resource, at: u64, name: &str, out: &mut Vec<(String, Field)>) -> Result<(), ResourceError> {
    if ptr(res, at)? != 0 {
        let curves = DOMAIN_CURVES.iter().enumerate();
        let start = ptr(res, at)? + 0x10;
        out.extend(curves.map(|(k, c)| (format!("{name}_{c}"), Field::Curve(start + k as u64 * 0x28))));
    }
    Ok(())
}

fn emitter_section(res: &Resource, at: u64) -> Result<Section, ResourceError> {
    let mut fields =
        vec![("duration".to_owned(), Field::Floats(at + 0x08, 1)), ("one_shot".to_owned(), Field::Flag(at + 0x1EC))];
    let curves = EMITTER_CURVES.iter().enumerate();
    fields.extend(curves.map(|(k, c)| ((*c).to_owned(), Field::Curve(at + 0x24 + k as u64 * 0x28))));
    domain_fields(res, at + 0x14, "start", &mut fields)?;
    domain_fields(res, at + 0x1C, "target", &mut fields)?;
    Ok(Section { kind: "emitter", name: string_at(res, at + 0x1E0)?, fields })
}

/// The section of a sprite; models have none of the fields.
fn particle_section(res: &Resource, at: u64) -> Result<Section, ResourceError> {
    let name = string_at(res, at + 0x124)?;
    let mut fields = Vec::new();
    if kind_name(res, at)? == "ptxsprite" {
        fields.push(("blend_mode".to_owned(), Field::Numbers(at + 0x104, 1)));
        fields.push(("frames".to_owned(), Field::Numbers(at + 0x174, 4)));
        for k in 0..24 {
            let p = at + 0x198 + k * 0x34;
            let id = res.u32(p + 0x28)?;
            let known = PROPERTIES.iter().find(|(i, _)| *i == id);
            let name = known.map_or_else(|| format!("property_{id}"), |(_, n)| (*n).to_owned());
            fields.push((name, Field::Curve(p)));
        }
    }
    Ok(Section { kind: "particle", name, fields })
}

/// The section of an effect with its emitter events; others are not shown.
fn effect_section(res: &Resource, at: u64, rules: &HashMap<u64, String>) -> Result<Section, ResourceError> {
    let mut fields = Vec::new();
    let (list, count) = (ptr(res, at + 0x130)?, u64::from(res.u16(at + 0x134)?));
    for i in 0..count {
        let event = ptr(res, list + i * 4)?;
        let rule = |offset: u64| ptr(res, event + offset).ok().and_then(|p| rules.get(&p));
        let (Some(_), Some(_)) = (rule(0x48), rule(0x4C)) else { continue };
        fields.push((format!("event_{i}_start"), Field::Floats(event + 0x08, 1)));
        fields.push((format!("event_{i}_playback_rate"), Field::Floats(event + 0x20, 2)));
        fields.push((format!("event_{i}_zoom"), Field::Floats(event + 0x28, 2)));
        fields.push((format!("event_{i}_scale"), Field::Floats(event + 0x30, 2)));
        fields.push((format!("event_{i}_colour"), Field::Colours(event + 0x38, 2)));
    }
    Ok(Section { kind: "effect", name: string_at(res, at + 0xF8)?, fields })
}

fn sections(res: &Resource) -> Result<Vec<Section>, ResourceError> {
    let list = parse(res)?;
    if let Some(e) = list.errors.first() {
        return Err(bad(format!("the effect list cannot be changed: {e}")));
    }
    let mut rules = HashMap::new();
    let mut out = Vec::new();
    let (particles, emitters) = (dictionary(res, ptr(res, ROOT + 0x0C)?)?, dictionary(res, ptr(res, ROOT + 0x14)?)?);
    for (at, section) in emitters
        .iter()
        .map(|&at| (at, emitter_section(res, at)))
        .chain(particles.iter().map(|&at| (at, particle_section(res, at))))
    {
        let section = section?;
        rules.insert(at, section.name.clone());
        out.push(section);
    }
    let effects = dictionary(res, ptr(res, ROOT + 0x18)?)?;
    let effects = effects.into_iter().map(|at| effect_section(res, at, &rules)).collect::<Result<Vec<_>, _>>()?;
    Ok(effects.into_iter().chain(out).collect())
}

const HEADER: &str = "\
# A GTA IV effect list (.wpfl). Put it back with `openrage text FILE --import`.
# A curve has a line per key: time (0 to 1) and four values. What is left out here stays as it is.
";

/// The effect list as text, and its number of sections.
pub fn to_text(res: &Resource) -> Result<(String, usize), ResourceError> {
    let list = parse(res)?;
    let sections = sections(res)?;
    let mut out = String::from(HEADER);
    // Writing to a string does not fail.
    for s in &sections {
        let _ = writeln!(out, "\n{} {}", s.kind, s.name);
        let effect = (s.kind == "effect").then(|| list.effect(&s.name)).flatten();
        for e in effect.iter().flat_map(|e| &e.events) {
            let _ = writeln!(
                out,
                "  # emitter {}, particle {}",
                list.emitters[e.emitter].name, list.particles[e.particle].name
            );
        }
        for (name, field) in &s.fields {
            let values = field.read(res)?;
            match field {
                Field::Curve(_) => {
                    let _ = writeln!(out, "  {name}");
                    values.iter().for_each(|key| {
                        let _ = writeln!(out, "    {}", show(*field, key));
                    });
                }
                _ => {
                    let _ = writeln!(out, "  {name} {}", show(*field, &values[0]));
                }
            }
        }
    }
    Ok((out, sections.len()))
}

fn show(field: Field, values: &[u32]) -> String {
    let one = |v: &u32| match field {
        Field::Numbers(..) | Field::Flag(_) => v.to_string(),
        Field::Colours(..) => format!("{v:08x}"),
        Field::Floats(..) | Field::Curve(_) => match f32::from_bits(*v) {
            f if f.is_finite() => f.to_string(),
            _ => format!("{v:#x}"),
        },
    };
    values.iter().map(one).collect::<Vec<_>>().join(" ")
}

impl Field {
    /// Its values' bits; a curve's keys with a time and four values each.
    fn read(self, res: &Resource) -> Result<Vec<Vec<u32>>, ResourceError> {
        let words = |at: u64, n: usize| (0..n as u64).map(|k| res.u32(at + k * 4)).collect::<Result<Vec<_>, _>>();
        Ok(match self {
            Self::Floats(at, n) | Self::Numbers(at, n) | Self::Colours(at, n) => vec![words(at, n)?],
            Self::Flag(at) => vec![vec![u32::from(res.u8(at)? & 1)]],
            Self::Curve(at) => {
                let curve = keyframes(res, at)?;
                curve.0.iter().map(|k| std::iter::once(k.time).chain(k.value).map(f32::to_bits).collect()).collect()
            }
        })
    }

    /// Numbers on each of its lines.
    fn width(self) -> usize {
        match self {
            Self::Floats(_, n) | Self::Numbers(_, n) | Self::Colours(_, n) => n,
            Self::Flag(_) => 1,
            Self::Curve(_) => 5,
        }
    }

    fn parse_line(self, line: &str) -> Result<Vec<u32>, String> {
        let one = |word: &str| {
            let value = match self {
                Self::Numbers(..) => word.parse().ok(),
                Self::Flag(_) => word.parse().ok().filter(|v| *v <= 1),
                Self::Colours(..) => u32::from_str_radix(word, 16).ok().filter(|_| word.len() == 8),
                Self::Floats(..) | Self::Curve(_) => match word.strip_prefix("0x") {
                    Some(hex) => u32::from_str_radix(hex, 16).ok(),
                    None => word.parse::<f32>().ok().filter(|f| f.is_finite()).map(f32::to_bits),
                },
            };
            value.ok_or_else(|| format!("{word:?} does not fit here"))
        };
        let values = line.split_whitespace().map(one).collect::<Result<Vec<_>, _>>()?;
        if values.len() != self.width() {
            return Err(format!("{} numbers instead of {}", values.len(), self.width()));
        }
        Ok(values)
    }
}

/// The keys as stored.
fn key_list(keys: &[Vec<u32>]) -> Vec<u8> {
    let mut out = Vec::with_capacity(keys.len() * KEY_SIZE);
    for (i, key) in keys.iter().enumerate() {
        let slope = |k: usize| -> f32 {
            let Some(next) = keys.get(i + 1) else { return 0.0 };
            let [time, after, a, b] = [key[0], next[0], key[k], next[k]].map(f32::from_bits);
            if after > time { (b - a) / (after - time) } else { 0.0 }
        };
        let words = [key[0], UNUSED, UNUSED, UNUSED].into_iter().chain(key[1..].iter().copied());
        out.extend(words.chain((1..5).map(|k| slope(k).to_bits())).flat_map(u32::to_le_bytes));
    }
    out
}

/// Puts what the text says into the file with this content and RSC5 flags;
/// `None` if that changes nothing.
pub fn from_text(res: &Resource, flags: u32, text: &str) -> Result<Option<Vec<u8>>, ResourceError> {
    let changes = changes(res, text)?;
    if changes.is_empty() { Ok(None) } else { write(res, flags, &changes).map(Some) }
}

type Change = (Field, Vec<Vec<u32>>);

fn changes(res: &Resource, text: &str) -> Result<Vec<Change>, ResourceError> {
    let sections = sections(res)?;
    let mut section: Option<&Section> = None;
    let mut given: Vec<(usize, Change)> = Vec::new();
    for (i, line) in text.lines().enumerate() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let wrong = |what: String| bad(format!("line {}: {what}", i + 1));
        let (word, rest) = line.split_once(char::is_whitespace).map_or((line, ""), |(w, r)| (w, r.trim()));
        if ["effect", "emitter", "particle"].contains(&word) {
            let mut found = sections.iter().filter(|s| s.kind == word && s.name.eq_ignore_ascii_case(rest));
            section = match (found.next(), found.next()) {
                (Some(s), None) => Some(s),
                (None, _) => return Err(wrong(format!("there is no {word} {rest:?} in this list"))),
                _ => return Err(wrong(format!("several {word}s are called {rest:?}"))),
            };
            continue;
        }
        let s = section.ok_or_else(|| wrong("expected `effect`, `emitter` or `particle` with a name".into()))?;
        if let Some((_, field)) = s.fields.iter().find(|(n, _)| n == word) {
            if given.iter().any(|(_, (f, _))| f == field) {
                return Err(wrong(format!("{word} is there twice")));
            }
            let values = match field {
                Field::Curve(_) if rest.is_empty() => Vec::new(),
                Field::Curve(_) => return Err(wrong(format!("the keys of {word} go on lines of their own"))),
                _ => vec![field.parse_line(rest).map_err(wrong)?],
            };
            given.push((i + 1, (*field, values)));
        } else if let (Some((_, (field @ Field::Curve(_), keys))), false) =
            (given.last_mut(), line.starts_with(|c: char| c.is_ascii_alphabetic()))
        {
            keys.push(field.parse_line(line).map_err(wrong)?);
        } else {
            return Err(wrong(format!("{} {} has no {word}", s.kind, s.name)));
        }
    }
    let mut out = Vec::new();
    for (line, (field, values)) in given {
        if field.read(res)? != values {
            check_curve(field, &values).map_err(|what| bad(format!("line {line}: {what}")))?;
            out.push((field, values));
        }
    }
    Ok(out)
}

fn check_curve(field: Field, keys: &[Vec<u32>]) -> Result<(), String> {
    let Field::Curve(_) = field else { return Ok(()) };
    if keys.is_empty() || keys.len() as u64 > MAX_KEYS {
        return Err(format!("a curve of {} keys", keys.len()));
    }
    let times = keys.iter().map(|k| f32::from_bits(k[0]));
    if !times.is_sorted() { Err("the times of a curve have to rise".into()) } else { Ok(()) }
}

fn write(res: &Resource, flags: u32, changes: &[Change]) -> Result<Vec<u8>, ResourceError> {
    let mut e = Rsc5Editor::new(res, flags)?;
    let system = |at: u64| (at - ROOT) as usize;
    for (field, values) in changes {
        match *field {
            Field::Floats(at, _) | Field::Numbers(at, _) | Field::Colours(at, _) => {
                for (k, v) in values[0].iter().enumerate() {
                    let at = system(at) + k * 4;
                    e.resource.system[at..at + 4].copy_from_slice(&v.to_le_bytes());
                }
            }
            Field::Flag(at) => {
                let byte = &mut e.resource.system[system(at)];
                *byte = *byte & !1 | values[0][0] as u8;
            }
            Field::Curve(at) => {
                let keys = e.add_system(key_list(values));
                e.point(At::Kept(at + 0x18), keys);
                let count = (values.len() as u32 * 0x1_0001).to_le_bytes();
                e.resource.system[system(at) + 0x1C..][..4].copy_from_slice(&count);
            }
        }
    }
    e.build()
}

/// What [`check`] compared.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Checked {
    pub sections: usize,
    pub values: usize,
    pub curves: usize,
    /// Curves whose stored slopes are not the ones this module computes.
    pub other_slopes: usize,
}

/// The text must change nothing, and the list with every value and curve
/// written anew must read back the same.
pub fn check(res: &Resource, flags: u32) -> Result<Checked, ResourceError> {
    let (text, count) = to_text(res)?;
    if !changes(res, &text)?.is_empty() {
        return Err(bad("the text of the effect list changes it"));
    }
    let mut all: Vec<Change> = Vec::new();
    let mut checked = Checked { sections: count, ..Default::default() };
    for (_, field) in sections(res)?.iter().flat_map(|s| &s.fields) {
        let values = field.read(res)?;
        checked.values += values.iter().map(Vec::len).sum::<usize>();
        if let Field::Curve(at) = field {
            checked.curves += 1;
            checked.other_slopes += usize::from(!same_slopes(res, ptr(res, at + 0x18)?, &key_list(&values))?);
        }
        if !values.is_empty() {
            all.push((*field, values));
        }
    }
    let back = Resource::from_rsc5(&write(res, flags, &all)?)?;
    if to_text(&back)?.0 != text || back.graphics != res.graphics {
        return Err(bad("the effect list differs after writing"));
    }
    Ok(checked)
}

/// Whether the keys at `list` have the slopes of `keys`, but for rounding.
fn same_slopes(res: &Resource, list: u64, keys: &[u8]) -> Result<bool, ResourceError> {
    for (i, key) in keys.as_chunks::<KEY_SIZE>().0.iter().enumerate() {
        for k in (0x20..0x30).step_by(4) {
            let new = f32::from_le_bytes([key[k], key[k + 1], key[k + 2], key[k + 3]]);
            let old = f32_at(res, list + (i * KEY_SIZE + k) as u64)?;
            if (new - old).abs() > 1e-3 * old.abs().max(1.0) {
                return Ok(false);
            }
        }
    }
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::super::tests::sample;
    use super::*;
    use rage_resource::rsc5::{Pages, flags};

    /// The sample with a page size its content fills.
    fn list() -> (Resource, u32) {
        let res = sample();
        let pages = Pages { count: 64, shift: 0 };
        assert_eq!(res.system.len(), pages.size());
        (res, flags(pages, Pages::default(), 0))
    }

    #[test]
    fn the_text_changes_nothing_by_itself() {
        let (res, flags) = list();
        let (text, sections) = to_text(&res).unwrap();
        assert_eq!(sections, 3);
        assert!(
            text.contains("\nemitter smoke_puff\n  duration 0.01\n  one_shot 1\n  spawn_rate\n    0 5 5 0 0\n"),
            "{text}"
        );
        assert!(text.contains("effect muz_test\n  # emitter smoke_puff, particle smoke_puff\n  event_0_start 0\n"));
        assert!(text.contains("  frames 3 48 7 7\n  colour_min\n"));
        assert_eq!(from_text(&res, flags, &text).unwrap(), None);
        let checked = check(&res, flags).unwrap();
        assert_eq!((checked.curves, checked.other_slopes), (10 + 4 + 24, 1), "the sample has no slopes");
    }

    #[test]
    fn changed_values_and_curves_are_written() {
        let (res, flags) = list();
        let text = "particle SMOKE_PUFF\nblend_mode 0\nsize\n0 1 2 3 4\n0.5 2 2 3 4\n1 2 2 2 2\n\
                    emitter smoke_puff\nduration 2.5\none_shot 0\neffect muz_test\nevent_0_zoom 3 4\nevent_0_colour ff00ff80 ffffffff\n";
        let file = from_text(&res, flags, text).unwrap().unwrap();
        let back = Resource::from_rsc5(&file).unwrap();
        let new = parse(&back).unwrap();
        let (e, p) = (&new.emitters[0], &new.particles[0]);
        assert_eq!((e.duration, e.one_shot, p.additive), (2.5, false, false));
        assert_eq!(new.effects[0].events[0].zoom, [3.0, 4.0]);
        assert_eq!(p.property(prop::SIZE).at(0.25), [1.5, 2.0, 3.0, 4.0]);
        let keys = ptr(&back, ROOT + 0x1198 + 4 * 0x34 + 0x18).unwrap();
        assert_eq!([0x20, 0x50, 0x58, 0x80].map(|k| f32_at(&back, keys + k).unwrap()), [2.0, 0.0, -2.0, 0.0]);
        let was = parse(&res).unwrap();
        assert_eq!((&e.life, &p.texture), (&was.emitters[0].life, &was.particles[0].texture));
    }

    #[test]
    fn texts_that_do_not_fit_are_refused() {
        let (res, flags) = list();
        let refused = |text: &str| from_text(&res, flags, text).unwrap_err().to_string();
        assert!(refused("duration 1").contains("line 1"));
        assert!(refused("emitter what").contains("\"what\""));
        assert!(refused("emitter smoke_puff\nsize 1").contains("no size"));
        assert!(refused("emitter smoke_puff\nduration x").contains("\"x\""));
        assert!(refused("emitter smoke_puff\nduration 1 2").contains("2 numbers"));
        assert!(refused("emitter smoke_puff\nduration 1\nduration 2").contains("twice"));
        assert!(refused("emitter smoke_puff\nlife 0 1 1 1 1").contains("lines of their own"));
        assert!(refused("emitter smoke_puff\nlife\n").contains("0 keys"));
        assert!(refused("emitter smoke_puff\nlife\n1 1 1 1 1\n0 1 1 1 1").contains("rise"));
        assert!(refused("emitter smoke_puff\none_shot 2").contains("\"2\""));
    }
}
