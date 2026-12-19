//! The children of a fragment's first physics level that have a model of
//! their own (a vehicle's wheels).

use rage_resource::{Resource, ResourceError};

use super::is_fragment;
use crate::drawable::first_physics_lod;

/// (drawable, bone tag) of every fragment child with a model, each drawable once.
pub(super) fn child_drawables(res: &Resource) -> Result<Vec<(u64, u16)>, ResourceError> {
    if !is_fragment(res) {
        return Ok(Vec::new());
    }
    let Some(lod) = first_physics_lod(res)? else { return Ok(Vec::new()) };
    let mut out: Vec<(u64, u16)> = Vec::new();
    for_each_child(res, lod, |child| add_child_drawable(res, child, &mut out))?;
    Ok(out)
}

/// Adds the drawable of a fragment child and its bone tag to `out`, if it
/// has a model that is not there yet.
fn add_child_drawable(res: &Resource, child: u64, out: &mut Vec<(u64, u16)>) -> Result<(), ResourceError> {
    if let Some(drawable) = child_model(res, child)?
        && !out.iter().any(|(d, _)| *d == drawable)
    {
        out.push((drawable, res.u16(child + 0x12)?));
    }
    Ok(())
}

/// The bone tags of every child of a fragment that has a model, also those
/// sharing a model (the four wheels share one).
pub(super) fn fragment_child_tags(template: &Resource) -> Result<Vec<u16>, ResourceError> {
    let Some(lod) = first_physics_lod(template)? else { return Ok(Vec::new()) };
    let mut tags = Vec::new();
    for_each_child(template, lod, |child| {
        tags.extend(child_tag(template, child)?);
        Ok(())
    })?;
    Ok(tags)
}

/// Calls `f` with the pointer of every child of the physics level at `lod`,
/// in order (0 for an empty one).
fn for_each_child(
    res: &Resource,
    lod: u64,
    mut f: impl FnMut(u64) -> Result<(), ResourceError>,
) -> Result<(), ResourceError> {
    let list = res.u64(lod + 0xD0)?;
    for i in 0..res.u8(lod + 0x11E)? as u64 {
        f(res.u64(list + i * 8)?)?;
    }
    Ok(())
}

/// The drawable of a fragment child, if it has a model.
fn child_model(template: &Resource, child: u64) -> Result<Option<u64>, ResourceError> {
    if child == 0 {
        return Ok(None);
    }
    let drawable = template.u64(child + 0xA0)?;
    if drawable == 0 || template.u64(drawable + 0x50)? == 0 {
        return Ok(None);
    }
    Ok(Some(drawable))
}

/// The bone tag of a fragment child, if it has a model.
fn child_tag(template: &Resource, child: u64) -> Result<Option<u16>, ResourceError> {
    match child_model(template, child)? {
        Some(_) => template.u16(child + 0x12).map(Some),
        None => Ok(None),
    }
}
