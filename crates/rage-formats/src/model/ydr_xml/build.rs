//! Building the system segment of a drawable from [`super::Drawable`].
//!
//! Layout (measured on drawables that the game loads, see the module
//! documentation of `ydr_write::rdr2` for the geometry): the root first, then
//! every structure behind it, each 16-byte aligned. Shaders:
//! * shader group (0x40): `0x10` shader pointers, `0x18` count and capacity;
//! * shader (0x40): `0x00` name hash, `0x04` the tag `meta`, `0x08` the
//!   constant buffers, `0x10` the texture slots, `0x18` the samplers, `0x20`
//!   the parameter table, `0x39` the draw bucket, `0x3A` (u16) the bytes the
//!   parameters take, `0x3C` the bucket as a bit, `0x3D` 0xFF;
//! * the memory of a shader's parameters is one block (its size is the u16
//!   at `0x3A`): a table of pointers to the constant buffers, one per buffer
//!   and each of four copies (the copies of a buffer one after the other), the
//!   copies themselves in the same order, four copies of the texture slots
//!   (a pointer per slot, the first copy is the one that is filled in, each a
//!   texture reference of 0x50 bytes with the name of the texture at `0x28`),
//!   and the number of each sampler, one byte;
//! * parameter table: `0x00` number of buffers, `0x01` of textures, `0x03` of
//!   samplers, `0x04` number of parameters (u32), then a hash and a value for
//!   each: textures `4 × slot`, samplers `2 + 4 × slot`, constants
//!   `3 | buffer << 2 | offset << 8 | length × 16 << 16`;
//! * the drawable's name is a string at `0xA8` of the root.

use std::collections::HashMap;

use rage_core::hash::joaat;
use rage_resource::{Resource, ResourceError};

use super::vertex::{Stream, declaration_fields, streams};
use super::{Drawable, Geometry, Model, Param, Shader};
use crate::ydr_write::VERSION_YDR_RDR2;

const SYS: u64 = Resource::ROOT;
/// The drawable itself: 0xB0 bytes of the common part and the bounds and sampler dictionary after it.
const ROOT_SIZE: usize = 0xD0;
const PAGE: usize = 0x1_0000;
const NO_LOD_DISTANCE: f32 = 10000.0;
/// How often the game keeps the constants and texture slots of a shader.
const COPIES: usize = 4;
const MAX_VERTICES: usize = 0xFFFF;

pub(super) fn bad(msg: impl Into<String>) -> ResourceError {
    ResourceError::Format(msg.into())
}

pub(super) fn put_u16(d: &mut [u8], at: usize, v: u16) {
    d[at..at + 2].copy_from_slice(&v.to_le_bytes());
}

fn put_u32(d: &mut [u8], at: usize, v: u32) {
    d[at..at + 4].copy_from_slice(&v.to_le_bytes());
}

pub(super) fn put_u64(d: &mut [u8], at: usize, v: u64) {
    d[at..at + 8].copy_from_slice(&v.to_le_bytes());
}

fn put_f32(d: &mut [u8], at: usize, v: f32) {
    d[at..at + 4].copy_from_slice(&v.to_le_bytes());
}

/// Appends blocks to the system segment.
pub(super) struct Out {
    system: Vec<u8>,
    strings: HashMap<String, u64>,
}

impl Out {
    pub(super) fn new() -> Self {
        Out { system: Vec::new(), strings: HashMap::new() }
    }

    /// The finished resource: the system segment filled up to one page.
    pub(super) fn finish(mut self) -> Resource {
        let len = one_page(self.system.len());
        self.system.resize(len, 0);
        Resource { version: VERSION_YDR_RDR2, system: self.system, graphics: Vec::new() }
    }

    /// Overwrites the bytes at address `at`, which [`Out::add`] gave.
    pub(super) fn patch(&mut self, at: u64, data: &[u8]) {
        let start = (at - SYS) as usize;
        self.system[start..start + data.len()].copy_from_slice(data);
    }

    pub(super) fn add(&mut self, data: &[u8]) -> u64 {
        while !self.system.len().is_multiple_of(16) {
            self.system.push(0);
        }
        let at = SYS + self.system.len() as u64;
        self.system.extend_from_slice(data);
        at
    }

