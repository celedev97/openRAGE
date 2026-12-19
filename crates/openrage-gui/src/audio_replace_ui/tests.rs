//! WAV files dropped on an audio container: which container they go to, the dialog, and the written result.

use super::*;
use crate::util::test_support::*;
use rage_formats::awc::Pcm;

fn wav_file(name: &str) -> LooseFile {
    LooseFile { rel: name.into(), source: PathBuf::from(name) }
}

fn place() -> Place {
    Place::Archive { vpath: "common.rpf".into(), in_overlay: false }
}

fn to(name: &str) -> Option<AwcTarget> {
    Some(AwcTarget { vpath: format!("common.rpf/{name}"), name: name.into(), place: place(), to: WavsTo::Named(None) })
}

/// The target for `files` dropped on the open listing with the row `selected` selected.
fn target(selected: Option<&str>, files: &[LooseFile]) -> Option<AwcTarget> {
    let selected = selected.map(index_of);
    with_app(|a| {
        let l = a.listing.as_ref().unwrap();
        target_of(l, selected.and_then(|i| l.items.get(i)), files, "mods").expect("not refused").map(|(t, _)| t)
    })
}

/// Why `files` are refused on the open listing.
fn refused(selected: Option<&str>, files: &[LooseFile]) -> String {
    let selected = selected.map(index_of);
    with_app(|a| {
        let l = a.listing.as_ref().unwrap();
        target_of(l, selected.and_then(|i| l.items.get(i)), files, "mods").expect_err("refused")
    })
}

#[test]
fn a_wav_goes_to_the_selected_container_or_the_one_named_like_it() {
    let s = game_folder();
    install_app(Some(&game_path(&s)));
    open_listing(&game_path(&s), "common.rpf");
    assert_eq!(target(Some("sounds.awc"), &[wav_file("x.wav")]), to("sounds.awc"));
    assert_eq!(target(None, &[wav_file("SOUNDS.wav")]), to("sounds.awc"));
    // The selected archive is no container; the name decides.
    assert_eq!(target(Some("inner.rpf"), &[wav_file("sounds.wav")]), to("sounds.awc"));
    assert_eq!(target(None, &[wav_file("other.wav")]), None, "copied as usual");
    assert_eq!(target(Some("sounds.awc"), &[wav_file("x.wav"), wav_file("y.txt")]), None);
}

#[test]
fn a_wav_dropped_in_an_opened_container_goes_to_it_and_its_selected_sound() {
    let awc = Arc::new(rage_formats::awc::Awc::parse(awc_bytes(), None).expect("awc"));
    let mut l =
        listing("mods/common.rpf/sfx/sounds.awc", Location::Audio { awc }, vec![item("0000abcd", ItemKind::Sound)]);
    l.origin = Origin::Mods;
    let (target, _) = target_of(&l, Some(&l.items[0]), &[wav_file("new.wav")], "mods").unwrap().expect("target");
    assert_eq!(target.name, "sounds.awc");
    assert_eq!(target.place, Place::Archive { vpath: "common.rpf/sfx".into(), in_overlay: true });
    assert_eq!(target.to, WavsTo::Named(Some(0xabcd)));
    let text = target_of(&l, None, &[wav_file("notes.txt")], "mods");
    assert_eq!(text, Err(ONLY_AUDIO.to_owned()), "a container is no folder to copy into");
}

fn tone() -> Pcm {
    Pcm { sample_rate: 22050, channels: 1, samples: (0..22050).map(|i| ((i % 100) * 300 - 15000) as i16).collect() }
}

fn wait_until(what: &str, mut done: impl FnMut() -> bool) {
    let start = Instant::now();
    while !done() {
        assert!(start.elapsed() < Duration::from_secs(10), "timed out waiting for {what}");
        std::thread::sleep(Duration::from_millis(20));
    }
}

