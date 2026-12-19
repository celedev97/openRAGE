# Seitennavigation und Asset Explorer: Entwurf

Status: Schritte 1–6 gebaut für GTA V, GTA IV mit seinen Episoden und GTA VI (Navigation, ModHub-Seite; Fahrzeuge, Waffen, Peds und Props mit Bildern und Detailansicht). Bei anderen Spielen ist die Gruppe *Assets* ausgeblendet.

## 1. Layout

```
┌──────────┬──────────────────────────────────────────────┬───────────────┐
│ ☰        │ Werkzeugleiste des Bereichs                  │               │
│ Dateien  │ (File Explorer: heutige Leiste unverändert)  │ Detailspalte  │
│ ModHub   ├──────────────────────────────────────────────┤ (nur Asset    │
│ Assets   │ Asset Explorer:                              │  Explorer)    │
│  Fahrz.  │ [Kategorie ▾] [Sortierung ▾]   327 Einträge  │ Vorschaubild  │
│  Waffen  │ (Alle 327)(suv 42)(sedan 34)…  ← Filterchips │ Name, Anzeige-│
│  Peds    │ ┌────┐┌────┐┌────┐┌────┐                     │ name, Klasse  │
│  Props   │ │Bild││Bild││Bild││Bild│  Kachelraster       │ Kennzahlen    │
│ ──────   │ │name││name││name││name│                     │ Hashes        │
│ Verlauf  │ └────┘└────┘└────┘└────┘                     │ Metadaten-    │
│ Favoriten│                                              │ tabelle       │
│ Werkzeuge│                                              │ (handling …)  │
└──────────┴──────────────────────────────────────────────┴───────────────┘
```

- **Leiste links**, einklappbar auf eine Spalte mit Symbolen (Breite und Zustand in
  `settings.conf`). Gruppen mit Überschrift wie im Referenzbild: *Spiel* (Dateien,
  ModHub), *Assets* (Fahrzeuge, Waffen, Peds, Props), *Welt*, *Werkzeuge*.
- **Umschalten wie Tabs**: Jeder Bereich behält seinen Zustand (Pfad, Auswahl,
  Scrollposition). Der File Explorer bleibt die heutige Ansicht, nur rechts von der
  Leiste. Menüleiste und Tastenkürzel bleiben, `Strg+1…n` wechselt den Bereich.
- **ModHub**: zieht vorhandene Funktionen zusammen (OIV installieren, ASI-Mods,
  Mod-Overlay `mods/`, DLC-Liste, Mod-Loader-Hinweis) und zeigt später den Mod Store
  aus `docs/mod-store.md`. Die Menüpunkte unter *Mods* bleiben als Abkürzung.
- **Asset Explorer**: Kachelraster mit Filterchips nach Klasse, Suche nach Name und
  Hash, Detailspalte rechts. „Im File Explorer zeigen“ springt zur Datei im Archiv.

### Weitere Bereiche (Vorschläge)

| Bereich | Inhalt | Grundlage im Code |
|---|---|---|
| Welt / Karte | 3D-Karte, Orte, Interiors (`ytyp`/`ymap`) | Menü *Karte des Spiels (3D)*, `rage-formats::world` |
| Verlauf | zuletzt geöffnete Dateien und Archive | `history.slint` |
| Favoriten | Lesezeichen mit Ordnern | `favourites.slint` |
| Werkzeuge | Plugin-Werkzeuge, Native-Namen, Schlüssel | Menü *Werkzeuge* |
| Texte | GXT2-/Text-Einträge durchsuchen | `rage-formats::text` |
| Audio | Sounds, Radiosender | `sound.slint` |
| Vergleich | zwei Builds/Mods gegeneinander | `rage-mods::compare` |

## 2. Datenquellen pro Spiel

