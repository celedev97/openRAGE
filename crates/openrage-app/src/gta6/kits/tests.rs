use super::*;

fn key(name: &str) -> String {
    format!("hash_{:016X}", hash64(name.as_bytes()))
}

/// A kit with a shirt, the same shirt in red, a hidden one, and a head.
fn kit() -> Kit {
    let xml = format!(
        r#"<hash_8DCB4CF5>
 <hash_05269A03><Item><Kits>
  <Item><hash_65121749>shirt</hash_65121749><hash_080EEC39 />
   <States>
    <Item><hash_3EADDCD7>base</hash_3EADDCD7><hash_46D26D93 value="4278255361" />
     <hash_E7CB9E1B><hash_41ACF8EB>{shirt}</hash_41ACF8EB><hash_EAD733FC>{cloth}</hash_EAD733FC></hash_E7CB9E1B></Item>
    <Item><hash_3EADDCD7>open</hash_3EADDCD7><hash_46D26D93 value="0" />
     <hash_E7CB9E1B><hash_41ACF8EB>{open}</hash_41ACF8EB><hash_EAD733FC /></hash_E7CB9E1B></Item>
   </States>
   <hash_5ECF9331>colours</hash_5ECF9331><hash_C4D75D79 value="0" /><hash_F4FB3DEC value="0" /><hash_AB5D2A85 value="0" />
   <hash_12F85293 /></Item>
  <Item><hash_65121749>red shirt</hash_65121749><hash_080EEC39>shirt</hash_080EEC39><States />
   <hash_5ECF9331 /><hash_C4D75D79 value="1" /><hash_F4FB3DEC value="255" /><hash_AB5D2A85 value="9" />
   <hash_12F85293 /></Item>
  <Item><hash_65121749>nothing</hash_65121749><hash_080EEC39 /><States /><hash_12F85293 /></Item>
  <Item><hash_65121749>head</hash_65121749><hash_080EEC39 />
   <States><Item><hash_3EADDCD7>base</hash_3EADDCD7><hash_46D26D93 value="0" />
    <hash_E7CB9E1B><hash_41ACF8EB>{shirt}</hash_41ACF8EB><hash_EAD733FC /></hash_E7CB9E1B></Item></States>
   <hash_12F85293><Item key="garment"><Value><Item>no</Item></Value></Item>
    <Item key="hash_4BFD27DD"><Value><Item>my_head</Item></Value></Item></hash_12F85293></Item>
 </Kits></Item></hash_05269A03>
 <hash_9BCF5F90><Item><Kits>
  <Item><hash_65121749>outfit</hash_65121749><hash_FB5BB20D>
   <Item><hash_65121749>top</hash_65121749><hash_3EADDCD7 /></Item>
   <Item><hash_65121749>head</hash_65121749><hash_3EADDCD7>base</hash_3EADDCD7></Item>
   <Item><hash_65121749>unknown</hash_65121749><hash_3EADDCD7 /></Item></hash_FB5BB20D></Item>
  <Item><hash_65121749>top</hash_65121749><hash_FB5BB20D>
   <Item><hash_65121749>red shirt</hash_65121749><hash_3EADDCD7>open</hash_3EADDCD7></Item>
   <Item><hash_65121749>nothing</hash_65121749><hash_3EADDCD7>base</hash_3EADDCD7></Item>
   <Item><hash_65121749>top</hash_65121749><hash_3EADDCD7 /></Item></hash_FB5BB20D></Item>
 </Kits></Item></hash_9BCF5F90></hash_8DCB4CF5>"#,
        shirt = key("shirt_model"),
        open = key("shirt_open"),
        cloth = key("cloth"),
    );
    Kit::parse(&xml).unwrap()
}

fn colours() -> Palettes {
    palettes(
        r#"<R><S><hash_E457962D><Item><hash_66771820 value="colours" /><hash_08676A67><Item value="4278190335" />
        <Item value="4278190081" /></hash_08676A67></Item></hash_E457962D></S></R>"#,
    )
}