#[test]
fn a_dropped_wav_replaces_the_sound_in_the_mods_folder() {
    let s = game_folder();
    let game = game_path(&s);
    install_app(Some(&game));
    let ui = headless();
    crate::callbacks::wire_archive(&ui);
    navigate_now(&ui, "common.rpf", true);
    ui.set_edit_mode(true);
    let wav = s.write("drop/sounds.wav", &tone().to_wav());
    let target = target(None, &[LooseFile { rel: "sounds.wav".into(), source: wav.clone() }]).expect("target");
    // What `dropped` does in the background, then on the UI thread.
    let replaced = convert(&game, None, &target, &Source::Wavs(vec![wav])).expect("converts");
    show(&ui, &game, target, replaced);
    assert!(ui.get_drop_visible());
    assert_eq!(ui.get_drop_title(), "Replace a sound of sounds.awc with sounds.wav");
    assert_eq!(ui.get_drop_names(), "00000007 ← sounds.wav: 2.0 s → 1.0 s, 8000 Hz → 22050 Hz, PCM");
    assert_eq!(ui.get_drop_mods_path(), "mods/common.rpf");
    assert_eq!(ui.get_drop_mods_note(), "sounds.awc is replaced.");
    let original = std::fs::read(game.join("common.rpf")).unwrap();
    ui.invoke_drop_copy(true);
    let rate = || openrage_app::audio::load(&game, None, "common.rpf/sounds.awc").ok().map(|a| a.sounds[0].sample_rate);
    wait_until("the container in the archive copy", || rate() == Some(22050));
    let awc = openrage_app::audio::load(&game, None, "common.rpf/sounds.awc").expect("as the game sees it");
    assert_eq!(awc.decode_sound(0).expect("decodes").samples, tone().samples);
    assert!(game.join("mods/common.rpf").is_file());
    assert_eq!(std::fs::read(game.join("common.rpf")).unwrap(), original, "the game's archive is untouched");
}

#[test]
fn a_stereo_wav_is_refused_with_its_name() {
    let s = game_folder();
    let game = game_path(&s);
    install_app(Some(&game));
    let stereo = Pcm { sample_rate: 8000, channels: 2, samples: vec![0; 8] };
    let wav = s.write("drop/sounds.wav", &stereo.to_wav());
    let err = convert(&game, None, &to("sounds.awc").unwrap(), &Source::Wavs(vec![wav])).unwrap_err();
    assert_eq!(err.to_string(), "sounds.wav has 2 channels; GTA V's sounds are mono: save it as mono (1 channel)");
}

#[test]
fn an_oac_goes_to_the_container_named_like_it_whatever_else_is_dropped() {
    let s = game_folder();
    install_app(Some(&game_path(&s)));
    open_listing(&game_path(&s), "common.rpf");
    let oac = LooseFile { rel: "sounds.oac".into(), source: PathBuf::from("/x/sounds.oac") };
    let folder = wav_file("sounds/00000007.wav");
    let found = with_app(|a| {
        target_of(
            a.listing.as_ref().unwrap(),
            None,
            &[oac.clone(), LooseFile { rel: folder.rel.clone(), source: folder.source.clone() }],
            "mods",
        )
    });
    assert_eq!(found, Ok(Some((to("sounds.awc").unwrap(), Source::Oac(PathBuf::from("/x/sounds.oac"))))));
    let two = refused(None, &[oac.clone(), wav_file("b.oac")]);
    assert_eq!(two, "2 .oac files: import one at a time, each is converted.");
    let mixed = refused(None, &[oac, wav_file("notes.txt")]);
    assert_eq!(mixed, "sounds.oac is converted, not copied: import it without other files (notes.txt).");
    assert!(replaces_sounds("sounds.awc", Path::new("/x/sounds.oac")));
    assert!(!replaces_sounds("sounds.ytd", Path::new("/x/sounds.oac")));
}