| Kategorie | GTA V (Legacy/Enhanced) | RDR2 | GTA IV | GTA VI |
|---|---|---|---|---|
| Fahrzeuge | `vehicles.meta` (Modell, Anzeigename, Klasse, Hersteller), `handling.meta`, `carcols.meta`/`carvariations.meta` (Liveries, Mods); Modelle `*.yft` in `vehicles.rpf` + DLC-Packs | `vehicles.meta`/`handling.meta` (PSO/RBF) | `vehicles.ide`, `handling.dat` (Text) | `vehicle_metadata.rpf` (je Fahrzeug eine `.#mt`), `vehiclehandling.#mt`, Anzeigenamen aus `GLOBAL.#ldbmt`; Modelle `*.#ft` unter `levels/americas/vehicles/` |
| Waffen | `weapons*.meta`, `weaponcomponents.meta`, `weaponarchetypes.meta` | `weapons.meta` | `weaponinfo.xml` | `weapon_metadata.rpf` (Waffen, Elemente, Zusammenbau); Modelle in `weapons.rpf`, einige unter den Props |
| Peds | `peds.meta`, Komponenten aus `*.ymt` | `peds.meta` | `peds.ide` | `metapeds.#mt`; Namen und Kleidung aus `character_kits_streamed.rpf`, Outfits aus `kitped_definitions.#mt`; Skelette in `metaped_fragments.rpf`, Körperteile in `metapeds_*.rpf` |
| Props | Archetypen aus `*.ytyp` | `*.ytyp` | `*.ide` | Archetypen aus den `.#typ` unter `levels/americas/props/` |

DLC-Packs überschreiben Basisdaten: Reihenfolge wie im Spiel (`dlclist.xml`,
`update.rpf` zuletzt). Der Index (`rage-index`) liefert die Fundstellen, damit nicht
bei jedem Start alle Archive gelesen werden.

### Kategorien in GTA V

| Bereich | Einträge | Klasse (Filterchips) | Detailtabellen | Modell |
|---|---|---|---|---|
| Fahrzeuge | `vehicles.meta` | `vehicleClass` | vehicles.meta, handling.meta | `.yft` |
| Waffen | `CWeaponInfo` aus `weapons*.meta`/`vehicleweapons*.meta`, nur mit Modell; Name über `HumanNameHash` (GXT2) | `Group` | Definition, Komponenten je Anbaupunkt | `.ydr` in `weapons.rpf` |
| Peds | `peds.ymt` (Basis) und `peds.meta` der DLCs; Ped-Typen per Hash aufgelöst | Namenspräfix (`a_` ambient, `s_` service, `ig_` story …) | Definition | `.ydd` (Komponenten), sonst `.yft` mit Ordner (Streamed Peds) |
| Props | Modelle unter `levels/gta5/props/` (Basis und DLC), Archetyp aus den `.ytyp` dort per Namens-Hash | Ordner (`roadside`, `vegetation` …), bei DLC-Archiven das Paket | Archetyp (Größe, Detailabstand) | `.ydr`/`.yft` |

Die Daten liest `openrage_app::assets::catalogue(Kategorie, …)` als gemeinsames
`Asset`; jeder Bereich behält beim Umschalten Liste, Chip und Suche.

### Kategorien in GTA IV

Die Definitionen sind Textdateien neben den Archiven. Das Grundspiel und die Episoden
(`TLAD/`, `TBoGT/`) haben je eigene; was beide definieren, steht für jede Episode einzeln
in der Liste (`EPISODIC_1` ist in jeder eine andere Waffe). Der Filter neben der Suche
wählt Grundspiel oder Episode. Modelle kommen zuerst aus der Episode, dann aus dem
Grundspiel.

| Bereich | Einträge | Klasse (Filterchips) | Detailtabellen | Modell |
|---|---|---|---|---|
| Fahrzeuge | `cars` aus `vehicles.ide`; Name über den Hash des GameName aus `american.gxt` | `Type`; Autos nach Flags und Animationen (`sports`, `van`, `truck`, `bus`) | vehicles.ide, handling.dat (mit den Zusatzzeilen für Boote, Zweiräder, Fluggeräte) | `.wft`, Lack aus `carcols.dat` |
| Waffen | `WeaponInfo.xml`, nur mit Modell; Namen aus einer Tabelle im Code | `group` | WeaponInfo.xml, Modellzeile aus default.ide | `.wdr` |
| Peds | `peds.ide` | Namenspräfix und Typ (`story`, `cutscene`, `gang`, `service` …) | peds.ide, Modelle je Körperteil aus pedVariations.dat | `.wdd`, sonst `.wdr`; Spielfigur aus `playerped.rpf` |
| Props | `.ide` unter `pc/data/maps/props/`, `int_props`, `procobj` und was Peds in der Hand tragen (`default.ide`); ohne LOD-Modelle | Ordner | `.ide` (Größe, Sichtweite) | `.wdr`/`.wft` |

- Die Waffennamen stehen in den Texten des Spiels nur unter Hashes, deren Schlüssel nicht
  bekannt sind. Darum die Tabelle `weapons::NAMES`.
