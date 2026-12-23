//! `replace-model` with an `RDR2Drawable` or `RDR2DrawableDictionary` XML
//! file: a Red Dead Redemption 2 drawable (`.ydr`) or drawable dictionary
//! (`.ydd`) built from the description, not from an OBJ on an existing one.

use crate::*;

use rage_formats::ydr_xml;

use super::edit::ReplaceOptions;

/// Whether `file` is a drawable or dictionary description (`*.ydr.xml`, `*.ydd.xml`).
pub(super) fn is_drawable_xml(file: &Path) -> bool {
    let name = file.to_string_lossy().to_ascii_lowercase();
    name.ends_with(".ydr.xml") || name.ends_with(".ydd.xml")
}

/// Whether the description is of a dictionary.
fn is_dictionary(xml: &Path) -> bool {
    xml.to_string_lossy().to_ascii_lowercase().ends_with(".ydd.xml")
}

fn check_options(vpath: &str, xml: &Path, o: &ReplaceOptions) -> Result<()> {
    let extension = if is_dictionary(xml) { ".ydd" } else { ".ydr" };
    if !vpath.to_ascii_lowercase().ends_with(extension) {
        bail!("{vpath}: a {extension}.xml description can only become a {extension}");
    }
    if o.mods {
        bail!("--mods is not available for XML drawables yet: write the file with --out");
    }
    if !o.lods.is_empty() || o.shader.is_some() || o.collision.is_some() || o.drawable.is_some() || o.donor.is_some() {
        bail!("--lod, --shader, --collision, --drawable and --donor do not apply to an XML drawable: the XML has them");
    }
    Ok(())
}

/// Says what of the description is not written.
fn warn_ignored(xml: &Path, drawable: &ydr_xml::Drawable) {
    if !drawable.ignored.is_empty() {
        eprintln!(
            "warning: {} has parts the writer does not use yet and leaves out: {}",
            xml.display(),
            drawable.ignored.join(", ")
        );
    }
}

fn report(drawable: &rage_formats::drawable::Drawable) {
    outln!(
        "{} shader(s), {} mesh(es), {} vertices, {} triangles after reading back",
        drawable.shaders.len(),
        drawable.meshes.len(),
        drawable.vertex_count(),
        drawable.triangle_count()
    );
}

/// The resource the XML describes; `out` names the file it becomes.
fn build_resource(xml: &Path, out: &Path) -> Result<rage_resource::Resource> {
    let text = fs::read_to_string(xml).with_context(|| format!("reading {}", xml.display()))?;
    let invalid = |e: String| anyhow::anyhow!("{}: {e}", xml.display());
    let context = || format!("building {}", xml.display());
    if !is_dictionary(xml) {
        let drawable = ydr_xml::parse_ydr_xml(&text).map_err(invalid)?;
        warn_ignored(xml, &drawable);
        return ydr_xml::build_ydr_rdr2(&drawable).with_context(context);
    }
    let entries = ydr_xml::parse_ydd_xml(&text).map_err(invalid)?;
    entries.iter().for_each(|e| warn_ignored(xml, &e.drawable));
    let stem = out.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
    if let [only] = entries.as_slice()
        && only.hash != rage_core::hash::joaat(&stem)
    {
        eprintln!("warning: the drawable is not named {stem}; the game finds a ped part by its file's name");
    }
    ydr_xml::build_ydd_rdr2(&entries).with_context(context)
}

/// The file the XML describes, read back the way the game's files are read.
fn build_file(xml: &Path, out: &Path) -> Result<Vec<u8>> {
    let resource = build_resource(xml, out)?;
    let bytes = rage_rpf::rpf8::stream_file(&resource, false).context("building the resource file")?;
    let back = rage_rpf::rpf8::parse_resource_file(&bytes).context("the written file does not read back")?;
    if is_dictionary(xml) {
        rage_formats::drawable::parse_ydd_rdr2(&back)?.iter().for_each(|(_, d)| report(d));
    } else {
        report(&rage_formats::drawable::parse_ydr_rdr2(&back)?);
    }
    Ok(bytes)
}

