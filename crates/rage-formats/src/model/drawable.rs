//! Drawables: the meshes of models (`.ydr`), fragments (`.yft`) and drawable
//! dictionaries (`.ydd`), for GTA V Legacy and Enhanced.
//!
//! Layout (shared by both versions unless noted):
//! * drawable: `0x10` shader group, `0x50..0x70` model lists for the four LODs
//!   (high, medium, low, very low), each a pointer-list header (pointer, count);
//! * model: `0x08` geometry pointers + count, `0x20` shader index per geometry;
//! * geometry: `0x18` vertex buffer, `0x38` index buffer;
//! * vertex buffer, Legacy: `0x08` stride, `0x10` data (else at `0x20`), `0x18` count,
//!   `0x30` declaration (component flags + 4-bit types);
//!   Enhanced: `0x08` count, `0x0C` stride, `0x18` data, `0x38` declaration
//!   (52 element slots with offsets and DXGI formats);
//! * index buffer: `0x08` count; data at `0x10` (Legacy) or `0x18` (Enhanced).
//!
//! Shaders reference textures by name; the names are resolved by the caller
//! (embedded texture dictionary, a `.ytd` next to the model, …).
//!
//! Skeletons (`0x18` of a drawable): `0x20` bones (0x50 bytes each: rotation
//! quaternion, translation, scale, parent index at `0x32`, name at `0x38`,
//! tag at `0x44`), bone count at `0x5E`. A model's skeleton binding (`0x28`)
//! says whether it is skinned (byte 1) or rigidly attached to a bone (byte 3).
//!
//! Fragments (`.yft`): main drawable at `0x30`, name at `0x58`, physics LOD
//! group at `0xF0` → LOD (`0x10`) → children (`0xD0`, count at `0x11E`); a child
//! has its bone tag at `0x12` and its drawable at `0xA0`. Vehicle wheels are
//! such children.

use rage_core::bytes::LeRead;
use rage_resource::{Resource, ResourceError};

use crate::math::{self, Mat4};
use crate::ytd::{self, TextureDictionary};

mod rdr2_fragment;

pub use rdr2_fragment::{fragment_skeleton_rdr2, parse_fragment_rdr2};

/// Resource versions of drawable resources.
pub const VERSION_YDR_LEGACY: u32 = 165;
pub const VERSION_YDR_ENHANCED: u32 = 159;
/// Older Enhanced drawable version, used by a few marker icons.
pub const VERSION_YDR_ENHANCED_OLD: u32 = 154;
pub const VERSION_YFT_LEGACY: u32 = 162;
pub const VERSION_YFT_ENHANCED: u32 = 171;

#[derive(Debug, Clone, Default)]
pub struct Mesh {
    pub positions: Vec<[f32; 3]>,
    pub normals: Vec<[f32; 3]>,
    pub uvs: Vec<[f32; 2]>,
    /// Second UV set (vehicle liveries and signs, see [`param::DIFFUSE_TEX2`]);
    /// empty if the mesh has none.
    pub uvs1: Vec<[f32; 2]>,
    pub colors: Vec<[f32; 4]>,
    /// Terrain in four layers (GTA V and VI, see [`Shader::terrain`]): how
    /// much of each layer shows at each vertex, together one; empty for
    /// other meshes.
    pub layer_weights: Vec<[f32; 4]>,
    /// GTA V terrain whose shader has a mask ([`param::LOOKUP_TEX`],
    /// [`Shader::terrain_mask`]): what the vertex says of how the layers
    /// mix — the blue and green of the second vertex colour, and how much
    /// of that counts against the mask (the alpha of the first). Mixed
    /// with the mask by [`masked_layer_weights`]; empty for other meshes.
    pub layer_blend: Vec<[f32; 3]>,
    pub indices: Vec<u32>,
    /// Index into [`Drawable::shaders`].
    pub shader: u16,
    /// Skinning: up to four bones per vertex (skeleton bone indices) and
    /// their weights; empty for meshes that are not skinned.
    pub bone_indices: Vec<[u16; 4]>,
    pub bone_weights: Vec<[f32; 4]>,
    /// RDR2 ped parts: the bone tags the blend indices stand for (index `i`
    /// is the bone tagged `bone_tags[i]` of the skeleton the part is worn
    /// on); empty when the indices are skeleton indices already.
    pub bone_tags: Vec<u16>,
    /// The same for GTA VI: hashes of the bones' names.
    pub bone_hashes: Vec<u32>,
    /// GTA VI: what shades a vertex. Red: how much of the sky it sees; alpha:
    /// how much of a decal, of dirt or of the second layer shows there.
    pub shading: Vec<[u8; 4]>,
}

#[derive(Debug, Clone, Default)]
pub struct Bone {
    pub name: String,
    pub tag: u16,
    /// Index of the parent bone, `-1` for the root.
    pub parent: i16,
    pub translation: [f32; 3],
    /// Quaternion `x, y, z, w`.
    pub rotation: [f32; 4],
    pub scale: [f32; 3],
}

#[derive(Debug, Clone, Default)]
pub struct Skeleton {
    pub bones: Vec<Bone>,
}

impl Skeleton {
    /// Model-space transform of every bone (parents applied).
    pub fn world_transforms(&self) -> Vec<Mat4> {
        let mut out: Vec<Mat4> = Vec::with_capacity(self.bones.len());
        for (i, b) in self.bones.iter().enumerate() {
            let local = math::from_trs(b.translation, b.rotation, b.scale);
            // Parents come before their children; guard against bad indices anyway.
            let world = match usize::try_from(b.parent).ok().filter(|&p| p < i) {
                Some(p) => math::mul(&out[p], &local),
                None => local,
            };
            out.push(world);
        }
        out
    }

    pub fn find_tag(&self, tag: u16) -> Option<usize> {
        self.bones.iter().position(|b| b.tag == tag)
    }

    /// The bone whose name has this hash (GTA VI's animations name bones so).
    pub fn find_hash(&self, hash: u32) -> Option<usize> {
        self.bones.iter().position(|b| rage_core::hash::joaat(&b.name) == hash)
    }

    pub fn find_name(&self, name: &str) -> Option<usize> {
        self.bones.iter().position(|b| b.name.eq_ignore_ascii_case(name))
    }
}

/// Texture parameter names (joaat), Enhanced (`…Tex`) and Legacy (`…Sampler`).
pub mod param {
    /// `DiffuseTex`: the base colour.
    pub const DIFFUSE_TEX: u32 = 0xc8e8c282;
    /// `DiffuseSampler`: the base colour (Legacy).
    pub const DIFFUSE_SAMPLER: u32 = 0xf1fe2b71;
    /// `DiffuseTex2`: a second colour layer on the second UV set (vehicle liveries and signs).
    pub const DIFFUSE_TEX2: u32 = 0x0df47048;
    /// GTA VI's far terrain: its normal map, `<cell>_slod_nm` or
    /// `<cell>_lod_<part>_nm`. The game's name for it is not known.
    pub const FAR_TERRAIN_NORMAL: u32 = 0xd7c3_8241;
    /// GTA VI: the colour of the second layer of layered shaders.
    pub const LAYER_1_TEX: u32 = 0x7d4f_12e2;
    /// GTA VI terrain: the colours of its first layer, which repeat over the
    /// ground; its base colour is a picture from above, or only wide shades
    /// (tyre marks, worn paths). Not a name of the game (`grnd`): the texture
    /// is kept under this one too. Not GTA V's `DetailSampler` (0x8dc1631c),
    /// a pattern of fine bumps, not colours.
    pub const GROUND_DETAIL_TEX: u32 = 0x6772_6e64;
    /// What the shaders of ground in several layers bind (RDR2 and GTA VI
    /// name them alike): how the layers mix, the colours of the first layer,
    /// and the colours that lie over the whole area.
    pub const GROUND: [u32; 3] = [0xc075_f9b6, 0x32b9_df09, 0x3fb7_964f];
    /// `lookuptexture` of terrain in four layers. GTA V: a mask that mixes
    /// them where the vertices let it ([`super::Mesh::layer_blend`]); GTA VI:
    /// a pattern the game's shader mixes them with, how much of each shows is
    /// in the vertices ([`super::Mesh::layer_weights`]).
    pub const LOOKUP_TEX: u32 = 0xc075_f9b6;
    /// `diffusetexture_layer0` … `_layer3`: the colours of terrain's four
    /// layers, repeated along the first UV set.
    pub const TERRAIN_LAYERS: [u32; 4] = [0xce7b_968e, 0xd883_aa9e, 0x32b9_df09, 0x3d10_f3b7];
    /// Legacy GTA V's names of the same: `TextureSampler_layer0` … `_layer3`.
    pub const TERRAIN_LAYER_SAMPLERS: [u32; 4] = [0xd52b_11df, 0x2420_afd1, 0x3193_4ab6, 0x78b7_58fd];
    /// Legacy GTA V's name of [`LOOKUP_TEX`]: `lookupSampler`.
    pub const LOOKUP_SAMPLER: u32 = 0x88cc_3d90;
    /// Not a name of the game: the four layers of terrain side by side in one
    /// picture (see [`super::Shader::terrain`]), named by [`super::terrain_atlas_name`].
    pub const TERRAIN_ATLAS: u32 = 0x6f72_6174;
    /// Not a name of the game: the colours of the whole cell a piece of GTA
    /// VI's near terrain lies in, as it looks from afar (see [`super::Shader::terrain_far`]).
    pub const TERRAIN_FAR: u32 = 0x6661_7274;
    /// Not a name of the game: what shifts the view through a pane of GTA V's
    /// `glass_displacement`, which the shader binds as its colour (see
    /// [`super::Shader::displaces_view`]).
    pub const DISPLACEMENT: u32 = 0x6469_7370;
    /// `DirtDecalMask` (see [`super::MaskDecal::Dirt`]): three numbers, not a texture.
    pub const DIRT_DECAL_MASK: u32 = 0x3e95_fa90;
    /// RDR2 `tintTexture`: the colours of a whole sector of terrain from
    /// above, which tint its four layers (`terrain_uber_4lyr…` shaders).
    pub const TERRAIN_TINT: u32 = 0x3fb7_964f;
    /// `DiffuseSampler2` (Legacy).
    pub const DIFFUSE_SAMPLER2: u32 = 0x0ad3a268;
    /// `DirtTex`, `SpecularTex`, `BumpTex`, `DamageTexture`.
    pub const DIRT_TEX: u32 = 0xa6f4cf58;
    pub const SPECULAR_TEX: u32 = 0xc6f46e79;
    pub const BUMP_TEX: u32 = 0x1e77bf4c;
    pub const DAMAGE_TEXTURE: u32 = 0xdf186a0e;
    /// Legacy: `DirtSampler`, `SpecSampler`, `BumpSampler`.
    pub const DIRT_SAMPLER: u32 = 0x7e9a27fe;
    pub const SPEC_SAMPLER: u32 = 0x608799c6;
    pub const BUMP_SAMPLER: u32 = 0x46b7c64f;

