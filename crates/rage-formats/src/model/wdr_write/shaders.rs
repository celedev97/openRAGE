//! The shaders meshes are drawn with, and copies of them for materials with a
//! texture of their own.

use rage_resource::rsc5::{At, Block, Rsc5Editor};
use rage_resource::{Resource, ResourceError};

use super::{bad, put_u16, put_u32};
use crate::drawable::param;
use crate::model::wdr::{pointer_list, ptr};
use crate::ytd::gta4_texture_name;

const SHADER_SIZE: usize = 0x60;
const REFERENCE_SIZE: usize = 0x20;
/// Parameter type of a texture.
const TEXTURE: u8 = 0;

/// A texture parameter of a shader.
struct TextureParameter {
    index: u64,
    hash: u32,
    /// What it points at: a reference by name, or a texture inside the model (0: none).
    texture: u64,
}

fn texture_parameters(res: &Resource, shader: u64) -> Result<Vec<TextureParameter>, ResourceError> {
    let (pointers, types, hashes) = (ptr(res, shader + 0x14)?, ptr(res, shader + 0x24)?, ptr(res, shader + 0x34)?);
    let mut out = Vec::new();
    for index in 0..u64::from(res.u32(shader + 0x1C)?) {
        if res.u8(types + index)? == TEXTURE {
            let (hash, texture) = (res.u32(hashes + index * 4)?, ptr(res, pointers + index * 4)?);
            out.push(TextureParameter { index, hash, texture });
        }
    }
    Ok(out)
}

/// The parameter that holds the colour texture of a shader, if it has one set.
fn colour_parameter(res: &Resource, shader: u64) -> Result<Option<TextureParameter>, ResourceError> {
    let mut all = texture_parameters(res, shader)?;
    let found = param::BASE.iter().find_map(|h| all.iter().position(|p| p.hash == *h && p.texture != 0));
    Ok(found.map(|k| all.swap_remove(k)))
}

/// The name of the colour texture of the shader at `shader`, if it has one.
pub(super) fn colour_texture(res: &Resource, shader: u64) -> Result<Option<String>, ResourceError> {
    let Some(p) = colour_parameter(res, shader)? else { return Ok(None) };
    Ok(Some(gta4_texture_name(&res.string(ptr(res, p.texture + 0x14)?)?).to_owned()))
}

/// What a copied shader shows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Bind {
    /// A texture inside the model.
    Inside(u64),
    /// One the game finds by its name.
    Named(String),
}

/// The shader group of a drawable and what is added to it.
pub(super) struct Group<'a> {
    /// The template.
    res: &'a Resource,
    pub(super) at: u64,
    shaders: Vec<u64>,
    /// The textures inside the model.
    inside: Vec<u64>,
    added: Vec<(u16, Bind, Block)>,
}

impl<'a> Group<'a> {
    pub(super) fn read(res: &'a Resource, at: u64) -> Result<Self, ResourceError> {
        if at == 0 {
            return Err(bad("the model has no shaders"));
        }
        let dictionary = ptr(res, at + 0x04)?;
        let inside = if dictionary != 0 { pointer_list(res, dictionary + 0x18)? } else { Vec::new() };
        Ok(Self { res, at, shaders: pointer_list(res, at + 0x08)?, inside, added: Vec::new() })
    }

    pub(super) fn shader(&self, index: u16) -> Result<u64, ResourceError> {
        self.shaders
            .get(index as usize)
            .copied()
            .filter(|s| *s != 0)
            .ok_or_else(|| bad(format!("the model has no shader {index}")))
    }

    /// The index of shader `index` showing `bind`: itself if it does already, else a copy.
    pub(super) fn bound(&mut self, e: &mut Rsc5Editor, index: u16, bind: Bind) -> Result<u16, ResourceError> {
        let shader = self.shader(index)?;
        let Some(colour) = colour_parameter(self.res, shader)? else {
            return Err(bad(format!("shader {index} takes no colour texture")));
        };
        let shows = match &bind {
            Bind::Inside(texture) => colour.texture == *texture,
            Bind::Named(name) => colour_texture(self.res, shader)?.is_some_and(|n| n.eq_ignore_ascii_case(name)),
        };
        if shows {
            return Ok(index);
        }
        let first = self.shaders.len();
        if let Some(k) = self.added.iter().position(|(i, b, _)| (*i, b) == (index, &bind)) {
            return Ok((first + k) as u16);
        }
        let copy = self.copy(e, shader, colour.index, &bind)?;
        self.added.push((index, bind, copy));
        u16::try_from(first + self.added.len() - 1).map_err(|_| bad("too many shaders"))
    }