- Welche Fahrzeugfarbe ein Lack nimmt, sagt sein Parameter `matDiffuseColor` (`2, n, n` =
  Farbe n), nicht die Nummer im Shadernamen. `rage_formats::wdr` nennt den Shader darum
  nach der Farbe: `gta_vehicle_paint1` die erste, `…paint2` die zweite, `…paint3` keine.
- Ist die erste Variante eines Körperteils nur ein Platzhalter mit wenigen Punkten
  (`ig_romanw`), zeigt der Modell-Lader die nächste richtige.
- Peds sind mal nach +Y, mal nach -Y gebaut; für das Bild zählt die Richtung der Füße
  (`thumbs::view_of`).
- Die Farbliste einer Episode setzt die des Grundspiels fort (`gta4::car_colours`).
- `TLAD` und `TBoGT` haben je einen `hexer`: die Bilder heißen `tlad_hexer.webp` und
  `tbogt_hexer.webp` (`Source::picture_name`).
- Für GTA IV gibt es kein Bilderpaket. Es wird auch keins angeboten; die Kacheln zeigen das
  Kategoriesymbol, bis die Bilder lokal erzeugt sind („fehlende Bilder erzeugen“).

### Kategorien in GTA VI

Alles kommt aus den Metadaten in den RPF9-Archiven; Schlüssel braucht der Katalog nicht.

| Bereich | Einträge | Klasse (Filterchips) | Detailtabellen | Modell |
|---|---|---|---|---|
| Fahrzeuge | 327: Typ `E59AA857` in `packs.rpf/packs/base/data/vehicles/vehicle_metadata.rpf`; Name aus Hersteller und `gameName` (323 haben einen Text) | `vehicleClass` | Definition, eigene Werte aus `data.rpf/data/vehiclehandling.#mt` | `.#ft`, alle 327 |
| Waffen | 76 von 112: Typ `454C2E3B` in `…/data/weapons/weapon_metadata.rpf`, nur mit Modell; Namen aus `weaponcontent.#mt` | `Group` | Definition, Bauteile je Steckplatz der üblichen Zusammenstellung | `.#dr`/`.#ft` des ersten Elements; der Lader setzt die Bauteile daran |
| Peds | 2714 in `…/data/metapeds.#mt`; 301 mit Namen, 360 mit Anzeigetext | `RelationshipGroup` | Definition | das Kit (`.#kit`), das der Lader zum Menschen oder Tier im ersten Outfit zusammensetzt |
| Props | 23 894 Modelle unter `levels.rpf/levels/americas/props/` ohne grobe Fernversionen, alle mit Archetyp | Ordner (`roadside`, `signs` …) | Archetyp (Größe, Detailabstand) | `.#dr`/`.#ft` |

- **Namen:** Die Dateien nennen das meiste nur als Hash. Ein Name erscheint nur, wenn er als
  Text im Spiel steht (Dateinamen, Listen) oder in der Wortliste `assets/gta6/words.rs`
  und sein Hash passt. Sonst steht dort `hash_0E0E822D`.
- **Menschen und Tiere** setzt `gta6/kits.rs` zusammen. `metapeds.#mt` nennt je Ped sein Kit und sein Skelett
  (64-Bit-Hash der Dateinamen), `kitped_definitions.#mt` die Outfits; jedes nennt eine Zusammenstellung des Kits.
  Sie listet Stücke (und andere Zusammenstellungen) mit dem Zustand, in dem sie getragen werden. Was ein Zustand
  nicht sagt (Modell, Bild, Farbe), sagt der Zustand `base`, sonst das Elternstück. Gezeigt wird das erste Outfit.
  2397 der 2453 Menschen nutzen `ambient_malebody` oder `ambient_femalebody`; das Skelett steht in der Zeile `body`.
- **Farben der Stücke:** Haut, Augen, Tiere und manche Schuhe haben ein Bild. Schmuck, Uhren und manche Tiere haben
  eine Maske, auf die drei Farben aus den Paletten in `settings.#mt` kommen. Die Rechenregel dafür steht nicht in den
  Dateien; sie ist an den Durchschnittsfarben geprüft, die einige Stücke zusätzlich haben. Den meisten Stoff färbt das
  Spiel selbst: Er erscheint einfarbig in der Durchschnittsfarbe aus dem Kit, ohne eine solche in der neutralen
  Ersatzfarbe (blaugrau). Muster und Aufdrucke fehlen.
