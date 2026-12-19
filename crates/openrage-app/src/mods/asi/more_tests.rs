use super::*;

fn loader(file: &str, for_enhanced: Option<bool>) -> Loader {
    Loader { file: file.into(), description: String::new(), for_enhanced }
}

fn status_of(enhanced: bool, loaders: Vec<Loader>, script_hook: bool, mods: &[(&str, bool)]) -> Status {
    Status {
        enhanced,
        loaders,
        script_hook,
        mods: mods.iter().map(|(n, e)| AsiMod { name: (*n).into(), enabled: *e, size: 1 }).collect(),
        proton: None,
        battleye: false,
    }
}

#[test]
fn a_loaders_dll_name_is_its_file_name_without_the_extension() {
    assert_eq!(loader("XInput1_4.dll", None).dll(), "xinput1_4");
    assert_eq!(loader("dinput8.DLL", None).dll(), "dinput8");
    assert_eq!(loader("Version.Dll", None).dll(), "version.dll", "only .dll and .DLL are cut off");
    assert_eq!(loader("noextension", None).dll(), "noextension");
}

#[test]
fn the_loader_for_this_edition_is_preferred_to_one_that_fits_both() {
    let both = loader("version.dll", None);
    let enhanced = loader("xinput1_4.dll", Some(true));
    let legacy = loader("dinput8.dll", Some(false));
    let pick = |enhanced_game: bool, loaders: Vec<Loader>| {
        status_of(enhanced_game, loaders, true, &[]).loader().map(|l| l.file.clone())
    };
    assert_eq!(pick(true, vec![both.clone(), enhanced.clone(), legacy.clone()]).as_deref(), Some("xinput1_4.dll"));
    assert_eq!(pick(false, vec![both.clone(), enhanced.clone(), legacy]).as_deref(), Some("dinput8.dll"));
    assert_eq!(pick(true, vec![both, loader("x.dll", Some(false))]).as_deref(), Some("version.dll"));
    assert_eq!(pick(true, vec![loader("x.dll", Some(false))]), None);
    assert_eq!(pick(true, Vec::new()), None);
}

#[test]
fn without_proton_the_loader_always_runs() {
    assert!(status_of(true, Vec::new(), false, &[]).loader_runs());
}

#[test]
fn a_game_without_a_loader_is_told_to_install_one() {
    let problems = status_of(false, Vec::new(), true, &[("a.asi", true)]).problems();
    assert_eq!(problems, ["No ASI loader in the game folder: install one (Script Hook V comes with one)."]);
}

#[test]
fn a_loader_for_the_other_edition_is_named() {
    let s = status_of(false, vec![loader("xinput1_4.dll", Some(true)), loader("a.dll", Some(true))], true, &[]);
    assert_eq!(
        s.problems(),
        [
            "The ASI loader in the game folder (xinput1_4.dll, a.dll) is for the other edition of the game, not GTA V Legacy."
        ]
    );
    let enhanced = status_of(true, vec![loader("d.dll", Some(false))], true, &[]);
    assert!(enhanced.problems()[0].ends_with("not GTA V Enhanced."), "{:?}", enhanced.problems());
}

#[test]
fn script_hook_is_only_missed_when_an_enabled_mod_exists() {
    let fine = loader("x.dll", None);
    let missing = |mods: &[(&str, bool)]| status_of(true, vec![fine.clone()], false, mods).problems();
    assert_eq!(missing(&[("a.asi", true)]), ["Script Hook V (ScriptHookV.dll) is missing: most ASI mods need it."]);
    assert!(missing(&[("a.asi", false)]).is_empty());
    assert!(missing(&[]).is_empty());
    assert!(status_of(true, vec![fine], true, &[("a.asi", true)]).problems().is_empty());
}

#[test]
fn a_proton_that_overrides_the_loader_elsewhere_is_a_problem() {
    let mut s = status_of(true, vec![loader("xinput1_4.dll", Some(true))], true, &[]);
    s.proton = Some(Proton { app_id: "1".into(), prefix: PathBuf::from("prefix-that-does-not-exist") });
    assert!(!s.loader_runs());
    let problems = s.problems();
    assert_eq!(problems.len(), 1);
    assert!(problems[0].starts_with("Proton uses its own xinput1_4.dll instead of the loader"), "{problems:?}");
    assert!(problems[0].contains("WINEDLLOVERRIDES=\"xinput1_4=n,b\""), "{problems:?}");
    s.loaders.clear();
    assert!(!s.loader_runs(), "no loader, no run");
}