    /// `TextureSampler`: the base colour (GTA IV).
    pub const TEXTURE_SAMPLER: u32 = 0x2b5170fd;

    /// RDR2 `lyr0DiffuseTex`: the colour of the first layer of layered
    /// shaders (`standard_vehicle_2lyr`, …). With a tint palette it holds a
    /// shade (and masks) that the palette colours.
    pub const LYR0_DIFFUSE_TEX: u32 = 0x346394ea;
    /// RDR2 `TintPaletteTex`: palette colours, one column per palette slot
    /// (vertex colour blue), one row per tint.
    pub const TINT_PALETTE_TEX: u32 = 0x2c8d7182;
    /// RDR2 `vehTintPaletteTex`: vehicle colours, one row per colour
    /// (`carcols.ymt`), columns from dark to light.
    pub const VEH_TINT_PALETTE_TEX: u32 = 0x7b21acbf;

    /// GTA V `vehicle_paint6`'s camouflage pattern (name unknown; `tank_camo`
    /// on the Rhino): the colour of the body, over a worn mask in
    /// `DiffuseSampler`. Other paint shaders bind panel lines to it
    /// (`volatol_panels`, mostly see-through): not their colour.
    pub const CAMOUFLAGE: u32 = 0x0294_945c;

    /// Parameters that hold the base colour, the first bound one wins.
    pub const BASE: [u32; 4] = [DIFFUSE_TEX, DIFFUSE_SAMPLER, TEXTURE_SAMPLER, LYR0_DIFFUSE_TEX];
    /// Parameters that never hold the base colour.
    pub const NOT_BASE: [u32; 11] = [
        TINT_PALETTE_TEX,
        VEH_TINT_PALETTE_TEX,
        DIFFUSE_TEX2,
        DIFFUSE_SAMPLER2,
        DIRT_TEX,
        SPECULAR_TEX,
        BUMP_TEX,
        DAMAGE_TEXTURE,
        DIRT_SAMPLER,
        SPEC_SAMPLER,
        BUMP_SAMPLER,
    ];
}

/// A decal of GTA V whose picture is no colour (see [`Shader::decal`]).
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum MaskDecal {
    /// `decal_dirt`: its picture keeps up to three shapes (dirt, soft shadows),
    /// one per colour channel. How much of its red, green and blue is the
    /// decal's opacity (`DirtDecalMask`, mostly one of them alone); the colour
    /// is that of the vertices, mostly black.
    Dirt([f32; 3]),
    /// `decal_shadow_only`: black, as opaque as the alpha of its picture, and
    /// only from afar ([`Self::SHADOW_FROM`]), in place of the real shadow.
    FarShadow,
    /// `decal_spec_only`: only makes what it lies on shine (wet spots, stains).
    Gloss,
}

impl MaskDecal {
    /// From how many metres on [`Self::FarShadow`] shows, and from how many wholly.
    pub const SHADOW_FROM: [f32; 2] = [70.0, 90.0];

    /// How opaque dirt is where its picture has this colour (from 0 to 1).
    pub fn dirt_opacity(mask: [f32; 3], [r, g, b]: [f32; 3]) -> f32 {
        (r * mask[0] + g * mask[1] + b * mask[2]).clamp(0.0, 1.0)
    }
}

#[derive(Debug, Clone, Default)]
pub struct Shader {
    /// joaat of the shader name (e.g. `vehicle_paint1`).
    pub name_hash: u32,
    /// Names of the textures the shader uses (each once).
    pub textures: Vec<String>,
    /// Texture parameters: (parameter name hash, see [`param`]; 0 if unknown,
    /// texture name).
    pub samplers: Vec<(u32, String)>,
    /// GTA V's decals that draw something else than the colours of their
    /// picture. RDR2 has shaders of the same names, with colours.
    pub decal: Option<MaskDecal>,
}

impl Shader {
    /// Binds texture `name` to parameter `hash`; the texture is listed once.
    pub(crate) fn add_sampler(&mut self, hash: u32, name: String) {
        self.samplers.push((hash, name.clone()));
        if !self.textures.contains(&name) {
            self.textures.push(name);
        }
    }

    /// Terrain in four layers (GTA V): the picture of its layers side by side
    /// when it binds all four, by Enhanced's names or Legacy's.
    fn lay_terrain(&mut self) {
        let four = |names: [u32; 4]| {
            let [a, b, c, d] = names.map(|p| self.sampler(p));
            a.zip(b).zip(c).zip(d).map(|(((a, b), c), d)| [a, b, c, d])
        };
        let Some(layers) = four(param::TERRAIN_LAYERS).or_else(|| four(param::TERRAIN_LAYER_SAMPLERS)) else {
            return;
        };
        let atlas = terrain_atlas_name(layers);
        self.samplers.push((param::TERRAIN_ATLAS, atlas));
    }

    /// Ground in several layers (RDR2): its base colour is what lies over the
    /// whole area, not the first texture it binds, which says how the layers
    /// mix; the colours of its first layer repeat over it.
    fn lay_ground(&mut self) {
        let [mix, layer, wide] = param::GROUND;
        let Some(layer) = self.sampler(mix).and(self.sampler(layer)).map(str::to_owned) else { return };
        let base = self.sampler(wide).map_or_else(|| layer.clone(), str::to_owned);
        self.samplers.insert(0, (param::DIFFUSE_TEX, base));
        self.samplers.push((param::GROUND_DETAIL_TEX, layer));
    }

    /// GTA V's `glass_displacement` (frosted panes, lenses, ice) shifts what is
    /// seen through the glass by its `DiffuseSampler`: normals, not a colour.
    /// RDR2's shader of the same name binds a real colour there (icicles).
    fn lay_displacement(&mut self, layout_gen: Gen) {
        if layout_gen == Gen::Rdr2 || !crate::shaders::is_displacement(self.name_hash) {
            return;
        }
        if let Some(name) = self.sampler(param::DIFFUSE_SAMPLER).or_else(|| self.sampler(param::DIFFUSE_TEX)) {
            let name = name.to_owned();
            self.samplers.push((param::DISPLACEMENT, name));
        }
    }

    /// Whether what it binds as its colour only shifts the view through it
    /// ([`param::DISPLACEMENT`]).
    pub fn displaces_view(&self) -> bool {
        self.sampler(param::DISPLACEMENT).is_some()
    }

    /// Whether nothing of it shows but in how the surface below takes the light.
    pub fn only_changes_light(&self) -> bool {
        crate::shaders::only_changes_light(self.name_hash) || self.decal == Some(MaskDecal::Gloss)
    }

    /// The texture bound to a parameter.
    pub fn sampler(&self, hash: u32) -> Option<&str> {
        self.samplers.iter().find(|(h, _)| *h == hash).map(|(_, n)| n.as_str())
    }

    /// Whether nothing is drawn with this shader: it only casts shadows, or
    /// is a helper of effects that shows the game's test pattern.
    pub fn is_unseen(&self) -> bool {
        const DEFAULT: u32 = 0xe4df_46d5;
        let helper = self.name_hash == DEFAULT && self.textures.iter().any(|t| t == "givemechecker");
        helper || crate::shaders::is_unseen(self.name_hash)
    }

    /// The base colour texture: the one bound to `DiffuseTex`/`DiffuseSampler`,
    /// else the first texture that is not bound to a known other parameter
    /// and does not look like a normal/specular/… map by its name.
    ///
    /// Vehicle shaders sometimes bind a placeholder or a grime map to
    /// `DiffuseTex` (paint: `vehicle_generic_smallspecmap`, its colour comes
    /// from the paint; decals: `roof_dirt`, alpha-blended in the game): those
    /// have no base colour texture. Nor have GTA V's shaders that keep a normal
    /// map there ([`Self::only_changes_light`], [`Self::displaces_view`]).
    /// Of its [`MaskDecal`]s it is the picture that holds the shape.
    pub fn base_texture(&self) -> Option<&str> {
        if self.only_changes_light() || self.displaces_view() {
            return None;
        }
        let is_detail = |n: &str| named_like_a_map(n);
        let shader = crate::shaders::name(self.name_hash);
        let paint = shader.is_some_and(|n| n.starts_with("vehicle_paint"));
        // Paint shaders bind the game's generic stand-ins where a model has no
        // picture of its own (`vehicle_generic_worn_env1`, `blank`, nearly or
        // wholly see-through): the colour then comes from the paint.
        let stand_in = |n: &str| {
            let n = n.to_ascii_lowercase();
            paint && (n == "blank" || n.starts_with("vehicle_generic_"))
        };
        if shader.is_some_and(|n| n.starts_with("vehicle_paint6"))
            && let Some(camouflage) = self.sampler(param::CAMOUFLAGE)
            && !stand_in(camouflage)
        {
            return Some(camouflage);
        }
        if let Some(name) = param::BASE.iter().find_map(|&h| self.sampler(h)) {
            let vehicle = shader.is_some_and(|n| n.starts_with("vehicle_"));
            // `pcj_detail`, `tank_detail`: colour pictures of the parts, not detail maps.
            let placeholder = vehicle && is_detail(name) && !name.to_ascii_lowercase().ends_with("_detail");
            return (!placeholder && !stand_in(name)).then_some(name);
        }
        // A colour of another name (`DiffuseHfSampler`, `TextureSampler_layer0`, …).
        if let Some((_, name)) = self.samplers.iter().find(|(h, n)| holds_colour(*h) == Some(true) && !stand_in(n)) {
            return Some(name);
        }
        // Bound only to parameters that are known not to be the base colour
        // (e.g. a livery in `DiffuseTex2`, which uses the second UV set, or a
        // normal map in `BumpSampler2`): never taken for the colour.
        let secondary = |n: &str| {
            let mut bound = self.samplers.iter().filter(|(_, s)| s == n).peekable();
            bound.peek().is_some() && bound.all(|(h, _)| holds_colour(*h) == Some(false))
        };
        // No fallback: shaders like vehicle paint have no colour texture at all.
        self.textures.iter().find(|t| !is_detail(t) && !secondary(t)).map(String::as_str)
    }