    /// The address the next block gets.
    fn next(&self) -> u64 {
        SYS + self.system.len().next_multiple_of(16) as u64
    }

    fn string(&mut self, s: &str) -> u64 {
        if let Some(at) = self.strings.get(s) {
            return *at;
        }
        let mut bytes = s.as_bytes().to_vec();
        bytes.push(0);
        let at = self.add(&bytes);
        self.strings.insert(s.to_string(), at);
        at
    }
}

/// The hash of a parameter's name: names the game's tools have no word for are
/// written `<text>_0x<hash>`.
pub(super) fn name_hash(name: &str) -> u32 {
    name.rsplit_once("_0x")
        .filter(|(_, hex)| hex.len() == 8)
        .and_then(|(_, hex)| u32::from_str_radix(hex, 16).ok())
        .unwrap_or_else(|| joaat(name))
}

/// A texture reference: a texture without data, found by its name.
fn texture_reference(out: &mut Out, name: &str) -> u64 {
    let name = out.string(name);
    let mut data = vec![0u8; 0x50];
    put_u32(&mut data, 0x00, 0x4091_00B0);
    put_u32(&mut data, 0x04, 1);
    put_u32(&mut data, 0x10, 0x1000_0000);
    put_u16(&mut data, 0x1C, 1);
    put_u16(&mut data, 0x1E, 1);
    data[0x20] = 0xFF;
    put_u16(&mut data, 0x26, 1);
    put_u64(&mut data, 0x28, name);
    out.add(&data)
}

/// Where each kind of parameter of `shader` goes.
struct Counts {
    textures: usize,
    samplers: usize,
}

fn counts(shader: &Shader) -> Result<Counts, ResourceError> {
    let (mut textures, mut samplers) = (0, 0);
    for p in &shader.params {
        match p {
            Param::Texture { index, .. } => textures = textures.max(*index as usize + 1),
            Param::Sampler { index, .. } => samplers = samplers.max(*index as usize + 1),
            Param::Constant { buffer, offset, length, .. } => {
                let size = shader.buffer_sizes.get(*buffer as usize).copied().unwrap_or(0);
                if offset + length > size {
                    return Err(bad(format!(
                        "{}: constant of {length} bytes at {offset} is outside buffer {buffer} ({size} bytes)",
                        shader.name
                    )));
                }
            }
        }
    }
    if shader.params.iter().filter(|p| matches!(p, Param::Texture { .. })).count() > textures {
        return Err(bad(format!("{}: two textures share a slot", shader.name)));
    }
    Ok(Counts { textures, samplers })
}

/// The bytes of each constant buffer, with the values the parameters give.
fn buffer_contents(shader: &Shader) -> Vec<Vec<u8>> {
    let mut buffers: Vec<Vec<u8>> = shader.buffer_sizes.iter().map(|&s| vec![0; s as usize]).collect();
    for p in &shader.params {
        if let Param::Constant { buffer, offset, length, values, .. } = p {
            let bytes: Vec<u8> = values.iter().flat_map(|v| v.to_le_bytes()).collect();
            let n = (*length as usize).min(16);
            let at = *offset as usize;
            buffers[*buffer as usize][at..at + n].copy_from_slice(&bytes[..n]);
        }
    }
    buffers
}

/// The memory a shader's parameters take, in one block: the constant buffers
/// (a table of pointers, then the copies), four copies of the texture slots
/// and the sampler numbers.
fn parameter_memory(out: &mut Out, shader: &Shader, c: &Counts, references: &[u64]) -> [u64; 3] {
    let contents = buffer_contents(shader);
    let (buffers, sum) = (contents.len(), contents.iter().map(Vec::len).sum::<usize>());
    let base = out.next();
    let textures_at = buffers * COPIES * 8 + COPIES * sum;
    let samplers_at = textures_at + COPIES * c.textures * 8;
    let mut memory = vec![0u8; samplers_at + c.samplers];
    let mut at = buffers * COPIES * 8;
    for frame in 0..COPIES {
        for (b, data) in contents.iter().enumerate() {
            put_u64(&mut memory, (frame * buffers + b) * 8, base + at as u64);
            memory[at..at + data.len()].copy_from_slice(data);
            at += data.len();
        }
    }
    for (i, r) in references.iter().enumerate() {
        put_u64(&mut memory, textures_at + i * 8, *r);
    }
    for p in &shader.params {
        if let Param::Sampler { index, sampler, .. } = p {
            memory[samplers_at + *index as usize] = *sampler as u8;
        }
    }
    let placed = out.add(&memory);
    debug_assert_eq!(placed, base);
    [base, base + textures_at as u64, base + samplers_at as u64]
}

