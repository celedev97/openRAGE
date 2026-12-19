//! Text tables (`.gxt2`) and audio name tables (`.nametable`) as editable text.
//!
//! `.gxt2` becomes OpenIV's `.oxt` form (`0xHASH = text`, or the label's name
//! when it is known); `.nametable` one name per line. Both convert back exactly.
//! Red Dead Redemption 2's text tables (`.yldb`) use the same text form. GTA IV's (`.gxt`) list their tables as `[NAME]` sections of
//! the same lines.

use std::path::Path;

use anyhow::{Context, Result, bail};
use rage_core::hash::joaat;
use rage_formats::gxt2;

use crate::install::{Applied, Op, apply_at};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// `.gxt2`, shown as `.oxt`.
    Gxt2,
    /// `.nametable`: NUL-separated names.
    NameTable,
    /// GTA IV `.gxt`: tables of strings.
    Gxt,
    /// Red Dead Redemption 2 `.yldb`, as the `RSC8` file it is outside an
    /// archive. [`Kind::of`] does not name it: in an archive it has no header
    /// (see [`rdr2_file`]).
    Yldb,
}

impl Kind {
    pub fn of(name: &str) -> Option<Self> {
        let lower = name.to_ascii_lowercase();
        if lower.ends_with(".gxt2") {
            Some(Self::Gxt2)
        } else if lower.ends_with(".nametable") {
            Some(Self::NameTable)
        } else if lower.ends_with(".gxt") {
            Some(Self::Gxt)
        } else {
            None
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::Gxt2 => "GXT2 text table",
            Self::NameTable => "name table",
            Self::Gxt => "GTA IV text table",
            Self::Yldb => "RDR2 text table",
        }
    }

    /// The text form's file extension, e.g. for exports.
    pub fn text_extension(self) -> &'static str {
        match self {
            Self::Gxt2 | Self::Yldb => "oxt",
            Self::NameTable => "txt",
            Self::Gxt => "txt",
        }
    }
}

pub fn is_text_table(name: &str) -> bool {
    Kind::of(name).is_some()
}

/// A label's name, if the name is known and really hashes to it.
fn label_name(hash: u32) -> Option<String> {
    let name = rage_formats::names::value(hash);
    (!name.starts_with("hash_") && joaat(&name) == hash).then_some(name)
}

/// The file as text, plus how many strings or names it has.
pub fn to_text(kind: Kind, data: &[u8]) -> Result<(String, usize)> {
    Ok(match kind {
        Kind::Gxt2 => {
            let entries = gxt2::parse(data)?;
            (gxt2::to_oxt(&entries, label_name), entries.len())
        }
        Kind::Gxt => {
            let tables = rage_formats::gxt::parse(data)?;
            let n = tables.iter().map(|t| t.entries.len()).sum();
            (rage_formats::gxt::to_text(&tables, label_name), n)
        }
        Kind::Yldb => {
            let res = rage_rpf::rpf8::parse_resource_file(data).context("not an RSC8 resource")?;
            rdr2_to_text(&res)?
        }
        Kind::NameTable if data.is_empty() => (String::new(), 0),
        Kind::NameTable => {
            let names: Vec<String> = data
                .strip_suffix(&[0])
                .unwrap_or(data)
                .split(|&b| b == 0)
                .map(|s| gxt2::escape(&String::from_utf8_lossy(s)))
                .collect();
            let n = names.len();
            (names.join("\n") + "\n", n)
        }
    })
}

/// Whether a file is a Red Dead Redemption 2 text table (`.yldb`).
pub fn is_rdr2_text_table(name: &str) -> bool {
    name.to_ascii_lowercase().ends_with(".yldb")
}

/// A Red Dead Redemption 2 text table (`.yldb`) in the `.oxt` text form, plus
/// its number of strings.
pub fn rdr2_to_text(res: &rage_resource::Resource) -> Result<(String, usize)> {
    let entries = rage_formats::ldb::parse(res)?;
    Ok((gxt2::to_oxt(&entries, label_name), entries.len()))
}

/// Reads the Red Dead Redemption 2 text table at entry `i` as text.
pub fn rdr2_entry_to_text(rpf: &rage_rpf::Rpf8, i: usize) -> Result<(String, usize)> {
    let entry = rpf.entries().and_then(|es| es.get(i)).ok_or_else(|| anyhow::anyhow!("no entry {i}"))?;
    rdr2_to_text(&rpf.read_resource(entry)?)
}

/// The `RSC8` file of the Red Dead Redemption 2 text table at `vpath`, for [`Kind::Yldb`].
pub fn rdr2_file(game_dir: &Path, vpath: &str) -> Result<Vec<u8>> {
    crate::rdr2::metadata::file(game_dir, vpath)
}

