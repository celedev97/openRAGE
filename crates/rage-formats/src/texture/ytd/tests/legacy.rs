use rage_resource::Resource;

use super::support::{Mem, SYS, Spec, dictionary};
use crate::texture::{Dimension, Format};
use crate::ytd::{Layout, VERSION_ENHANCED, VERSION_LEGACY, parse, parse_at};

const DXT1: u32 = 0x3154_5844;

#[test]
fn a_legacy_dictionary_is_read_with_its_fields() {
    let spec =
        Spec { name: "brick", width: 8, height: 4, levels: 2, usage: 0x3F, data: (0..24).collect(), ..Spec::default() };
    let dict = parse(&dictionary(Layout::Legacy, VERSION_LEGACY, std::slice::from_ref(&spec))).unwrap();
    assert!(dict.errors.is_empty(), "{:?}", dict.errors);
    assert_eq!((dict.layout, dict.version, dict.root.len()), (Layout::Legacy, 13, 64));
    let t = &dict.textures[0];
    assert_eq!((t.name.as_str(), t.width, t.height, t.depth, t.levels), ("brick", 8, 4, 1, 2));
    assert_eq!((t.format, t.dimension, t.usage), (Format::BC1_UNORM, Dimension::Texture2D, 0x1F));
    assert_eq!(t.data, spec.data);
    assert_eq!(dict.stored[0].template.len(), 144);
    assert_eq!(dict.stored[0].data_ptr, 0x6000_0000);
}

#[test]
fn legacy_depth_and_levels_of_zero_count_as_one() {
    let spec = Spec { depth: 0, levels: 0, data: vec![0; 8], ..Spec::default() };
    let dict = parse(&dictionary(Layout::Legacy, VERSION_LEGACY, &[spec])).unwrap();
    assert_eq!((dict.textures[0].depth, dict.textures[0].levels), (1, 1));
}

#[test]
fn a_legacy_texture_may_carry_a_dxgi_code_in_the_low_byte() {
    let spec = Spec { format: 0x0100 | 71, ..Spec::default() };
    let dict = parse(&dictionary(Layout::Legacy, VERSION_LEGACY, &[spec])).unwrap();
    assert_eq!(dict.textures[0].format, Format::BC1_UNORM);
}

#[test]
fn an_unknown_legacy_format_is_recorded_per_texture() {
    let bad = Spec { name: "bad", format: 0x0100 | 200, ..Spec::default() };
    let good = Spec { name: "good", ..Spec::default() };
    let dict = parse(&dictionary(Layout::Legacy, VERSION_LEGACY, &[bad, good])).unwrap();
    assert_eq!(dict.textures.len(), 1);
    assert_eq!(dict.stored.len(), 1);
    assert_eq!(dict.errors, ["texture #0: bad: unknown D3D9 format 0x1c8"]);
}

#[test]
fn a_small_unknown_legacy_code_is_not_taken_for_dxgi() {
    let spec = Spec { format: 71, ..Spec::default() };
    let dict = parse(&dictionary(Layout::Legacy, VERSION_LEGACY, &[spec])).unwrap();
    assert_eq!(dict.errors, ["texture #0: tex: unknown D3D9 format 0x47"]);
}

#[test]
fn an_enhanced_dictionary_is_read_with_its_fields() {
    let spec = Spec { name: "wall", width: 4, height: 4, format: 98, usage: 22, data: vec![5; 16], ..Spec::default() };
    let dict = parse(&dictionary(Layout::Enhanced, VERSION_ENHANCED, &[spec])).unwrap();
    assert!(dict.errors.is_empty(), "{:?}", dict.errors);
    assert_eq!((dict.layout, dict.version), (Layout::Enhanced, 5));
    let t = &dict.textures[0];
    assert_eq!((t.name.as_str(), t.format, t.usage, t.data.len()), ("wall", Format::BC7_UNORM, 22, 16));
    assert_eq!(dict.stored[0].template.len(), 128);
}

#[test]
fn enhanced_dimension_codes() {
    let make = |dimension, depth, size| Spec { format: 61, dimension, depth, data: vec![0; size], ..Spec::default() };
    let specs = [make(0, 1, 16), make(1, 1, 16), make(2, 3, 48), make(3, 0, 96), make(3, 8, 128)];
    let dict = parse(&dictionary(Layout::Enhanced, VERSION_ENHANCED, &specs)).unwrap();
    assert!(dict.errors.is_empty(), "{:?}", dict.errors);
    let got: Vec<_> = dict.textures.iter().map(|t| (t.dimension, t.depth)).collect();
    assert_eq!(
        got,
        [
            (Dimension::Texture2D, 1),
            (Dimension::Texture2D, 1),
            (Dimension::Texture3D, 3),
            (Dimension::Cube, 6),
            (Dimension::Cube, 8)
        ]
    );
}