    /// A second colour layer drawn over the base colour with its alpha, on
    /// the second UV set (vehicle liveries and signs: `DiffuseTex2`), or the
    /// second layer of GTA VI's layered shaders, on the first.
    pub fn overlay_texture(&self) -> Option<&str> {
        let overlay = self.sampler(param::DIFFUSE_TEX2).or_else(|| self.sampler(param::DIFFUSE_SAMPLER2));
        overlay.or_else(|| self.sampler(param::LAYER_1_TEX))
    }

    /// The colours repeated over ground (RDR2 terrain).
    pub fn ground_texture(&self) -> Option<&str> {
        self.sampler(param::GROUND_DETAIL_TEX)
    }

    /// Terrain in four layers (GTA V and VI): the picture of the four side by
    /// side; how much of each shows is in the vertices ([`Mesh::layer_weights`]).
    pub fn terrain(&self) -> Option<&str> {
        self.sampler(param::TERRAIN_ATLAS)
    }

    /// GTA VI's near terrain: the picture of its whole cell (512 m, north at
    /// the top) as it looks from afar. The game colours its layers further
    /// (by the vertices and by pictures, each layer as its shader says); this
    /// picture holds the outcome, so the layers are brought to its colours.
    pub fn terrain_far(&self) -> Option<&str> {
        self.terrain().and(self.sampler(param::TERRAIN_FAR))
    }

    /// RDR2 terrain in four layers (`terrain_uber_4lyr…`): the picture of a
    /// whole sector from above that tints its layers, which repeat along the
    /// second UV set; its mask ([`Self::terrain_mask`]) lies on the first and
    /// mixes them by itself ([`lookup_layer_weights`]).
    ///
    /// GTA VI's terrain binds the same parameter, but not as its colour: its
    /// base colour is its first layer, and what it binds there is the colour
    /// of the grass of its cell or a pattern of dirt. That is not this.
    pub fn terrain_tint(&self) -> Option<&str> {
        let tint = self.terrain().and(self.sampler(param::TERRAIN_TINT))?;
        (self.base_texture() == Some(tint)).then_some(tint)
    }

    /// GTA V terrain in four layers with a mask: a picture whose blue and
    /// green mix the layers like the second vertex colour, on the second UV
    /// set (the first if there is none), where the vertices let it
    /// ([`Mesh::layer_blend`]).
    pub fn terrain_mask(&self) -> Option<&str> {
        self.terrain().and(self.sampler(param::LOOKUP_TEX).or_else(|| self.sampler(param::LOOKUP_SAMPLER)))
    }
}

/// Whether a texture's name says it is a map of something other than colour
/// (normals, specular, dirt, …): `wall_n`, `wall_nm`, `brick_nrm02`, `door_spec`.
pub fn named_like_a_map(name: &str) -> bool {
    let n = name.to_ascii_lowercase();
    // A number after the kind of map: `wall_n2`, `wall_nrm_01`.
    let stem = n.trim_end_matches(|c: char| c.is_ascii_digit() || c == '_');
    const SUFFIXES: [&str; 14] = [
        "_n", "_s", "_nm", "_nrm", "_norm", "_nml", "_normal", "_spec", "_bump", "_bmp", "_dirt", "_mask", "_detail",
        "_ao",
    ];
    SUFFIXES.iter().any(|suffix| n.ends_with(suffix) || stem.ends_with(suffix))
        || n.contains("normal")
        || n.contains("spec")
        || n.contains("dirt")
        || n.contains("mud")
        || n.starts_with("detail")
}

/// Texture parameters whose names the game's files keep by hash only, beyond
/// those [`crate::openformats`] writes: RDR2's and GTA VI's, and GTA V's rarer ones.
const MORE_TEXTURE_PARAMS: &[&str] = &[
    "NormalTex",
    "NormalSampler",
    "NormalMapTex",
    "SpecularSampler",
    "SpecTex",
    "BumpTex2",
    "DetailTex2",
    "DetailNormalTex",
    "DetailBumpSampler",
    "lyr0NormalTex",
    "lyr1NormalTex",
    "lyr1DiffuseTex",
    "lyr0SpecularTex",
    "lyr1SpecularTex",
    "MaterialIdTex",
    "HeightTex",
    "HeightMapTex",
    "AmbientOcclusionTex",
    "OcclusionTex",
    "EmissiveTex",
    "EmissiveSampler",
    "WrinkleTex",
    "DiffuseSampler3",
    "DiffuseTex3",
    // Water: which way it flows, its fog and foam.
    "FlowTexture",
    "FogSampler",
    "FogTexture",
    "FoamTexture",
    // GTA V Enhanced's terrain in four layers.
    "diffusetexture_layer0",
    "diffusetexture_layer1",
    "diffusetexture_layer2",
    "diffusetexture_layer3",
    "bumptexture_layer0",
    "bumptexture_layer1",
    "bumptexture_layer2",
    "bumptexture_layer3",
    "heightMapTextureLayer0",
    "heightMapTextureLayer1",
    "heightMapTextureLayer2",
    "heightMapTextureLayer3",
    "lookuptexture",
];

/// Whether a texture parameter holds the colour of what is drawn (`true`),
/// something else (`false`: normals, specular, dirt, masks, …), as told by
/// its name; `None` where its name is not known or does not tell.
pub fn holds_colour(hash: u32) -> Option<bool> {
    use std::collections::HashMap;
    use std::sync::OnceLock;
    if param::BASE.contains(&hash) {
        return Some(true);
    }
    if param::NOT_BASE.contains(&hash) {
        return Some(false);
    }
    static NAMES: OnceLock<HashMap<u32, String>> = OnceLock::new();
    let names = NAMES.get_or_init(|| {
        let known = crate::openformats::PARAMS.iter().filter(|(_, numbers)| *numbers == 0).map(|(n, _)| *n);
        known
            .chain(MORE_TEXTURE_PARAMS.iter().copied())
            .map(|n| (rage_core::hash::joaat(n), n.to_ascii_lowercase()))
            .collect()
    });
    names.get(&hash).and_then(|name| colour_by_name(name))
}

/// [`holds_colour`] for a texture parameter of this name (lower case).
fn colour_by_name(name: &str) -> Option<bool> {
    if holds_no_colour(name) {
        return Some(false);
    }
    // Of terrain's four layers, the first is taken for the colour.
    if ["layer1", "layer2", "layer3"].iter().any(|l| name.ends_with(l)) {
        return None;
    }
    let first_layer = name == "texturesampler" || name == "texturesampler_layer0";
    (name.contains("diffuse") || first_layer || name == "platebgsampler").then_some(true)
}

/// Whether a texture parameter's name (lower case) tells it holds something
/// other than the colour: drawn over it, or normals, specular, masks, ….
fn holds_no_colour(name: &str) -> bool {
    // Of the second layer or another UV set, drawn over the colour: not it.
    let over = name.ends_with("sampler2") || name.ends_with("tex2") || name.starts_with("lyr1");
    const OTHER: [&str; 19] = [
        "bump",
        "normal",
        "spec",
        "detail",
        "dirt",
        "damage",
        "height",
        "noise",
        "mask",
        "lookup",
        "palette",
        "environment",
        "flow",
        "foam",
        "fog",
        "stipple",
        "wrinkle",
        "occlusion",
        "emissive",
    ];
    over || OTHER.iter().any(|o| name.contains(o)) || name == "materialidtex"
}

/// How much of each of RDR2 terrain's four layers shows where its mask
/// ([`Shader::terrain_tint`]) has this colour (red, green, blue, from 0 to
/// 1): red lays the second layer over the first, green the third over
/// those, blue the fourth over all; black is the first layer alone.
pub fn lookup_layer_weights([red, green, blue, ..]: [f32; 4]) -> [f32; 4] {
    let [r, g, b] = [red, green, blue].map(|v| v.clamp(0.0, 1.0));
    [(1.0 - r) * (1.0 - g) * (1.0 - b), r * (1.0 - g) * (1.0 - b), g * (1.0 - b), b]
}

/// How much of each of terrain's four layers shows: blue mixes the first
/// with the second and the third with the fourth, green those two pairs.
pub fn layer_weights(blue: f32, green: f32) -> [f32; 4] {
    let (b, g) = (blue.clamp(0.0, 1.0), green.clamp(0.0, 1.0));
    [(1.0 - b) * (1.0 - g), b * (1.0 - g), (1.0 - b) * g, b * g]
}

/// The weights of terrain's layers at a vertex ([`Mesh::layer_blend`]) with
/// its shader's mask, whose colour there is `mask` (red, green, blue, alpha):
/// the mask where the vertex gives it its place, the vertex's own blue and
/// green elsewhere.
pub fn masked_layer_weights(blend: [f32; 3], mask: [f32; 4]) -> [f32; 4] {
    let [blue, green, own] = blend;
    let own = own.clamp(0.0, 1.0);
    layer_weights(mask[2] * (1.0 - own) + blue * own, mask[1] * (1.0 - own) + green * own)
}

/// The name of the picture of four terrain layers side by side (`layers`:
/// the names of their textures, in order).
pub fn terrain_atlas_name(layers: [&str; 4]) -> String {
    format!("atlas-{}", layers.join("-"))
}

