//! File-type icons and human-readable type names.

use slint::Color;

use crate::browser::ItemKind;

const fn rgb(hex: u32) -> Color {
    Color::from_rgb_u8((hex >> 16) as u8, (hex >> 8) as u8, hex as u8)
}

/// Tint for generic items.
pub const NEUTRAL: Color = rgb(0x7C8592);

fn extension(name: &str) -> String {
    let ext = name.rsplit_once('.').map(|(_, e)| e.to_ascii_lowercase()).unwrap_or_default();
    // GTA VI's `#dr` is what GTA V's `ydr` was, and so on.
    match ext.strip_prefix('#') {
        Some(rest) => format!("y{rest}"),
        None => ext,
    }
}

/// Icon (a name known to the UI's `Icons.get`) and tint for a file, so
/// formats can be told apart at a glance. The tints are mid-tone colors that
/// stay readable on light and dark backgrounds.
pub fn icon(name: &str, kind: ItemKind) -> (&'static str, Color) {
    match kind {
        ItemKind::Dir => {
            let icon = folder_icon(name);
            return (icon, folder_tint(icon));
        }
        ItemKind::Archive => return ("archive", rgb(0xD9822B)),
        ItemKind::Texture => return ("texture", rgb(0x9061D8)),
        ItemKind::Sound => return ("audio", rgb(0xDB4F8A)),
        _ => {}
    }
    if let Some(icon) = core_icon(&extension(name)) {
        return icon;
    }
    match crate::plugins::file_type(name) {
        Some((_, category)) => category_icon(&category),
        None => ("file", NEUTRAL),
    }
}

/// Tint of folders.
const FOLDER: Color = rgb(0xC7962C);

/// Folders that hold one kind of thing in the games: their names (lower case) and icon.
const SPECIAL_FOLDERS: &[(&[&str], &str)] = &[
    (&["models", "vehicles", "peds", "props"], "folder-models"),
    (&["maps", "levels", "map", "world"], "folder-maps"),
    (&["audio", "sfx", "sounds", "sound", "music"], "folder-sounds"),
    (&["movies", "movie", "videos", "cutscene", "cutscenes"], "folder-movies"),
    (&["text", "lang", "language", "languages"], "folder-text"),
    (&["data", "metadata"], "folder-data"),
    (&["config", "settings"], "folder-config"),
    (&["textures", "images", "screenshots"], "folder-images"),
    (&["update", "updates", "patch", "dlcpacks", "dlc"], "folder-update"),
    (&["temp", "tmp", "cache"], "folder-temp"),
    (&["profiles", "profile", "user", "savegames", "saves"], "folder-user"),
    (&["mods", "plugins"], "folder-mods"),
    (&["x64"], "folder-x64"),
];

/// The folders that matter most when modding have a colour of their own, to be found at a glance: the mods
/// folder, the updates and the game's own archives.
fn folder_tint(icon: &str) -> Color {
    match icon {
        "folder-mods" => rgb(0x8B5CD6),
        "folder-update" => rgb(0x3B82F6),
        "folder-x64" => rgb(0x2F9A5E),
        _ => FOLDER,
    }
}

/// The icon of a folder: its own for the folders of `SPECIAL_FOLDERS`, the plain one otherwise.
fn folder_icon(name: &str) -> &'static str {
    let name = name.to_ascii_lowercase();
    SPECIAL_FOLDERS.iter().find(|(names, _)| names.contains(&name.as_str())).map_or("folder", |&(_, icon)| icon)
}

/// File types OpenRAGE knows itself: their extensions, icon and tint, the first match wins.
const CORE_ICONS: &[(&[&str], &str, Color)] = &[
    (&["ytd", "wtd"], "texture", rgb(0x9061D8)),
    (&["dds", "png", "jpg", "jpeg", "bmp", "tga", "gif", "webp", "ico"], "image", rgb(0x9061D8)),
    (&["yft", "wft", "ybft"], "fragment", rgb(0x3B82F6)),
    (&["ydr", "ydd", "yld", "wdr", "wdd", "ybdr", "ybdd"], "model", rgb(0x3B82F6)),
    (&["ypt"], "particles", rgb(0xE0679B)),
    (&["ybn", "wbn", "wbd"], "collision", rgb(0x14A08F)),
    (&["ynv", "ynvs", "ycov", "ynd", "yvr", "ywr", "nod", "wnv"], "path", rgb(0x14A08F)),
    (&["ymap", "wpl", "ytyp", "ipl", "ide"], "map", rgb(0x2FA866)),
    (&["yhdat", "ymsk"], "terrain", rgb(0x2FA866)),
    (&["xml", "meta"], "xml", rgb(0x3B82F6)),
    (&["csv", "nametable"], "table", rgb(0x2FA866)),
    (&["ymt", "ymf", "ykit", "dat", "json", "pso"], "data", rgb(0x2FA866)),
    (&["cut"], "anim", rgb(0xDB4F8A)),
    (&["bik", "bk2", "gfx"], "video", rgb(0xDB4F8A)),
    (&["ini", "cfg"], "settings", rgb(0x7C8592)),
    (&["txt", "log"], "text", rgb(0x7C8592)),
    (&["ycd", "yad", "ypm", "yed", "yas", "yascd", "ysmm"], "anim", rgb(0xDB4F8A)),
    (&["awc", "rel", "dat151", "dat54", "dat4", "dat10", "dat15", "dat16", "dat22"], "audio", rgb(0xDB4F8A)),
    (&["ysc", "yscript", "sco", "asi", "dll", "lua", "cs"], "script", rgb(0xE05252)),
    (&["gxt2", "gxt", "yldb", "yldbmt"], "lang", rgb(0x5B76DE)),
    (&["oiv", "orp", "zip", "7z", "rar"], "package", rgb(0xD9822B)),
];