- **Keine Haare:** Haare, Brauen, Wimpern und Fell sind in den Modellen nur Platzhalter aus einem Dreieck. Sie
  werden weggelassen, Menschen sind darum kahl. Auch die Körpergröße je Outfit wird nicht angewendet.
- **Waffen** setzt `gta6/guns.rs` zusammen. Jeder Steckplatz der üblichen Zusammenstellung nennt seine Bauteile mit
  einer Bedingung; erfüllt wird sie durch die erste Ausstattung des Gegenstands, also die Waffe ab Werk. Der erste
  Knochen eines Bauteils (`AAP_Barrel`) sitzt auf dem gleichnamigen (`WAP_Barrel`) eines anderen. Bei 52 der 74
  Modelle gibt es Bauteile, 368 von 376 haben einen Platz. Ohne passenden Knochen bleiben weg: das Zielfernrohr
  `w_at_optic_scope_03` dreier Gewehre, drei Visierteile, die Rakete des Hauners und der Lappen des Molotows.
  Patronen und der Zubringer im Magazin werden nicht gezeigt.
- **Farbe der Waffen** (`gta6/surfaces.rs`): Die Bauteile haben kein Farbbild. Jede Ecke sagt, zu welchem von acht
  Materialplätzen sie gehört: das Grün ihrer Schattierung ist 2, 6 … 30, Platz = Grün / 4. Dasselbe sagt je Pixel das
  Rot eines Bildes des Shaders (Parameter `8ADB8480`); 724 von 805 Modellen nennen aber eines, das in keinem
  Texturpool steht, dann zählen die Ecken. Welcher Materialsatz die Plätze füllt, steht am Element in
  `weapon_metadata.rpf` (`72F5E33E`); genommen wird das Element, das die Waffe ab Werk hat. Sätze und Materialien
  stehen in `data/weapon_surface_presets.#mt`: ein Satz nennt je Platz ein Material und kann dessen Farbe ersetzen.
  Gezeigt wird die Oberflächenfarbe (`F574261B`, Ebene 0), gespeichert ABGR (nur so ist die Leuchtpistole orange).
  Abnutzung, Glanz und die übrigen Ebenen fehlen; was sie bedeuten, sagen die Dateien nicht. Bauteile ohne
  Materialsatz erscheinen in der einen Farbe der groben Fernversion, die am Grundteil hängt und sonst ausgeblendet
  ist. Einen Anzeigenamen verknüpfen die Dateien nicht.
- **Props ohne Farbe** (auch die Props unter den Waffen, etwa Volleyball und Mine): Wie in RDR2 ist ihr Farbbild nur
  eine helle Schattierung; die Farbe kommt aus einer Palette (Parameter `2c8d7182`, Schlüssel = `hash64` von
  `<modell>_pal`, etwa `prop_am_volleyball_01a_pal`), Zeile oder Platz = Blau der Eck-Schattierung (der Volleyball hat
  sechs Werte für seine sechs Feldgruppen). Keine dieser Paletten ist in den Spieldateien: geprüft 823 verschiedene in
  1.478 Props aus vier Archiven, in keinem Texturpool, keiner Alias-Tabelle und keinem Texturwörterbuch von
  `textures.rpf`, und die Modelle verweisen nur darauf. Auch die Fernversion (`_batchlod`) nennt dieselbe Palette.
  Diese Props erscheinen darum weiß-grau.
- **Handling:** Viele Einträge bauen auf einem anderen auf (Zeile `parent`). Gezeigt werden nur die
  Werte, die der Eintrag selbst hat.
- **Aus für GTA VI:** Bilderpaket (Bilder entstehen lokal), Lack, Liveries, Kleidung, Fahrzeug-Mods und das
  Mod-Abzeichen (`Source::mods`).
- **Nicht enthalten:** Modelle der Inhaltspakete (`pack/…`). Dort liegen vor allem Gelände und
  Schiffsteile; ihre Ordner haben keine Namen, an denen man Props erkennen könnte.
- **Lesezeit** (Release-Build, 8 Threads, Rechner durch andere Arbeit ausgelastet): erster Zugriff
  aufs Spiel 5 s, danach Fahrzeuge 17 s, Waffen 2,4 s, Peds 0,5 s, Props 4,7 s; höchstens 1 GB
  Arbeitsspeicher samt geladener Modelle. Bei den Fahrzeugen kostet vor allem das Öffnen der
  Modellarchive: Der Archivleser sucht darin die Namen noch unbenannter Dateien. Ohne die Namensliste
  aus dem Suchindex dauern auch die anderen Bereiche deutlich länger.