#[test]
fn only_native_first_overrides_load_the_game_folders_dll() {
    for yes in ["native", "n", "native,builtin", " n , b", "n,b"] {
        assert!(loads_native(yes), "{yes}");
    }
    for no in ["builtin", "b,n", "builtin,native", "", "disabled", "nativeish"] {
        assert!(!loads_native(no), "{no}");
    }
}

#[test]
fn asi_names_are_plain_file_names() {
    assert_eq!(checked_name("Trainer.ASI").unwrap(), "Trainer.ASI");
    for bad in ["x.dll", "a/b.asi", "a\\b.asi", "c:x.asi", ".hidden.asi", "tab\t.asi", "new\nline.asi", "", ".asi"] {
        let error = checked_name(bad).unwrap_err().to_string();
        assert_eq!(error, format!("{bad:?} is not the name of an .asi file"), "{bad:?}");
    }
}

#[test]
fn the_disabled_folder_is_inside_openrages_folder() {
    let dir = disabled_dir(Path::new("game"));
    assert_eq!(dir, Path::new("game").join(".openrage").join("disabled-asi"));
}

#[test]
fn loaders_are_known_by_their_file_names() {
    for name in ["xinput9_1_0.dll", "d3d11.dll", "d3d9.dll", "dinput.dll", "winmm.dll", "dsound.dll", "dxgi.dll"] {
        assert!(is_loader_name(name), "{name}");
    }
    for name in ["wininet.dll", "winhttp.dll", "binkw64.dll", "bink2w64.dll", "version", "xinput1_3"] {
        assert!(is_loader_name(name), "{name}");
    }
    for name in ["kernel32.dll", "scripthookv.dll", "", "my.asi"] {
        assert!(!is_loader_name(name), "{name}");
    }
}

#[test]
fn a_dll_without_loader_words_is_not_a_loader() {
    assert!(identify_loader("xinput1_4.dll", b"").is_none());
    let utf16 = "Ultimate ASI Loader".encode_utf16().flat_map(u16::to_le_bytes).collect::<Vec<u8>>();
    let l = identify_loader("dsound.dll", &utf16).unwrap();
    assert_eq!((l.description.as_str(), l.for_enhanced), ("Ultimate ASI Loader", None));
    let both = identify_loader("a.dll", b"Ultimate ASI Loader LOADER: Loading *.asi plugins").unwrap();
    assert_eq!(both.description, "Ultimate ASI Loader", "the Ultimate loader's own words win");
}

#[test]
fn values_are_read_from_steam_manifests() {
    let acf = "\"AppState\"\n{\n\t\"appid\"\t\t\"3240220\"\n\t\"name\"\t\t\"Grand Theft Auto V\"\n\t\"installdir\"\t\"GTA V\"\n}\n";
    assert_eq!(acf_value(acf, "appid").as_deref(), Some("3240220"));
    assert_eq!(acf_value(acf, "installdir").as_deref(), Some("GTA V"));
    assert_eq!(acf_value(acf, "name").as_deref(), Some("Grand Theft Auto V"));
    assert_eq!(acf_value(acf, "missing"), None);
    assert_eq!(acf_value("\"appid\"\n", "appid"), None, "a key without a value");
    assert_eq!(acf_value("", "appid"), None);
}

#[test]
fn an_override_is_found_in_its_section_only_and_ignoring_case() {
    let reg = "[Software\\\\Wine\\\\DllOverrides] 1\n\"DInput8\"=\"native,builtin\"\n\"other\"=\"x\"\n\n[Software\\\\Other] 1\n\"late\"=\"y\"\n";
    assert_eq!(dll_override(reg, "dinput8").as_deref(), Some("native,builtin"));
    assert_eq!(dll_override(reg, "other").as_deref(), Some("x"));
    assert_eq!(dll_override(reg, "late"), None);
    assert_eq!(dll_override("", "x"), None);
}

#[test]
fn removing_an_override_that_is_not_there_changes_nothing() {
    let reg = "WINE REGISTRY Version 2\n\n[Software\\\\Wine\\\\DllOverrides] 1\n\"a\"=\"native\"\n";
    assert_eq!(with_override(reg, "b", None), reg);
}