/// Icons of the file types OpenRAGE knows itself.
fn core_icon(ext: &str) -> Option<(&'static str, Color)> {
    CORE_ICONS.iter().find(|(exts, ..)| exts.contains(&ext)).map(|&(_, icon, tint)| (icon, tint))
}

/// Icon and tint of a plugin's file-type category (`plugin.toml`).
fn category_icon(category: &str) -> (&'static str, Color) {
    match category {
        "texture" => ("texture", rgb(0x9061D8)),
        "image" => ("image", rgb(0x9061D8)),
        "video" => ("video", rgb(0xDB4F8A)),
        "model" => ("model", rgb(0x3B82F6)),
        "map" => ("map", rgb(0x2FA866)),
        "data" => ("data", rgb(0x2FA866)),
        "text" => ("text", rgb(0x7C8592)),
        "lang" => ("lang", rgb(0x5B76DE)),
        "audio" => ("audio", rgb(0xDB4F8A)),
        "anim" => ("anim", rgb(0xDB4F8A)),
        "script" => ("script", rgb(0xE05252)),
        "package" => ("package", rgb(0xD9822B)),
        _ => ("file", NEUTRAL),
    }
}

/// Whether OpenRAGE itself knows this file type (plugins only fill the gaps).
pub fn is_known(name: &str) -> bool {
    let ext = extension(name);
    !known_name(&ext).is_empty() || core_icon(&ext).is_some()
}

/// Descriptive type column text.
pub fn type_name(name: &str, kind: ItemKind) -> String {
    let ext = extension(name);
    let known = match kind {
        ItemKind::Dir => "Folder",
        ItemKind::Archive => "Archive",
        ItemKind::Texture => "Texture",
        ItemKind::Sound => "Sound",
        _ => known_name(&ext),
    };
    if !known.is_empty() {
        known.into()
    } else if let Some((plugin_name, _)) = crate::plugins::file_type(name) {
        plugin_name
    } else if ext.is_empty() {
        "File".into()
    } else {
        let ext = name.rsplit_once('.').map_or(ext.as_str(), |(_, e)| e);
        format!("{} file", ext.to_ascii_uppercase())
    }
}

/// What an audio data file is, for the files named after their type number as well.
const AUDIO_DATA: &str =
    "Audio settings of GTA V (sounds, game audio, mixer, curves, speech); select a .rel to search its entries";