#[test]
fn an_oac_converts_with_its_fields_and_the_preview_lists_its_notes() {
    let s = game_folder();
    let game = game_path(&s);
    install_app(Some(&game));
    s.write("drop/sounds/00000007.wav", &tone().to_wav());
    s.write("drop/sounds/new.wav", &Pcm { sample_rate: 8000, channels: 1, samples: vec![1; 80] }.to_wav());
    let track = |name: &str, wave: &str| {
        format!(
            "\t\tWaveTrack {name}\r\n\t\t{{\r\n\t\t\tCompression ADPCM\r\n\t\t\tHeadroom 12\r\n\t\t\tWave {wave}\r\n\t\t\tEvents x\r\n\t\t}}\r\n"
        )
    };
    let text = format!(
        "Version 1 11\r\n{{\r\n\tIsStream False\r\n\tDescriptorsInOrder False\r\n\tEntries\r\n\t{{\r\n{}{}\t}}\r\n}}\r\n",
        track("0x00000007", "sounds\\00000007.wav"),
        track("NEW_ONE", "sounds\\new.wav")
    );
    let oac = s.write("drop/sounds.oac", text.as_bytes());
    let replaced = convert(&game, None, &to("sounds.awc").unwrap(), &Source::Oac(oac)).expect("converts");
    let (title, lines) = describe(&to("sounds.awc").unwrap(), &replaced);
    assert_eq!(title, "Replace 2 sounds of sounds.awc");
    let lines: Vec<&str> = lines.lines().collect();
    assert_eq!(lines[0], "00000007 ← sounds/00000007.wav: 2.0 s → 1.0 s, 8000 Hz → 22050 Hz, IMA ADPCM");
    assert!(lines[1].ends_with("← sounds/new.wav: new, 0.0 s, 8000 Hz, IMA ADPCM"), "{}", lines[1]);
    assert_eq!(lines[2], "Events of 0x00000007 (line 12) is not read; the container's own stay");
    let awc = rage_formats::awc::Awc::parse(replaced.data, None).expect("parses");
    assert_eq!(awc.sounds.len(), 2);
    assert!(awc.sounds.iter().all(|s| s.codec == rage_formats::awc::Codec::Adpcm));
}

/// An `.oac` of one sound (id 7) with its folder, as OpenIV exports `sounds.awc`; the `.oac`'s path.
fn export(s: &Scratch, name: &str) -> PathBuf {
    s.write(&format!("drop/{name}/00000007.wav"), &tone().to_wav());
    let text = format!(
        "Version 1 11\r\n{{\r\n\tIsStream False\r\n\tDescriptorsInOrder False\r\n\tEntries\r\n\t{{\r\n\
         \t\tWaveTrack 0x00000007\r\n\t\t{{\r\n\t\t\tCompression PCM\r\n\t\t\tWave {name}\\00000007.wav\r\n\t\t}}\r\n\
         \t}}\r\n}}\r\n"
    );
    s.write(&format!("drop/{name}.oac"), text.as_bytes())
}

const NO_OTHER: &str = "other.oac was not imported: there is no other.awc in this archive folder to convert it into. \
                        Open the folder that has other.awc, or select another .awc and use Replace…";

/// A window on `vpath` with editing unlocked.
fn window(s: &Scratch, vpath: &str) -> AppWindow {
    install_app(Some(&game_path(s)));
    let ui = headless();
    crate::callbacks::wire_archive(&ui);
    navigate_now(&ui, vpath, true);
    ui.set_edit_mode(true);
    ui.set_status("".into());
    ui
}

#[test]
fn importing_an_oac_converts_it_into_the_container_of_its_name() {
    let s = game_folder();
    let ui = window(&s, "common.rpf");
    let oac = export(&s, "sounds");
    archive_ops::archive_import(&ui, Some(vec![oac.clone()]));
    assert_eq!(ui.get_status(), "Converting audio for sounds.awc…");
    assert!(!ui.get_busy(), "nothing is written before the dialog is answered");
    // Picked together with its WAVs: the same.
    ui.set_status("".into());
    archive_ops::archive_import(&ui, Some(vec![oac, s.path().join("drop/sounds/00000007.wav")]));
    assert_eq!(ui.get_status(), "Converting audio for sounds.awc…");
}

#[test]
fn an_oac_its_folder_or_both_dropped_on_the_archive_are_converted() {
    let s = game_folder();
    let ui = window(&s, "common.rpf");
    let oac = export(&s, "sounds");
    let folder = s.path().join("drop/sounds");
    for paths in [vec![oac.clone()], vec![oac.clone(), folder.clone()], vec![folder]] {
        let files = drop_ui::collect(&paths).files;
        let found = with_app(|a| target_of(a.listing.as_ref().unwrap(), None, &files, "mods"));
        assert_eq!(found, Ok(Some((to("sounds.awc").unwrap(), Source::Oac(oac.clone())))), "{paths:?}");
        ui.set_status("".into());
        drop_ui::files_dropped(&ui, paths);
        assert_eq!(ui.get_status(), "Converting audio for sounds.awc…");
        assert!(!ui.get_drop_visible(), "no copy dialog");
    }
    let replaced = convert(&game_path(&s), None, &to("sounds.awc").unwrap(), &Source::Oac(oac)).expect("converts");
    let awc = rage_formats::awc::Awc::parse(replaced.data, None).expect("parses");
    assert_eq!(awc.decode_sound(0).expect("decodes").samples, tone().samples);
}