/// The names of the four layer textures of a picture named by [`terrain_atlas_name`].
pub fn terrain_atlas_layers(name: &str) -> Option<[&str; 4]> {
    let mut parts = name.strip_prefix("atlas-")?.split('-');
    let layers = [parts.next()?, parts.next()?, parts.next()?, parts.next()?];
    parts.next().is_none().then_some(layers)
}

#[derive(Debug, Clone, Default)]
pub struct Drawable {
    pub name: String,
    /// Meshes of the most detailed LOD that has any.
    pub meshes: Vec<Mesh>,
    pub shaders: Vec<Shader>,
    /// Textures embedded in the drawable's shader group.
    pub textures: Option<TextureDictionary>,
    pub bounds_min: [f32; 3],
    pub bounds_max: [f32; 3],
    pub skeleton: Option<Skeleton>,
}

/// A child drawable of a fragment, attached to a bone of the main skeleton.
#[derive(Debug, Clone)]
pub struct FragmentChild {
    pub bone_tag: u16,
    pub drawable: Drawable,
}

#[derive(Debug, Clone, Default)]
pub struct Fragment {
    pub drawable: Drawable,
    /// Children with meshes of their own (e.g. wheels).
    pub children: Vec<FragmentChild>,
    /// Cloth (RDR2's flags and straps) in its rest pose, in model space.
    pub cloths: Vec<Drawable>,
}

impl Drawable {
    pub fn triangle_count(&self) -> usize {
        self.meshes.iter().map(|m| m.indices.len() / 3).sum()
    }

    pub fn vertex_count(&self) -> usize {
        self.meshes.iter().map(|m| m.positions.len()).sum()
    }
}

/// Which game's drawable layout a resource uses.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Gen {
    /// GTA V Legacy (`grm` structures, D3D9-era vertex declarations).
    Legacy,
    /// GTA V Enhanced (`rage::sga`, interleaved vertices).
    Enhanced,
    /// Red Dead Redemption 2 (`rage::sga`; geometry with the vertex buffer at
    /// `0x08` and the index buffer at `0x10`; vertex attributes stored as
    /// separate streams, one after another).
    Rdr2,
}

impl Gen {
    fn sga(self) -> bool {
        self != Gen::Legacy
    }
}

pub(crate) fn bad(msg: impl Into<String>) -> ResourceError {
    ResourceError::Format(msg.into())
}

/// The float at `o`; 0 past the end (callers pass slices of the right size).
fn f32_at(d: &[u8], o: usize) -> f32 {
    d.f32_at(o).unwrap_or(0.0)
}

/// `N` consecutive floats from `at`.
pub(crate) fn floats<const N: usize>(res: &Resource, at: u64) -> Result<[f32; N], ResourceError> {
    let mut out = [0.0; N];
    for (k, v) in out.iter_mut().enumerate() {
        *v = f32::from_bits(res.u32(at + k as u64 * 4)?);
    }
    Ok(out)
}

pub(crate) fn vec3(res: &Resource, ptr: u64) -> Result<[f32; 3], ResourceError> {
    let b = res.bytes(ptr, 12)?;
    Ok([f32_at(b, 0), f32_at(b, 4), f32_at(b, 8)])
}

/// How a vertex attribute is stored.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Encoding {
    Float2,
    Float3,
    Float4,
    Half2,
    Half4,
    Unorm8x4,
    Snorm8x4,
    /// Four unsigned bytes as integers (bone indices).
    Uint8x4,
    /// 10:10:10:2, signed normalized (Enhanced normals).
    R10G10B10A2,
    /// 10:10:10:2, unsigned normalized and mapped to −1..1 (RDR2 normals).
    R10G10B10A2Unorm,
}

impl Encoding {
    /// Decodes one value; bytes missing at the end of `d` read as zero.
    pub(crate) fn decode(self, d: &[u8]) -> [f32; 4] {
        let mut padded = [0u8; 16];
        let n = d.len().min(16);
        padded[..n].copy_from_slice(&d[..n]);
        let d = &padded;
        let h = |i: usize| d.f16_at(i).unwrap_or(0.0);
        match self {
            Encoding::Float2 => [f32_at(d, 0), f32_at(d, 4), 0.0, 0.0],
            Encoding::Float3 => [f32_at(d, 0), f32_at(d, 4), f32_at(d, 8), 0.0],
            Encoding::Float4 => [f32_at(d, 0), f32_at(d, 4), f32_at(d, 8), f32_at(d, 12)],
            Encoding::Half2 => [h(0), h(2), 0.0, 0.0],
            Encoding::Half4 => [h(0), h(2), h(4), h(6)],
            Encoding::Unorm8x4 => [d[0], d[1], d[2], d[3]].map(|v| v as f32 / 255.0),
            Encoding::Uint8x4 => [d[0], d[1], d[2], d[3]].map(|v| v as f32),
            Encoding::Snorm8x4 => [d[0], d[1], d[2], d[3]].map(|v| (v as i8 as f32 / 127.0).max(-1.0)),
            Encoding::R10G10B10A2 => {
                let v = d.u32_at(0).unwrap_or(0);
                let s10 = |x: u32| {
                    let x = (x & 0x3FF) as i32;
                    let x = if x >= 512 { x - 1024 } else { x };
                    (x as f32 / 511.0).max(-1.0)
                };
                [s10(v), s10(v >> 10), s10(v >> 20), ((v >> 30) & 3) as f32 / 3.0]
            }
            Encoding::R10G10B10A2Unorm => {
                let v = d.u32_at(0).unwrap_or(0);
                let u10 = |x: u32| (x & 0x3FF) as f32 / 1023.0 * 2.0 - 1.0;
                [u10(v), u10(v >> 10), u10(v >> 20), ((v >> 30) & 3) as f32 / 3.0]
            }
        }
    }

    pub(crate) fn size(self) -> usize {
        match self {
            Encoding::Float2 | Encoding::Half4 => 8,
            Encoding::Float3 => 12,
            Encoding::Float4 => 16,
            Encoding::Half2
            | Encoding::Unorm8x4
            | Encoding::Snorm8x4
            | Encoding::Uint8x4
            | Encoding::R10G10B10A2
            | Encoding::R10G10B10A2Unorm => 4,
        }
    }
}

/// Byte offsets and encodings of the attributes we use.
#[derive(Debug, Default)]
pub(crate) struct VertexLayout {
    pub(crate) stride: usize,
    /// Attributes are stored as separate streams (RDR2): attribute `a` of
    /// vertex `i` is at `offset + i × size` instead of `i × stride + offset`.
    pub(crate) streamed: bool,
    pub(crate) position: Option<(usize, Encoding)>,
    pub(crate) normal: Option<(usize, Encoding)>,
    pub(crate) uv: Option<(usize, Encoding)>,
    pub(crate) uv1: Option<(usize, Encoding)>,
    pub(crate) color: Option<(usize, Encoding)>,
    /// The second vertex colour: how terrain mixes its layers (see [`mix_terrain_layers`]).
    pub(crate) color1: Option<(usize, Encoding)>,
    pub(crate) weights: Option<(usize, Encoding)>,
    pub(crate) indices: Option<(usize, Encoding)>,
}

fn legacy_encoding(t: u64) -> Option<(usize, Option<Encoding>)> {
    // (size, encoding) for the legacy 4-bit component types.
    Some(match t {
        0 => (0, None),
        1 => (4, Some(Encoding::Half2)),
        2 => (4, None), // single float
        3 => (8, Some(Encoding::Half4)),
        5 => (8, Some(Encoding::Float2)),
        6 => (12, Some(Encoding::Float3)),
        7 => (16, Some(Encoding::Float4)),
        8 => (4, Some(Encoding::Uint8x4)), // ubyte4 (blend indices)
        9 => (4, Some(Encoding::Unorm8x4)),
        10 => (4, Some(Encoding::Snorm8x4)),
        _ => return None,
    })
}

pub(crate) fn legacy_layout(res: &Resource, decl: u64, stride: usize) -> Result<VertexLayout, ResourceError> {
    let flags = res.u32(decl)?;
    let types = res.u64(decl + 8)?;
    let mut layout = VertexLayout { stride, ..Default::default() };
    let mut offset = 0usize;
    for k in 0..16 {
        if (flags >> k) & 1 == 0 {
            continue;
        }
        let t = (types >> (k * 4)) & 0xF;
        let (size, enc) = legacy_encoding(t).ok_or_else(|| bad(format!("unknown vertex component type {t}")))?;
        if let Some(enc) = enc {
            let slot = Some((offset, enc));
            match k {
                0 => layout.position = slot,
                1 => layout.weights = slot,
                2 => {
                    // Typed like a colour, but bytes: indices into the bone table.
                    let bytes = if enc == Encoding::Unorm8x4 { Encoding::Uint8x4 } else { enc };
                    layout.indices = Some((offset, bytes));
                }
                3 => layout.normal = slot,
                4 => layout.color = slot,
                5 => layout.color1 = slot,
                6 => layout.uv = slot,
                7 => layout.uv1 = slot,
                _ => {}
            }
        }
        offset += size;
    }
    Ok(layout)
}

/// The encoding of a DXGI vertex format of the gen9 (Enhanced, RDR2) declarations.
pub(crate) fn gen9_encoding(t: u8) -> Option<Encoding> {
    match t {
        2 => Some(Encoding::Float4),
        6 => Some(Encoding::Float3),
        10 => Some(Encoding::Half4),
        16 => Some(Encoding::Float2), // R32G32_TYPELESS
        24 => Some(Encoding::R10G10B10A2),
        28 => Some(Encoding::Unorm8x4),
        30 => Some(Encoding::Uint8x4),
        34 => Some(Encoding::Half2),
        _ => None,
    }
}

/// The layout attribute a `GEN9_SLOTS` target number stands for.
fn gen9_target(layout: &mut VertexLayout, target: u8) -> &mut Option<(usize, Encoding)> {
    match target {
        0 => &mut layout.position,
        1 => &mut layout.normal,
        2 => &mut layout.color,
        3 => &mut layout.uv,
        4 => &mut layout.weights,
        5 => &mut layout.indices,
        6 => &mut layout.uv1,
        _ => &mut layout.color1,
    }
}

