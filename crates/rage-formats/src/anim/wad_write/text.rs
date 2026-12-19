//! The text form: see the [module](super).

use std::fmt::Write;

use rage_resource::ResourceError;

use super::{Animation, Dictionary, Shape, Track, Values, bad, stride_for};

/// What tracks are called; others are `kind<number>`.
const KINDS: [(u8, &str); 12] = [
    (0, "translation"),
    (1, "rotation"),
    (5, "mover_translation"),
    (6, "mover_rotation"),
    (7, "camera_translation"),
    (8, "camera_rotation"),
    (136, "camera_fov"),
    (139, "light_colour"),
    (140, "light_range"),
    (141, "light_intensity"),
    (142, "light_cone"),
    (143, "light_direction"),
];

fn kind_name(kind: u8) -> String {
    KINDS.iter().find(|(k, _)| *k == kind).map_or_else(|| format!("kind{kind}"), |(_, n)| (*n).to_owned())
}

fn kind_of(name: &str) -> Option<u8> {
    let known = KINDS.iter().find(|(_, n)| *n == name).map(|(k, _)| *k);
    known.or_else(|| name.strip_prefix("kind")?.parse().ok())
}

/// What a text changed.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Changes {
    pub added: Vec<String>,
    pub changed: Vec<String>,
    pub removed: Vec<String>,
}

impl Changes {
    pub fn any(&self) -> bool {
        !(self.added.is_empty() && self.changed.is_empty() && self.removed.is_empty())
    }
}

impl Dictionary {
    /// The dictionary as text.
    pub fn to_text(&self) -> Result<String, ResourceError> {
        let mut out = String::from(HEADER);
        for a in &self.animations {
            animation_text(a, &mut out)?;
        }
        Ok(out)
    }

    /// Takes over what the text says: animations it has replace those with
    /// the same name or are added, `remove` takes one out, the others stay.
    pub fn apply_text(&mut self, text: &str) -> Result<Changes, ResourceError> {
        let mut changes = Changes::default();
        for item in parse(text)? {
            match item {
                Item::Remove(name) => {
                    let k = self.find(&name).ok_or_else(|| bad(format!("there is no animation {name:?} to remove")))?;
                    self.animations.remove(k);
                    changes.removed.push(name);
                }
                Item::Set(new) => self.set(&new, &mut changes).map_err(|e| match e {
                    ResourceError::Format(what) => bad(format!("{}: {what}", new.name)),
                    other => other,
                })?,
            }
        }
        if self.animations.is_empty() {
            return Err(bad("a dictionary needs an animation"));
        }
        Ok(changes)
    }

    fn find(&self, name: &str) -> Option<usize> {
        self.animations.iter().position(|a| a.name().eq_ignore_ascii_case(name))
    }

    fn set(&mut self, new: &New, changes: &mut Changes) -> Result<(), ResourceError> {
        let old = self.find(&new.name);
        let template =
            match old {
                Some(k) => &self.animations[k],
                None => self.animations.iter().find(|a| has_tracks(a, new)).ok_or_else(|| {
                    bad("a new animation needs the same tracks as one that is in the dictionary already")
                })?,
            };
        let mut a = template.clone();
        if old.is_none() {
            a.path = format!("pack:/{}.anim", new.name);
            a.hash = super::name_hash(&new.name);
        }
        let same_frames = a.frames == new.frames;
        if !same_frames {
            if !has_tracks(&a, new) {
                return Err(bad("with another number of frames, every track has to be given"));
            }
            (a.frames, a.stride) = (new.frames, stride_for(new.frames));
        }
        a.duration = new.duration;
        let before = template.block_frames();
        let ranges = a.block_frames();
        let mut given = vec![false; a.tracks.len()];
        for (kind, bone, lines) in &new.tracks {
            let mut tracks = a.tracks.iter_mut().zip(&mut given);
            let found = tracks.find(|(t, given)| !**given && (t.kind, t.bone) == (*kind, *bone));
            let (track, given) = found.ok_or_else(|| bad(format!("it has no track {} {bone}", kind_name(*kind))))?;
            *given = true;
            let values = values_of(lines, track.shape()?, new.frames)
                .map_err(|what| bad(format!("track {} {bone}: {what}", kind_name(*kind))))?;
            if !same_frames || track.values(&before)? != values {
                track.set(&values, &ranges)?;
            }
        }
        match old {
            Some(k) if self.animations[k] == a => {}
            Some(k) => {
                self.animations[k] = a;
                changes.changed.push(new.name.clone());
            }
            None => {
                self.animations.push(a);
                changes.added.push(new.name.clone());
            }
        }
        Ok(())
    }
}

