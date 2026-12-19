use slint::Model;

use super::*;
use crate::util::test_support::*;

fn awc() -> Arc<Awc> {
    let s = game_folder();
    install_app(Some(&game_path(&s)));
    match container_window::list("common.rpf/sounds.awc")().expect("listed").location {
        Location::Audio { awc } => awc,
        _ => panic!("not an audio container"),
    }
}

/// A player with the test container read into it, without playing it.
fn window() -> (AppWindow, SoundWindow, Shared) {
    let awc = awc();
    with_app(|a| a.cfg.track_autoplay = Some(false));
    let ui = headless();
    open(&ui, "common.rpf/sounds.awc");
    let (id, win, state) =
        OPEN.with(|o| o.borrow().last().map(|(i, w, s)| (*i, w.clone_strong(), Rc::clone(s)))).expect("a window");
    loaded(&win, id, Ok((awc, Origin::Base)));
    (ui, win, state)
}

fn track(id: u32, secs: f32) -> Track {
    Track { id, sample_rate: 48_000, codec: "PCM".into(), secs }
}

fn silence(seconds: usize) -> Arc<Pcm> {
    Arc::new(Pcm { sample_rate: 1, channels: 1, samples: vec![0; seconds] })
}

#[test]
fn tracks_are_named_by_their_place_or_their_hash() {
    let t = track(0x0051_64f6, 1.0);
    assert_eq!(track_name(&t, 0, None, false), "Track 1");
    assert_eq!(track_name(&t, 4, None, true), "0x005164F6");
    assert_eq!(track_name(&t, 0, Some("radio"), false), "radio (stream)");
    assert_eq!(track_name(&t, 0, Some("radio"), true), "0x005164F6");
}

#[test]
fn rates_and_the_summary_read_like_the_player_of_openiv() {
    assert_eq!(rate(48_000), "48,000 Hz");
    assert_eq!(rate(44_100), "44,100 Hz");
    assert_eq!(rate(800), "800 Hz");
    assert_eq!(summary(&[track(1, 3.0), track(2, 4.0)]), "2 tracks, 0:07.0");
    assert_eq!(summary(&[track(1, 2.0)]), "1 track, 0:02.0");
}

#[test]
fn the_container_is_listed_with_rate_codec_and_length() {
    let awc = awc();
    let tracks = tracks(&awc);
    assert_eq!(tracks, [Track { id: 7, sample_rate: 8000, codec: "PCM".into(), secs: 2.0 }]);
}

#[test]
fn the_player_lists_the_tracks_and_takes_its_options_from_the_settings() {
    let (_ui, win, state) = window();
    assert!(!win.get_loading() && !win.get_autoplay() && !win.get_play_next() && !win.get_show_hash());
    let row = win.get_tracks().row_data(0).expect("a track");
    assert_eq!((row.name.as_str(), row.rate.as_str(), row.codec.as_str()), ("Track 1", "8,000 Hz", "PCM"));
    assert_eq!(row.length, "0:02.0");
    assert_eq!((win.get_summary().as_str(), win.get_picked(), win.get_current()), ("1 track, 0:02.0", 0, -1));
    assert!(state.borrow().current.is_none(), "it waits to be played");

    // Showing the hash renames the tracks; the options are kept in the settings.
    win.set_show_hash(true);
    win.set_play_next(true);
    win.invoke_options_changed();
    assert_eq!(win.get_tracks().row_data(0).map(|r| r.name.to_string()), Some("0x00000007".to_owned()));
    assert_eq!(
        with_app(|a| (a.cfg.track_autoplay, a.cfg.track_next, a.cfg.track_hash)),
        (Some(false), Some(true), Some(true))
    );
}

#[test]
fn playing_a_track_makes_it_the_current_one_until_it_is_decoded() {
    let (_ui, win, state) = window();
    win.invoke_play_track(0);
    assert_eq!((win.get_current(), win.get_picked()), (0, 0));
    assert_eq!(win.get_time(), "0:00.0 / 0:02.0", "the length is known before the sound");
    let generation = state.borrow().generation;
    // Previous and next stay within the list.
    win.invoke_step(5);
    win.invoke_step(-5);
    assert_eq!(state.borrow().current, Some(0));
    assert_eq!(state.borrow().generation, generation + 2, "each start drops a sound still decoding");
}

#[test]
fn seeking_while_stopped_sets_where_playback_starts_within_the_track() {
    let mut s = State { pcm: Some(silence(10)), ..State::default() };
    s.seek(4.0);
    assert_eq!((s.start, s.position()), (4.0, 4.0));
    s.seek(99.0);
    assert_eq!(s.start, 10.0);
    s.output = Some(audio::Output::silent(silence(10), Duration::ZERO));
    s.seek(6.0);
    assert_eq!(s.start, 10.0, "a running output moves instead");
    assert!(s.position() >= 6.0 && s.position() < 7.0);
}