/// The texture references of the shader's slots, 0 for a slot without texture.
fn texture_references(out: &mut Out, shader: &Shader, slots: usize) -> Vec<u64> {
    let mut references = vec![0u64; slots];
    for p in &shader.params {
        if let Param::Texture { index, texture: Some(texture), .. } = p {
            references[*index as usize] = texture_reference(out, texture);
        }
    }
    references
}

fn parameter_table(out: &mut Out, shader: &Shader, c: &Counts) -> u64 {
    let mut table = vec![0u8; 8 + shader.params.len() * 8];
    table[0] = shader.buffer_sizes.len() as u8;
    table[1] = c.textures as u8;
    table[3] = c.samplers as u8;
    put_u32(&mut table, 4, shader.params.len() as u32);
    let mut ordered: Vec<&Param> = shader.params.iter().collect();
    ordered.sort_by_key(|p| match p {
        Param::Texture { .. } => 0,
        Param::Sampler { .. } => 1,
        Param::Constant { .. } => 2,
    });
    for (i, p) in ordered.into_iter().enumerate() {
        let at = 8 + i * 8;
        put_u32(&mut table, at, name_hash(p.name()));
        match p {
            Param::Texture { index, .. } => put_u32(&mut table, at + 4, index * 4),
            Param::Sampler { index, .. } => put_u32(&mut table, at + 4, 2 + index * 4),
            Param::Constant { buffer, offset, length, .. } => {
                // The buffer in bits 2 and up, the offset from bit 8, the length (in 16ths) from bit 16.
                put_u32(&mut table, at + 4, 3 | buffer << 2 | offset << 8 | (length * 16) << 16);
            }
        }
    }
    out.add(&table)
}

fn write_shader(out: &mut Out, shader: &Shader) -> Result<u64, ResourceError> {
    let c = counts(shader)?;
    let references = texture_references(out, shader, c.textures);
    let [buffers, textures, samplers] = parameter_memory(out, shader, &c, &references);
    let table = parameter_table(out, shader, &c);
    let mut data = vec![0u8; 0x40];
    put_u32(&mut data, 0x00, name_hash(&shader.name));
    put_u32(&mut data, 0x04, 0x6D65_7461);
    put_u64(&mut data, 0x08, buffers);
    put_u64(&mut data, 0x10, textures);
    put_u64(&mut data, 0x18, samplers);
    put_u64(&mut data, 0x20, table);
    let bucket = shader.draw_bucket.min(7);
    data[0x39] = bucket as u8;
    let size = (samplers - buffers) as usize + c.samplers;
    put_u16(&mut data, 0x3A, size.min(0xFFFF) as u16);
    data[0x3C] = 1 << bucket;
    data[0x3D] = 0xFF;
    Ok(out.add(&data))
}

fn write_shader_group(out: &mut Out, shaders: &[Shader]) -> Result<u64, ResourceError> {
    let mut pointers = Vec::new();
    for shader in shaders {
        pointers.push(write_shader(out, shader)?);
    }
    let mut list = vec![0u8; (pointers.len() * 8).next_multiple_of(16).max(16)];
    pointers.iter().enumerate().for_each(|(i, p)| put_u64(&mut list, i * 8, *p));
    let mut group = vec![0u8; 0x40];
    put_u64(&mut group, 0x10, out.add(&list));
    put_u16(&mut group, 0x18, pointers.len() as u16);
    put_u16(&mut group, 0x1A, pointers.len() as u16);
    Ok(out.add(&group))
}

