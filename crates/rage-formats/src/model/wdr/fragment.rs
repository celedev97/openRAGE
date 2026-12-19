//! GTA IV fragments (`.wft`): the main drawable and the children with
//! meshes of their own.

use rage_resource::{Resource, ResourceError};

use super::pieces::is_skinned;
use super::{name_at, ptr, read_drawable, read_drawable_on, valid};
use crate::drawable::{Drawable, Fragment, FragmentChild, bad};

/// The name a fragment keeps for itself (`pack:/admiral` → `admiral`).
pub fn fragment_name(res: &Resource) -> Option<String> {
    let n = name_at(res, ptr(res, Resource::ROOT + 0xB0).ok()?)?;
    Some(n.strip_prefix("pack:/").unwrap_or(&n).to_owned())
}

/// The collision bound of a fragment (`0xEC`, usually a composite with one
/// part per breakable or moving piece), read with [`crate::wbn::parse_bound`].
pub fn fragment_bound(res: &Resource) -> Option<u64> {
    let at = ptr(res, Resource::ROOT + 0xEC).ok()?;
    (valid(res, at) && matches!(res.u8(at + 0x04).ok()?, 0 | 1 | 3 | 4 | 10 | 12)).then_some(at)
}

/// Where a child has the drawable it is drawn with, and the one it is drawn
/// with once damaged.
const WHOLE: u64 = 0x90;
const DAMAGED: u64 = 0x94;

/// A `.wft` file: the main drawable and the children that have meshes of
/// their own (vehicle wheels, …), attached to bones of the main skeleton.
pub fn parse_wft(res: &Resource) -> Result<Fragment, ResourceError> {
    let mut fragment = Fragment { drawable: read_wft_main(res)?, ..Default::default() };
    fragment.children = read_wft_children(res, WHOLE, &fragment.drawable)?;
    Ok(fragment)
}

/// What the children of a `.wft` file look like once they are damaged (a
/// dented petrol can); `main` is the file's main drawable. Few have that.
pub fn parse_wft_damaged(res: &Resource, main: &Drawable) -> Result<Vec<FragmentChild>, ResourceError> {
    read_wft_children(res, DAMAGED, main)
}

fn read_wft_children(res: &Resource, field: u64, main: &Drawable) -> Result<Vec<FragmentChild>, ResourceError> {
    let list = ptr(res, Resource::ROOT + 0xD4)?;
    let mut out = Vec::new();
    if !valid(res, list) {
        return Ok(out);
    }
    let named = !is_skinned(res, ptr(res, Resource::ROOT + 0xB4)?)?;
    for i in 0..u64::from(res.u8(Resource::ROOT + 0x1F3)?) {
        let child = ptr(res, list + i * 4)?;
        out.extend(read_wft_child(res, child, field, main, named)?);
    }
    Ok(out)
}

/// The main drawable of a fragment, with the fragment's name.
fn read_wft_main(res: &Resource) -> Result<Drawable, ResourceError> {
    let main = ptr(res, Resource::ROOT + 0xB4)?;
    if !valid(res, main) {
        return Err(bad("fragment without a drawable"));
    }
    let mut drawable = read_drawable(res, main)?;
    drawable.name = fragment_name(res).unwrap_or_default();
    Ok(drawable)
}

/// The child at `c`, if it has a drawable with meshes at `field`; on the bone
/// of `main`'s skeleton it names.
fn read_wft_child(
    res: &Resource,
    c: u64,
    field: u64,
    main: &Drawable,
    named: bool,
) -> Result<Option<FragmentChild>, ResourceError> {
    if !valid(res, c) {
        return Ok(None);
    }
    let d = ptr(res, c + field)?;
    if !valid(res, d) {
        return Ok(None);
    }
    let bone = res.u16(c + 0x0E)? as usize;
    let mut drawable = read_drawable_on(res, d, Some(bone), named)?;
    if drawable.meshes.is_empty() {
        return Ok(None);
    }
    // Children (wheels) use the main drawable's shaders.
    if drawable.shaders.is_empty() {
        drawable.shaders = main.shaders.clone();
        drawable.textures = main.textures.clone();
    }
    let tag = main.skeleton.as_ref().and_then(|s| s.bones.get(bone)).map_or(0, |b| b.tag);
    Ok(Some(FragmentChild { bone_tag: tag, drawable }))
}
