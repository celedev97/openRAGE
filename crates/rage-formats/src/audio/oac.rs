//! OpenIV's audio containers in openFormats (`.oac`): a text file that
//! describes the sounds of an `.awc`, next to a folder with one `.wav` per
//! sound (and, for speech, a `.yclip` with its facial animation).
//!
//! ```text
//! Version 1 11
//! {
//!     IsStream False
//!     DescriptorsInOrder False
//!     Entries
//!     {
//!         WaveTrack 0x005164F6
//!         {
//!             Compression PCM
//!             Headroom 69
//!             LoopPoint -1
//!             LoopBegin 0
//!             LoopEnd 0
//!             PlayBegin 0
//!             PlayEnd 0
//!             Wave boar_near\0x005164F6.wav
//!             AnimClip null
//!             Events null
//!         }
//!     }
//! }
//! ```
//!
//! A track is named by its id (`0x…`) or by its name, whose hash is the id.
//! Paths are relative to the `.oac`, with backslashes; `null` means none.
//!
//! `DescriptorsInOrder` is inferred from two of OpenIV's exports: it is `True`
//! where the container keeps its sounds' data in the order of the sounds.

use std::fmt::Write as _;

use rage_core::hash::joaat;

use crate::awc::{Awc, CHUNK_ANIMATION, CHUNK_DATA, Codec, Playback};
use crate::openformats::ExportedFile;

#[derive(Debug, thiserror::Error, PartialEq, Eq)]
#[non_exhaustive]
pub enum OacError {
    #[error("not an openFormats audio container (no \"Version\" line)")]
    NotOac,
    #[error("line {line}: {message}")]
    Syntax { line: usize, message: String },
    #[error("streamed audio (IsStream True) cannot be imported yet")]
    Stream,
    #[error("streamed audio (music, radio, cutscenes) has no openFormats export yet; export it to WAV")]
    StreamExport,
    #[error("only GTA V audio containers have an openFormats counterpart")]
    NotGtaV,
    #[error("the container has no sounds")]
    Empty,
    #[error("{0} has no openFormats counterpart (only PCM and ADPCM)")]
    Codec(String),
    #[error("sound 0x{id:08X}: {message}")]
    Sound { id: u32, message: String },
}

/// One sound of an `.oac`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WaveTrack {
    /// As written after `WaveTrack`: `0x…` or a name.
    pub name: String,
    /// The stream id (29 bits).
    pub id: u32,
    pub codec: Codec,
    pub playback: Playback,
    /// The `.wav`, relative to the `.oac` (forward slashes).
    pub wave: Option<String>,
    /// The `.yclip` with the facial animation, relative to the `.oac`.
    pub anim_clip: Option<String>,
    /// Fields with a value other than `null` that are not read (`Events`, …), with their line.
    pub ignored: Vec<(String, usize)>,
    /// The line of `WaveTrack`.
    pub line: usize,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Oac {
    pub version: String,
    /// The sounds are stored in the order given (else by id).
    pub in_order: bool,
    pub tracks: Vec<WaveTrack>,
}

/// A line of the file: its key, the rest, and whether a block follows.
#[derive(Debug)]
struct Node {
    key: String,
    value: String,
    line: usize,
    children: Vec<Node>,
}

fn syntax(line: usize, message: impl Into<String>) -> OacError {
    OacError::Syntax { line, message: message.into() }
}

/// The lines as a tree: a `{` line opens the block of the line before it.
fn parse_tree(text: &str) -> Result<Vec<Node>, OacError> {
    let mut stack: Vec<Vec<Node>> = vec![Vec::new()];
    let mut last_line = 0;
    for (i, raw) in text.lines().enumerate() {
        let line = i + 1;
        last_line = line;
        let t = raw.trim();
        match t {
            "" => {}
            "{" => {
                if stack.last().is_none_or(Vec::is_empty) {
                    return Err(syntax(line, "a block without a name"));
                }
                stack.push(Vec::new());
            }
            "}" => {
                let children = stack.pop().filter(|_| !stack.is_empty()).ok_or_else(|| syntax(line, "too many }"))?;
                let parent = stack.last_mut().and_then(|s| s.last_mut()).ok_or_else(|| syntax(line, "too many }"))?;
                parent.children = children;
            }
            _ => {
                let (key, value) = t.split_once(char::is_whitespace).unwrap_or((t, ""));
                let node = Node { key: key.to_owned(), value: value.trim().to_owned(), line, children: Vec::new() };
                stack.last_mut().expect("never empty").push(node);
            }
        }
        if stack.len() > 16 {
            return Err(syntax(line, "blocks nested too deep"));
        }
    }
    if stack.len() != 1 {
        return Err(syntax(last_line, "a block is not closed"));
    }
    Ok(stack.pop().expect("one level"))
}

fn child<'a>(node: &'a Node, key: &str) -> Option<&'a Node> {
    node.children.iter().find(|c| c.key.eq_ignore_ascii_case(key))
}