/// A buffer object, which the game fills in when it loads the buffer.
fn buffer_object(out: &mut Out) -> u64 {
    let mut data = vec![0u8; 0x20];
    put_u32(&mut data, 0x00, 0x4091_0080);
    put_u32(&mut data, 0x04, 1);
    put_u32(&mut data, 0x10, 0x104);
    put_u32(&mut data, 0x18, 5);
    out.add(&data)
}

fn declaration(out: &mut Out, streams: &[Stream], vertices: usize) -> u64 {
    let (offsets, sizes, formats, stride) = declaration_fields(streams);
    let mut data = vec![0u8; 0x140];
    for (slot, offset) in offsets.iter().enumerate() {
        put_u32(&mut data, slot * 4, *offset);
    }
    data[208..260].copy_from_slice(&sizes);
    data[260..312].copy_from_slice(&formats);
    put_u64(&mut data, 0x138, ((vertices as u64 * 4) << 8) | ((stride as u64 / 4) << 4) | 1);
    out.add(&data)
}

type BoxCorners = ([f32; 3], [f32; 3]);

/// A skinned model's vertices have weights and indices, and the indices with a
/// weight are places in its bone list; a model that is not skinned has neither.
fn check_skin(g: &Geometry, bones: usize) -> Result<(), ResourceError> {
    let has = |letter| g.layout.iter().any(|e| e.letter == letter);
    if bones == 0 {
        return if has('W') || has('I') {
            Err(bad("a model without HasSkin has blend weights or indices"))
        } else {
            Ok(())
        };
    }
    if !has('W') || !has('I') {
        return Err(bad("a skinned model has vertices without blend weights (W) or indices (I)"));
    }
    // The values of the first W and I, then of the second ones, at their places in a vertex.
    let places = |letter| {
        let mut at = 0;
        let mut found = Vec::new();
        for e in &g.layout {
            if e.letter == letter {
                found.push(at);
            }
            at += super::vertex_layout_values(*e);
        }
        found
    };
    for (w, i) in places('W').into_iter().zip(places('I')) {
        for vertex in g.values.chunks_exact(g.stride()) {
            if (0..4).any(|k| vertex[w + k] > 0.0 && vertex[i + k] as usize >= bones) {
                return Err(bad(format!("a vertex moves with a bone past the {bones} of BoneMapping")));
            }
        }
    }
    Ok(())
}

fn write_geometry(out: &mut Out, g: &Geometry, bones: usize) -> Result<(u64, BoxCorners), ResourceError> {
    let (count, stride) = (g.vertex_count(), g.stride());
    if count == 0 || g.indices.is_empty() || !g.indices.len().is_multiple_of(3) {
        return Err(bad("a geometry has no triangles"));
    }
    if count > MAX_VERTICES || g.indices.iter().any(|&i| i as usize >= count) {
        return Err(bad(format!(
            "a geometry has {count} vertices and indices past them (at most {MAX_VERTICES} fit one geometry)"
        )));
    }
    let streams = streams(g).map_err(bad)?;
    check_skin(g, bones)?;
    let data: Vec<u8> = streams.iter().flat_map(|s| s.data.iter().copied()).collect();
    let vertex_data = out.add(&data);
    let index_data: Vec<u8> = g.indices.iter().flat_map(|&i| (i as u16).to_le_bytes()).collect();
    let index_data = out.add(&index_data);
    let declaration = declaration(out, &streams, count);
    let size: usize = streams.iter().map(|s| usize::from(s.size)).sum();
    let mut vb = vec![0u8; 0x40];
    put_u32(&mut vb, 0x00, 0x4091_2400);
    put_u32(&mut vb, 0x04, 1);
    put_u32(&mut vb, 0x08, count as u32);
    put_u32(&mut vb, 0x0C, size as u32);
    put_u32(&mut vb, 0x10, 0x0020_9000);
    put_u64(&mut vb, 0x18, vertex_data);
    put_u64(&mut vb, 0x30, buffer_object(out));
    put_u64(&mut vb, 0x38, declaration);
    let mut ib = vec![0u8; 0x40];
    put_u32(&mut ib, 0x00, 0x4091_23E0);
    put_u32(&mut ib, 0x04, 1);
    put_u32(&mut ib, 0x08, g.indices.len() as u32);
    put_u32(&mut ib, 0x0C, 2);
    put_u32(&mut ib, 0x10, 0x0020_A000);
    put_u64(&mut ib, 0x18, index_data);
    put_u64(&mut ib, 0x30, buffer_object(out));
    let mut geometry = vec![0u8; 0x40];
    put_u64(&mut geometry, 0x08, out.add(&vb));
    put_u64(&mut geometry, 0x10, out.add(&ib));
    put_u32(&mut geometry, 0x2C, bones as u32);
    debug_assert!(stride > 0);
    Ok((out.add(&geometry), geometry_bounds(g, &streams)))
}