- **Prüfen am echten Spiel:** Test `gta6_game_gives_assets_whose_models_load` (`--ignored`, `OPENRAGE_GAME_DIR`).

### Spiele mit und ohne Katalog

`openrage_app::assets::Game` nennt die Spiele mit Katalog. Jedes hat ein eigenes Modul
(`assets/gta5.rs`, `assets/gta4.rs`, `assets/gta6.rs`), das `assets::game::Source` umsetzt: Kurzname für
Bildpfade und Einstellungen, Erkennung des Ordners, Katalog, Modell laden, DLC oder Episode
einer Datei, Bildname und ob es ein Bilderpaket gibt. Seiten, Bilder, Pakete und Caches
fragen nur das Spiel und halten die Spiele über den Kurznamen getrennt.

Ein weiteres Spiel braucht:

1. ein Modul mit seinem `Source`,
2. eine Variante in `Game`, den Eintrag in `Game::ALL` und den Zweig in `Game::source`,
3. die Titel seiner Detailtabellen in `asset-meta-title()`/`asset-extra-title()` (`main.slint`).

Für alle anderen Spiele (RDR2) blendet die Seitennavigation die
Gruppe *Assets* ganz aus, statt sie ausgegraut zu zeigen. Ist beim Öffnen eines
solchen Spiels gerade ein Asset-Bereich offen, wechselt die Seite in den File
Explorer. Wird ein Asset-Bereich trotzdem aufgerufen (etwa über
`OPENRAGE_SECTION` im Debug-Build), zeigt die Seite einen Hinweis mit den
unterstützten Spielen.

## 3. Vorschaubilder

