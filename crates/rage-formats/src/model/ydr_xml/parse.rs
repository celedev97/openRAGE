//! Reading the `RDR2Drawable` XML, see [`super`].

use roxmltree::{Document, Node};

use super::{Drawable, Geometry, Model, Param, Shader, VertexElement};

type Result<T> = std::result::Result<T, String>;

/// The numbers one vertex has for an element of its layout: the digit of
/// the format says how many floats (1–4) or that four values are packed
/// (5 and up).
pub fn vertex_layout_values(e: VertexElement) -> usize {
    match e.format {
        1 => 1,
        2 => 2,
        3 => 3,
        _ => 4,
    }
}

pub(super) fn child<'a, 'b>(node: Node<'a, 'b>, name: &str) -> Option<Node<'a, 'b>> {
    node.children().find(|c| c.is_element() && c.has_tag_name(name))
}

pub(super) fn children<'a, 'b>(node: Node<'a, 'b>, name: &'a str) -> impl Iterator<Item = Node<'a, 'b>> {
    node.children().filter(move |c| c.is_element() && c.has_tag_name(name))
}

fn number<T: std::str::FromStr>(text: &str, what: &str) -> Result<T> {
    text.trim().parse().map_err(|_| format!("{what}: {text:?} is not a number"))
}

fn attr<'a>(node: Node<'a, '_>, name: &str) -> Result<&'a str> {
    node.attribute(name).ok_or_else(|| format!("<{}> has no {name}", node.tag_name().name()))
}

fn attr_number<T: std::str::FromStr>(node: Node, name: &str) -> Result<T> {
    number(attr(node, name)?, &format!("<{}> {name}", node.tag_name().name()))
}

fn float_attr(node: Node, name: &str) -> f32 {
    node.attribute(name).and_then(|v| v.trim().parse().ok()).unwrap_or(0.0)
}

fn vector(node: Option<Node>) -> [f32; 3] {
    node.map_or([0.0; 3], |n| [float_attr(n, "x"), float_attr(n, "y"), float_attr(n, "z")])
}

fn value_of(node: Node, name: &str) -> Option<Result<f32>> {
    child(node, name).map(|n| attr_number(n, "value"))
}

fn parse_param(item: Node) -> Result<Param> {
    let name = attr(item, "name")?.to_string();
    match attr(item, "type")? {
        "Texture" => parse_texture(item, name),
        "Sampler" => {
            Ok(Param::Sampler { name, index: attr_number(item, "index")?, sampler: attr_number(item, "sampler")? })
        }
        "CBuffer" => parse_constant(item, name),
        other => Err(format!("shader parameter {name} has the unknown type {other}")),
    }
}

fn parse_texture(item: Node, name: String) -> Result<Param> {
    let texture = item.attribute("texture").filter(|t| !t.is_empty()).map(str::to_string);
    Ok(Param::Texture { name, index: attr_number(item, "index")?, texture })
}

fn parse_constant(item: Node, name: String) -> Result<Param> {
    Ok(Param::Constant {
        name,
        buffer: attr_number(item, "buffer")?,
        offset: attr_number(item, "offset")?,
        length: attr_number(item, "length")?,
        values: ["x", "y", "z", "w"].map(|a| float_attr(item, a)),
    })
}

fn parse_shader(item: Node) -> Result<Shader> {
    let name = child(item, "Name").and_then(|n| n.text()).ok_or("a shader has no name")?.trim().to_string();
    let draw_bucket = value_of(item, "DrawBucket").transpose()?.unwrap_or(0.0) as u32;
    let parameters = child(item, "Parameters").ok_or_else(|| format!("shader {name} has no parameters"))?;
    let sizes = child(parameters, "BufferSizes").and_then(|n| n.text()).unwrap_or("");
    let buffer_sizes = sizes.split_whitespace().map(|s| number(s, "BufferSizes")).collect::<Result<Vec<u32>>>()?;
    let items = child(parameters, "Items").map(|i| children(i, "Item").map(parse_param).collect());
    Ok(Shader { name, draw_bucket, buffer_sizes, params: items.transpose()?.unwrap_or_default() })
}

fn parse_layout(geometry: Node) -> Result<Vec<VertexElement>> {
    let layout = child(geometry, "VertexLayout").ok_or("a geometry has no VertexLayout")?;
    let semantics = child(layout, "Semantics").and_then(|n| n.text()).unwrap_or("").trim();
    let formats = child(layout, "Formats").and_then(|n| n.text()).unwrap_or("").trim();
    if semantics.chars().count() != formats.chars().count() || semantics.is_empty() {
        return Err(format!("the vertex layout {semantics:?} does not match its formats {formats:?}"));
    }
    semantics
        .chars()
        .zip(formats.chars())
        .map(|(letter, digit)| {
            let format = digit.to_digit(10).ok_or_else(|| format!("{digit:?} is not a vertex format"))? as u8;
            Ok(VertexElement { letter, format })
        })
        .collect()
}

fn parse_numbers<T: std::str::FromStr>(node: Option<Node>, what: &str) -> Result<Vec<T>> {
    node.and_then(|n| n.text()).unwrap_or("").split_whitespace().map(|v| number(v, what)).collect()
}