/// The box around a geometry's positions.
fn geometry_bounds(g: &Geometry, streams: &[Stream]) -> BoxCorners {
    if let Some(bounds) = g.bounds {
        return bounds;
    }
    let positions = streams.iter().find(|s| s.slot == 0).map(|s| s.data.as_slice()).unwrap_or(&[]);
    let (mut min, mut max) = ([f32::MAX; 3], [f32::MIN; 3]);
    for v in positions.chunks(12).filter(|v| v.len() == 12) {
        for k in 0..3 {
            let x = f32::from_le_bytes(v[k * 4..k * 4 + 4].try_into().unwrap_or_default());
            min[k] = min[k].min(x);
            max[k] = max[k].max(x);
        }
    }
    (min, max)
}

/// Writes a box as the game stores it: min, `w` = min x, max, `w` = max x.
fn put_box(d: &mut [u8], at: usize, (min, max): ([f32; 3], [f32; 3])) {
    for k in 0..3 {
        put_f32(d, at + k * 4, min[k]);
        put_f32(d, at + 16 + k * 4, max[k]);
    }
    put_f32(d, at + 12, min[0]);
    put_f32(d, at + 28, max[0]);
}

fn union(boxes: &[([f32; 3], [f32; 3])]) -> ([f32; 3], [f32; 3]) {
    let mut all = ([f32::MAX; 3], [f32::MIN; 3]);
    for (min, max) in boxes {
        for k in 0..3 {
            all.0[k] = all.0[k].min(min[k]);
            all.1[k] = all.1[k].max(max[k]);
        }
    }
    all
}

/// A model with its geometries; gives the model's address.
fn write_model(out: &mut Out, model: &Model, shaders: usize) -> Result<u64, ResourceError> {
    let n = model.geometries.len();
    if n == 0 {
        return Err(bad("a model has no geometry"));
    }
    let mut pointers = vec![0u8; (8 * n).max(16)];
    let mut boxes = vec![0u8; 32 * if n > 1 { n + 1 } else { 1 }];
    let mut mapping = vec![0u8; (2 * n).div_ceil(16) * 16];
    let mut written = Vec::new();
    for (i, g) in model.geometries.iter().enumerate() {
        if usize::from(g.shader) >= shaders {
            return Err(bad(format!("a geometry uses shader {}, the drawable has {shaders}", g.shader)));
        }
        let (geometry, bounds) = write_geometry(out, g, model.bones.len())?;
        put_u64(&mut pointers, i * 8, geometry);
        put_u16(&mut mapping, i * 2, g.shader);
        put_box(&mut boxes, 32 * (i + usize::from(n > 1)), bounds);
        written.push(bounds);
    }
    if n > 1 {
        put_box(&mut boxes, 0, model.bounds.unwrap_or_else(|| union(&written)));
    }
    let mut data = vec![0u8; 0x40];
    put_u32(&mut data, 0x00, 0x4061_0A98);
    put_u32(&mut data, 0x04, 1);
    put_u64(&mut data, 0x08, out.add(&pointers));
    put_u16(&mut data, 0x10, n as u16);
    put_u16(&mut data, 0x12, n as u16);
    put_u64(&mut data, 0x18, out.add(&boxes));
    put_u64(&mut data, 0x20, out.add(&mapping));
    data[0x34] = 0xFF;
    put_u16(&mut data, 0x36, n as u16);
    if !model.bones.is_empty() {
        // The binding: how many bones, and that the model is skinned.
        let count = u8::try_from(model.bones.len()).map_err(|_| bad("a model moves with more than 255 bones"))?;
        let mut tags = vec![0u8; (2 * model.bones.len()).next_multiple_of(16)];
        model.bones.iter().enumerate().for_each(|(i, &t)| put_u16(&mut tags, i * 2, t));
        put_u64(&mut data, 0x28, out.add(&tags));
        put_u32(&mut data, 0x30, u32::from(count) | 0x100);
        data[0x35] = 1;
    }
    Ok(out.add(&data))
}

