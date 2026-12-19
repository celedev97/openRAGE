//! Writing edited XML back into Red Dead Redemption 2's metadata files.
//!
//! Both kinds: `PSO` files (most `.ymt` and `.ymf`) and resources (`.ymap`,
//! `.ytyp` and many `.ymt`). Their fields and types are taken from the file
//! itself.

use std::path::Path;

use anyhow::{Context, Result, bail};
use rage_formats::{meta, pso};
use rage_resource::Resource;
use rage_rpf::rpf8::{parse_resource_file, parse_stream_file, stream_file};
use rage_rpf::vfs::Node;

use crate::install::{Applied, Op, apply_at};

/// Longest XML taken (the game's largest files are far below).
const MAX_XML: usize = 1 << 30;

/// Writes `xml`, an edited copy of what [`crate::metadata::load`] gives for
/// the file at `vpath`, back into that file in `lml/replace`.
pub fn set_xml(game_dir: &Path, vpath: &str, xml: &str) -> Result<Applied> {
    let original = file(game_dir, vpath)?;
    let new = from_xml(&original, xml).with_context(|| vpath.to_owned())?;
    let name = vpath.rsplit('/').next().unwrap_or(vpath);
    apply_at(game_dir, None, vpath, Op::Set(new), &format!("Changed the metadata of {name}"))
}

/// The file at `vpath` as it is outside an archive (a resource with its
/// `RSC8` header); one in `lml/replace` comes before the game's.
pub fn file(game_dir: &Path, vpath: &str) -> Result<Vec<u8>> {
    match rage_mods::resolve(game_dir, vpath, None)?.0 {
        Node::Rpf8File(rpf, i) => {
            let entry = rpf.entries().and_then(|e| e.get(i)).with_context(|| format!("{vpath} not found"))?;
            Ok(if entry.is_resource { rpf.resource_file(entry)? } else { rpf.read(entry)? })
        }
        Node::PlainFile(path) => std::fs::read(&path).with_context(|| format!("reading {}", path.display())),
        _ => bail!("{vpath} is not a file"),
    }
}

/// The file `original` with the content `xml` says instead of its own.
/// Reading the result gives that content again, or it is an error.
pub fn from_xml(original: &[u8], xml: &str) -> Result<Vec<u8>> {
    if let Some(res) = parse_resource_file(original) {
        return resource_from_xml(original, &res, xml);
    }
    if !pso::is_pso(original) {
        bail!("only PSO files and metadata resources can be written from XML");
    }
    let old = pso::parse_rdr2(original)?;
    if let Some(problem) = old.to_xml_with_limit(MAX_XML).1.first() {
        bail!("parts of the file cannot be read ({problem}), so it cannot be written back safely");
    }
    let file = old.from_xml(xml).context("the XML does not fit the file")?;
    // Hashes and numbers may be spelled in several ways; a second pass
    // through the writer must not change the file any more.
    let written = pso::parse_rdr2(&file)?;
    let (again, problems) = written.to_xml_with_limit(MAX_XML);
    if let Some(problem) = problems.first() {
        bail!("the written file does not read back ({problem})");
    }
    if written.from_xml(&again)? != file {
        bail!("the written file does not read back as written");
    }
    Ok(file)
}

/// A file to take the structures from when a metadata file is written anew
/// ([`write_file`]).
pub enum Template {
    /// A `.ymap`, `.ytyp` or `.ymt` resource.
    Resource(Resource),
    /// A PSO file, such as a resource's `_manifest.ymf`.
    Pso(Vec<u8>),
}

/// The template at `spec`: a file on disk (as saved by this tool or taken from a `stream`
/// folder) or a virtual path of the game.
pub fn template(game_dir: &Path, spec: &str) -> Result<Template> {
    let data = if Path::new(spec).is_file() {
        std::fs::read(spec).with_context(|| format!("reading {spec}"))?
    } else {
        file(game_dir, spec)?
    };
    if let Some(res) = parse_stream_file(&data) {
        return Ok(Template::Resource(res));
    }
    if pso::is_pso(&data) {
        return Ok(Template::Pso(data));
    }
    bail!("{spec} is neither a metadata resource nor a PSO file")
}