/// Declaration slots and the attribute (`gen9_target`) each holds: 0 position, 4 normal, 16 blend weights,
/// 20 blend indices, 24 colour, 25 second colour, 28 uv0, 29 uv1.
const GEN9_SLOTS: [(usize, u8); 8] = [(0, 0), (4, 1), (24, 2), (28, 3), (16, 4), (20, 5), (29, 6), (25, 7)];

fn gen9_layout(res: &Resource, decl: u64, stride: usize) -> Result<VertexLayout, ResourceError> {
    let offsets = res.bytes(decl, 52 * 4)?;
    let types = res.bytes(decl + 52 * 4 + 52, 52)?;
    let mut layout = VertexLayout { stride, ..Default::default() };
    for (slot, target) in GEN9_SLOTS {
        let t = types[slot];
        if t == 0 {
            continue;
        }
        let off = u32::from_le_bytes(offsets[slot * 4..slot * 4 + 4].try_into().unwrap()) as usize;
        let Some(e) = gen9_encoding(t) else { continue };
        *gen9_target(&mut layout, target) = Some((off, e));
    }
    Ok(layout)
}

/// Vertex count, stride, data pointer and layout of a geometry's vertex buffer at `vb`.
fn read_vertex_buffer(
    res: &Resource,
    vb: u64,
    layout_gen: Gen,
) -> Result<(usize, usize, u64, VertexLayout), ResourceError> {
    if layout_gen.sga() { read_vertex_buffer_gen9(res, vb) } else { read_vertex_buffer_legacy(res, vb) }
}

fn read_vertex_buffer_gen9(res: &Resource, vb: u64) -> Result<(usize, usize, u64, VertexLayout), ResourceError> {
    let count = res.u32(vb + 0x08)? as usize;
    let stride = res.u16(vb + 0x0C)? as usize;
    let data = res.u64(vb + 0x18)?;
    Ok((count, stride, data, gen9_layout(res, res.u64(vb + 0x38)?, stride)?))
}

fn read_vertex_buffer_legacy(res: &Resource, vb: u64) -> Result<(usize, usize, u64, VertexLayout), ResourceError> {
    let stride = res.u16(vb + 0x08)? as usize;
    // Some files leave the first pointer empty and fill only the second.
    let data = match res.u64(vb + 0x10)? {
        0 => res.u64(vb + 0x20)?,
        data => data,
    };
    let count = res.u32(vb + 0x18)? as usize;
    Ok((count, stride, data, legacy_layout(res, res.u64(vb + 0x30)?, stride)?))
}

/// The vertex bytes of a geometry and where its attributes lie in them.
struct VertexReader<'a> {
    layout: &'a VertexLayout,
    bytes: &'a [u8],
    count: usize,
}

impl VertexReader<'_> {
    /// Where attribute (offset, encoding) of vertex i starts, if inside the buffer.
    fn at(&self, (o, e): (usize, Encoding), i: usize) -> Option<usize> {
        if self.layout.streamed {
            let start = o + i * e.size();
            (o + self.count * e.size() <= self.bytes.len()).then_some(start)
        } else {
            (o + e.size() <= self.layout.stride).then_some(i * self.layout.stride + o)
        }
    }

    fn attr(&self, slot: Option<(usize, Encoding)>, i: usize) -> Option<[f32; 4]> {
        slot.and_then(|s| Some(s.1.decode(&self.bytes[self.at(s, i)?..])))
    }

    fn read_into(&self, mesh: &mut Mesh, pos_slot: (usize, Encoding)) -> Result<(), ResourceError> {
        for i in 0..self.count {
            let Some(p_at) = self.at(pos_slot, i) else { return Err(bad("position outside vertex")) };
            let p = pos_slot.1.decode(&self.bytes[p_at..]);
            mesh.positions.push([p[0], p[1], p[2]]);
            self.push_attributes(mesh, i);
        }
        Ok(())
    }

    fn push_attributes(&self, mesh: &mut Mesh, i: usize) {
        push_attributes(mesh, self.layout, |slot| self.attr(slot, i));
    }
}

/// Appends the attributes of a vertex but its position to `mesh`: those of
/// `layout` that `attr` decodes.
pub(crate) fn push_attributes(
    mesh: &mut Mesh,
    layout: &VertexLayout,
    attr: impl Fn(Option<(usize, Encoding)>) -> Option<[f32; 4]>,
) {
    if let Some(n) = attr(layout.normal) {
        mesh.normals.push([n[0], n[1], n[2]]);
    }
    if let Some(t) = attr(layout.uv) {
        mesh.uvs.push([t[0], t[1]]);
    }
    if let Some(t) = attr(layout.uv1) {
        mesh.uvs1.push([t[0], t[1]]);
    }
    if let Some(c) = attr(layout.color) {
        mesh.colors.push(c);
    }
    // As it is, until the shaders say whether it is terrain (see [`mix_terrain_layers`]).
    if let Some(c) = attr(layout.color1) {
        mesh.layer_weights.push(c);
    }
    if let (Some(w), Some(b)) = (attr(layout.weights), attr(layout.indices)) {
        mesh.bone_weights.push(w);
        mesh.bone_indices.push(b.map(|v| v as u16));
    }
}

/// Addresses a bone table of RDR2 can have.
const RDR2_BONE_TABLE: std::ops::Range<u64> = 0x5000_0000..0x7000_0000;

/// Blend indices point into the geometry's bone table (skeleton indices).
/// RDR2 keeps the table at 0x18 without a count: look up just the entries used.
fn remap_bones_rdr2(res: &Resource, g: u64, mesh: &mut Mesh) -> Result<(), ResourceError> {
    let table = res.u64(g + 0x18)?;
    if RDR2_BONE_TABLE.contains(&table) {
        let used = mesh.bone_indices.iter().flatten().copied().max().unwrap_or(0) as u64 + 1;
        if let Ok(ids) = (0..used).map(|i| res.u16(table + i * 2)).collect::<Result<Vec<u16>, _>>() {
            for b in &mut mesh.bone_indices {
                *b = b.map(|i| ids.get(i as usize).copied().unwrap_or(0));
            }
        }
    }
    Ok(())
}

fn remap_bones(res: &Resource, g: u64, mesh: &mut Mesh) -> Result<(), ResourceError> {
    let table = res.u64(g + 0x68)?;
    let count = res.u16(g + 0x72)? as u64;
    if table != 0 && count > 0 && count <= 1024 {
        let ids: Vec<u16> = (0..count).map(|i| res.u16(table + i * 2)).collect::<Result<_, _>>()?;
        for b in &mut mesh.bone_indices {
            *b = b.map(|i| ids.get(i as usize).copied().unwrap_or(0));
        }
    }
    Ok(())
}

fn remap_blend_indices(res: &Resource, g: u64, layout_gen: Gen, mesh: &mut Mesh) -> Result<(), ResourceError> {
    if mesh.bone_indices.is_empty() {
        Ok(())
    } else if layout_gen == Gen::Rdr2 {
        remap_bones_rdr2(res, g, mesh)
    } else {
        remap_bones(res, g, mesh)
    }
}

fn read_indices(res: &Resource, ib: u64, layout_gen: Gen) -> Result<Vec<u32>, ResourceError> {
    let index_count = res.u32(ib + 0x08)? as usize;
    let (index_ptr, index_size) = if layout_gen.sga() {
        (res.u64(ib + 0x18)?, res.u16(ib + 0x0C)?.max(2) as usize)
    } else {
        (res.u64(ib + 0x10)?, 2)
    };
    let ib_bytes = res.bytes(index_ptr, index_count * index_size)?;
    Ok(if index_size == 4 {
        ib_bytes.as_chunks::<4>().0.iter().map(|c| u32::from_le_bytes(*c)).collect()
    } else {
        ib_bytes.as_chunks::<2>().0.iter().map(|c| u16::from_le_bytes(*c) as u32).collect()
    })
}

/// The RDR2 vertex buffer keeps normals as unsigned 10:10:10:2.
fn fix_rdr2_normal(layout: &mut VertexLayout) {
    if let Some((o, Encoding::R10G10B10A2)) = layout.normal {
        layout.normal = Some((o, Encoding::R10G10B10A2Unorm));
    }
}

/// The vertices of a geometry's vertex buffer at `vb`, and their count.
fn read_vertices(res: &Resource, vb: u64, layout_gen: Gen) -> Result<(Mesh, usize), ResourceError> {
    let (count, stride, data, mut layout) = read_vertex_buffer(res, vb, layout_gen)?;
    if stride == 0 || count > 1 << 22 {
        return Err(bad("implausible vertex buffer"));
    }
    layout.streamed = layout_gen == Gen::Rdr2;
    if layout_gen == Gen::Rdr2 {
        fix_rdr2_normal(&mut layout);
    }
    let bytes = res.bytes(data, count * stride)?;
    let pos_slot = layout.position.ok_or_else(|| bad("vertices without positions"))?;
    let mut mesh = Mesh::default();
    VertexReader { layout: &layout, bytes, count }.read_into(&mut mesh, pos_slot)?;
    Ok((mesh, count))
}

fn read_geometry(res: &Resource, g: u64, layout_gen: Gen) -> Result<Mesh, ResourceError> {
    let (vb, ib) = if layout_gen == Gen::Rdr2 {
        (res.u64(g + 0x08)?, res.u64(g + 0x10)?)
    } else {
        (res.u64(g + 0x18)?, res.u64(g + 0x38)?)
    };
    let (mut mesh, count) = read_vertices(res, vb, layout_gen)?;
    remap_blend_indices(res, g, layout_gen, &mut mesh)?;

    mesh.indices = read_indices(res, ib, layout_gen)?;
    if mesh.indices.iter().any(|&i| i as usize >= count) {
        return Err(bad("index outside the vertex buffer"));
    }
    mesh.indices.truncate(mesh.indices.len() / 3 * 3);
    Ok(mesh)
}

