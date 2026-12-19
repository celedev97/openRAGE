use rage_resource::rsc5::Pages;
use rage_resource::rsc5_header;

use super::channel::Runs;
use super::*;

const CLASS: u32 = 0x006A_EF64;

fn bits(v: &[f32]) -> Vec<u32> {
    v.iter().map(|x| x.to_bits()).collect()
}

fn track(kind: u8, format: u8, bone: u16, values: Values, frames: usize, stride: usize) -> Track {
    let mut t = Track { kind, format, bone, blocks: Vec::new() };
    t.set(&values, &block_frames(frames, stride)).unwrap();
    t
}

fn animation(name: &str, frames: usize) -> Animation {
    let stride = stride_for(frames);
    let each = |f: &dyn Fn(usize) -> Vec<u32>| (0..frames).map(f).collect::<Values>();
    Animation {
        path: format!("pack:/{name}.anim"),
        hash: rage_core::hash::joaat(name),
        words: [0x01F1_0001, 7, 2, 0],
        frames,
        stride,
        duration: (frames - 1) as f32 / 30.0,
        tracks: vec![
            track(0, 0, 0, each(&|f| bits(&[f as f32, 0.5, -0.0])), frames, stride),
            track(1, 1, 417, each(&|_| bits(&[0.0, 0.0, 0.0, 1.0])), frames, stride),
            track(1, 1, 418, each(&|f| bits(&[0.0, f as f32 * 0.01, 0.0, 1.0])), frames, stride),
            track(21, 2, 9, each(&|f| vec![if f == 1 { 0x7FC0_0001 } else { 0 }]), frames, stride),
            track(128, 3, 0, each(&|f| vec![u32::from(f > 2) * 0x40]), frames, stride),
        ],
    }
}

fn dictionary() -> Dictionary {
    let mut animations = vec![animation("walk", 5), animation("run", 600)];
    animations.sort_by_key(|a| a.hash);
    // A channel only the game's files have.
    let quantised = Channel::Quantised {
        bits: 2,
        count: 5,
        scale: 0.5f32.to_bits(),
        offset: 1f32.to_bits(),
        data: vec![0b01_11_10_01_00],
    };
    let walk = animations.iter_mut().find(|a| a.name() == "walk").unwrap();
    walk.tracks[2].blocks[0][1] = quantised;
    Dictionary { class: 1, classes: Classes::test(CLASS, 0), page_map: vec![0xCD; PAGE_MAP_SIZE], animations }
}

fn written(d: &Dictionary) -> Dictionary {
    let file = d.write(0).unwrap();
    let (kind, flags) = rsc5_header(&file).unwrap();
    assert_eq!((kind, Pages::graphics(flags).size()), (TYPE, 0));
    read(&Resource::from_rsc5(&file).unwrap()).unwrap()
}

#[test]
fn a_dictionary_reads_back_as_written() {
    let d = dictionary();
    let back = written(&d);
    assert_eq!(back, d);
    assert_eq!(back.animations.iter().find(|a| a.name() == "run").unwrap().tracks[0].blocks.len(), 3);
    let (checked, _) = check(&Resource::from_rsc5(&d.write(0).unwrap()).unwrap(), 0).unwrap();
    assert_eq!(checked, Checked { animations: 2, tracks: 10, values: 605 * (3 + 4 + 4 + 1 + 1) });
}

#[test]
fn the_viewer_reads_what_was_written() {
    let res = Resource::from_rsc5(&dictionary().write(0).unwrap()).unwrap();
    let seen = crate::wad::parse_wad(&res).unwrap();
    let run = seen.animations.iter().find(|a| a.frames == 600).unwrap();
    assert_eq!(run.value(0, 599.0).unwrap(), [599.0, 0.5, 0.0, 0.0]);
    assert_eq!(run.value(0, 256.0).unwrap()[0], 256.0);
}

#[test]
fn the_text_form_changes_nothing_by_itself() {
    let mut d = dictionary();
    let text = d.to_text().unwrap();
    assert!(text.contains("\nanimation walk\n  frames 5\n"), "{text}");
    assert!(text.contains("  track rotation 417\n    0 0 0 1\n"));
    assert!(text.contains("  track kind128 0\n    0 0x0\n    3 0x40\n"));
    assert!(text.contains("0x7fc00001"));
    assert!(!d.apply_text(&text).unwrap().any());
    assert_eq!(d, dictionary());
}

#[test]
fn changed_values_survive_and_the_rest_stays() {
    let mut d = dictionary();
    let text = "animation WALK\nframes 5\ntrack translation 0\n9.5 1 2\ntrack kind128 0\n0 1\n4 0x80\n";
    let changes = d.apply_text(text).unwrap();
    assert_eq!(changes, Changes { changed: vec!["WALK".into()], ..Default::default() });
    let back = written(&d);
    let a = back.animations.iter().find(|a| a.name() == "walk").unwrap();
    let values = |t: usize| a.tracks[t].values(&a.block_frames()).unwrap();
    assert_eq!(values(0), vec![bits(&[9.5, 1.0, 2.0]); 5]);
    assert_eq!(values(4), [1, 1, 1, 1, 0x80].map(|v| vec![v]));
    let old = dictionary();
    let was = old.animations.iter().find(|a| a.name() == "walk").unwrap();
    assert_eq!(a.tracks[1..4], was.tracks[1..4], "other tracks keep their channels");
}