pub(crate) fn replace_rdr2_drawable_from_xml(vpath: &str, xml: &Path, o: &ReplaceOptions) -> Result<()> {
    check_options(vpath, xml, o)?;
    let Some(out) = o.out else { bail!("--out is needed") };
    let bytes = build_file(xml, out)?;
    fs::write(out, &bytes).with_context(|| format!("writing {}", out.display()))?;
    outln!("Saved {} ({})", out.display(), human(bytes.len() as u64));
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    const XML: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<RDR2Drawable version="1">
 <Name>cli_test</Name>
 <BoundingSphereCenter x="0" y="0" z="0" /><BoundingSphereRadius value="1" />
 <BoundingBoxMin x="0" y="0" z="0" /><BoundingBoxMax x="1" y="1" z="0" />
 <FlagsHigh value="15" />
 <ShaderGroup><Shaders><Item>
  <Name>standard</Name><DrawBucket value="0" />
  <Parameters><BufferSizes>16</BufferSizes><Items>
   <Item type="Texture" name="diffusetex" index="0" texture="cli_test_ab" />
   <Item type="Sampler" name="diffusesampler" index="0" sampler="2" />
   <Item type="CBuffer" name="bumpiness" buffer="0" offset="0" length="4" x="1" y="0" z="0" w="0" />
  </Items></Parameters>
 </Item></Shaders></ShaderGroup>
 <LodHigh><Models><Item><Geometries><Item>
  <ShaderID value="0" />
  <VertexLayout><Semantics>PNT</Semantics><Formats>392</Formats></VertexLayout>
  <Vertices>
0 0 0	0 0 1 0	0 0
1 0 0	0 0 1 0	1 0
0 1 0	0 0 1 0	0 1
  </Vertices>
  <Indices>0 1 2</Indices>
 </Item></Geometries></Item></Models></LodHigh>
</RDR2Drawable>"#;

    fn scratch(name: &str) -> PathBuf {
        let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/tmp/openrage-cli-rdr2-xml");
        fs::create_dir_all(&dir).unwrap();
        dir.join(format!("{}-{name}", std::process::id()))
    }

    fn options(out: Option<&Path>) -> ReplaceOptions<'_> {
        ReplaceOptions {
            out,
            mods: false,
            shader: None,
            lods: &[],
            textures: true,
            drawable: None,
            collision: None,
            donor: None,
        }
    }

    #[test]
    fn writes_a_drawable_from_xml_that_reads_back() {
        let (xml, out) = (scratch("a.ydr.xml"), scratch("a.ydr"));
        fs::write(&xml, XML).unwrap();
        replace_rdr2_drawable_from_xml("new_prop.ydr", &xml, &options(Some(&out))).unwrap();
        let file = fs::read(&out).unwrap();
        let resource = rage_rpf::rpf8::parse_resource_file(&file).unwrap();
        let drawable = rage_formats::drawable::parse_ydr_rdr2(&resource).unwrap();
        assert_eq!((drawable.shaders.len(), drawable.meshes.len(), drawable.meshes[0].positions.len()), (1, 1, 3));
        assert_eq!(drawable.shaders[0].textures, vec!["cli_test_ab".to_string()]);
        let _ = (fs::remove_file(&xml), fs::remove_file(&out));
    }

    #[test]
    fn refuses_what_does_not_apply() {
        let out = scratch("b.ydr");
        let xml = scratch("b.ydr.xml");
        assert!(replace_rdr2_drawable_from_xml("p.ydd", &xml, &options(Some(&out))).is_err());
        let mods = ReplaceOptions { mods: true, ..options(None) };
        assert!(replace_rdr2_drawable_from_xml("p.ydr", &xml, &mods).is_err());
        assert!(replace_rdr2_drawable_from_xml("p.ydr", &xml, &options(None)).is_err());
        assert!(is_drawable_xml(Path::new("a/B.YDR.XML")) && !is_drawable_xml(Path::new("a/b.obj")));
    }

    #[test]
    fn writes_a_skinned_dictionary_from_xml() {
        let item = XML.split_once("<RDR2Drawable version=\"1\">").unwrap().1.strip_suffix("</RDR2Drawable>").unwrap();
        let item = item
            .replace("<Geometries>", "<HasSkin value=\"True\" /><BoneMapping>100 200</BoneMapping><Geometries>")
            .replace(
                "<Semantics>PNT</Semantics><Formats>392</Formats>",
                "<Semantics>PNWIT</Semantics><Formats>39562</Formats>",
            )
            .replace("0 0 1 0\t", "0 0 1 0\t255 0 0 0\t1 0 0 0\t");
        let dictionary =
            format!("<RDR2DrawableDictionary><Drawables><Item>{item}</Item></Drawables></RDR2DrawableDictionary>");
        let (xml, out) = (scratch("c.ydd.xml"), scratch("cli_test.ydd"));
        fs::write(&xml, &dictionary).unwrap();
        replace_rdr2_drawable_from_xml("cli_test.ydd", &xml, &options(Some(&out))).unwrap();
        let resource = rage_rpf::rpf8::parse_resource_file(&fs::read(&out).unwrap()).unwrap();
        let entries = rage_formats::drawable::parse_ydd_rdr2(&resource).unwrap();
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].0, rage_core::hash::joaat("cli_test"));
        let mesh = &entries[0].1.meshes[0];
        assert_eq!(mesh.bone_tags, [100, 200]);
        assert_eq!((mesh.bone_indices[0], mesh.bone_weights[0]), ([1, 0, 0, 0], [1.0, 0.0, 0.0, 0.0]));

        // A bone past the list, and a skin the model does not declare.
        for bad in [dictionary.replace("1 0 0 0\t", "2 0 0 0\t"), dictionary.replace("True", "False")] {
            fs::write(&xml, bad).unwrap();
            assert!(replace_rdr2_drawable_from_xml("cli_test.ydd", &xml, &options(Some(&out))).is_err());
        }
        assert!(replace_rdr2_drawable_from_xml("cli_test.ydr", &xml, &options(Some(&out))).is_err());
        let _ = (fs::remove_file(&xml), fs::remove_file(&out));
    }
}