/// What a model says about its geometries.
struct ModelInfo {
    geoms: u64,
    count: u64,
    mapping: u64,
    /// The bone a rigidly attached model sits on.
    bone: Option<usize>,
    tags: Vec<u16>,
}

/// The bone tags of a skinned RDR2 model (`binding & 0xFF` of them, from the table at `0x28`).
fn read_model_tags(res: &Resource, model: u64, binding: u32) -> Result<Vec<u16>, ResourceError> {
    let table = res.u64(model + 0x28)?;
    if !RDR2_BONE_TABLE.contains(&table) {
        return Ok(Vec::new());
    }
    (0..(binding & 0xFF) as u64).map(|k| res.u16(table + k * 2)).collect()
}

fn read_model_info(res: &Resource, model: u64, layout_gen: Gen) -> Result<ModelInfo, ResourceError> {
    let geoms = res.u64(model + 0x08)?;
    let count = res.u16(model + 0x10)? as u64;
    let mapping = res.u64(model + 0x20)?;
    // RDR2 keeps a pointer at 0x28 (the bone tags of a part without a
    // skeleton of its own) and the binding at 0x30.
    let rdr2 = layout_gen == Gen::Rdr2;
    let binding = res.u32(model + if rdr2 { 0x30 } else { 0x28 })?;
    let skinned = (binding >> 8) & 0xFF != 0;
    let bone = (!skinned && binding >> 24 != 0).then_some((binding >> 24) as usize);
    let tags = if rdr2 && skinned { read_model_tags(res, model, binding)? } else { Vec::new() };
    Ok(ModelInfo { geoms, count, mapping, bone, tags })
}

/// Geometry `i` of a model.
fn read_model_mesh(res: &Resource, info: &ModelInfo, i: u64, layout_gen: Gen) -> Result<Mesh, ResourceError> {
    let g = res.u64(info.geoms + i * 8)?;
    let mut mesh = read_geometry(res, g, layout_gen)?;
    mesh.shader = if info.mapping != 0 { res.u16(info.mapping + i * 2)? } else { 0 };
    // Without a bone table of its own the geometry's indices point into the model's tags.
    if !info.tags.is_empty() && !mesh.bone_indices.is_empty() && res.u64(g + 0x18)? == 0 {
        mesh.bone_tags = info.tags.clone();
    }
    Ok(mesh)
}

/// Reads the models of one LOD. Meshes of models rigidly attached to a bone
/// come with that bone's index.
fn read_models(
    res: &Resource,
    list: u64,
    layout_gen: Gen,
    out: &mut Vec<(Mesh, Option<usize>)>,
) -> Result<(), ResourceError> {
    let ptr = res.u64(list)?;
    let count = res.u16(list + 8)? as u64;
    for m in 0..count {
        let model = res.u64(ptr + m * 8)?;
        if model == 0 {
            continue;
        }
        let info = read_model_info(res, model, layout_gen)?;
        for i in 0..info.count {
            out.push((read_model_mesh(res, &info, i, layout_gen)?, info.bone));
        }
    }
    Ok(())
}

/// Texture name of a texture structure referenced by a shader.
fn texture_name(res: &Resource, tex: u64) -> Option<String> {
    let name = res.string(res.u64(tex + 0x28).ok()?).ok()?;
    (!name.is_empty() && name.len() < 128 && name.chars().all(|c| c.is_ascii_graphic())).then_some(name)
}

/// Most shaders and, per shader, textures and parameters read.
const MAX_SHADERS: u64 = 512;
const MAX_SHADER_TEXTURES: u64 = 32;
const MAX_SHADER_PARAMETERS: u64 = 128;

/// (parameter hash or 0, texture structure) per texture reference.
type TextureRefs = Vec<(u32, u64)>;

/// The name hashes of the texture slots of an Enhanced shader, from its parameter info block at `infos`.
/// The block has the number of textures at 1, the number of parameters at 4 and from 8 on
/// (name hash, slot) pairs; the low two bits of a slot are its kind (0 = texture), the rest its index.
fn sga_texture_hashes(res: &Resource, infos: u64) -> Vec<u32> {
    let (num, total) = if infos != 0 {
        (res.u8(infos + 1).unwrap_or(0) as u64, res.u8(infos + 4).unwrap_or(0) as u64)
    } else {
        (0, 0)
    };
    let mut hashes = vec![0u32; num.min(MAX_SHADER_TEXTURES) as usize];
    for k in 0..total.min(MAX_SHADER_PARAMETERS) {
        let (Ok(hash), Ok(slot)) = (res.u32(infos + 8 + k * 8), res.u32(infos + 12 + k * 8)) else { break };
        if slot & 3 == 0
            && let Some(h) = hashes.get_mut((slot >> 2) as usize)
        {
            *h = hash;
        }
    }
    hashes
}

/// Name hash and texture references of the Enhanced / RDR2 shader at `s`.
fn read_sga_shader(res: &Resource, s: u64) -> Result<(u32, TextureRefs), ResourceError> {
    let name_hash = res.u32(s)?;
    // Texture references: a pointer array at 0x10, the parameter info block at 0x20.
    let ptrs = res.u64(s + 0x10)?;
    let infos = res.u64(s + 0x20)?;
    let hashes = sga_texture_hashes(res, infos);
    let mut refs = TextureRefs::new();
    if ptrs != 0 {
        for (t, hash) in hashes.into_iter().enumerate() {
            if let Some(p) = res.u64(ptrs + t as u64 * 8).ok().filter(|&p| p != 0) {
                refs.push((hash, p));
            }
        }
    }
    Ok((name_hash, refs))
}

/// Name hash and texture references of the Legacy shader at `s`.
fn read_legacy_shader(res: &Resource, s: u64) -> Result<(u32, TextureRefs), ResourceError> {
    // Parameters: 16 bytes each (data type at 0, 0 = texture; data
    // pointer at 8), then the data of the other parameters (data type
    // × 16 bytes each), then one name hash per parameter.
    let params = res.u64(s)?;
    let name_hash = res.u32(s + 0x08)?;
    let pcount = res.u8(s + 0x10)? as u64;
    let types = (0..pcount).map(|p| res.u8(params + p * 16).map(u64::from)).collect::<Result<Vec<u64>, _>>()?;
    let data: u64 = types.iter().sum::<u64>() * 16;
    let hashes = params + pcount * 16 + data;
    let mut refs = TextureRefs::new();
    for (p, &t) in types.iter().enumerate() {
        let p = p as u64;
        if t == 0
            && let Some(ptr) = res.u64(params + p * 16 + 8).ok().filter(|&ptr| ptr != 0)
        {
            refs.push((res.u32(hashes + p * 4).unwrap_or(0), ptr));
        }
    }
    Ok((name_hash, refs))
}

/// Three numbers of the Legacy shader at `s`: its parameter `name` (laid out as in [`read_legacy_shader`]).
fn legacy_vector(res: &Resource, s: u64, name: u32) -> Result<Option<[f32; 3]>, ResourceError> {
    let params = res.u64(s)?;
    let count = res.u8(s + 0x10)? as u64;
    let sizes = (0..count).map(|p| res.u8(params + p * 16).map(u64::from)).collect::<Result<Vec<u64>, _>>()?;
    let hashes = params + (count + sizes.iter().sum::<u64>()) * 16;
    for (p, &size) in (0u64..).zip(&sizes) {
        if size > 0 && res.u32(hashes + p * 4)? == name {
            return floats(res, res.u64(params + p * 16 + 8)?).map(Some);
        }
    }
    Ok(None)
}

/// Three numbers of the Enhanced shader at `s`: its parameter `name`. The
/// parameter info block (see [`sga_texture_hashes`]) says of a number (kind 3)
/// in which buffer it is (6 bits), at which byte (12) and how long (12); the
/// shader has a list of its buffers at 0x08.
fn sga_vector(res: &Resource, s: u64, name: u32) -> Result<Option<[f32; 3]>, ResourceError> {
    let Some(slot) = sga_number_slot(res, s, name)? else {
        return Ok(None);
    };
    let buffer = res.u64(res.u64(s + 0x08)? + u64::from(slot >> 2 & 0x3F) * 8)?;
    floats(res, buffer + u64::from(slot >> 8 & 0xFFF)).map(Some)
}

/// The slot of the Enhanced shader at `s` that holds `name` as at least three numbers.
fn sga_number_slot(res: &Resource, s: u64, name: u32) -> Result<Option<u32>, ResourceError> {
    let infos = res.u64(s + 0x20)?;
    if infos == 0 {
        return Ok(None);
    }
    for k in 0..u64::from(res.u8(infos + 4)?).min(MAX_SHADER_PARAMETERS) {
        let slot = res.u32(infos + 12 + k * 8)?;
        if slot & 3 == 3 && slot >> 20 >= 12 && res.u32(infos + 8 + k * 8)? == name {
            return Ok(Some(slot));
        }
    }
    Ok(None)
}

/// What the shader at `s` draws if it is a decal of GTA V without colours.
fn read_mask_decal(res: &Resource, s: u64, name_hash: u32, layout_gen: Gen) -> Option<MaskDecal> {
    if layout_gen == Gen::Rdr2 {
        return None;
    }
    match crate::shaders::name(name_hash)? {
        "decal_dirt" => {
            let read = if layout_gen.sga() { sga_vector } else { legacy_vector };
            // Without the parameter: red, as nearly all have it.
            let mask = read(res, s, param::DIRT_DECAL_MASK).ok().flatten().unwrap_or([1.0, 0.0, 0.0]);
            Some(MaskDecal::Dirt(mask.map(|v| if v.is_finite() { v.clamp(0.0, 1.0) } else { 0.0 })))
        }
        "decal_shadow_only" => Some(MaskDecal::FarShadow),
        "decal_spec_only" => Some(MaskDecal::Gloss),
        _ => None,
    }
}

