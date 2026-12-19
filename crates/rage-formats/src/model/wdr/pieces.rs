//! Where the rigid pieces of a drawable are.
//!
//! Every model of a drawable that is not skinned sits on a bone (byte `0x17`)
//! and its vertices are in that bone's space: the planks of a scaffold, gulls
//! over a dock. The model of a fragment's child is drawn on the child's bone
//! and can have further pieces on bones below it. Vehicles, whose body is
//! skinned, are the exception: there the byte only counts the pieces with
//! meshes (a helicopter's still and turning rotor), which are all in the
//! child's space.

use rage_resource::{Resource, ResourceError};

use super::{pointer_list, ptr, valid};
use crate::drawable::{Mesh, Skeleton};
use crate::math::{self, Mat4};

/// How the pieces of a drawable are placed.
#[derive(Debug, Clone, Default)]
pub(in crate::model) struct Pieces {
    world: Vec<Mat4>,
    /// The bone of the fragment child the drawable belongs to.
    child: Option<usize>,
    /// Whether the pieces name bones of the skeleton (no vehicle).
    named: bool,
}

impl Pieces {
    pub(in crate::model) fn new(skeleton: Option<&Skeleton>, child: Option<usize>, named: bool) -> Self {
        Self { world: skeleton.map(Skeleton::world_transforms).unwrap_or_default(), child, named }
    }

    /// The skeleton bone of piece `nth` of a detail level, whose model has `number` at `0x17`.
    pub(in crate::model) fn bone(&self, number: u8, nth: usize) -> usize {
        if self.named { number.into() } else { self.child.unwrap_or(0) + nth }
    }

    /// From the space of the piece to the drawable's (the model's, for a
    /// fragment child its bone's); `None` where they are the same.
    pub(in crate::model) fn place(&self, number: u8) -> Option<Mat4> {
        let own = self.child.unwrap_or(0);
        let bone = usize::from(number);
        if !self.named || bone == own {
            return None;
        }
        let to_model = *self.world.get(bone)?;
        match self.child {
            None => Some(to_model),
            Some(child) => Some(math::mul(&math::inverse_affine(self.world.get(child)?), &to_model)),
        }
    }

    /// Moves a mesh of piece `number` into the drawable's space. Outside of
    /// fragment children it is bound to its bone, so that animations move it.
    pub(super) fn put(&self, mesh: &mut Mesh, number: u8) {
        let Some(to) = self.place(number) else { return };
        mesh.positions.iter_mut().for_each(|p| *p = math::transform_point(&to, *p));
        mesh.normals.iter_mut().for_each(|n| *n = math::transform_dir(&to, *n));
        if self.child.is_none() {
            mesh.bone_indices = vec![[number.into(), 0, 0, 0]; mesh.positions.len()];
            mesh.bone_weights = vec![[1.0, 0.0, 0.0, 0.0]; mesh.positions.len()];
        }
    }
}

/// Whether the drawable at `root` has a skinned model.
pub(in crate::model) fn is_skinned(res: &Resource, root: u64) -> Result<bool, ResourceError> {
    for level in 0..4 {
        let header = ptr(res, root + 0x40 + level * 4)?;
        if !valid(res, header) {
            continue;
        }
        for model in pointer_list(res, header)? {
            if model != 0 && res.u8(model + 0x15)? != 0 {
                return Ok(true);
            }
        }
    }
    Ok(false)
}