/// Whether the text has every track of `a`, and no others.
fn has_tracks(a: &Animation, new: &New) -> bool {
    let mut own: Vec<(u8, u16)> = a.tracks.iter().map(|t| (t.kind, t.bone)).collect();
    let mut given: Vec<(u8, u16)> = new.tracks.iter().map(|(kind, bone, _)| (*kind, *bone)).collect();
    own.sort_unstable();
    given.sort_unstable();
    own == given
}

const HEADER: &str = "\
# Animations of a GTA IV dictionary (.wad). Put it back with `openrage text FILE --import`.
# A track is named by what it moves and its bone, with a line per frame (one line: the same for all).
# Rotations are quaternions x y z w. Event tracks have a line `frame value` wherever the value changes.
# Animations left out here stay as they are; a line `remove NAME` takes one out.
";

fn animation_text(a: &Animation, out: &mut String) -> Result<(), ResourceError> {
    let ranges = a.block_frames();
    // Writing to a string does not fail.
    let _ = write!(out, "\nanimation {}\n  frames {}\n  duration {}\n", a.name(), a.frames, a.duration);
    for track in &a.tracks {
        track_text(track, &track.values(&ranges)?, out)?;
    }
    Ok(())
}

fn track_text(track: &Track, values: &Values, out: &mut String) -> Result<(), ResourceError> {
    let _ = writeln!(out, "  track {} {}", kind_name(track.kind), track.bone);
    if track.shape()? == Shape::Events {
        let mut frame = 0;
        for run in values.chunk_by(|a, b| a == b) {
            let _ = writeln!(out, "    {frame} {:#x}", run[0][0]);
            frame += run.len();
        }
        return Ok(());
    }
    let constant = values.iter().all(|v| *v == values[0]);
    for v in if constant { &values[..1] } else { &values[..] } {
        out.push_str("   ");
        for bits in v {
            let value = f32::from_bits(*bits);
            // Not numbers: their bits, as they differ.
            let _ = if !value.is_finite() { write!(out, " {bits:#x}") } else { write!(out, " {value}") };
        }
        out.push('\n');
    }
    Ok(())
}

struct New<'a> {
    name: String,
    frames: usize,
    duration: f32,
    /// Kind, bone and lines of every track.
    tracks: Vec<(u8, u16, Vec<&'a str>)>,
}

enum Item<'a> {
    Remove(String),
    Set(New<'a>),
}

fn parse(text: &str) -> Result<Vec<Item<'_>>, ResourceError> {
    let mut out: Vec<Item> = Vec::new();
    for (i, line) in text.lines().enumerate() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        parse_line(line, &mut out).map_err(|what| bad(format!("line {}: {what}", i + 1)))?;
    }
    for item in &mut out {
        if let Item::Set(new) = item {
            if new.frames == 0 || new.frames > u16::MAX.into() {
                return Err(bad(format!("{}: `frames` is missing or no number of frames", new.name)));
            }
            if new.duration.is_nan() {
                // 30 frames per second, as all of the game's.
                new.duration = (new.frames - 1) as f32 / 30.0;
            }
        }
    }
    Ok(out)
}

