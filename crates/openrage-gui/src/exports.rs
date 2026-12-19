//! The "Export to …" entries of a file's context menu: which formats a file can be turned into, one place for all
//! file types. The menu shows them in this order, titled by `ExportNames` in `components/export_names.slint`.

use openrage_app::batch::Kind;

use crate::*;

/// A format a file can be exported to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Export {
    /// Textures as PNG pictures: those of a dictionary, one of an opened dictionary, or a loose `.dds`.
    Png,
    /// … as DDS files: the game's own format with all mipmaps, nothing is lost.
    Dds,
    /// A model as glTF (`.glb`).
    Gltf,
    /// OpenIV's openFormats text files (`.odr`, `.oft`, `.odd`, `.otd`).
    OpenFormats,
    /// Binary metadata as XML.
    Xml,
    /// A text table as text (`.oxt`, `.txt`).
    Text,
    /// A Scaleform movie as `.swf`.
    Swf,
    /// The sounds of an audio container as WAV files.
    Wav,
}

impl Export {
    /// The action of the context menu (also the key of its title and icon in `ExportNames`).
    pub(crate) fn action(self) -> &'static str {
        match self {
            Self::Png => "export:png",
            Self::Dds => "export:dds",
            Self::Gltf => "export:gltf",
            Self::OpenFormats => "export:openformats",
            Self::Xml => "export:xml",
            Self::Text => "export:text",
            Self::Swf => "export:swf",
            Self::Wav => "export:wav",
        }
    }

    /// The export an action of the context menu stands for.
    pub(crate) fn of_action(action: &str) -> Option<Self> {
        ALL.into_iter().find(|e| e.action() == action)
    }

    /// The "Extract as" conversion that does the same for several files at once, if there is one.
    pub(crate) fn batch(self) -> Option<&'static str> {
        match self {
            Self::Png => Some("png"),
            Self::Dds => Some("dds"),
            Self::Gltf => Some("glb"),
            Self::Xml => Some("xml"),
            Self::Wav => Some("wav"),
            Self::OpenFormats => Some("openformats"),
            Self::Text | Self::Swf => None,
        }
    }
}

const ALL: [Export; 8] =
    [Export::Png, Export::Dds, Export::Gltf, Export::OpenFormats, Export::Wav, Export::Xml, Export::Text, Export::Swf];

/// What a file of the list can be exported to. Folders and archives have none of their own (their "Export to"
/// menu converts what they hold); nor have files removed by a mod, the entries of an opened audio container (they have
/// their own export), or the history's packages.
pub(crate) fn of(listing: &Listing, item: &Item) -> Vec<Export> {
    if matches!(listing.location, Location::Textures { .. }) {
        return vec![Export::Png, Export::Dds];
    }
    if !has_exports(listing, item) {
        return Vec::new();
    }
    ALL.into_iter().filter(|e| e.applies(listing, item)).collect()
}

/// Whether a row can have exports of its own at all.
fn has_exports(listing: &Listing, item: &Item) -> bool {
    let not_here = matches!(listing.location, Location::Audio { .. } | Location::History);
    !not_here && item.mark != Some(Mark::Removed) && !item.kind.is_container()
}

impl Export {
    /// Whether a file (one that can have exports) can be exported to this format.
    fn applies(self, listing: &Listing, item: &Item) -> bool {
        match self {
            Self::Png | Self::Dds => Kind::of(&item.name) == Some(Kind::Textures),
            Self::Gltf => Kind::of(&item.name) == Some(Kind::Model) || is_model_item(item),
            Self::OpenFormats => has_openformats(listing, item),
            Self::Xml => is_meta_file(item),
            Self::Text => is_text_file(item) && openrage_app::texttable::is_text_table(&item.name),
            Self::Swf => item.name.to_ascii_lowercase().ends_with(".gfx"),
            Self::Wav => Kind::of(&item.name) == Some(Kind::Audio),
        }
    }
}

/// A GTA V model, texture dictionary or audio container, which OpenIV's openFormats describe.
fn has_openformats(listing: &Listing, item: &Item) -> bool {
    (item.kind == ItemKind::Resource && openrage_app::openformats::Kind::of_game_file(&item.name).is_some())
        || is_gta5_audio(listing, item)
}

/// An audio container of GTA V: RDR2's and GTA VI's have the same extension, but no openFormats form.
pub(crate) fn is_gta5_audio(listing: &Listing, item: &Item) -> bool {
    let other_game = matches!(listing.location, Location::Rpf8(..) | Location::Rpf9(..));
    !other_game && Kind::of(&item.name) == Some(Kind::Audio)
}

/// The actions of [`of`], for the row of the list.
pub(crate) fn actions(listing: &Listing, item: &Item) -> ModelRc<SharedString> {
    let actions: Vec<SharedString> = of(listing, item).into_iter().map(|e| e.action().into()).collect();
    if actions.is_empty() { ModelRc::default() } else { ModelRc::new(VecModel::from(actions)) }
}

#[cfg(test)]
mod tests;