/// Writes `text`, an edited copy of the table's text form, back into the
/// `.yldb` at `vpath` (in `lml/replace`); `None` if nothing changed.
pub fn set_rdr2_text(game_dir: &Path, vpath: &str, text: &str) -> Result<Option<Applied>> {
    let old = to_text(Kind::Yldb, &rdr2_file(game_dir, vpath)?)?.0;
    let new = from_text(Kind::Yldb, text)?;
    if to_text(Kind::Yldb, &new)?.0 == old {
        return Ok(None);
    }
    let name = vpath.rsplit('/').next().unwrap_or(vpath);
    apply_at(game_dir, None, vpath, Op::Set(new), &format!("Edited {name}")).map(Some)
}

/// The text form of a `.yldb` as an `RSC8` file.
fn rdr2_from_text(text: &str) -> Result<Vec<u8>> {
    // The game's tables all have this header: nothing compressed, resource version 5.
    const INFO: u32 = 0x1F05;
    let res = rage_formats::ldb_write::write(&gxt2::from_oxt(text)?)?;
    let header = [rage_rpf::rpf8::RSC8_MAGIC, INFO, res.version >> 4, res.version & 0xF].map(u32::to_le_bytes).concat();
    Ok(crate::rdr2::textures::with_pages(&header, &res))
}