#[test]
fn a_new_override_goes_to_the_end_of_the_last_section() {
    let reg = "[Software\\\\Wine\\\\DllOverrides] 1\n\"a\"=\"native\"\n";
    assert_eq!(with_override(reg, "b", Some("native,builtin")), format!("{reg}\"b\"=\"native,builtin\"\n"));
    let empty = with_override("", "b", Some("native"));
    assert_eq!(empty, "\n[Software\\\\Wine\\\\DllOverrides]\n\"b\"=\"native\"\n");
}

#[test]
fn lines_are_inserted_before_the_blank_lines_that_end_a_section() {
    let mut out = vec!["[s]".to_owned(), "a".to_owned(), String::new(), "  ".to_owned()];
    insert_before_blank(&mut out, "new".to_owned());
    assert_eq!(out, ["[s]", "a", "new", "", "  "]);
    let mut blank = vec![String::new()];
    insert_before_blank(&mut blank, "x".to_owned());
    assert_eq!(blank, [String::new(), "x".to_owned()], "a section of blank lines only gets it at the end");
}

#[test]
fn a_dll_override_needs_a_plain_dll_name() {
    let proton = Proton { app_id: "1".into(), prefix: PathBuf::from("prefix-that-does-not-exist") };
    for bad in ["", "a b", "a/b", "x\"y", "ü"] {
        let error = set_proton_override(&proton, bad, true).unwrap_err().to_string();
        assert_eq!(error, format!("{bad:?} is not a DLL name"));
    }
}

#[test]
fn only_wine_with_the_games_prefix_counts_as_using_it() {
    let args = |a: &[&str]| a.iter().map(|s| (*s).to_owned()).collect::<Vec<_>>();
    let env = |e: &'static str| move || Ok(e.to_owned());
    let broken = || Err(std::io::Error::other("no access"));
    assert!(uses_prefix(&args(&["/x/PlayGTAV.exe"]), env(""), "1"));
    assert!(uses_prefix(&args(&["C:\\g\\GTA5.EXE"]), env(""), "1"));
    assert!(uses_prefix(&args(&["wine64-preloader"]), env("WINEPREFIX=/l/steamapps/compatdata/1/pfx\0"), "1"));
    assert!(uses_prefix(&args(&["/x/proton", "run"]), env("STEAM_COMPAT_DATA_PATH=/l/compatdata/1\0"), "1"));
    assert!(uses_prefix(&args(&["pressure-vessel-wrap"]), env("WINEPREFIX=/l/compatdata/1/pfx"), "1"));
    assert!(!uses_prefix(&args(&["wine64"]), env("WINEPREFIX=/l/compatdata/12/pfx"), "1"), "app 12 is not app 1");
    assert!(!uses_prefix(&args(&["wine64"]), env("HOME=/l/compatdata/1/\0"), "1"), "only the prefix variables count");
    assert!(!uses_prefix(&args(&["wine64"]), broken, "1"), "an unreadable environment counts as not in use");
    assert!(!uses_prefix(&[], env(""), "1"));
}

#[test]
fn enhanced_does_not_count_a_loader_named_dinput8_as_fitting() {
    let ultimate = |file: &str| loader(file, None);
    let pick = |enhanced_game: bool, loaders: Vec<Loader>| {
        status_of(enhanced_game, loaders, true, &[]).loader().map(|l| l.file.clone())
    };
    assert_eq!(pick(true, vec![ultimate("dinput8.dll")]), None);
    assert_eq!(pick(true, vec![ultimate("DInput8.DLL")]), None);
    assert_eq!(pick(true, vec![ultimate("dinput8.dll"), ultimate("xinput1_4.dll")]).as_deref(), Some("xinput1_4.dll"));
    assert_eq!(pick(true, vec![ultimate("version.dll")]).as_deref(), Some("version.dll"));
    // Legacy imports dinput8.dll.
    assert_eq!(pick(false, vec![ultimate("dinput8.dll")]).as_deref(), Some("dinput8.dll"));
}

#[test]
fn enhanced_with_only_a_dinput8_loader_is_told_what_to_do() {
    let s = status_of(true, vec![loader("dinput8.dll", None)], true, &[]);
    assert_eq!(
        s.problems(),
        [
            "GTA V Enhanced does not load an ASI loader named dinput8.dll (it loads xinput1_4.dll): rename it, or install the loader as xinput1_4.dll."
        ]
    );
}