fn read_shader(res: &Resource, s: u64, layout_gen: Gen) -> Result<Shader, ResourceError> {
    let (name_hash, refs) = if layout_gen.sga() { read_sga_shader(res, s)? } else { read_legacy_shader(res, s)? };
    let mut shader = Shader { name_hash, decal: read_mask_decal(res, s, name_hash, layout_gen), ..Default::default() };
    for (hash, ptr) in refs {
        if let Some(name) = texture_name(res, ptr) {
            shader.add_sampler(hash, name);
        }
    }
    shader.lay_ground();
    shader.lay_terrain();
    shader.lay_displacement(layout_gen);
    Ok(shader)
}

/// GTA V terrain mixes its four layers by the second vertex colour: blue
/// between the first and second and between the third and fourth, green
/// between those two pairs ([`layer_weights`]); where its shader has a mask,
/// the vertices keep what the mask is mixed with ([`Mesh::layer_blend`]).
/// RDR2's terrain is mixed by its mask alone, pixel by pixel
/// ([`Shader::terrain_tint`]): its vertices say nothing. Other meshes, and
/// RDR2's others, whose second colour means something else, are left
/// without weights.
fn mix_terrain_layers(d: &mut Drawable, layout_gen: Gen) {
    for mesh in &mut d.meshes {
        let shader = d.shaders.get(usize::from(mesh.shader));
        let terrain = shader.is_some_and(|s| s.terrain().is_some());
        let masked = shader.is_some_and(|s| s.terrain_mask().is_some());
        let n = mesh.positions.len();
        if layout_gen == Gen::Rdr2 {
            mesh.layer_weights = Vec::new();
            continue;
        }
        let own = mesh.layer_weights.len() == n;
        if !terrain || !(own || masked) {
            mesh.layer_weights = Vec::new();
            continue;
        }
        if masked {
            // Without a second colour (`…_cm` shaders) the mask alone.
            mesh.layer_blend = (0..n)
                .map(|i| match (own, mesh.colors.get(i)) {
                    (true, Some(c)) => [mesh.layer_weights[i][2], mesh.layer_weights[i][1], c[3]],
                    (true, None) => [mesh.layer_weights[i][2], mesh.layer_weights[i][1], 1.0],
                    (false, _) => [0.0, 0.0, 0.0],
                })
                .collect();
        }
        mesh.layer_weights = if own {
            mesh.layer_weights.iter().map(|w| layer_weights(w[2], w[1])).collect()
        } else {
            vec![[1.0, 0.0, 0.0, 0.0]; n]
        };
    }
}

/// How wide and high GTA V's distant tree cards are (metres): the game
/// sizes them in its shader, the files keep only where each tree stands.
pub const TREE_CARD: [f32; 2] = [8.0, 11.0];

/// GTA V's distant trees (`trees_lod2`) keep all four corners of a card at
/// the tree's middle, and which corner each is in its texture coordinates;
/// the game spreads them towards the camera. Here each card is spread into
/// two upright crossed ones, seen from every side.
fn spread_tree_cards(d: &mut Drawable) {
    let trees = rage_core::hash::joaat("trees_lod2");
    let mut spread = false;
    for mesh in &mut d.meshes {
        if d.shaders.get(usize::from(mesh.shader)).is_some_and(|s| s.name_hash == trees) {
            spread |= cross_tree_cards(mesh, TREE_CARD);
        }
    }
    if spread {
        // The box holds the middles of the trees; the cards reach beyond them.
        let reach = [TREE_CARD[0] / 2.0, TREE_CARD[0] / 2.0, TREE_CARD[1] / 2.0];
        for ((lo, hi), r) in d.bounds_min.iter_mut().zip(&mut d.bounds_max).zip(reach) {
            *lo -= r;
            *hi += r;
        }
    }
}

/// Spreads cards whose corners lie together into two crossed upright ones
/// of `size`; whether the mesh was such cards.
pub fn cross_tree_cards(mesh: &mut Mesh, [wide, high]: [f32; 2]) -> bool {
    let n = mesh.positions.len();
    let collapsed = n >= 4 && mesh.uvs.len() == n && mesh.positions[..4].iter().all(|p| *p == mesh.positions[0]);
    if !collapsed {
        return false;
    }
    fn twice<T: Clone>(v: &mut Vec<T>, n: usize) {
        if v.len() == n {
            v.extend_from_within(..);
        }
    }
    let middles = mesh.positions.clone();
    mesh.positions = (0..2 * n)
        .map(|k| {
            let (p, uv) = (middles[k % n], mesh.uvs[k % n]);
            let (side, up) = ((uv[0] - 0.5) * wide, (0.5 - uv[1]) * high);
            if k < n { [p[0] + side, p[1], p[2] + up] } else { [p[0], p[1] + side, p[2] + up] }
        })
        .collect();
    mesh.normals = vec![[0.0, 0.0, 1.0]; 2 * n];
    twice(&mut mesh.uvs, n);
    twice(&mut mesh.uvs1, n);
    twice(&mut mesh.colors, n);
    twice(&mut mesh.layer_weights, n);
    twice(&mut mesh.layer_blend, n);
    twice(&mut mesh.bone_indices, n);
    twice(&mut mesh.bone_weights, n);
    twice(&mut mesh.shading, n);
    let more: Vec<u32> = mesh.indices.iter().map(|i| i + n as u32).collect();
    mesh.indices.extend(more);
    true
}

fn read_shaders(res: &Resource, group: u64, layout_gen: Gen) -> Result<Vec<Shader>, ResourceError> {
    let list = res.u64(group + 0x10)?;
    let count = res.u16(group + 0x18)? as u64;
    (0..count.min(MAX_SHADERS)).map(|i| read_shader(res, res.u64(list + i * 8)?, layout_gen)).collect()
}

/// Where a skeleton and its bones keep what we read.
struct BoneLayout {
    /// Pointer to the bones list, in the skeleton.
    list: u64,
    /// Name pointer, tag and parent, in a bone.
    name: u64,
    tag: u64,
    parent: u64,
}

const BONES_GTA5: BoneLayout = BoneLayout { list: 0x20, name: 0x38, tag: 0x44, parent: 0x32 };
const BONES_RDR2: BoneLayout = BoneLayout { list: 0x28, name: 0x30, tag: 0x4A, parent: 0x46 };

fn read_bone_gen(res: &Resource, b: u64, layout: &BoneLayout) -> Result<Bone, ResourceError> {
    let name_ptr = res.u64(b + layout.name)?;
    Ok(Bone {
        name: if name_ptr != 0 { res.string(name_ptr).unwrap_or_default() } else { String::new() },
        tag: res.u16(b + layout.tag)?,
        parent: res.u16(b + layout.parent)? as i16,
        rotation: floats(res, b)?,
        translation: floats(res, b + 0x10)?,
        scale: floats(res, b + 0x20)?,
    })
}

/// A skeleton: GTA V's bones list is at 0x20 (parent at bone+0x32, tag at
/// +0x44); RDR2's at 0x28 (parent at +0x46, tag at +0x4A). Both keep the
/// bone count at 0x5E and 0x50-byte bones with rotation, translation,
/// scale and name pointer first.
fn read_skeleton_gen(res: &Resource, ptr: u64, layout_gen: Gen) -> Result<Skeleton, ResourceError> {
    let layout = if layout_gen == Gen::Rdr2 { &BONES_RDR2 } else { &BONES_GTA5 };
    let bones = res.u64(ptr + layout.list)?;
    let count = res.u16(ptr + 0x5E)? as u64;
    if bones == 0 || count > 2048 {
        return Err(bad("invalid skeleton"));
    }
    let mut out = Vec::with_capacity(count as usize);
    for i in 0..count {
        out.push(read_bone_gen(res, bones + i * 0x50, layout)?);
    }
    Ok(Skeleton { bones: out })
}

/// Reads the drawable structure at `ptr`. Meshes rigidly attached to a bone
/// are moved to their place in model space.
pub fn read_drawable(res: &Resource, ptr: u64, enhanced: bool) -> Result<Drawable, ResourceError> {
    read_drawable_gen(res, ptr, if enhanced { Gen::Enhanced } else { Gen::Legacy })
}

/// Reads the drawable structure at `ptr` in the layout of `gen`.
pub fn read_drawable_gen(res: &Resource, ptr: u64, layout_gen: Gen) -> Result<Drawable, ResourceError> {
    let mut d = read_drawable_bounds(res, ptr)?;
    let skel = res.u64(ptr + 0x18)?;
    if skel != 0 {
        d.skeleton = read_skeleton_gen(res, skel, layout_gen).ok();
    }
    d.meshes = read_first_lod(res, ptr, layout_gen, d.skeleton.as_ref())?;
    let group = res.u64(ptr + 0x10)?;
    if group != 0 {
        read_shader_group(res, group, layout_gen, &mut d)?;
    }
    mix_terrain_layers(&mut d, layout_gen);
    spread_tree_cards(&mut d);
    Ok(d)
}

/// A drawable with only its bounding box.
fn read_drawable_bounds(res: &Resource, ptr: u64) -> Result<Drawable, ResourceError> {
    Ok(Drawable { bounds_min: vec3(res, ptr + 0x30)?, bounds_max: vec3(res, ptr + 0x40)?, ..Default::default() })
}

thread_local! {
    /// The detail level drawables are read from first (0: the most detailed).
    static FIRST_LOD: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
    /// The detail level a reader took meshes from (the first one noted since [`with_first_lod`] began).
    static USED_LOD: std::cell::Cell<Option<u64>> = const { std::cell::Cell::new(None) };
}

/// Runs `read` with drawables taking the meshes of detail level `level` (0 most detailed, up to 3), or the
/// next level that has any, instead of the most detailed. Only the calling thread is affected. Gives what `read`
/// returned and the level the meshes really came from (the asked one if the readers named none).
pub fn with_first_lod<T>(level: u64, read: impl FnOnce() -> T) -> (T, u64) {
    let level = level.min(3);
    let before = FIRST_LOD.replace(level);
    let used_before = USED_LOD.replace(None);
    let out = read();
    FIRST_LOD.set(before);
    let used = USED_LOD.replace(used_before).unwrap_or(level);
    (out, used)
}

/// Notes that meshes were read from detail level `level`.
pub(crate) fn note_lod(level: u64) {
    if USED_LOD.get().is_none() {
        USED_LOD.set(Some(level));
    }
}