#[test]
fn an_outfit_gives_its_pieces_with_what_their_parents_say() {
    // Blue above green above red.
    assert_eq!(colours()[&joaat("colours")], [[255, 0, 0], [1, 0, 0]]);
    let pieces = kit().pieces(joaat("outfit"), &colours());
    // The assembly that lists itself ends, and what has no model is left out.
    let shirts: Vec<&Piece> = pieces.iter().filter(|p| p.head.is_none()).collect();
    assert!(shirts.len() <= MAX_DEPTH + 1 && shirts.windows(2).all(|w| w[0] == w[1]));
    let shirt = shirts[0];
    assert_eq!(shirt.model, hash64(b"shirt_open"), "the wanted state");
    assert_eq!(shirt.albedo, hash64(b"cloth"), "else the base state");
    assert_eq!(shirt.colour, Some([0, 255, 1]), "the state's before the palette's");
    assert_eq!(shirt.palette, Some([Some([1, 0, 0]), None, None]));
    let head = pieces.last().unwrap();
    assert_eq!((head.head, head.model), (Some(joaat("my_head")), hash64(b"shirt_model")));
    assert_eq!((head.colour, head.palette), (None, None));
    assert!(kit().pieces(joaat("none"), &colours()).is_empty());
}

#[test]
fn a_palette_colours_clothes_without_an_average_colour() {
    let mut kit = kit();
    kit.items.get_mut(&joaat("shirt")).unwrap().states[0].colour = None;
    let colour = |item: &str| kit.piece(joaat(item), 0, &colours()).unwrap().colour;
    assert_eq!(colour("red shirt"), Some([1, 0, 0]));
    assert_eq!(colour("shirt"), None, "number 0 is no choice");
}

#[test]
fn peds_name_their_kit_and_skeleton() {
    let item = |name: &str, kit: &str, skeleton: &str| {
        format!(
            r#"<Item><hash_E91FA78E value="{}" /><hash_ACEC22BE value="{name}" /><hash_93124EBD value="{}" /></Item>"#,
            key(kit),
            key(skeleton)
        )
    };
    let items = [item("cat_b", "k1", "cat"), item("cat", "k2", "cat"), item("man", "k3", "ambient_malebody")];
    let peds = peds(&format!("<R><hash_5A24736F>{}</hash_5A24736F></R>", items.concat()));
    assert_eq!(peds.len(), 3);
    assert_eq!(own_skeleton(&peds, "cat").unwrap().kit, hash64(b"k2"), "the one of that name");
    assert_eq!(own_skeleton(&peds[..1], "cat").unwrap().kit, hash64(b"k1"));
    assert_eq!(own_skeleton(&peds, "ambient_malebody"), None);
    assert_eq!(own_skeleton(&peds, "dog"), None);

    let outfits = outfits(
        r#"<R><hash_A0DAB8B2><Item><key value="cat" /><value><Item><hash_FC7EAA76 value="a" /></Item>
        <Item><hash_FC7EAA76 value="b" /></Item></value></Item></hash_A0DAB8B2></R>"#,
    );
    assert_eq!(outfits[&joaat("cat")], [joaat("a"), joaat("b")]);
}

/// A picture of 10 pixels, the first `n` of them `a`, the others `b`.
fn pixels(a: [u8; 3], n: usize, b: [u8; 3]) -> Vec<u8> {
    (0..10).map(|i| if i < n { a } else { b }).flat_map(|[r, g, b]| [r, g, b, 255]).collect()
}

#[test]
fn masks_and_black_pictures_are_told_from_colours() {
    let is = |a, n, b| picture(&pixels(a, n, b), MASK_WITH_PALETTE);
    assert_eq!(is([0, 0, 0], 5, [32, 33, 32]), Picture::Nothing);
    assert_eq!(is([255, 128, 0], 5, [0, 120, 255]), Picture::Mask);
    assert_eq!(is([0, 90, 0], 6, [120, 128, 60]), Picture::Mask, "mixed colours");
    assert_eq!(is([190, 140, 120], 6, [0, 90, 0]), Picture::Colours);
    assert_eq!(is([255, 255, 255], 5, [0, 0, 0]), Picture::Colours, "black does not count");
    // A red shoe is no mask if it has no palette.
    assert_eq!(picture(&pixels([160, 20, 40], 9, [90, 80, 80]), MASK), Picture::Colours);
}