#[test]
fn an_oac_without_its_container_is_refused_and_never_copied() {
    let s = game_folder();
    let ui = window(&s, "common.rpf");
    let before = std::fs::read(game_path(&s).join("common.rpf")).unwrap();
    let oac = export(&s, "other");
    let folder = s.path().join("drop/other");
    archive_ops::archive_import(&ui, Some(vec![oac.clone()]));
    assert_eq!(ui.get_status_error(), NO_OTHER);
    for paths in [vec![oac.clone()], vec![oac.clone(), folder.clone()], vec![folder.clone()]] {
        ui.set_status_error("".into());
        drop_ui::files_dropped(&ui, paths);
        assert_eq!(ui.get_status_error(), NO_OTHER);
        assert!(!ui.get_drop_visible(), "no copy dialog");
    }
    // Another container that happens to be selected is not meant.
    assert_eq!(refused(Some("sounds.awc"), &drop_ui::collect(std::slice::from_ref(&oac)).files), NO_OTHER);
    // The folder without its .oac.
    std::fs::remove_file(&oac).unwrap();
    let wavs = refused(None, &drop_ui::collect(&[folder]).files);
    assert!(wavs.starts_with("The WAV files of other were not imported: there is no other.awc"), "{wavs}");
    assert!(!ui.get_busy());
    assert_eq!(std::fs::read(game_path(&s).join("common.rpf")).unwrap(), before);
    assert!(!game_path(&s).join("mods/common.rpf").exists());
}

#[test]
fn an_oac_dropped_on_a_folder_outside_archives_is_refused() {
    let s = game_folder();
    let ui = window(&s, "");
    let oac = export(&s, "other");
    drop_ui::files_dropped(&ui, vec![oac]);
    assert_eq!(ui.get_status_error(), NO_OTHER);
    assert!(!ui.get_drop_visible());
    // A folder of WAVs is an ordinary folder there.
    std::fs::remove_file(s.path().join("drop/other.oac")).unwrap();
    assert_eq!(target(None, &drop_ui::collect(&[s.path().join("drop/other")]).files), None);
}

#[test]
fn sounds_dropped_in_an_opened_container_are_converted() {
    let s = game_folder();
    let ui = window(&s, "common.rpf/sounds.awc");
    assert!(with_app(|a| matches!(a.listing.as_ref().unwrap().location, Location::Audio { .. })));
    drop_ui::files_dropped(&ui, vec![export(&s, "other")]);
    assert_eq!(ui.get_status(), "Converting audio for sounds.awc…");
}

const OPENED: &str = "common.rpf/sounds.awc";

fn opened() -> Opened {
    Opened { vpath: OPENED.into(), origin: Origin::Base }
}

/// The ids of the sounds listed in the file list, in order.
fn listed() -> Vec<String> {
    with_app(|a| a.listing.as_ref().unwrap().items.iter().map(|i| i.name.clone()).collect())
}

/// What the dialog's answer does, but on this thread (the testing backend has no event loop): writes `replaced`
/// into the mods copy, then shows the place with `row_to_select` selected.
fn write_and_show(ui: &AppWindow, game: &Path, target: &AwcTarget, replaced: Replaced) {
    let select = row_to_select(target, &replaced);
    let ops = vec![("sounds.awc".to_owned(), Op::Set(replaced.data))];
    let dest = openrage_app::install::Dest::Overlay;
    openrage_app::install::apply_to(game, None, "common.rpf", &ops, "test", dest).expect("written");
    let current = with_app(|a| a.listing.as_ref().unwrap().vpath.clone());
    archive_ops::show_applied(ui, &current, select.as_deref());
}

