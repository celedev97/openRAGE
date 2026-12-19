use crate::texture::{Dimension, Format, Texture, mip_side};

fn texture(format: Format, width: u32, height: u32, levels: u32) -> Texture {
    Texture {
        name: "t".into(),
        width,
        height,
        depth: 1,
        levels,
        format,
        dimension: Dimension::Texture2D,
        usage: 0,
        data: Vec::new(),
    }
}

#[test]
fn d3d9_codes_map_to_dxgi_and_back() {
    let pairs = [
        (21, Format::B8G8R8A8_UNORM),
        (22, Format::B8G8R8X8_UNORM),
        (25, Format::B5G5R5A1_UNORM),
        (28, Format::A8_UNORM),
        (32, Format::R8G8B8A8_UNORM),
        (50, Format::R8_UNORM),
        (0x3154_5844, Format::BC1_UNORM),
        (0x3354_5844, Format::BC2_UNORM),
        (0x3554_5844, Format::BC3_UNORM),
        (0x3149_5441, Format::BC4_UNORM),
        (0x3249_5441, Format::BC5_UNORM),
        (0x2037_4342, Format::BC7_UNORM),
    ];
    for (code, format) in pairs {
        assert_eq!(Format::from_d3d9(code), Some(format));
        assert_eq!(format.to_d3d9(), Some(code));
    }
}

#[test]
fn unknown_d3d9_codes_and_formats_without_one_give_none() {
    assert_eq!(Format::from_d3d9(0), None);
    assert_eq!(Format::from_d3d9(0xDEAD_BEEF), None);
    assert_eq!(Format::R16G16B16A16_FLOAT.to_d3d9(), None);
    assert_eq!(Format::BC6H_UF16.to_d3d9(), None);
}

#[test]
fn block_bytes_by_family() {
    for code in [70, 71, 72, 79, 80, 81] {
        assert_eq!(Format(code).block_bytes(), Some(8), "code {code}");
    }
    for code in [73, 74, 75, 76, 77, 78, 82, 83, 84, 94, 95, 96, 97, 98, 99] {
        assert_eq!(Format(code).block_bytes(), Some(16), "code {code}");
    }
    assert_eq!(Format::R8G8B8A8_UNORM.block_bytes(), None);
    assert_eq!(Format(100).block_bytes(), None);
}

#[test]
fn bits_per_pixel_by_range() {
    let table = [
        (Format::R32G32B32A32_FLOAT, Some(128)),
        (Format(6), Some(96)),
        (Format::R16G16B16A16_UNORM, Some(64)),
        (Format::R8G8B8A8_UNORM, Some(32)),
        (Format::R8G8_UNORM, Some(16)),
        (Format::B5G6R5_UNORM, Some(16)),
        (Format::B4G4R4A4_UNORM, Some(16)),
        (Format::R8_UNORM, Some(8)),
        (Format::B8G8R8X8_UNORM, Some(32)),
        (Format::BC1_UNORM, None),
        (Format(0), None),
        (Format(200), None),
    ];
    for (format, bits) in table {
        assert_eq!(format.bits_per_pixel(), bits, "code {}", format.0);
    }
}

#[test]
fn block_or_pixel_bytes_covers_blocks_pixels_and_unknown() {
    assert_eq!(Format::BC1_UNORM.block_or_pixel_bytes(), 8);
    assert_eq!(Format::BC7_UNORM.block_or_pixel_bytes(), 16);
    assert_eq!(Format::R8G8B8A8_UNORM.block_or_pixel_bytes(), 4);
    assert_eq!(Format::R8_UNORM.block_or_pixel_bytes(), 1);
    assert_eq!(Format::R32G32B32A32_FLOAT.block_or_pixel_bytes(), 16);
    assert_eq!(Format(200).block_or_pixel_bytes(), 8);
}

#[test]
fn pitch_rounds_blocks_up_and_clamps_zero_sizes() {
    assert_eq!(Format::BC1_UNORM.pitch(5, 5), Some((16, 32)));
    assert_eq!(Format::BC3_UNORM.pitch(0, 0), Some((16, 16)));
    assert_eq!(Format::R8_UNORM.pitch(3, 2), Some((3, 6)));
    assert_eq!(Format::B5G6R5_UNORM.pitch(0, 0), Some((2, 2)));
    assert_eq!(Format(200).pitch(4, 4), None);
}

#[test]
fn srgb_flag_is_set_only_for_srgb_codes() {
    for code in [29, 72, 75, 78, 91, 93, 99] {
        assert!(Format(code).is_srgb(), "code {code}");
    }
    for code in [28, 71, 74, 77, 87, 98, 0] {
        assert!(!Format(code).is_srgb(), "code {code}");
    }
}