**Entscheidung (Maintainer):** Die Vorschaubilder kommen als Bilderpaket je Spiel aus den
Releases von [openRAGE-org/openrage-thumbnails](https://github.com/openRAGE-org/openrage-thumbnails),
nicht mehr aus dem Programm. Es sind Abbildungen, keine Kopien der Modelle. Zur Laufzeit
wird nichts gerendert.

- Beim ersten Öffnen der Asset-Ansicht eines Spiels fragt ein Hinweis einmal, ob das Paket
  heruntergeladen werden darf („Bilder herunterladen“ / „Nein, danke“). Die Antwort steht in
  `settings.conf` (`thumb_pack=gta5:on|off`). Vor dem Ja fragt OpenRAGE GitHub nichts.
- Mit Ja sucht OpenRAGE einmal je Programmstart das neueste Release `<spiel>-<datum>` mit
  `<spiel>.zip` und `SHA256SUMS.txt` und lädt es, wenn es neuer ist als das vorhandene
  (`assets::packs`). Das Zip wird gegen die Prüfsumme und auf seinen Inhalt geprüft (nur
  `<spiel>/<kategorie>/<name>.webp`) und liegt als eine Datei in
  `~/.cache/openrage/thumb-packs/<spiel>.zip`; die Bilder werden direkt daraus gelesen.
- Wie ein neues Paket entsteht (rendern, `tools/pack.py`, Pull Request mit Link, Release
  per Workflow), steht in der CONTRIBUTING.md jenes Repos.

- `openrage-gui --thumbs <ordner> [--only <name>]… [--missing]` rendert ohne Fenster
  alle Fahrzeuge des eingestellten Spiels (GTA V oder GTA IV) mit dem GPU-Renderer (wgpu) im
  Studiolicht: Haupt-, Füll- und Kantenlicht, Glanzlichter, Spiegelung eines Studios
  (Softboxen) mit Fresnel auf Lack und Glas, filmische Tonkurve. Die Kamera schaut von
  vorne links, das Bild wird auf das Modell zugeschnitten (256×192, verlustfreies WebP).
  GTA V: 935 Fahrzeuge in rund vier Minuten.
- **Lack:** Farbliste aus `carcols.ymt` (`<Colors>`), Farbkombinationen je Fahrzeug aus
  `carvariations`. Gewählt wird eine Kombination nach dem Hash des Namens, damit die
  Bilder abwechseln, bevorzugt nicht fast schwarz. Primärfarbe auf `vehicle_paint*`,
  Sekundärfarbe auf `vehicle_paint2*`.
- `tools/pack.py <ordner> --game gta5 --quality 85` im Bilderpaket-Repo schreibt sie
  verlustbehaftet in `gta5.zip` (Stand Dezember 2026: 2122 Bilder, etwa 16 MB). Fehlt ein
  Bild, zeigt die Kachel das Kategoriesymbol.
- Waffen werden von der Seite, Peds fast von vorn aufgenommen. `--thumbs` erzeugt ohne
  `--category` Fahrzeuge, Waffen und Peds; `--category props` die Props (rund 14 600,
  daher nicht im Paket).
- Nach einem Spiel-Update (und für die Props): Der Asset Explorer zählt die gezeigten
  Einträge ohne Bild (also nach Filterchip und Suche) und bietet
  „{n} fehlende Bilder erzeugen“ an. Das rendert nur diese, im Hintergrund und abbrechbar,
  nach `~/.cache/openrage/thumbs/`. Der Cache hat Vorrang vor dem Bilderpaket.
- Felgen nehmen die Felgenfarbe der Kombination (Index 3), Innenraum und Armaturen die
  Indizes 4 und 5. Fehlende Texturen holt der Loader aus `vehshare_worn`, `vehshare_army`
  und `vehshare_truck` (Tarnmuster, abgenutzter Lack).
- Texturen erbt ein Fahrzeug über seinen `txdName` und die `txdRelationships` aus
  vehicles.meta (z. B. Reever → `vehicles_biker_shared`). Ist die Livery-Ebene leer
  (`blank`) oder fehlt ihr Bild, kommt die erste Livery aus den Mod-Teilen (`…_livery1`).
  Beides macht der gemeinsame Modell-Lader (`models::livery`), also auch der Viewer und
  die CLI; der Index entsteht mit dem der Mod-Teile (`vehicle_mods`).
- Hat ein Fahrzeug in allen Paketen nur ein Platzhaltermodell (wenige Dreiecke), gibt es
  kein Bild; die Kachel zeigt das Symbol.
- Gemoddete Assets: Beim Öffnen einer Asset-Seite vergleicht OpenRAGE im Hintergrund den
  `mods`-Ordner mit dem Spiel (`rage_mods::list_changes`, schnell, nur wenn sich der Ordner
  geändert hat). Ein Asset gilt als gemoddet, wenn ein geändertes Modell oder eine Textur
  seinen Namen trägt (`adder.yft`, `adder_hi.yft`, `adder+hi.ytd`), ein Ordner seines Namens
  (Peds) oder ein ganzes Archiv um sein Modell neu ist (`assets::modded`). Die Kachel
  bekommt das Abzeichen „Mod“; die Details bieten „Neu rendern“, die Kopfzeile alle
  gezeigten gemoddeten Assets ohne aktuelles Bild. Diese Bilder liegen in
  `~/.cache/openrage/thumbs/modded/` und gelten nur, solange der Mod da ist; ist der Mod
  neuer als das Bild, wird es wieder angeboten. Die Bilder des Pakets werden nie ersetzt: „Zurück zum Original“ legt das Mod-Bild beiseite
  (`….webp.parked`), „Bild mit Mod“ holt es zurück; solange das Original gewählt ist, bietet
  die Kopfzeile das Asset nicht zum Neu-Rendern an.
- Dateien in den Details: Dateiname, darunter der Ordner gedämpft und in der Mitte gekürzt
  (`update/…/gta5/vehicles`); der ganze Pfad im Tooltip, Knöpfe zum Kopieren und für
  „Im Datei-Explorer zeigen“.
- Offen: Schatten auf dem Boden.

## 4. Reihenfolge

1. Seitennavigation mit Bereichsumschaltung; File Explorer unverändert darin.
2. Asset-Explorer-Gerüst: Raster, Filterchips, Detailspalte, Platzhaltersymbole.
3. Fahrzeuge für GTA V: `vehicles.meta` + `handling.meta` lesen, Detailansicht.
4. Vorschaubilder (`openrage-gui --thumbs`, Bilderpaket je Spiel) und Cache; Anzeige der Bilder.
5. ModHub-Bereich mit den vorhandenen Mod-Funktionen.
6. Weitere Kategorien (Waffen, Peds, Props) – GTA V, GTA IV und GTA VI erledigt; weitere Spiele offen.
7. Später: Fahrzeug-Mods, Liveries, Ped-Komponenten; Mod Store.