#[test]
fn an_opened_container_offers_the_edit_actions() {
    let s = game_folder();
    let ui = window(&s, OPENED);
    assert!(ui.get_audio_mode_folder() && !ui.get_archive_mode());
    assert_eq!(ui.get_audio_locked(), 0);
    let calls: std::rc::Rc<RefCell<Vec<&str>>> = std::rc::Rc::default();
    let log = |name: &'static str| {
        let calls = std::rc::Rc::clone(&calls);
        move || calls.borrow_mut().push(name)
    };
    ui.on_archive_import(log("import"));
    ui.on_archive_replace(log("replace"));
    ui.on_archive_delete(log("delete"));
    // The toolbar's button and the bar above the sounds; "Import files…" is the toolbar's.
    let click = |label: &str| {
        let found: Vec<_> = i_slint_backend_testing::ElementHandle::find_by_accessible_label(&ui, label).collect();
        assert!(!found.is_empty(), "no {label}");
        found.iter().for_each(|e| e.invoke_accessible_default_action());
        std::mem::take(&mut *calls.borrow_mut())
    };
    assert_eq!(click("Import files…"), ["import"]);
    assert_eq!(click("Import…"), ["import"]);
    assert!(click("Replace…").is_empty(), "no sound is selected");
    select_row(&ui, 0);
    assert_eq!(click("Replace…"), ["replace", "replace"]);
    for action in ["replace", "import", "delete"] {
        crate::callbacks::row_action(&ui, 0, action);
    }
    assert_eq!(std::mem::take(&mut *calls.borrow_mut()), ["replace", "import", "delete"]);
    // While editing is locked the buttons ask to unlock it.
    ui.set_edit_mode(false);
    assert!(click("Import files…").is_empty());
    assert!(ui.get_unlock_visible());
}

#[test]
fn a_locked_container_says_why_and_starts_nothing() {
    let s = game_folder();
    let ui = window(&s, OPENED);
    with_app(|a| {
        let Some(Location::Audio { awc }) = a.listing.as_mut().map(|l| &mut l.location) else { panic!("open") };
        let mut stream = (**awc).clone();
        stream.stream_format = Some(rage_formats::awc::StreamFormat { block_count: 1, block_size: 1, channels: 2 });
        *awc = Arc::new(stream);
    });
    refresh_files(&ui, None);
    assert_eq!(ui.get_audio_locked(), 1);
    let reason = "sounds.awc is streamed audio (music, radio, cutscenes): it can be played and saved as WAV, but \
                  not changed yet.";
    let wav = s.write("drop/00000007.wav", &tone().to_wav());
    let actions: [&dyn Fn(); 4] = [
        &|| archive_ops::archive_import(&ui, None),
        &|| archive_ops::archive_replace(&ui),
        &|| archive_ops::archive_delete(&ui),
        &|| drop_ui::files_dropped(&ui, vec![wav.clone()]),
    ];
    for action in actions {
        ui.set_status_error("".into());
        action();
        assert_eq!(ui.get_status_error(), reason);
    }
    assert!(!ui.get_busy() && !ui.get_drop_visible());
}

#[test]
fn only_gta_v_containers_can_be_changed() {
    let s = game_folder();
    let awc = Awc::parse(awc_bytes(), None).expect("awc");
    assert_eq!(locked(&awc, Some(&game_path(&s))), None);
    s.write("rdr2/RDR2.exe", b"");
    assert_eq!(locked(&awc, Some(&s.path().join("rdr2"))), Some(Locked::OtherGame));
    assert_eq!(Locked::code(Some(Locked::OtherGame)), 2);
}

#[test]
fn a_replaced_sound_is_shown_in_the_container_that_stays_open() {
    let s = game_folder();
    let game = game_path(&s);
    let ui = window(&s, OPENED);
    // Named after nothing: it goes to the sound it was picked for.
    let wav = s.write("drop/my horn.wav", &tone().to_wav());
    replace_sound(&ui, &opened(), 7, wav.clone());
    assert_eq!(ui.get_status(), "Converting audio for sounds.awc…");
    let target = opened().target("mods", WavsTo::Sound(7)).expect("target");
    let replaced = convert(&game, None, &target, &Source::Wavs(vec![wav])).expect("converts");
    show(&ui, &game, target.clone(), replaced.clone());
    assert!(ui.get_drop_visible());
    assert_eq!(ui.get_drop_title(), "Replace a sound of sounds.awc with my horn.wav");
    assert_eq!(ui.get_drop_mods_path(), "mods/common.rpf");
    let before = std::fs::read(game.join("common.rpf")).unwrap();
    write_and_show(&ui, &game, &target, replaced);
    assert!(ui.get_audio_mode_folder(), "still the container");
    assert_eq!(with_app(|a| a.listing.as_ref().unwrap().vpath.clone()), OPENED);
    assert_eq!(listed(), ["00000007"]);
    assert_eq!(with_app(|a| a.selected), Some(0), "the new sound is selected");
    let rate = with_app(|a| match &a.listing.as_ref().unwrap().location {
        Location::Audio { awc } => awc.sounds[0].sample_rate,
        _ => 0,
    });
    assert_eq!(rate, 22050, "and it is the new one");
    assert_eq!(std::fs::read(game.join("common.rpf")).unwrap(), before, "the game's archive is untouched");
    openrage_app::install::undo_last(&game).expect("undone");
    navigate_now(&ui, OPENED, false);
    let awc = openrage_app::audio::load(&game, None, OPENED).expect("reads");
    assert_eq!(awc.sounds[0].sample_rate, 8000, "undo brings the old sound back");
}