fn parse_bounds(node: Node) -> Option<([f32; 3], [f32; 3])> {
    Some((vector(Some(child(node, "BoundingBoxMin")?)), vector(Some(child(node, "BoundingBoxMax")?))))
}

fn parse_geometry(item: Node) -> Result<Geometry> {
    let layout = parse_layout(item)?;
    let shader = value_of(item, "ShaderID").transpose()?.unwrap_or(0.0) as u16;
    let values: Vec<f32> = parse_numbers(child(item, "Vertices"), "Vertices")?;
    let indices: Vec<u32> = parse_numbers(child(item, "Indices"), "Indices")?;
    let colour_semantic = value_of(item, "ColourSemantic").transpose()?.unwrap_or(0.0) as u8;
    let geometry = Geometry { shader, bounds: parse_bounds(item), colour_semantic, layout, values, indices };
    let stride = geometry.stride();
    if stride == 0 || !geometry.values.len().is_multiple_of(stride) {
        return Err(format!(
            "the vertices of a geometry are {} numbers, not a whole number of {stride}",
            geometry.values.len()
        ));
    }
    Ok(geometry)
}

fn parse_model(item: Node) -> Result<Model> {
    let geometries = child(item, "Geometries").map(|g| children(g, "Item").map(parse_geometry).collect());
    let skinned =
        child(item, "HasSkin").and_then(|n| n.attribute("value")).is_some_and(|v| v.eq_ignore_ascii_case("true"));
    let bones: Vec<u16> = if skinned { parse_numbers(child(item, "BoneMapping"), "BoneMapping")? } else { Vec::new() };
    if skinned && bones.is_empty() {
        return Err("a skinned model has no BoneMapping".into());
    }
    Ok(Model { bounds: parse_bounds(item), geometries: geometries.transpose()?.unwrap_or_default(), bones })
}

const LEVELS: [(&str, &str, &str); 4] = [
    ("LodHigh", "LodDistHigh", "FlagsHigh"),
    ("LodMed", "LodDistMed", "FlagsMed"),
    ("LodLow", "LodDistLow", "FlagsLow"),
    ("LodVlow", "LodDistVlow", "FlagsVlow"),
];

/// The drawable an `RDR2Drawable` document describes.
pub fn parse_ydr_xml(xml: &str) -> Result<Drawable> {
    let options = roxmltree::ParsingOptions { allow_dtd: false, ..Default::default() };
    let document = Document::parse_with_options(xml, options).map_err(|e| format!("not an XML document: {e}"))?;
    let root = document.root_element();
    if !root.has_tag_name("RDR2Drawable") {
        return Err(format!("the root element is <{}>, not <RDR2Drawable>", root.tag_name().name()));
    }
    parse_drawable(root)
}

/// The drawable an element describes: the root of an `RDR2Drawable` document,
/// or an `Item` of a dictionary.
pub(crate) fn parse_drawable(root: Node) -> Result<Drawable> {
    let mut drawable = Drawable {
        name: child(root, "Name").and_then(|n| n.text()).unwrap_or("").trim().to_string(),
        sphere: (
            vector(child(root, "BoundingSphereCenter")),
            value_of(root, "BoundingSphereRadius").transpose()?.unwrap_or(0.0),
        ),
        bounds: (vector(child(root, "BoundingBoxMin")), vector(child(root, "BoundingBoxMax"))),
        ..Default::default()
    };
    let shaders = child(root, "ShaderGroup").and_then(|g| child(g, "Shaders"));
    drawable.shaders =
        shaders.map(|s| children(s, "Item").map(parse_shader).collect()).transpose()?.unwrap_or_default();
    drawable.ignored = ignored_elements(root);
    for (k, (lod, distance, flags)) in LEVELS.into_iter().enumerate() {
        drawable.distances[k] = value_of(root, distance).transpose()?;
        drawable.flags[k] = value_of(root, flags).transpose()?.map(|f| f as u32);
        let models = child(root, lod).and_then(|l| child(l, "Models"));
        drawable.lods[k] =
            models.map(|m| children(m, "Item").map(parse_model).collect()).transpose()?.unwrap_or_default();
    }
    Ok(drawable)
}

const KNOWN: [&str; 19] = [
    "Name",
    "Hash",
    "BoundingSphereCenter",
    "BoundingSphereRadius",
    "BoundingBoxMin",
    "BoundingBoxMax",
    "LodDistHigh",
    "LodDistMed",
    "LodDistLow",
    "LodDistVlow",
    "FlagsHigh",
    "FlagsMed",
    "FlagsLow",
    "FlagsVlow",
    "ShaderGroup",
    "LodHigh",
    "LodMed",
    "LodLow",
    "LodVlow",
];

/// The elements the writer has no use for yet (`Skeleton`, `Bounds`, the
/// embedded `TextureDictionary` …), by their path.
fn ignored_elements(root: Node) -> Vec<String> {
    let mut ignored = Vec::new();
    for e in root.children().filter(Node::is_element) {
        let name = e.tag_name().name();
        if name == "ShaderGroup" {
            ignored.extend(
                e.children()
                    .filter(|c| c.is_element() && !c.has_tag_name("Shaders"))
                    .map(|c| format!("ShaderGroup/{}", c.tag_name().name())),
            );
        } else if !KNOWN.contains(&name) {
            ignored.push(name.to_string());
        }
    }
    ignored
}