fn number<T: std::str::FromStr>(node: &Node, key: &str, default: T) -> Result<T, OacError> {
    match child(node, key) {
        None => Ok(default),
        Some(c) => c.value.parse().map_err(|_| syntax(c.line, format!("{key}: \"{}\" is not a number", c.value))),
    }
}

fn flag(node: &Node, key: &str) -> Result<bool, OacError> {
    match child(node, key) {
        None => Ok(false),
        Some(c) if c.value.eq_ignore_ascii_case("true") => Ok(true),
        Some(c) if c.value.eq_ignore_ascii_case("false") => Ok(false),
        Some(c) => Err(syntax(c.line, format!("{key}: \"{}\" is neither True nor False", c.value))),
    }
}

/// A path field: `None` for `null` or no field; backslashes become slashes.
fn path(node: &Node, key: &str) -> Option<String> {
    child(node, key)
        .map(|c| c.value.as_str())
        .filter(|v| !v.is_empty() && !v.eq_ignore_ascii_case("null"))
        .map(|v| v.replace('\\', "/"))
}

/// The id a track name stands for: `0x…` as written, any other name hashed.
pub fn track_id(name: &str) -> Option<u32> {
    let id = match name.strip_prefix("0x").or_else(|| name.strip_prefix("0X")) {
        Some(hex) => u32::from_str_radix(hex, 16).ok()?,
        None => joaat(name),
    };
    Some(id & 0x1FFF_FFFF)
}

fn codec(node: &Node) -> Result<Codec, OacError> {
    let Some(c) = child(node, "Compression") else { return Ok(Codec::Pcm16) };
    match c.value.to_ascii_uppercase().as_str() {
        "PCM" => Ok(Codec::Pcm16),
        "ADPCM" => Ok(Codec::Adpcm),
        other => Err(syntax(c.line, format!("compression {other} cannot be written (only PCM and ADPCM)"))),
    }
}

/// Fields this reader knows; any other with a value is reported as ignored.
const KNOWN: [&str; 10] = [
    "Compression",
    "Headroom",
    "LoopPoint",
    "LoopBegin",
    "LoopEnd",
    "PlayBegin",
    "PlayEnd",
    "Wave",
    "AnimClip",
    "SampleRate",
];

fn wave_track(node: &Node) -> Result<WaveTrack, OacError> {
    let id = track_id(&node.value).ok_or_else(|| syntax(node.line, format!("\"{}\" is not a track id", node.value)))?;
    let playback = Playback {
        headroom: number(node, "Headroom", 0)?,
        loop_point: number(node, "LoopPoint", -1)?,
        loop_begin: number(node, "LoopBegin", 0)?,
        loop_end: number(node, "LoopEnd", 0)?,
        play_begin: number(node, "PlayBegin", 0)?,
        play_end: number(node, "PlayEnd", 0)?,
    };
    let ignored = node
        .children
        .iter()
        .filter(|c| !KNOWN.iter().any(|k| k.eq_ignore_ascii_case(&c.key)))
        .filter(|c| !c.value.eq_ignore_ascii_case("null") || !c.children.is_empty())
        .map(|c| (c.key.clone(), c.line))
        .collect();
    Ok(WaveTrack {
        name: node.value.clone(),
        id,
        codec: codec(node)?,
        playback,
        wave: path(node, "Wave"),
        anim_clip: path(node, "AnimClip"),
        ignored,
        line: node.line,
    })
}

/// Reads an `.oac`.
pub fn read_oac(text: &str) -> Result<Oac, OacError> {
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    let tree = parse_tree(text)?;
    let root = tree.iter().find(|n| n.key.eq_ignore_ascii_case("Version")).ok_or(OacError::NotOac)?;
    if flag(root, "IsStream")? {
        return Err(OacError::Stream);
    }
    let entries = child(root, "Entries").ok_or_else(|| syntax(root.line, "no Entries"))?;
    let tracks = tracks_of(entries)?;
    Ok(Oac { version: root.value.clone(), in_order: flag(root, "DescriptorsInOrder")?, tracks })
}

/// The tracks of the `Entries` block; ids must differ.
fn tracks_of(entries: &Node) -> Result<Vec<WaveTrack>, OacError> {
    let mut tracks = Vec::new();
    for node in &entries.children {
        if !node.key.eq_ignore_ascii_case("WaveTrack") {
            return Err(syntax(node.line, format!("{} cannot be imported yet (only WaveTrack)", node.key)));
        }
        let track = wave_track(node)?;
        if let Some(first) = tracks.iter().find(|t: &&WaveTrack| t.id == track.id) {
            return Err(syntax(
                track.line,
                format!("{} has the same id as {} (line {})", track.name, first.name, first.line),
            ));
        }
        tracks.push(track);
    }
    Ok(tracks)
}

/// The version OpenIV writes.
const VERSION: &str = "1 11";