#[test]
fn a_piece_is_shown_in_its_picture_its_palette_or_its_average_colour() {
    let plain =
        |data: Vec<u8>| Texture { width: 10, height: 1, data, ..crate::gta6::models::plain_texture("t", [0; 3]) };
    let palette = Some([Some([100, 50, 10]), Some([20, 40, 60]), None]);
    let piece = Piece { albedo: 7, colour: Some([1, 2, 3]), palette, ..Piece::default() };

    let real = colouring(&piece, &|_| Some(plain(pixels([190, 140, 120], 5, [90, 80, 70])))).unwrap();
    assert!(real.picture && real.texture.name == "t" && real.texture.data.is_empty(), "the pools have it");
    let mask = |_: u64| Some(plain(pixels([0, 64, 0], 5, [255, 64, 0])));
    let masked = colouring(&piece, &mask).unwrap().texture;
    assert_eq!((masked.width, masked.name.as_str()), (10, "t (64320a 14283c -)"));
    assert_eq!((&masked.data[..4], &masked.data[36..]), (&[50, 25, 5, 255][..], &[10, 20, 30, 255][..]));
    // Without a palette a mask is shown as it is.
    let bare = Piece { palette: None, ..piece.clone() };
    assert_eq!(colouring(&bare, &mask).unwrap().texture.name, "t");

    let black = |_: u64| Some(plain(pixels([0; 3], 10, [0; 3])));
    for none in [&black as &dyn Fn(u64) -> Option<Texture>, &|_| None] {
        let average = colouring(&piece, none).unwrap();
        assert!(!average.picture);
        assert_eq!(
            (average.texture.name.as_str(), &average.texture.data[..4]),
            ("010203 (average colour)", &[1, 2, 3, 255][..])
        );
        assert!(colouring(&Piece { colour: None, ..piece.clone() }, none).is_none());
    }
}

#[test]
fn an_average_colour_is_opaque() {
    let data = vec![10, 20, 30, 0, 30, 40, 51, 0];
    let texture = Texture { width: 2, height: 1, data, ..crate::gta6::models::plain_texture("t", [0; 3]) };
    let average = average(&texture).unwrap();
    assert_eq!((average.name.as_str(), &average.data[..4]), ("141e28 (average colour)", &[20, 30, 40, 255][..]));
}

#[test]
fn assemblies_that_list_each_other_many_times_are_followed_once() {
    // Each lists the other and itself many times: without remembering what
    // was followed, this would take the number of lists to the depth's power.
    let (a, b, shirt) = (1, 2, 3);
    let many = |other: u32| std::iter::repeat_n([(a, 0), (other, 0)], 500).flatten().collect::<Vec<_>>();
    let mut kit = Kit::default();
    kit.items.insert(shirt, Item::default());
    kit.assemblies.insert(a, many(b));
    let mut of_b = many(a);
    of_b.push((shirt, 7));
    kit.assemblies.insert(b, of_b);
    let mut worn = Vec::new();
    kit.collect(a, 0, &mut HashSet::new(), &mut worn);
    assert_eq!(worn, [(shirt, 7)]);
}

#[test]
fn a_kit_is_found_by_the_hash_of_its_name_from_any_archive() {
    let ped = Ped { name: 1, kit: 0xAB, skeleton: 2 };
    let wardrobe = Wardrobe {
        peds: vec![ped],
        outfits: HashMap::new(),
        palettes: Palettes::default(),
        models: Models::default(),
        kits: None,
    };
    assert_eq!(wardrobe.ped("anywhere.#kit", Some(0xAB)), Some(ped));
    assert_eq!(wardrobe.ped("anywhere.#kit", Some(0xCD)), None);
    assert_eq!(wardrobe.ped("anywhere.#kit", None), None);
}
