use std::path::Path;

use super::*;

#[test]
fn hashes_are_read_in_both_spellings() {
    assert_eq!(bare_hash("hash_0E0E822D"), Some(0x0E0E_822D));
    assert_eq!(bare_hash("0x0E0E822D"), Some(0x0E0E_822D));
    assert_eq!(bare_hash("hash_64C136F030398043"), None);
    assert_eq!(bare_hash("hash_brown"), None);
    assert_eq!(bare_hash64("0x64C136F030398043"), Some(0x64C1_36F0_3039_8043));
    assert_eq!(value_hash("Tempesta"), joaat("tempesta"));
    assert_eq!(value_hash(""), 0);
    assert_ne!(name_hash("Name"), name_hash("name"), "field names are hashed as spelled");
}

#[test]
fn fields_are_found_by_name_or_by_its_hash() {
    let hashed = format!("hash_{:08X}", jenkins_bytes(b"fMass"));
    let fields = vec![(hashed, "1500".to_owned()), ("empty".to_owned(), String::new())];
    assert_eq!(field(&fields, "fMass"), Some("1500"));
    assert_eq!(field(&fields, "empty"), None);
}

#[test]
fn only_known_hashes_get_a_name() {
    let mut names = Names::new();
    names.add("Zz_Test_Car");
    assert_eq!(names.show(&format!("0x{:08X}", joaat("zz_test_car"))), "Zz_Test_Car");
    assert_eq!(names.show("0x00C0FFE1"), "hash_00C0FFE1");
    assert_eq!(names.show("0x00000000"), "");
    assert_eq!(names.show("0x0000000000000000"), "");
    assert_eq!(names.show("12.5"), "12.5");
    names.add_listed("<Other><L><Item>zz_other</Item></L></Other>", name_hash("R"));
    assert_ne!(names.of(joaat("zz_other")), "zz_other");
    names.add_listed(
        "<R><L><Item>zz_listed</Item><Item>hash_00C0FFE1</Item><Item value=\"3\" /></L></R>",
        name_hash("R"),
    );
    assert_eq!(names.of(joaat("zz_listed")), "zz_listed");
    assert_eq!(names.of(0x00C0_FFE1), "hash_00C0FFE1");
}

#[test]
fn a_label_of_an_unknown_value_is_none() {
    assert_eq!(label("VC_OFF_ROAD", "VC_").as_deref(), Some("off road"));
    assert_eq!(label("hash_C3E4F1AC", "VC_"), None);
    assert_eq!(label("", "VC_"), None);
}

/// A text table with these labels.
fn texts(entries: &[(&str, &str)]) -> Texts {
    let items: String = entries
        .iter()
        .map(|(key, text)| {
            format!("<Item key=\"hash_{:08X}\"><Value type=\"t\"><Text>{text}</Text></Value></Item>", joaat(key))
        })
        .collect();
    Texts::parse(&format!("<R><Entries>{items}</Entries></R>"))
}

#[test]
fn empty_texts_do_not_count() {
    let texts = texts(&[("car", "Car"), ("gone", "_")]);
    assert_eq!(texts.of(Some("CAR")), Some("Car"));
    assert_eq!(texts.of(Some("gone")), None);
    assert_eq!(texts.of(None), None);
}

#[test]
fn models_are_drawables_and_fragments() {
    assert_eq!(model_name("a.b.#dr"), Some(("a.b", false)));
    assert_eq!(model_name("A.#FT"), Some(("A", true)));
    assert_eq!(model_name("a.#bdr"), None);
    assert_eq!(model_name("a"), None);
    let mut models = Models::default();
    models.add(&File { index: 0, size: 0, path: "x.rpf/Sled.#ft".to_owned() });
    assert_eq!(models.0.get(&joaat("sled")).map(String::as_str), Some("x.rpf/Sled.#ft"));
    assert_eq!(models.stems().collect::<Vec<_>>(), ["Sled"]);
}

#[test]
fn a_folder_without_the_game_has_no_assets() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("src/gta6");
    for category in Category::ALL {
        assert!(catalogue(category, &dir).is_empty());
    }
}

/// Reads the catalogues of a real game and loads a few models of each
/// (`OPENRAGE_SAMPLE`: how many):
/// `OPENRAGE_GAME_DIR=… cargo test -p openrage-app --release gta6_game -- --ignored --nocapture`
#[test]
#[ignore = "needs GTA VI"]
fn gta6_game_gives_assets_whose_models_load() {
    let game = std::env::var("OPENRAGE_GAME_DIR").expect("OPENRAGE_GAME_DIR");
    let game = Path::new(&game);
    // As the programs do: with the names learned when the game was indexed.
    if std::env::var_os("OPENRAGE_NO_LEARNED_NAMES").is_none() {
        crate::rpf9::register(std::sync::Arc::new(|_| {}));
    }
    let sample = std::env::var("OPENRAGE_SAMPLE").ok().and_then(|s| s.parse().ok()).unwrap_or(12usize);
    // The first access reads the game's executable and names.
    let start = std::time::Instant::now();
    assert!(!Texts::read(game).0.is_empty());
    println!("first access and texts: {:.1?}", start.elapsed());
    for category in Category::ALL {
        let start = std::time::Instant::now();
        let assets = catalogue(category, game);
        let took = start.elapsed();
        let count = |keep: &dyn Fn(&&Asset) -> bool| assets.iter().filter(keep).count();
        println!(
            "\n{}: {} in {took:.1?}; {} with a model, {} without a name, {} titled, {} with numbers, {} with extra",
            category.key(),
            assets.len(),
            count(&|a| a.model_path.is_some()),
            count(&|a| bare_hash(&a.name).is_some()),
            count(&|a| !a.title.is_empty()),
            count(&|a| !a.stats.is_empty()),
            count(&|a| !a.extra.is_empty()),
        );
        assert!(!assets.is_empty());
        let unique: std::collections::HashSet<_> = assets.iter().map(|a| a.name.to_ascii_lowercase()).collect();
        assert_eq!(unique.len(), assets.len(), "two entries with one name");
        let mut classes = std::collections::BTreeMap::<&str, usize>::new();
        assets.iter().for_each(|a| *classes.entry(&a.class).or_default() += 1);
        println!("  classes: {classes:?}");
        let with_model: Vec<&Asset> = assets.iter().filter(|a| a.model_path.is_some()).collect();
        let (mut tried, mut bare) = (0, Vec::new());
        for asset in with_model.iter().step_by((with_model.len() / sample).max(1)) {
            let model = crate::models::load(game, None, asset.model_path.as_deref().unwrap());
            let textures = model.map(|m| m.external.iter().map(|(_, d)| d.textures.len()).sum::<usize>());
            tried += 1;
            if !matches!(textures, Ok(1..)) {
                bare.push(format!("{}: {textures:?}", asset.name));
            }
            if tried <= 12 {
                println!(
                    "  {} | {} | {} | {} | {:?} | {textures:?}",
                    asset.name, asset.title, asset.class, asset.info, asset.stats
                );
            }
        }
        println!("  {tried} models loaded, {} without textures: {bare:?}", bare.len());
        if let Some(asset) = with_model.first() {
            println!("  ids: {:?}\n  fields: {:?}\n  extra: {:?}", asset.ids, asset.fields, asset.extra);
        }
    }
}