/// Fields OpenIV writes after `AnimClip`; what it puts there is unknown, so they are `null`.
const UNREAD: [&str; 4] = ["Events", "UNKNOWN_23097A2B", "UNKNOWN_E787895A", "UNKNOWN_252C20D9"];

fn compression(codec: Codec) -> Result<&'static str, OacError> {
    match codec {
        Codec::Pcm16 => Ok("PCM"),
        Codec::Adpcm => Ok("ADPCM"),
        other => Err(OacError::Codec(other.name())),
    }
}

fn write_track(out: &mut String, t: &WaveTrack) -> Result<(), OacError> {
    let path = |p: &Option<String>| p.as_deref().map_or_else(|| "null".to_owned(), |p| p.replace('/', "\\"));
    let p = &t.playback;
    let mut fields = vec![
        ("Compression", compression(t.codec)?.to_owned()),
        ("Headroom", p.headroom.to_string()),
        ("LoopPoint", p.loop_point.to_string()),
        ("LoopBegin", p.loop_begin.to_string()),
        ("LoopEnd", p.loop_end.to_string()),
        ("PlayBegin", p.play_begin.to_string()),
        ("PlayEnd", p.play_end.to_string()),
        ("Wave", path(&t.wave)),
        ("AnimClip", path(&t.anim_clip)),
    ];
    fields.extend(UNREAD.map(|key| (key, "null".to_owned())));
    let _ = write!(out, "\t\tWaveTrack {}\r\n\t\t{{\r\n", t.name);
    for (key, value) in fields {
        let _ = write!(out, "\t\t\t{key} {value}\r\n");
    }
    out.push_str("\t\t}\r\n");
    Ok(())
}

/// Writes an `.oac` as OpenIV does: tabs, CRLF line ends, backslashes in paths.
pub fn write_oac(oac: &Oac) -> Result<String, OacError> {
    let in_order = if oac.in_order { "True" } else { "False" };
    let mut out = format!(
        "Version {}\r\n{{\r\n\tIsStream False\r\n\tDescriptorsInOrder {in_order}\r\n\tEntries\r\n\t{{\r\n",
        oac.version
    );
    for t in &oac.tracks {
        write_track(&mut out, t)?;
    }
    out.push_str("\t}\r\n}\r\n");
    Ok(out)
}

/// Whether the sounds' data is stored in the order of the sounds.
fn stored_in_order(awc: &Awc) -> bool {
    (0..awc.streams.len()).filter_map(|i| awc.chunk(i, CHUNK_DATA)).map(|c| c.offset).is_sorted()
}

/// The sound at `index` as a track, with its WAV and its clip (if it has one) in the folder `stem`.
fn export_sound(awc: &Awc, index: usize, stem: &str, files: &mut Vec<ExportedFile>) -> Result<WaveTrack, OacError> {
    let sound = &awc.sounds[index];
    compression(sound.codec)?;
    let stream = awc.streams.iter().position(|(id, _)| *id == sound.id).ok_or(OacError::NotGtaV)?;
    let playback = awc.playback(stream).ok_or(OacError::NotGtaV)?;
    let name = format!("0x{:08X}", sound.id);
    let pcm = awc.decode_sound(index).map_err(|e| OacError::Sound { id: sound.id, message: e.to_string() })?;
    let wave = format!("{stem}/{name}.wav");
    files.push(ExportedFile { path: wave.clone(), data: pcm.to_wav() });
    let anim_clip = awc.chunk(stream, CHUNK_ANIMATION).map(|c| {
        let path = format!("{stem}/{name}.yclip");
        files.push(ExportedFile { path: path.clone(), data: awc.data[c.offset..c.offset + c.size].to_vec() });
        path
    });
    Ok(WaveTrack {
        name,
        id: sound.id,
        codec: sound.codec,
        playback,
        wave: Some(wave),
        anim_clip,
        ignored: Vec::new(),
        line: 0,
    })
}

/// The openFormats files of a GTA V container: a mono 16-bit WAV per sound at its own rate (and a `.yclip` for
/// its facial animation) in the folder `stem`, and last `stem.oac`. Sounds are named by their id: the container
/// does not hold their names. Markers are not written; importing the `.oac` leaves the container's in place.
pub fn export_awc(awc: &Awc, stem: &str) -> Result<Vec<ExportedFile>, OacError> {
    if awc.stream_format.is_some() {
        return Err(OacError::StreamExport);
    }
    if awc.sounds.is_empty() {
        return Err(OacError::Empty);
    }
    let mut files = Vec::new();
    let tracks =
        (0..awc.sounds.len()).map(|i| export_sound(awc, i, stem, &mut files)).collect::<Result<Vec<_>, _>>()?;
    let text = write_oac(&Oac { version: VERSION.to_owned(), in_order: stored_in_order(awc), tracks })?;
    files.push(ExportedFile { path: format!("{stem}.oac"), data: text.into_bytes() });
    Ok(files)
}

#[cfg(test)]
mod tests;