#[test]
fn an_enhanced_format_without_a_size_is_an_unsupported_format() {
    let spec = Spec { name: "odd", format: 200, ..Spec::default() };
    let dict = parse(&dictionary(Layout::Enhanced, VERSION_ENHANCED, &[spec])).unwrap();
    assert_eq!(dict.errors, ["texture #0: odd: unsupported format DXGI 200"]);
}

#[test]
fn pixel_data_beyond_graphics_memory_is_an_error() {
    let spec = Spec { width: 16, height: 16, ..Spec::default() };
    let dict = parse(&dictionary(Layout::Legacy, VERSION_LEGACY, &[spec])).unwrap();
    assert_eq!(dict.errors.len(), 1);
    assert!(dict.errors[0].starts_with("texture #0: read of 128 bytes at 0x60000000"), "{}", dict.errors[0]);
}

#[test]
fn a_bad_texture_pointer_is_an_error_for_that_entry() {
    let mut res = dictionary(Layout::Legacy, VERSION_LEGACY, &[Spec::default()]);
    res.system[0x40..0x48].copy_from_slice(&0x1234u64.to_le_bytes());
    let dict = parse(&res).unwrap();
    assert_eq!(dict.errors, ["texture #0: pointer 0x125c is not a valid resource address"]);
}

#[test]
fn a_texture_list_at_the_end_of_the_address_space_is_an_error_per_entry() {
    // Found by fuzzing: the address of the second entry overflowed a u64.
    let mut res = dictionary(Layout::Legacy, VERSION_LEGACY, &[Spec::default(), Spec::default()]);
    res.system[0x30..0x38].copy_from_slice(&(u64::MAX - 4).to_le_bytes());
    let dict = parse(&res).unwrap();
    assert!(dict.textures.is_empty());
    assert_eq!(dict.errors.len(), 2);
    assert!(parse_at(&res, Resource::ROOT, true).is_ok_and(|d| d.errors.len() == 2));
}

#[test]
fn an_implausible_texture_count_is_refused() {
    let mut res = dictionary(Layout::Legacy, VERSION_LEGACY, &[]);
    res.system[0x38..0x3A].copy_from_slice(&5000u16.to_le_bytes());
    let err = parse(&res).unwrap_err();
    assert_eq!(err.to_string(), "implausible texture count 5000");
    assert!(parse_at(&res, Resource::ROOT, true).is_err());
}

#[test]
fn a_resource_too_small_for_the_root_is_an_error() {
    let res = Resource { version: VERSION_LEGACY, system: vec![0; 0x20], graphics: Vec::new() };
    assert!(parse(&res).is_err());
}

#[test]
fn an_empty_dictionary_has_no_textures_and_no_errors() {
    let dict = parse(&dictionary(Layout::Enhanced, VERSION_ENHANCED, &[])).unwrap();
    assert!(dict.textures.is_empty() && dict.errors.is_empty() && dict.stored.is_empty());
}

#[test]
fn an_older_version_is_read_as_legacy_when_that_works() {
    let res = dictionary(Layout::Legacy, 7, &[Spec { format: DXT1, ..Spec::default() }]);
    let dict = parse(&res).unwrap();
    assert_eq!((dict.layout, dict.textures.len(), dict.version), (Layout::Legacy, 1, 7));
}

#[test]
fn an_older_version_falls_back_to_the_enhanced_layout() {
    let res = dictionary(Layout::Enhanced, 7, &[Spec { format: 71, ..Spec::default() }]);
    let dict = parse(&res).unwrap();
    assert_eq!((dict.layout, dict.textures.len()), (Layout::Enhanced, 1));
}

#[test]
fn an_unreadable_older_version_names_the_version() {
    let mut m = Mem::new(0x100);
    m.u64(0x30, SYS + 0x40);
    m.u16(0x38, 1);
    let err = parse(&m.resource(9)).unwrap_err();
    assert_eq!(err.to_string(), "unsupported texture dictionary version 9");
}

#[test]
fn layout_texture_sizes() {
    assert_eq!(Layout::Legacy.texture_size(), 144);
    assert_eq!(Layout::Enhanced.texture_size(), 128);
    assert_eq!(Layout::Rdr2.texture_size(), 0xB0);
    assert_eq!(Layout::Gta4.texture_size(), 0x50);
}
