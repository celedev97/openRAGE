//! Formats read straight from a file's bytes: text tables, metadata, audio,
//! video headers, map masks, height maps, scripts and more. The first input
//! byte picks the parser.
#![no_main]

use libfuzzer_sys::fuzz_target;
use rage_formats::{anim, audio, meta, model, script, text, video, world};

fuzz_target!(|data: &[u8]| {
    let Some((&selector, d)) = data.split_first() else { return };
    match selector % 15 {
        0 => drop(text::gxt2::parse(d)),
        1 => drop(text::gxt::parse(d)),
        2 => drop(meta::pso::parse(d)),
        3 => drop(meta::rbf::parse(d)),
        4 => drop(meta::psin::parse(d)),
        5 => drop(world::msk::parse(d)),
        6 => drop(world::hmap::parse(d)),
        7 => drop(world::wpl::parse(d)),
        8 => drop(video::bink::read(d)),
        9 => drop(audio::ivaud::decode(d)),
        10 => drop(anim::move6::parse(d)),
        11 => drop(script::sco::parse(d, None)),
        12 => drop(model::ydr_write::read_back(d)),
        13 => {
            if let Ok(awc) = audio::awc::Awc::parse(d.to_vec(), None) {
                for i in 0..awc.sounds.len().min(4) {
                    if let Ok(pcm) = awc.decode_sound(i) {
                        let _ = pcm.to_wav();
                    }
                }
            }
        }
        _ => drop(audio::awc::decode_adpcm(d, d.len() * 2)),
    }
});