/// Converts edited text back to the file format.
pub fn from_text(kind: Kind, text: &str) -> Result<Vec<u8>> {
    Ok(match kind {
        Kind::Gxt2 => gxt2::write(&gxt2::from_oxt(text)?),
        Kind::Gxt => rage_formats::gxt::write(&rage_formats::gxt::from_text(text)?),
        Kind::Yldb => rdr2_from_text(text)?,
        Kind::NameTable => {
            let mut out = Vec::new();
            for line in text.lines() {
                if line.contains('\0') {
                    bail!("names cannot contain NUL characters");
                }
                out.extend(gxt2::unescape(line).as_bytes());
                out.push(0);
            }
            out
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn name_table_round_trip() {
        let data = b"CBR2_Train\0xm4_cbr6_agg\0".to_vec();
        let (text, n) = to_text(Kind::NameTable, &data).unwrap();
        assert_eq!(n, 2);
        assert_eq!(text, "CBR2_Train\nxm4_cbr6_agg\n");
        assert_eq!(from_text(Kind::NameTable, &text).unwrap(), data);
    }

    #[test]
    fn rdr2_tables_use_the_oxt_form() {
        let mut system = vec![0u8; 0x80];
        let put = |s: &mut Vec<u8>, at: usize, v: u64| s[at..at + 8].copy_from_slice(&v.to_le_bytes());
        put(&mut system, 0x10, 0x5000_0030); // one bucket
        put(&mut system, 0x18, 1);
        put(&mut system, 0x20, 1);
        put(&mut system, 0x30, 0x5000_0040); // node
        put(&mut system, 0x40, 0xABCD);
        put(&mut system, 0x48, 0x5000_0058); // value
        put(&mut system, 0x68, 0x5000_0078); // string
        put(&mut system, 0x70, 3);
        system[0x78..0x7A].copy_from_slice(b"Hi");
        let res = rage_resource::Resource { version: 1, system, graphics: Vec::new() };
        let (text, n) = rdr2_to_text(&res).unwrap();
        assert_eq!(n, 1);
        assert_eq!(text, "Version 2 30\n{\n\t0x0000ABCD = Hi\n}\n");
        assert!(is_rdr2_text_table("data/lang/global.YLDB"));
    }

    #[test]
    fn rdr2_tables_are_written_from_their_text() {
        let text = "Version 2 30\n{\n\t0x0000ABCD = Hi\\nthere\n\t0x0000ABCE = \n}\n";
        let file = from_text(Kind::Yldb, text).unwrap();
        assert_eq!(to_text(Kind::Yldb, &file).unwrap(), (text.to_owned(), 2));
        assert_eq!(rage_rpf::rpf8::parse_resource_file(&file).unwrap().version, 5);
        assert!(from_text(Kind::Yldb, "\t0x1 = a\n\t0x1 = b\n").is_err());
        assert!(to_text(Kind::Yldb, b"no resource").is_err());
        assert_eq!(Kind::of("a.yldb"), None);
    }

    #[test]
    fn gxt2_round_trip() {
        let data = gxt2::write(&[gxt2::Entry { hash: 7, text: "Hello".into() }]);
        let (text, n) = to_text(Kind::Gxt2, &data).unwrap();
        assert_eq!(n, 1);
        assert_eq!(from_text(Kind::Gxt2, &text).unwrap(), data);
    }

    #[test]
    fn files_are_recognised_by_extension_in_any_case() {
        assert_eq!(Kind::of("american.GXT2"), Some(Kind::Gxt2));
        assert_eq!(Kind::of("a.nametable"), Some(Kind::NameTable));
        assert_eq!(Kind::of("american.gxt"), Some(Kind::Gxt));
        assert_eq!(Kind::of("gxt"), None);
        assert_eq!(Kind::of("a.txt"), None);
        assert!(is_text_table("x/y.Gxt2"));
        assert!(!is_text_table("x/y.oxt"));
    }

    #[test]
    fn every_kind_has_a_name_and_a_text_extension() {
        let all = [Kind::Gxt2, Kind::NameTable, Kind::Gxt, Kind::Yldb];
        let names = ["GXT2 text table", "name table", "GTA IV text table", "RDR2 text table"];
        assert_eq!(all.map(Kind::name), names);
        assert_eq!(all.map(Kind::text_extension), ["oxt", "txt", "txt", "oxt"]);
    }

    #[test]
    fn known_labels_are_shown_by_name_and_unknown_ones_by_hash() {
        rage_formats::names::register(["ZZ_TEXT_LABEL"]);
        let data = gxt2::write(&[
            gxt2::Entry { hash: joaat("ZZ_TEXT_LABEL"), text: "Known".into() },
            gxt2::Entry { hash: 0x0000_0042, text: "Unknown".into() },
        ]);
        let (text, n) = to_text(Kind::Gxt2, &data).unwrap();
        assert_eq!(n, 2);
        assert!(text.contains("\tZZ_TEXT_LABEL = Known\n"), "{text}");
        assert!(text.contains("\t0x00000042 = Unknown\n"));
        assert_eq!(from_text(Kind::Gxt2, &text).unwrap(), data);
    }

    #[test]
    fn a_label_whose_name_does_not_hash_to_it_stays_a_hash() {
        assert_eq!(label_name(0xDEAD_BEEF), None);
    }

    #[test]
    fn a_damaged_gxt2_is_an_error() {
        assert!(to_text(Kind::Gxt2, b"nope").is_err());
        let data = gxt2::write(&[gxt2::Entry { hash: 1, text: "Hello".into() }]);
        assert!(to_text(Kind::Gxt2, &data[..data.len() - 3]).is_err());
        assert!(to_text(Kind::Gxt2, &[]).is_err());
    }

    #[test]
    fn an_edited_gxt2_text_with_a_bad_line_is_an_error() {
        assert!(from_text(Kind::Gxt2, "Version 2 30\n{\n\tno equals sign\n}\n").is_err());
        assert!(from_text(Kind::Gxt2, "\t0xZZ = x\n").is_err());
    }

    #[test]
    fn an_empty_name_table_has_no_names() {
        assert_eq!(to_text(Kind::NameTable, b"").unwrap(), (String::new(), 0));
        assert_eq!(from_text(Kind::NameTable, "").unwrap(), Vec::<u8>::new());
    }

    #[test]
    fn a_name_table_without_a_final_terminator_still_reads() {
        let (text, n) = to_text(Kind::NameTable, b"one\0two").unwrap();
        assert_eq!((text.as_str(), n), ("one\ntwo\n", 2));
    }

    #[test]
    fn name_table_names_with_backslashes_and_line_breaks_survive_the_text_form() {
        let data = b"a\\b\0c\nd\0".to_vec();
        let (text, n) = to_text(Kind::NameTable, &data).unwrap();
        assert_eq!((text.as_str(), n), ("a\\\\b\nc\\nd\n", 2));
        assert_eq!(from_text(Kind::NameTable, &text).unwrap(), data);
    }

    #[test]
    fn a_name_in_a_name_table_cannot_contain_a_nul() {
        let e = from_text(Kind::NameTable, "ok\nbad\0name\n").unwrap_err();
        assert_eq!(e.to_string(), "names cannot contain NUL characters");
    }

    #[test]
    fn gta4_tables_round_trip_through_their_text() {
        let tables = vec![rage_formats::gxt::Table {
            name: "MAIN".into(),
            entries: vec![(0x10, "First".into()), (0x20, "Zwei\nZeilen".into())],
        }];
        let data = rage_formats::gxt::write(&tables);
        let (text, n) = to_text(Kind::Gxt, &data).unwrap();
        assert_eq!(n, 2);
        assert_eq!(text, "[MAIN]\n\t0x00000010 = First\n\t0x00000020 = Zwei\\nZeilen\n");
        assert_eq!(from_text(Kind::Gxt, &text).unwrap(), data);
    }

    #[test]
    fn the_entries_of_all_gta4_tables_are_counted() {
        let table = |name: &str, n: u32| rage_formats::gxt::Table {
            name: name.into(),
            entries: (0..n).map(|i| (i + 1, "x".into())).collect(),
        };
        let data = rage_formats::gxt::write(&[table("A", 2), table("B", 3)]);
        assert_eq!(to_text(Kind::Gxt, &data).unwrap().1, 5);
    }

    #[test]
    fn damaged_gta4_input_is_an_error() {
        assert!(to_text(Kind::Gxt, b"not a table").is_err());
        assert!(from_text(Kind::Gxt, "\tno table = x\n").is_err());
        assert!(from_text(Kind::Gxt, "[TOOLONGNAME]\n").is_err());
    }

    #[test]
    fn something_that_is_not_a_text_table_resource_is_an_error() {
        let res = rage_resource::Resource { version: 1, system: vec![0; 8], graphics: Vec::new() };
        assert!(rdr2_to_text(&res).is_err());
        assert!(!is_rdr2_text_table("global.gxt2"));
    }
}