fn parse_line<'a>(line: &'a str, out: &mut Vec<Item<'a>>) -> Result<(), String> {
    let (word, rest) = line.split_once(char::is_whitespace).map_or((line, ""), |(w, r)| (w, r.trim()));
    match word {
        "animation" | "remove" => {
            if rest.is_empty() || !rest.bytes().all(|b| b.is_ascii_graphic() || b == b' ') {
                return Err(format!("{rest:?} is no name for an animation"));
            }
            let set = || New { name: rest.to_owned(), frames: 0, duration: f32::NAN, tracks: Vec::new() };
            out.push(if word == "remove" { Item::Remove(rest.to_owned()) } else { Item::Set(set()) });
            return Ok(());
        }
        _ => {}
    }
    let Some(Item::Set(new)) = out.last_mut() else { return Err("expected `animation NAME`".into()) };
    let number = || format!("{rest:?} is no number");
    match word {
        "frames" => new.frames = rest.parse().map_err(|_| number())?,
        "duration" => {
            new.duration = rest.parse().ok().filter(|d: &f32| d.is_finite() && *d >= 0.0).ok_or_else(number)?;
        }
        "track" => {
            let (kind, bone) = rest.split_once(char::is_whitespace).ok_or("expected `track KIND BONE`")?;
            let kind = kind_of(kind).ok_or_else(|| format!("{kind:?} is no kind of track"))?;
            let bone = bone.trim().parse().map_err(|_| format!("{bone:?} is no bone number"))?;
            new.tracks.push((kind, bone, Vec::new()));
        }
        _ => new.tracks.last_mut().ok_or("values outside of a track")?.2.push(line),
    }
    Ok(())
}

/// The bits of a number: `0x…` as they are, else a float's.
fn bits_of(word: &str) -> Result<u32, String> {
    let bad = || format!("{word:?} is no number");
    match word.strip_prefix("0x") {
        Some(hex) => u32::from_str_radix(hex, 16).map_err(|_| bad()),
        None => word.parse::<f32>().ok().filter(|v| v.is_finite()).map(f32::to_bits).ok_or_else(bad),
    }
}

fn values_of(lines: &[&str], shape: Shape, frames: usize) -> Result<Values, String> {
    if shape == Shape::Events {
        return events_of(lines, frames);
    }
    if lines.len() != 1 && lines.len() != frames {
        return Err(format!("{} lines, but the animation has {frames} frames", lines.len()));
    }
    let values: Values = lines
        .iter()
        .map(|l| {
            let v: Vec<u32> = l.split_whitespace().map(bits_of).collect::<Result<_, _>>()?;
            if v.len() == shape.width() { Ok(v) } else { Err(format!("{l:?} has not {} numbers", shape.width())) }
        })
        .collect::<Result<_, String>>()?;
    Ok(if values.len() == 1 { vec![values[0].clone(); frames] } else { values })
}

fn events_of(lines: &[&str], frames: usize) -> Result<Values, String> {
    let mut out: Values = Vec::with_capacity(frames);
    let mut value = None;
    for line in lines {
        let read = |w: &str| match w.strip_prefix("0x") {
            Some(hex) => u32::from_str_radix(hex, 16).ok(),
            None => w.parse().ok(),
        };
        let words: Vec<&str> = line.split_whitespace().collect();
        let parsed = if let [frame, v] = words[..] { frame.parse::<usize>().ok().zip(read(v)) } else { None };
        let (frame, v) = parsed.ok_or_else(|| format!("{line:?} is no `frame value`"))?;
        let next = if value.is_none() { frame == 0 } else { frame > out.len().saturating_sub(1) };
        if !next || frame >= frames {
            return Err(format!("frame {frame} is out of order or behind the last one"));
        }
        out.resize(frame, vec![value.unwrap_or(0)]);
        value = Some(v);
        out.push(vec![v]);
    }
    let last = value.ok_or("no values")?;
    out.resize(frames, vec![last]);
    Ok(out)
}