#[test]
fn a_track_that_played_to_its_end_stops_there_unless_asked_to_go_on() {
    let (_ui, win, state) = window();
    {
        let mut s = state.borrow_mut();
        s.current = Some(0);
        s.pcm = Some(silence(2));
        s.output = Some(audio::Output::silent(silence(2), Duration::from_secs(2)));
    }
    refresh(&win, &state);
    assert!(state.borrow().output.is_none() && !win.get_playing() && !win.get_paused());
    assert_eq!(win.get_position(), 0.0);
}

#[test]
fn closing_the_player_forgets_it_and_a_late_sound() {
    let (ui, win, state) = window();
    let count = OPEN.with(|o| o.borrow().len());
    open(&ui, "common.rpf/sounds.awc");
    assert_eq!(OPEN.with(|o| o.borrow().len()), count, "the same container brings its player");
    let generation = state.borrow().generation;
    win.invoke_close_window();
    assert_eq!(OPEN.with(|o| o.borrow().len()), count - 1);
    assert!(state.borrow().generation > generation);
}

#[test]
fn export_writes_one_wav_per_track() {
    let awc = awc();
    let out = Scratch::new("sound-window-export");
    let msg = write_sounds(&awc, None, out.path(), "sounds");
    assert!(msg.starts_with("Saved 1 WAV file(s)"), "{msg}");
    assert!(out.path().join("sounds_00000007.wav").is_file());
}

#[test]
fn toggling_pauses_and_resumes_a_running_sound_and_waits_for_one_still_decoding() {
    assert!(State::default().toggle().is_none(), "nothing decoded yet");
    let mut s = State { pcm: Some(silence(10)), ..State::default() };
    s.output = Some(audio::Output::silent(silence(10), Duration::ZERO));
    assert_eq!(s.toggle(), Some(Ok(())));
    assert!(!s.output.as_ref().expect("an output").is_playing());
    assert_eq!(s.toggle(), Some(Ok(())));
    assert!(s.output.as_ref().expect("an output").is_playing());
}

/// The test container with another sound, id 9.
fn two_sounds() -> Arc<Awc> {
    let new = Pcm { sample_rate: 8000, channels: 1, samples: vec![1; 8000] };
    let data = awc().with_sounds(&[rage_formats::awc::NewSound::new(9, &new)], rage_formats::awc::Order::Kept);
    Arc::new(Awc::parse(data.expect("written"), None).expect("parses"))
}

#[test]
fn a_changed_container_is_listed_again_and_an_unchanged_one_plays_on() {
    let (_ui, win, state) = window();
    let id = state.borrow().id;
    win.invoke_play_track(0);
    let same = state.borrow().awc.clone().expect("read");
    reloaded(&win, id, Ok((same, Origin::Base)));
    assert_eq!(win.get_current(), 0, "nothing changed");
    reloaded(&win, id, Ok((two_sounds(), Origin::Mods)));
    assert_eq!((win.get_tracks().row_count(), win.get_current(), win.get_picked()), (2, -1, 0));
    assert_eq!(state.borrow().origin, Some(Origin::Mods));
    // A track deleted from the end: the picked row stays within the list.
    win.set_picked(1);
    reloaded(&win, id, Ok((awc(), Origin::Mods)));
    assert_eq!((win.get_tracks().row_count(), win.get_picked()), (1, 0));
    reloaded(&win, id, Err("gone".into()));
    assert_eq!(win.get_status(), "Cannot read the container again: gone");
}

#[test]
fn deleting_a_track_asks_to_unlock_editing_first() {
    let (ui, win, _state) = window();
    assert_eq!(win.get_locked(), 0);
    win.invoke_edit("delete".into());
    assert!(ui.get_unlock_visible());
    assert!(win.get_status().contains("Editing is locked"), "{}", win.get_status());
}

#[test]
fn a_stream_cannot_be_edited() {
    let (ui, win, state) = window();
    let mut stream = (*awc()).clone();
    stream.stream_format = Some(rage_formats::awc::StreamFormat { block_count: 1, block_size: 1, channels: 2 });
    let id = state.borrow().id;
    reloaded(&win, id, Ok((two_sounds(), Origin::Base)));
    stream.data.push(0);
    reloaded(&win, id, Ok((Arc::new(stream), Origin::Base)));
    assert_eq!(win.get_locked(), 1);
    win.invoke_edit("delete".into());
    assert!(!ui.get_unlock_visible());
}