/// A metadata file written anew from `xml`, as a file of its own: for a resource's `stream`
/// folder (with `deflate`, as the game's have it) or to put into an archive.
///
/// The first template gives the structures. For a resource the others add those it lacks (a
/// `.ytyp` with rooms and portals can lend them to one without); a PSO file takes no others.
pub fn write_file(templates: &[Template], xml: &str, deflate: bool) -> Result<Vec<u8>> {
    match templates {
        [] => bail!("no template file"),
        [Template::Pso(_)] if !deflate => bail!("a PSO file has no stored form: --stored does not apply"),
        [Template::Pso(data)] => from_xml(data, xml),
        [Template::Pso(_), ..] => bail!("a PSO file takes no other templates"),
        [Template::Resource(base), others @ ..] => write_resource(base, others, xml, deflate),
    }
}

/// A resource written from `xml` with the structures of `base` and, where it lacks some, of `others`.
fn write_resource(base: &Resource, others: &[Template], xml: &str, deflate: bool) -> Result<Vec<u8>> {
    let lenders = others.iter().map(lender).collect::<Result<Vec<_>>>()?;
    let new = meta::write_rdr2::new_from_xml(base, &lenders, xml)?;
    let file = stream_file(&new, deflate)?;
    // As for the others: a second pass must not change the file any more.
    let read = parse_stream_file(&file).context("the written file is no resource")?;
    let back = meta::write_rdr2::whole_xml(&read)?;
    if meta::write_rdr2::from_xml(&read, &back)?.system != read.system {
        bail!("the written file does not read back as written");
    }
    // And it says what the XML said (more is fine: what the XML leaves out is zero there).
    super::same_xml::says_all(xml, &back).map_err(|e| anyhow::anyhow!("the written file differs from the XML: {e}"))?;
    Ok(file)
}

fn lender(template: &Template) -> Result<Resource> {
    match template {
        Template::Resource(res) => Ok(res.clone()),
        Template::Pso(_) => bail!("a resource cannot take structures from a PSO file"),
    }
}

/// [`from_xml`] for an `RSC8` file with the resource `res`.
fn resource_from_xml(original: &[u8], res: &Resource, xml: &str) -> Result<Vec<u8>> {
    if !meta::is_meta(res.version) {
        bail!("the file is a resource, but not metadata (version {})", res.version);
    }
    let new = meta::write_rdr2::from_xml(res, xml)?;
    let file = super::textures::with_pages(original, &new);
    // As for PSO files: a second pass must not change the file any more.
    let read = parse_resource_file(&file).context("the written file is no resource")?;
    if meta::write_rdr2::from_xml(&read, &meta::write_rdr2::whole_xml(&read)?)?.system != read.system {
        bail!("the written file does not read back as written");
    }
    Ok(file)
}

#[cfg(test)]
mod tests {
    use rage_core::hash::joaat;

    use super::*;

    /// A PSO file as RDR2 has them: a structure with a number `radius`.
    fn file(radius: f32) -> Vec<u8> {
        let be = |values: &[u32]| values.iter().flat_map(|v| v.to_be_bytes()).collect::<Vec<u8>>();
        let word = |text: &[u8; 4]| u32::from_be_bytes(*text);
        let root = joaat("CSomething");
        let data = be(&[word(b"PSIN"), 32, word(b"pppp"), word(b"pppp"), radius.to_bits(), 0, 0, 0]);
        // The root is block 1; one block.
        let map = be(&[word(b"PMAP"), 40, 1, 0, 0x0001_7070, word(b"pppp"), root, 16, 0, 16]);
        // One structure with one entry: a float (kind 7) at offset 0.
        let schema = be(&[word(b"PSCH"), 44, 1, root, 20, 1, 16, 0, joaat("radius"), 0x0700_0000, 0]);
        [data, map, schema].concat()
    }