/// File extension -> type name and a short meaning, for the extensions OpenRAGE knows.
pub(crate) const KNOWN_NAMES: &[(&str, &str, &str)] = &[
    ("ytd", "Texture dictionary", "A set of textures that models and maps use"),
    ("wtd", "Texture dictionary", "A set of textures that models and maps use"),
    ("dds", "DDS texture", "A single texture as a file of its own"),
    ("png", "PNG image", "A picture; shown in the preview"),
    ("jpg", "JPEG image", "A picture; shown in the preview"),
    ("jpeg", "JPEG image", "A picture; shown in the preview"),
    ("bmp", "Windows bitmap", "A picture; shown in the preview"),
    ("gif", "GIF image", "A picture; shown in the preview"),
    ("tga", "Targa image", "A picture; shown in the preview"),
    ("webp", "WebP image", "A picture; shown in the preview"),
    ("ico", "Windows icon", "An icon with pictures of several sizes; the largest is shown"),
    ("ydr", "Drawable", "A 3D model"),
    ("wdr", "Drawable", "A 3D model"),
    ("ydd", "Drawable dict", "Several 3D models stored together"),
    ("wdd", "Drawable dict", "Several 3D models stored together"),
    ("yft", "Fragment", "A 3D model that can have moving or breakable parts, such as a vehicle"),
    ("wft", "Fragment", "A 3D model that can have moving or breakable parts, such as a vehicle"),
    ("ypt", "Particles", "Particle effects such as smoke or sparks, with their textures"),
    ("ybn", "Bounds", "Collision shapes that physics uses"),
    ("wbn", "Bounds", "Collision shapes that physics uses"),
    ("wbd", "Bounds dict", "Several sets of collision shapes stored together"),
    ("ynv", "Nav mesh", "Navigation mesh that characters and vehicles use to find their way"),
    ("ynvs", "Nav mesh", "Navigation mesh that characters and vehicles use to find their way"),
    ("ycov", "Cover", "Cover points for characters in a map area"),
    ("yscript", "Script", "A compiled game script"),
    ("yldb", "Text table", "A table of in-game texts"),
    ("yldbmt", "Text table", "A table of in-game texts"),
    ("yhdat", "Height data", "Terrain height data: the lowest and highest ground of each cell of a map tile"),
    ("ynd", "Path nodes", "Path nodes of the road and pedestrian network"),
    ("nod", "Path nodes", "Path nodes of the road and pedestrian network"),
    ("wnv", "Nav mesh", "Navigation mesh that characters and vehicles use to find their way"),
    ("ymap", "Map placement", "Where objects are placed in the world"),
    ("wpl", "Map placement", "Where objects are placed in the world"),
    ("ytyp", "Archetypes", "Definitions of the objects that maps can place"),
    ("ymt", "Metadata", "Structured game data in binary form; can be shown as XML"),
    ("ymf", "Manifest", "A manifest that describes game data"),
    ("pso", "Metadata", "Structured game data in binary form"),
    ("cut", "Cutscene", "A cutscene definition"),
    ("ycd", "Clip dict", "A set of animation clips"),
    ("ymsk", "Mask tile", "A grid of values for a piece of the GTA VI map; shown as a picture"),
    ("ypm", "Motion dict", "The motions of a set of movements in GTA VI; lists their names and lengths"),
    ("yad", "Animation dict", "The animations that clips of GTA VI play; shown as one clip each"),
    ("yas", "Animation scene", "A scene of GTA VI that plays animations together; can be shown as XML"),
    ("yascd", "Animation scene data", "The data of a GTA VI animation scene; can be shown as XML"),
    ("ybdr", "Ray-tracing structure", "The ray-tracing tree of a GTA VI model; opens that model"),
    ("ybft", "Ray-tracing structure", "The ray-tracing tree of a GTA VI model; opens that model"),
    ("ybdd", "Ray-tracing structure", "The ray-tracing trees of several GTA VI models; opens those models"),
    ("yed", "Expressions", "Expression data that animations use"),
    ("yld", "Cloth", "Cloth simulation data"),
    ("ysc", "Script", "A compiled game script"),
    ("sco", "Script", "A compiled game script"),
    ("awc", "Audio container", "Sounds stored together; opens like a folder"),
    ("gxt2", "Text table", "A table of in-game texts, such as subtitles and labels"),
    ("gxt", "Text table", "A table of in-game texts, such as subtitles and labels"),
    ("gfx", "Scaleform movie", "A Scaleform interface movie; can be exported as .swf"),
    ("bik", "Bink video", "A video in the Bink format"),
    ("bk2", "Bink video", "A video in the Bink format"),
    ("nametable", "Name table", "A table of names, edited as text"),
    ("ugc", "UGC (JSON)", "User-generated content data in JSON format"),
    ("orp", "OpenRAGE plugin", "A plugin package for OpenRAGE"),
    ("xml", "XML", "Text data in XML format"),
    ("meta", "Meta", "Game metadata, usually in XML text"),
    ("dat", "Data", "A data file; what it holds depends on the game"),
    ("rel", "Audio data", AUDIO_DATA),
    ("dat151", "Audio data", AUDIO_DATA),
    ("dat54", "Audio data", AUDIO_DATA),
    ("txt", "Text", "A plain text file"),
];

/// The name of a file type OpenRAGE knows ("" if it does not).
fn known_name(ext: &str) -> &'static str {
    KNOWN_NAMES.iter().find(|(e, ..)| *e == ext).map_or("", |(_, name, _)| name)
}

/// One sentence about a file type OpenRAGE knows ("" if it does not).
pub(crate) fn type_meaning(name: &str, kind: ItemKind) -> &'static str {
    match kind {
        ItemKind::Dir => "A folder",
        ItemKind::Archive => "An archive that holds files; opens like a folder",
        ItemKind::Texture => "A texture of the opened texture dictionary",
        ItemKind::Sound => "A sound of the opened audio container",
        _ => KNOWN_NAMES.iter().find(|(e, ..)| *e == extension(name)).map_or("", |(.., meaning)| meaning),
    }
}

#[cfg(test)]
mod tests;