/// The detail level readers of the other games start with (see [`with_first_lod`]).
pub(crate) fn first_lod() -> u64 {
    FIRST_LOD.get()
}

/// The meshes of the first detail level of the drawable at `ptr` that has
/// any, those on a bone moved to their place in model space.
fn read_first_lod(
    res: &Resource,
    ptr: u64,
    layout_gen: Gen,
    skeleton: Option<&Skeleton>,
) -> Result<Vec<Mesh>, ResourceError> {
    let world = skeleton.map(Skeleton::world_transforms).unwrap_or_default();
    let mut out = Vec::new();
    let start = first_lod();
    for lod in (start..4).chain(0..start) {
        let list = res.u64(ptr + 0x50 + lod * 8)?;
        if list != 0 {
            let mut meshes = Vec::new();
            read_models(res, list, layout_gen, &mut meshes)?;
            out.extend(meshes.into_iter().map(|(mesh, bone)| place_on_bone(mesh, bone, &world)));
            if !out.is_empty() {
                note_lod(lod);
                break;
            }
        }
    }
    Ok(out)
}

/// A mesh rigidly attached to bone `bone`, moved by its world transform.
fn place_on_bone(mut mesh: Mesh, bone: Option<usize>, world: &[Mat4]) -> Mesh {
    if let Some((b, m)) = bone.and_then(|b| Some((b, world.get(b)?))) {
        mesh.positions.iter_mut().for_each(|p| *p = math::transform_point(m, *p));
        mesh.normals.iter_mut().for_each(|n| *n = math::transform_dir(m, *n));
        // Fully bound to its bone, so animations move it.
        mesh.bone_indices = vec![[b as u16, 0, 0, 0]; mesh.positions.len()];
        mesh.bone_weights = vec![[1.0, 0.0, 0.0, 0.0]; mesh.positions.len()];
    }
    mesh
}

/// The shaders and the embedded texture dictionary of the shader group at
/// `group`, both optional.
fn read_shader_group(res: &Resource, group: u64, layout_gen: Gen, d: &mut Drawable) -> Result<(), ResourceError> {
    d.shaders = read_shaders(res, group, layout_gen).unwrap_or_default();
    let txd = res.u64(group + 0x08)?;
    if txd != 0 {
        d.textures = if layout_gen == Gen::Rdr2 {
            ytd::parse_rdr2_at(res, txd).ok()
        } else {
            ytd::parse_at(res, txd, layout_gen.sga()).ok()
        };
    }
    Ok(())
}

fn is_enhanced(version: u32) -> Result<bool, ResourceError> {
    match version {
        VERSION_YDR_ENHANCED | VERSION_YFT_ENHANCED | VERSION_YDR_ENHANCED_OLD => Ok(true),
        VERSION_YDR_LEGACY | VERSION_YFT_LEGACY => Ok(false),
        v => Err(bad(format!("unsupported drawable resource version {v}"))),
    }
}

/// Adds the drawables of the parts (wheels, doors, …) of a GTA V `.yft` that carry their own.
fn push_part_drawables(res: &Resource, drawables: &mut Vec<u64>) {
    if let Ok(group) = res.u64(Resource::ROOT + 0xF0)
        && group != 0
        && let Some(lod) = (0..3).filter_map(|i| res.u64(group + 0x10 + i * 8).ok()).find(|&p| p != 0)
        && let (Ok(list), Ok(count)) = (res.u64(lod + 0xD0), res.u8(lod + 0x11E))
    {
        for i in 0..count as u64 {
            if let Ok(child) = res.u64(list + i * 8)
                && child != 0
                && let Ok(d) = res.u64(child + 0xA0)
            {
                drawables.push(d);
            }
        }
    }
}

/// The drawables of a GTA V model (`ext`: `ydr`, `yft` with its parts, or `ydd`).
fn model_drawables(res: &Resource, ext: &str) -> Result<Vec<u64>, ResourceError> {
    let root = Resource::ROOT;
    let mut drawables = Vec::new();
    match ext.to_ascii_lowercase().as_str() {
        "ydr" => drawables.push(root),
        "yft" => {
            drawables.push(res.u64(root + 0x30)?);
            // Parts (wheels, doors, …) can carry their own.
            push_part_drawables(res, &mut drawables);
        }
        "ydd" => {
            let list = res.u64(root + 0x30)?;
            for i in 0..res.u16(root + 0x38)? as u64 {
                drawables.push(res.u64(list + i * 8)?);
            }
        }
        other => return Err(bad(format!("{other} files have no drawables"))),
    }
    Ok(drawables)
}

/// The texture dictionary of the drawable at `d`, if it has one.
fn texture_dict_of(res: &Resource, d: u64) -> Result<Option<u64>, ResourceError> {
    let group = res.u64(d + 0x10)?;
    if group == 0 {
        return Ok(None);
    }
    Ok(Some(res.u64(group + 0x08)?).filter(|&txd| txd != 0))
}

/// The texture dictionaries a GTA V model carries (`ext`: `ydr`, `yft`
/// with its parts, or `ydd`), each once, and whether the model is Enhanced.
pub fn embedded_texture_dicts(res: &Resource, ext: &str) -> Result<(bool, Vec<u64>), ResourceError> {
    let enhanced = is_enhanced(res.version)?;
    let drawables = model_drawables(res, ext)?;
    let mut dicts = Vec::new();
    for d in drawables.into_iter().filter(|&d| d != 0) {
        if let Some(txd) = texture_dict_of(res, d)?
            && !dicts.contains(&txd)
        {
            dicts.push(txd);
        }
    }
    Ok((enhanced, dicts))
}

/// A `.ydr` file.
pub fn parse_ydr(res: &Resource) -> Result<Drawable, ResourceError> {
    read_drawable(res, Resource::ROOT, is_enhanced(res.version)?)
}

/// A `.yft` file: its main drawable.
pub fn parse_yft(res: &Resource) -> Result<Drawable, ResourceError> {
    Ok(parse_fragment(res)?.drawable)
}

pub fn parse_fragment(res: &Resource) -> Result<Fragment, ResourceError> {
    let enhanced = is_enhanced(res.version)?;
    let root = Resource::ROOT;
    let drawable = res.u64(root + 0x30)?;
    if drawable == 0 {
        return Err(bad("fragment without drawable"));
    }
    let mut d = read_drawable(res, drawable, enhanced)?;
    if let Ok(name) = res.u64(root + 0x58).and_then(|p| res.string(p)) {
        d.name = name.strip_prefix("pack:/").unwrap_or(&name).to_owned();
    }
    // Children are optional extras: a fragment without readable ones is still fine.
    let children = read_fragment_children(res, enhanced).unwrap_or_default();
    Ok(Fragment { drawable: d, children, cloths: Vec::new() })
}

fn read_fragment_children(res: &Resource, enhanced: bool) -> Result<Vec<FragmentChild>, ResourceError> {
    let Some(lod) = first_physics_lod(res)? else { return Ok(Vec::new()) };
    let list = res.u64(lod + 0xD0)?;
    let count = res.u8(lod + 0x11E)? as u64;
    let mut seen = Vec::new();
    let mut out = Vec::new();
    for i in 0..count {
        let child = res.u64(list + i * 8)?;
        out.extend(read_fragment_child(res, child, enhanced, &mut seen)?);
    }
    Ok(out)
}

/// The first physics LOD of a GTA V fragment, if it has one.
pub(crate) fn first_physics_lod(res: &Resource) -> Result<Option<u64>, ResourceError> {
    let group = res.u64(Resource::ROOT + 0xF0)?;
    if group == 0 {
        return Ok(None);
    }
    Ok((0..3).map(|i| res.u64(group + 0x10 + i * 8)).find_map(|p| p.ok().filter(|&p| p != 0)))
}

/// The fragment child at `child` with its drawable, unless it has none,
/// one without meshes, or one an earlier child (in `seen`) has.
fn read_fragment_child(
    res: &Resource,
    child: u64,
    enhanced: bool,
    seen: &mut Vec<u64>,
) -> Result<Option<FragmentChild>, ResourceError> {
    if child == 0 {
        return Ok(None);
    }
    let ptr = res.u64(child + 0xA0)?;
    if ptr == 0 || seen.contains(&ptr) {
        return Ok(None);
    }
    seen.push(ptr);
    let drawable = read_drawable(res, ptr, enhanced)?;
    if drawable.meshes.is_empty() {
        return Ok(None);
    }
    Ok(Some(FragmentChild { bone_tag: res.u16(child + 0x12)?, drawable }))
}

/// A `.ydd` file: all drawables with their name hashes.
pub fn parse_ydd(res: &Resource) -> Result<Vec<(u32, Drawable)>, ResourceError> {
    let layout_gen = if is_enhanced(res.version)? { Gen::Enhanced } else { Gen::Legacy };
    parse_ydd_gen(res, layout_gen)
}

/// A Red Dead Redemption 2 `.ydr`.
pub fn parse_ydr_rdr2(res: &Resource) -> Result<Drawable, ResourceError> {
    read_drawable_gen(res, Resource::ROOT, Gen::Rdr2)
}

/// A Red Dead Redemption 2 `.ydd`.
pub fn parse_ydd_rdr2(res: &Resource) -> Result<Vec<(u32, Drawable)>, ResourceError> {
    parse_ydd_gen(res, Gen::Rdr2)
}

fn parse_ydd_gen(res: &Resource, layout_gen: Gen) -> Result<Vec<(u32, Drawable)>, ResourceError> {
    let root = Resource::ROOT;
    let hashes = res.u64(root + 0x20)?;
    let list = res.u64(root + 0x30)?;
    let count = res.u16(root + 0x38)? as u64;
    let mut out = Vec::new();
    for i in 0..count.min(4096) {
        let hash = if hashes != 0 { res.u32(hashes + i * 4)? } else { 0 };
        out.push((hash, read_drawable_gen(res, res.u64(list + i * 8)?, layout_gen)?));
    }
    Ok(out)
}

#[cfg(test)]
mod tests;