    /// A copy of the shader at `shader`. Nothing is shared between shaders
    /// but textures inside the model, so everything else is copied.
    fn copy(&self, e: &mut Rsc5Editor, shader: u64, colour: u64, bind: &Bind) -> Result<Block, ResourceError> {
        let res = self.res;
        let copy = e.add_system(res.bytes(shader, SHADER_SIZE)?.to_vec());
        // One block holds the parameters' pointers, types, names and values.
        let (start, size) = (ptr(res, shader + 0x14)?, res.u32(shader + 0x20)? as u64);
        let into = |p: u64| {
            let inside = p >= start && p < start + size;
            inside.then(|| (p - start) as usize).ok_or_else(|| bad("a shader of an unknown layout cannot be copied"))
        };
        let block = e.add_system(res.bytes(start, size as usize)?.to_vec());
        for field in [0x14, 0x24, 0x34] {
            e.point_into(At::In(copy, field), block, into(ptr(res, shader + field as u64)?)?);
        }
        for field in [0x44, 0x48] {
            let name = ptr(res, shader + field as u64)?;
            if name != 0 {
                let name = add_name(e, &res.string(name)?);
                e.point(At::In(copy, field), name);
            }
        }
        let types = ptr(res, shader + 0x24)?;
        for k in 0..u64::from(res.u32(shader + 0x1C)?) {
            let value = ptr(res, start + k * 4)?;
            let at = At::In(block, k as usize * 4);
            if value == 0 {
                continue;
            }
            if res.u8(types + k)? != TEXTURE {
                e.point_into(at, block, into(value)?);
            } else if k != colour {
                self.keep_texture(e, at, value)?;
            } else {
                self.bind(e, at, value, bind)?;
            }
        }
        Ok(copy)
    }

    /// A texture the copy has like its original.
    fn keep_texture(&self, e: &mut Rsc5Editor, at: At, texture: u64) -> Result<(), ResourceError> {
        if self.inside.contains(&texture) {
            return use_inside(e, at, texture);
        }
        let name = self.res.string(ptr(self.res, texture + 0x14)?)?;
        add_reference(e, at, texture, &name)
    }

    /// The colour texture of the copy; `old` is its original's.
    fn bind(&self, e: &mut Rsc5Editor, at: At, old: u64, bind: &Bind) -> Result<(), ResourceError> {
        match bind {
            Bind::Inside(texture) => use_inside(e, at, *texture),
            Bind::Named(name) => add_reference(e, at, old, name),
        }
    }

    /// Writes the group's lists with the added shaders.
    pub(super) fn finish(self, e: &mut Rsc5Editor) -> Result<(), ResourceError> {
        if self.added.is_empty() {
            return Ok(());
        }
        let count = self.shaders.len() + self.added.len();
        let mut list: Vec<u8> = self.shaders.iter().flat_map(|s| (*s as u32).to_le_bytes()).collect();
        list.resize(count * 4, 0);
        let list = e.add_system(list);
        for (k, (_, _, copy)) in self.added.iter().enumerate() {
            e.point(At::In(list, (self.shaders.len() + k) * 4), *copy);
        }
        point_list(e, self.at + 0x08, list, count)?;
        // Two further lists with a number per shader: its vertices' components, and its place.
        for field in [0x40, 0x48] {
            let old = pointer_list(self.res, self.at + field)?;
            if old.is_empty() {
                continue;
            }
            if old.len() != self.shaders.len() {
                return Err(bad("the model's shader lists differ in length"));
            }
            let added = self.added.iter().map(|(i, _, _)| old[*i as usize]);
            let numbers = old.iter().copied().chain(added).flat_map(|n| (n as u32).to_le_bytes()).collect();
            let numbers = e.add_system(numbers);
            point_list(e, self.at + field, numbers, count)?;
        }
        Ok(())
    }
}

/// Points the list header at `header` to `list` with `count` entries.
fn point_list(e: &mut Rsc5Editor, header: u64, list: Block, count: usize) -> Result<(), ResourceError> {
    let count = u16::try_from(count).map_err(|_| bad("too many shaders"))?;
    let counts = e.resource.bytes_mut(header + 4, 4)?;
    put_u16(counts, 0, count);
    put_u16(counts, 2, count);
    e.point(At::Kept(header), list);
    Ok(())
}

fn add_name(e: &mut Rsc5Editor, name: &str) -> Block {
    e.add_system(format!("{name}\0").into_bytes())
}

/// Points at a texture inside the model, which counts who uses it.
fn use_inside(e: &mut Rsc5Editor, at: At, texture: u64) -> Result<(), ResourceError> {
    let users = e.resource.u16(texture + 0x0A)?;
    put_u16(e.resource.bytes_mut(texture + 0x0A, 2)?, 0, users.saturating_add(1));
    let At::In(block, offset) = at else { return Err(bad("a texture is bound to an added shader only")) };
    e.set_u32(block, offset, texture as u32);
    Ok(())
}

/// Points at a new reference to the texture `name`; `like` is the texture its original had there.
fn add_reference(e: &mut Rsc5Editor, at: At, like: u64, name: &str) -> Result<(), ResourceError> {
    let mut reference = vec![0u8; REFERENCE_SIZE];
    reference[..4].copy_from_slice(e.resource.bytes(like, 4)?);
    put_u32(&mut reference, 0x08, 0x0001_0002);
    let reference = e.add_system(reference);
    let name = add_name(e, name);
    e.point(At::In(reference, 0x14), name);
    e.point(at, reference);
    Ok(())
}