    fn xml(file: &[u8]) -> String {
        rage_formats::names::register(["CSomething", "radius"]);
        let (text, errors) = pso::parse_rdr2(file).unwrap().to_xml();
        assert!(errors.is_empty(), "{errors:?}");
        text
    }

    #[test]
    fn an_edited_copy_of_the_xml_is_written_into_the_file() {
        let old = file(1.5);
        let text = xml(&old);
        assert!(text.contains("<radius value=\"1.5\" />"), "{text}");
        assert_eq!(from_xml(&old, &text).unwrap(), old);
        let edited = text.replace("1.5", "-7.25");
        let new = from_xml(&old, &edited).unwrap();
        assert_eq!(new, file(-7.25));
        assert_eq!(xml(&new), edited);
    }

    #[test]
    fn a_pso_file_is_written_from_the_xml_of_a_template() {
        let old = file(1.5);
        let text = xml(&old).replace("1.5", "-7.25");
        let template = || Template::Pso(old.clone());
        assert_eq!(write_file(&[template()], &text, true).unwrap(), file(-7.25));
        let err = write_file(&[template(), template()], &text, true).unwrap_err().to_string();
        assert_eq!(err, "a PSO file takes no other templates");
        assert!(write_file(&[], &text, true).is_err());
    }

    /// The manifests of a folder of the game (`OPENRAGE_RDR2_MANIFEST_DIR`, when set) are written
    /// back from their XML, also with a new name in them.
    #[test]
    fn stock_manifests_take_new_names() {
        let Ok(dir) = std::env::var("OPENRAGE_RDR2_MANIFEST_DIR") else { return };
        for entry in std::fs::read_dir(dir).unwrap() {
            let data = std::fs::read(entry.unwrap().path()).unwrap();
            let xml = crate::metadata::from_bytes_rdr2(&data).unwrap();
            assert!(xml.errors.is_empty(), "{:?}", xml.errors);
            let template = || Template::Pso(data.clone());
            let written = write_file(&[template()], &xml.text, true).unwrap();
            assert_eq!(crate::metadata::from_bytes_rdr2(&written).unwrap().text, xml.text);
            let Some((head, tail)) = xml.text.split_once("<itypName>") else { continue };
            let Some((_, rest)) = tail.split_once("</itypName>") else { continue };
            let renamed = format!("{head}<itypName>openrage_test</itypName>{rest}");
            let written = write_file(&[template()], &renamed, true).unwrap();
            let hash = rage_core::hash::joaat("openrage_test");
            let text = crate::metadata::from_bytes_rdr2(&written).unwrap().text;
            assert!(text.contains(&format!("<itypName>hash_{hash:08X}</itypName>")), "{text}");
        }
    }

    #[test]
    fn xml_that_does_not_fit_is_refused() {
        let old = file(1.5);
        let wrong = xml(&old).replace("radius", "Speed");
        assert!(format!("{:#}", from_xml(&old, &wrong).unwrap_err()).contains("no field Speed"));
        assert!(from_xml(&old, "no xml").is_err());
    }

    #[test]
    fn other_kinds_of_metadata_are_refused_by_name() {
        assert_eq!(
            from_xml(b"<a/>", "<a/>").unwrap_err().to_string(),
            "only PSO files and metadata resources can be written from XML"
        );
        let resource = [rage_rpf::rpf8::RSC8_MAGIC, 0x1F02, 0, 2].map(u32::to_le_bytes).concat();
        let err = from_xml(&resource, "<a/>").unwrap_err().to_string();
        assert!(
            err.contains("not metadata (version 2)")
                || err.contains("no data blocks")
                || err.contains("not a metadata resource"),
            "{err}"
        );
    }
}