#[test]
fn names_come_from_the_table_or_fall_back_to_the_code() {
    assert_eq!(Format::R8G8B8A8_UNORM.name(), "R8G8B8A8_UNORM");
    assert_eq!(Format::BC1_UNORM.name(), "BC1");
    assert_eq!(Format::BC7_UNORM_SRGB.name(), "BC7_SRGB");
    assert_eq!(Format::B4G4R4A4_UNORM.name(), "B4G4R4A4");
    assert_eq!(Format(3).name(), "DXGI 3");
    assert_eq!(Format(0).name(), "DXGI 0");
}

#[test]
fn usage_names_by_code() {
    let named = [
        (1, "default"),
        (2, "terrain"),
        (3, "cloud density"),
        (4, "cloud normal"),
        (5, "cable"),
        (6, "fence"),
        (8, "script"),
        (9, "water flow"),
        (10, "water foam"),
        (11, "water fog"),
        (12, "water ocean"),
        (14, "foam opacity"),
        (16, "diffuse mip sharpen"),
        (18, "diffuse dark"),
        (19, "diffuse alpha opaque"),
        (20, "diffuse"),
        (21, "detail"),
        (22, "normal"),
        (23, "specular"),
        (24, "emissive"),
        (25, "tint palette"),
        (26, "skip processing"),
    ];
    for (usage, name) in named {
        let t = Texture { usage, ..texture(Format::BC1_UNORM, 4, 4, 1) };
        assert_eq!(t.usage_name(), name);
    }
    for usage in [0, 7, 13, 15, 17, 27, 255] {
        let t = Texture { usage, ..texture(Format::BC1_UNORM, 4, 4, 1) };
        assert_eq!(t.usage_name(), "unknown");
    }
}

#[test]
fn level_sizes_halve_and_stop_at_one_block() {
    let t = texture(Format::BC1_UNORM, 16, 8, 5);
    let sizes: Vec<_> = (0..5).map(|l| t.level_size(l)).collect();
    assert_eq!(sizes, [Some(64), Some(16), Some(8), Some(8), Some(8)]);
}

#[test]
fn mip_sides_halve_and_stay_at_one_for_any_level() {
    assert_eq!([0, 1, 2, 3, 4].map(|l| mip_side(16, l)), [16, 8, 4, 2, 1]);
    assert_eq!(mip_side(0, 0), 1);
    assert_eq!(mip_side(u32::MAX, 31), 1);
    assert_eq!(mip_side(u32::MAX, 32), 1);
    assert_eq!(mip_side(16, u32::MAX), 1);
}

#[test]
fn levels_past_the_width_in_bits_are_one_block() {
    // Found by fuzzing: a texture with 32 or more levels overflowed the shift.
    let t = texture(Format::BC1_UNORM, 16, 16, 40);
    assert_eq!(t.level_size(39), Some(8));
    assert_eq!(t.level_size(u32::MAX), Some(8));
    assert_eq!(t.expected_size(), Some(128 + 32 + 8 * 38));
}

#[test]
fn sizes_no_usize_holds_are_none() {
    assert_eq!(Format::R8G8B8A8_UNORM.pitch(u32::MAX, u32::MAX), None);
    assert_eq!(Format::BC1_UNORM.pitch(u32::MAX, u32::MAX), Some((8 << 30, 8 << 60)));
    assert_eq!(texture(Format::R8G8B8A8_UNORM, u32::MAX, u32::MAX, 1).expected_size(), None);
    let cube = Texture { depth: 6, dimension: Dimension::Cube, ..texture(Format::BC1_UNORM, u32::MAX, u32::MAX, 1) };
    assert_eq!(cube.expected_size(), None);
}

#[test]
fn level_size_of_an_unknown_format_is_none() {
    assert_eq!(texture(Format(200), 4, 4, 1).level_size(0), None);
}

#[test]
fn expected_size_sums_levels_and_multiplies_by_slices() {
    let mut t = texture(Format::R8G8B8A8_UNORM, 4, 4, 3);
    assert_eq!(t.expected_size(), Some(64 + 16 + 4));
    t.depth = 6;
    t.dimension = Dimension::Cube;
    assert_eq!(t.expected_size(), Some(6 * 84));
    t.depth = 0;
    assert_eq!(t.expected_size(), Some(84));
}

#[test]
fn expected_size_with_an_unknown_format_is_none() {
    assert_eq!(texture(Format(200), 4, 4, 2).expected_size(), None);
}

#[test]
fn expected_size_with_no_levels_is_zero() {
    assert_eq!(texture(Format::BC1_UNORM, 4, 4, 0).expected_size(), Some(0));
}
