//! The compressed resource files around the page data: RSC7 (GTA V), RSC5
//! (GTA IV) and DDS textures imported by the user.
#![no_main]

use libfuzzer_sys::fuzz_target;
use rage_resource::Resource;

fuzz_target!(|data: &[u8]| {
    let _ = Resource::from_rsc7(data);
    let _ = Resource::from_rsc5(data);
    let _ = rage_resource::rsc5_header(data);
    if let Ok(texture) = rage_formats::dds::from_dds("fuzz", data) {
        let _ = texture.to_rgba();
    }
});