#[test]
fn animations_are_added_removed_and_made_longer() {
    let mut d = dictionary();
    let walk = d.animations.iter().find(|a| a.name() == "walk").unwrap();
    let mut text = String::from("remove run\n");
    let longer: String = (0..7).map(|f| format!("{f} 0 0\n")).collect();
    text += &format!("animation jump\nframes 7\ntrack translation 0\n{longer}");
    for t in &walk.tracks[1..] {
        let numbers = ["0", "0", "0", "0"][..t.shape().unwrap().width()].join(" ");
        let line = if t.format == 3 { "0 0".into() } else { numbers };
        text += &format!("track kind{} {}\n{line}\n", t.kind, t.bone);
    }
    let changes = d.apply_text(&text).unwrap();
    assert_eq!((changes.added, changes.removed), (vec!["jump".to_owned()], vec!["run".to_owned()]));
    let back = written(&d);
    assert!(back.same_as(&d));
    let a = back.animations.iter().find(|a| a.name() == "jump").unwrap();
    assert_eq!((a.frames, a.duration, a.words[1]), (7, 0.2, 7));
    assert_eq!(a.tracks[0].values(&a.block_frames()).unwrap()[6], bits(&[6.0, 0.0, 0.0]));
}

#[test]
fn texts_that_make_no_sense_are_refused() {
    let refused = |text: &str| dictionary().apply_text(text).unwrap_err().to_string();
    assert!(refused("frames 3").contains("line 1"));
    assert!(refused("animation walk\n").contains("frames"));
    assert!(refused("animation walk\nframes 5\ntrack rotation 1\n0 0 0 1").contains("no track rotation 1"));
    assert!(refused("animation walk\nframes 5\ntrack rotation 417\n0 0 1").contains("4 numbers"));
    assert!(refused("animation walk\nframes 5\ntrack rotation 417\n0 0 0 1\n0 0 0 1").contains("2 lines"));
    assert!(refused("animation walk\nframes 5\ntrack rotation 417\n0 0 x 1").contains("\"x\""));
    assert!(refused("animation walk\nframes 5\ntrack kind128 0\n1 1").contains("frame 1"));
    assert!(refused("animation walk\nframes 5\ntrack kind128 0\n0 1\n2 2\n2 3").contains("frame 2"));
    assert!(refused("animation walk\nframes 9").contains("every track"));
    assert!(refused("animation new\nframes 5").contains("same tracks"));
    assert!(refused("remove what").contains("what"));
    assert!(refused("remove walk\nremove run").contains("needs an animation"));
}

#[test]
fn what_is_not_known_is_refused() {
    let good = Resource::from_rsc5(&dictionary().write(0).unwrap()).unwrap();
    let mut other = good.clone();
    other.version = 8;
    assert!(read(&other).is_err());
    // Another class of the first channel.
    let find = |res: &Resource, word: u32| {
        res.system.as_chunks::<4>().0.iter().position(|w| u32::from_le_bytes(*w) == word).unwrap() * 4
    };
    let mut other = good.clone();
    let at = find(&good, CLASS + 2312);
    other.system[at] ^= 4;
    assert!(read(&other).unwrap_err().to_string().contains("another class"));
    let mut other = good;
    other.system[at + 5] = 77;
    assert!(read(&other).unwrap_err().to_string().contains("unknown kind"));
}

#[test]
fn event_lengths_are_stored_as_the_game_does() {
    let frames = vec![1, 0, 0, 0, 0, 0];
    // From a file of the game.
    let game = Runs { values: vec![1, 0], bits: 9, shift: 2, code: vec![0x63] };
    assert_eq!(game.frames().unwrap(), frames);
    assert_eq!(Runs::encode(&frames), game);
}

#[test]
fn rotations_by_three_angles_are_kept() {
    let mut d = dictionary();
    let walk = d.animations.iter_mut().find(|a| a.name() == "walk").unwrap();
    walk.tracks[1].blocks = vec![vec![Channel::Constant(0), Channel::Constant(1f32.to_bits()), Channel::Constant(0)]];
    assert_eq!(written(&d), d);
    let text = d.to_text().unwrap();
    assert!(text.contains("  track rotation 417\n    0 1 0\n"), "{text}");
    let changes = d.apply_text("animation walk\nframes 5\ntrack rotation 417\n0 2 0\n").unwrap();
    assert!(changes.any());
    assert!(written(&d).to_text().unwrap().contains("  track rotation 417\n    0 2 0\n"));
    check(&Resource::from_rsc5(&d.write(0).unwrap()).unwrap(), 0).unwrap();
}

#[test]
fn files_of_the_ballad_of_gay_tony_keep_their_classes() {
    let mut d = dictionary();
    for table in [2, 1] {
        d.classes = Classes::test(CLASS, table);
        assert_eq!(written(&d), d);
    }
    let res = Resource::from_rsc5(&d.write(0).unwrap()).unwrap();
    check(&res, 0).unwrap();
    let first = read(&Resource::from_rsc5(&dictionary().write(0).unwrap()).unwrap()).unwrap();
    assert_ne!(first.classes, d.classes);
}

#[test]
fn movements_of_textures_have_the_hash_of_their_model() {
    let joaat = rage_core::hash::joaat;
    assert_eq!(name_hash("sign_uv_3"), joaat("sign").wrapping_add(4));
    assert_eq!(name_hash("walk_uv_fast"), joaat("walk_uv_fast"));
    let mut d = dictionary();
    (d.animations[0].path, d.animations[0].hash) = ("pack:/sign_uv_0.anim".into(), joaat("sign").wrapping_add(1));
    assert!(written(&d).same_as(&d));
}