/// A list of the models of one level; gives its address.
fn write_level(out: &mut Out, models: &[Model], shaders: usize) -> Result<u64, ResourceError> {
    let mut pointers = vec![0u8; (8 * models.len()).max(16)];
    for (i, m) in models.iter().enumerate() {
        put_u64(&mut pointers, i * 8, write_model(out, m, shaders)?);
    }
    let mut list = vec![0u8; 16];
    put_u64(&mut list, 0, out.add(&pointers));
    put_u16(&mut list, 8, models.len() as u16);
    put_u16(&mut list, 10, models.len() as u16);
    Ok(out.add(&list))
}

fn write_root(root: &mut [u8], d: &Drawable, lists: &[Option<u64>; 4], (group, pages, name): (u64, u64, u64)) {
    put_u64(root, 0x08, pages);
    put_u64(root, 0xA8, name);
    put_u64(root, 0x10, group);
    for k in 0..3 {
        put_f32(root, 0x20 + k * 4, d.sphere.0[k]);
        put_f32(root, 0x30 + k * 4, d.bounds.0[k]);
        put_f32(root, 0x40 + k * 4, d.bounds.1[k]);
    }
    put_f32(root, 0x2C, d.sphere.1);
    let flags = d.flags.iter().flatten().next().copied().unwrap_or(0);
    for (k, list) in lists.iter().enumerate() {
        if let Some(list) = *list {
            put_u64(root, 0x50 + k * 8, list);
            put_u32(root, 0x80 + k * 4, 0xFF00 | d.flags[k].unwrap_or(flags));
        }
        put_f32(root, 0x70 + k * 4, d.distances[k].unwrap_or(NO_LOD_DISTANCE));
    }
}

/// The size to fill a system segment of `len` bytes up to, so that it is one page.
fn one_page(len: usize) -> usize {
    if len <= PAGE { len.next_multiple_of(16) } else { len.next_multiple_of(PAGE) }
}

/// A Red Dead Redemption 2 drawable (resource version 162) as `drawable` describes it.
pub fn build_ydr_rdr2(drawable: &Drawable) -> Result<Resource, ResourceError> {
    let mut out = Out::new();
    write_drawable(&mut out, drawable)?;
    Ok(out.finish())
}

/// Appends a drawable (its root, shaders and models) to `out` and returns the
/// address of its root. The first drawable of an empty `out` is the root of a
/// `.ydr`; a dictionary or a fragment writes several.
pub(super) fn write_drawable(out: &mut Out, drawable: &Drawable) -> Result<u64, ResourceError> {
    if drawable.lods.iter().all(Vec::is_empty) {
        return Err(bad("the drawable has no model in any detail level"));
    }
    if drawable.shaders.is_empty() {
        return Err(bad("the drawable has no shaders"));
    }
    let at = out.add(&[0u8; ROOT_SIZE]);
    let group = write_shader_group(out, &drawable.shaders)?;
    let mut lists = [None; 4];
    for (k, models) in drawable.lods.iter().enumerate().filter(|(_, m)| !m.is_empty()) {
        lists[k] = Some(write_level(out, models, drawable.shaders.len())?);
    }
    let mut pages = vec![0u8; 0x30];
    pages[8] = 1;
    let pages = out.add(&pages);
    let mut root = vec![0u8; ROOT_SIZE];
    let name = out.string(&drawable.name);
    write_root(&mut root, drawable, &lists, (group, pages, name));
    out.patch(at, &root);
    Ok(at)
}