#[test]
fn imported_wavs_are_added_and_single_sounds_deleted() {
    let s = game_folder();
    let game = game_path(&s);
    let ui = window(&s, OPENED);
    let wav = s.write("drop/0000000a.wav", &tone().to_wav());
    import_files(&ui, &opened(), std::slice::from_ref(&wav));
    assert_eq!(ui.get_status(), "Converting audio for sounds.awc…");
    import_files(&ui, &opened(), &[s.write("drop/notes.txt", b"x")]);
    assert_eq!(ui.get_status_error(), ONLY_AUDIO);
    let target = opened().target("mods", WavsTo::NamedOrNew).expect("target");
    let replaced = convert(&game, None, &target, &Source::Wavs(vec![wav])).expect("converts");
    assert!(describe(&target, &replaced).1.contains("0000000a ← 0000000a.wav: new, 1.0 s"));
    write_and_show(&ui, &game, &target, replaced);
    assert_eq!(listed(), ["00000007", "0000000a"]);
    assert_eq!(with_app(|a| a.selected), Some(1));
    // As the game sees it, so the added sound is there to delete.
    let data = without(&game, None, OPENED, &[7]).expect("written");
    assert_eq!(Awc::parse(data, None).expect("parses").sounds.iter().map(|s| s.id).collect::<Vec<_>>(), [10]);
    let all = without(&game, None, OPENED, &[7, 10]).unwrap_err();
    assert_eq!(format!("{all:#}"), "cannot write sounds.awc: a container needs at least one sound");
    assert_eq!(deleted("sounds.awc", &[7]), "Deleted sound 00000007 of sounds.awc");
    assert_eq!(deleted("sounds.awc", &[7, 10]), "Deleted 2 sounds of sounds.awc");
}

#[test]
fn a_change_made_in_the_audio_player_leaves_the_file_list_where_it_is() {
    let s = game_folder();
    let ui = window(&s, "common.rpf");
    let wav = s.write("drop/x.wav", &tone().to_wav());
    let target = opened().target("mods", WavsTo::Sound(7)).expect("target");
    let replaced = convert(&game_path(&s), None, &target, &Source::Wavs(vec![wav])).expect("converts");
    assert_eq!(row_to_select(&target, &replaced).as_deref(), Some("sounds.awc"));
    navigate_now(&ui, "common.rpf/data", true);
    assert_eq!(row_to_select(&target, &replaced), None);
}

#[test]
fn the_channels_of_an_adpcm_stream_can_be_replaced_but_no_sound_added_or_deleted() {
    let s = game_folder();
    let ui = window(&s, OPENED);
    with_app(|a| {
        let Some(Location::Audio { awc }) = a.listing.as_mut().map(|l| &mut l.location) else { panic!("open") };
        let mut stream = (**awc).clone();
        stream.stream_format = Some(rage_formats::awc::StreamFormat { block_count: 1, block_size: 1, channels: 2 });
        stream.sounds.iter_mut().for_each(|s| s.codec = rage_formats::awc::Codec::Adpcm);
        *awc = Arc::new(stream);
    });
    refresh_files(&ui, None);
    assert_eq!(ui.get_audio_locked(), 3);
    assert!(Locked::can_replace(Some(Locked::StreamChannels)) && !Locked::can_replace(Some(Locked::Stream)));
    let reason = "sounds.awc is streamed audio: its channels can be replaced, but sounds cannot be added or deleted.";
    let actions: [&dyn Fn(); 2] = [&|| archive_ops::archive_import(&ui, None), &|| archive_ops::archive_delete(&ui)];
    for action in actions {
        ui.set_status_error("".into());
        action();
        assert_eq!(ui.get_status_error(), reason);
    }
}
