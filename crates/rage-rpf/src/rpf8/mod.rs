//! RPF8 archives (Red Dead Redemption 2).
//!
//! Layout (all little-endian):
//! - 16-byte header: magic `RPF8`, entry count, names length, decryption tag
//!   (0xFF = table in plaintext), platform character (`'y'` = PC).
//! - 256-byte signature.
//! - `entry count` × 24-byte entries, sorted by name hash. There are no
//!   directories: every entry is a file, identified by the hash of its path.
//! - File data, then (for some archives) a table of the paths, NUL-separated,
//!   in the last `names length` bytes.
//!
//! Most of the game's archives encrypt the entry table and many files with a
//! cipher whose keys only exist in the running game; reading those needs keys
//! the user provides. Without keys, the header is still readable and
//! plaintext archives open fully.

pub mod editor;
pub mod exe;
pub mod keys;
pub mod names;

use std::collections::HashMap;
use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use rage_core::hash::joaat;

use crate::RpfError;

pub(crate) const MAGIC: u32 = 0x5250_4638;
pub(crate) const HEADER_LEN: u64 = 16;
pub(crate) const SIGNATURE_LEN: u64 = 256;
pub(crate) const ENTRY_LEN: usize = 24;
/// `RSC8`: the start of a resource as stored in an archive, and of a
/// resource saved as a file of its own.
pub const RSC8_MAGIC: u32 = 0x3843_5352;
/// Decryption tag of an archive whose entry table is not encrypted.
pub const PLAINTEXT: u16 = 0xFF;

/// The 16-byte header.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Header {
    pub entry_count: u32,
    pub names_length: u32,
    /// Which key encrypts the entry table ([`PLAINTEXT`] = none).
    pub decryption_tag: u16,
    /// Platform character: `'y'` for PC.
    pub platform: char,
}

impl Header {
    pub fn parse(b: &[u8]) -> Option<Header> {
        if b.len() < HEADER_LEN as usize || u32::from_le_bytes(b[0..4].try_into().ok()?) != MAGIC {
            return None;
        }
        Some(Header {
            entry_count: u32::from_le_bytes(b[4..8].try_into().ok()?),
            names_length: u32::from_le_bytes(b[8..12].try_into().ok()?),
            decryption_tag: u16::from_le_bytes(b[12..14].try_into().ok()?),
            platform: char::from(b[14]),
        })
    }

    pub fn is_encrypted(&self) -> bool {
        self.decryption_tag != PLAINTEXT
    }
}

/// How an entry's data is compressed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Compression {
    None,
    /// Raw deflate, no zlib header.
    Deflate,
    Oodle,
    Unknown(u8),
}

/// One entry of the table.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    /// Hash of the path (without extension when the extension is in `ext_id`).
    pub hash: u32,
    /// Index into [`EXTENSIONS`], or 0xFF when the hash covers the full path.
    pub ext_id: u8,
    /// Key id of the file data (0xFF = not encrypted).
    pub key_id: u8,
    /// Which parts of the data are encrypted.
    pub encryption_config: u8,
    pub is_resource: bool,
    /// The last 256 bytes of the data are a signature.
    pub signed: bool,
    /// Byte offset of the data in the archive.
    pub offset: u64,
    /// Size of the data on disk.
    pub size_on_disk: u64,
    pub compression: Compression,
    /// Binary files: uncompressed size. Resources: virtual and physical flags.
    pub size_or_flags: u64,
    /// The path, when the archive's name table or a name list knows it.
    pub path: Option<String>,
    /// The three words as stored, so that bits OpenRAGE does not interpret
    /// survive a rewrite of the table.
    pub(crate) raw: [u64; 3],
}

/// Extensions by id; `#` stands for the platform character.
const EXTENSIONS: [(u8, &str); 38] = [
    (0, "rpf"),
    (1, "#mf"),
    (2, "#dr"),
    (3, "#ft"),
    (4, "#dd"),
    (5, "#td"),
    (6, "#bn"),
    (7, "#bd"),
    (8, "#pd"),
    (9, "#bs"),
    (10, "#sd"),
    (11, "#mt"),
    (12, "#sc"),
    (13, "#cs"),
    (64, "mrf"),
    (65, "cut"),
    (66, "gfx"),
    (67, "#cd"),
    (68, "#ld"),
    (69, "#pmd"),
    (70, "#pm"),
    (71, "#ed"),
    (72, "#pt"),
    (73, "#map"),
    (74, "#typ"),
    (75, "#ch"),
    (76, "#ldb"),
    (77, "#jd"),
    (78, "#ad"),
    (79, "#nv"),
    (80, "#hn"),
    (81, "#pl"),
    (82, "#nd"),
    (83, "#vr"),
    (84, "#wr"),
    (85, "#nh"),
    (86, "#fd"),
    (87, "#as"),
];

/// The extension for an id on a platform (`None` for 0xFF and unknown ids).
pub fn extension(ext_id: u8, platform: char) -> Option<String> {
    let (_, ext) = EXTENSIONS.iter().find(|(id, _)| *id == ext_id)?;
    Some(ext.replace('#', &platform.to_string()))
}

/// The id of an extension (`None` when it is stored as part of the hashed path).
pub fn extension_id(ext: &str, platform: char) -> Option<u8> {
    EXTENSIONS.iter().find(|(_, e)| e.replace('#', &platform.to_string()) == ext).map(|(id, _)| *id)
}

/// The hash an entry with this path carries.
pub fn path_hash(path: &str, platform: char) -> (u32, u8) {
    let path = path.to_ascii_lowercase().replace('\\', "/");
    if let Some((stem, ext)) = path.rsplit_once('.')
        && !stem.ends_with('/')
        && let Some(id) = extension_id(ext, platform)
    {
        return (joaat(stem), id);
    }
    (joaat(&path), 0xFF)
}

impl Entry {
    pub fn parse(b: &[u8]) -> Entry {
        let q = |i: usize| u64::from_le_bytes(b[i * 8..i * 8 + 8].try_into().expect("8 bytes"));
        let (q0, q1, q2) = (q(0), q(1), q(2));
        Entry {
            hash: q0 as u32,
            encryption_config: (q0 >> 32) as u8,
            key_id: (q0 >> 40) as u8,
            ext_id: (q0 >> 48) as u8,
            is_resource: q0 >> 56 & 1 == 1,
            signed: q0 >> 57 & 1 == 1,
            size_on_disk: (q1 & 0x0FFF_FFFF) << 4,
            offset: (q1 >> 28 & 0x7FFF_FFFF) << 4,
            compression: match (q1 >> 59) as u8 {
                0 => Compression::None,
                1 => Compression::Deflate,
                2 => Compression::Oodle,
                n => Compression::Unknown(n),
            },
            size_or_flags: q2,
            path: None,
            raw: [q0, q1, q2],
        }
    }

    /// A new entry for data stored as is (no key, no compression, unsigned).
    pub fn new_plain(hash: u32, ext_id: u8, is_resource: bool, size_or_flags: u64) -> Entry {
        Entry {
            hash,
            ext_id,
            key_id: 0xFF,
            encryption_config: 0,
            is_resource,
            signed: false,
            offset: 0,
            size_on_disk: 0,
            compression: Compression::None,
            size_or_flags,
            path: None,
            raw: [0; 3],
        }
    }

    /// The 24 bytes of this entry in a table. Bits that are not fields of
    /// [`Entry`] keep their stored value.
    pub fn to_bytes(&self) -> [u8; ENTRY_LEN] {
        let [mut q0, mut q1, _] = self.raw;
        q0 &= !(0xFFFF_FFFF | 0xFF << 32 | 0xFF << 40 | 0xFF << 48 | 0b11 << 56);
        q0 |= u64::from(self.hash)
            | u64::from(self.encryption_config) << 32
            | u64::from(self.key_id) << 40
            | u64::from(self.ext_id) << 48
            | u64::from(self.is_resource) << 56
            | u64::from(self.signed) << 57;
        let comp = match self.compression {
            Compression::None => 0,
            Compression::Deflate => 1,
            Compression::Oodle => 2,
            Compression::Unknown(n) => u64::from(n),
        };
        q1 &= !(0x0FFF_FFFF | 0x7FFF_FFFF << 28 | 0x1F << 59);
        q1 |= (self.size_on_disk >> 4) & 0x0FFF_FFFF | ((self.offset >> 4) & 0x7FFF_FFFF) << 28 | (comp & 0x1F) << 59;
        let mut out = [0u8; ENTRY_LEN];
        out[0..8].copy_from_slice(&q0.to_le_bytes());
        out[8..16].copy_from_slice(&q1.to_le_bytes());
        out[16..24].copy_from_slice(&self.size_or_flags.to_le_bytes());
        out
    }

    pub fn is_encrypted(&self) -> bool {
        self.key_id != 0xFF
    }

    /// Size of the file once read: uncompressed size, or both resource page sizes.
    pub fn size(&self) -> u64 {
        if self.is_resource {
            (self.size_or_flags & 0xFFFF_FFF0) + (self.size_or_flags >> 32 & 0xFFFF_FFF0)
        } else {
            self.size_or_flags
        }
    }

    /// Resource version, from the low nibbles of the two flags.
    pub fn resource_version(&self) -> Option<u32> {
        self.is_resource.then_some(((self.size_or_flags as u32 & 0xF) << 4) | ((self.size_or_flags >> 32) as u32 & 0xF))
    }

    /// The entry's name: its path when known, else `hash/XXXXXXXX.ext`.
    pub fn display_name(&self, platform: char) -> String {
        if let Some(p) = &self.path {
            return p.clone();
        }
        match extension(self.ext_id, platform) {
            Some(ext) => format!("hash/{:08X}.{ext}", self.hash),
            None => format!("hash/{:08X}", self.hash),
        }
    }
}

/// The decryption keys of RDR2 PC archives, taken from the user's own game.
pub struct Rdr2Keys {
    pub context: rage_tfit2::Context,
    pub iv: [u8; 16],
    /// By key id (0–162, 0xC0, 0xC5, 0xC6).
    pub keys: HashMap<u8, rage_tfit2::Key>,
}

impl std::fmt::Debug for Rdr2Keys {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Rdr2Keys({} keys)", self.keys.len())
    }
}

/// Whether decrypted table bytes look like a real entry table: hashes in
/// ascending order, data inside the file, known compression, valid key ids.
/// Used to recognise the right key without any reference data.
pub fn plausible_table(table: &[u8], archive_size: u64) -> bool {
    let entries: Vec<Entry> = table.as_chunks::<ENTRY_LEN>().0.iter().map(|c| Entry::parse(c)).collect();
    !entries.is_empty()
        && entries.windows(2).all(|w| w[0].hash <= w[1].hash)
        && entries.iter().all(|e| {
            e.offset + e.size_on_disk <= archive_size
                && !matches!(e.compression, Compression::Unknown(_))
                && (e.key_id <= 162 || matches!(e.key_id, 0xC0 | 0xC5 | 0xC6 | 0xFF))
                && (e.ext_id == 0xFF || EXTENSIONS.iter().any(|(id, _)| *id == e.ext_id))
        })
}

/// Keys and names used when archives are opened without passing them, e.g.
/// through the virtual file system.
///
/// This is process-wide state: one set of keys and names for every archive
/// the process opens with [`Rpf8::open_default`]. Set it once at start-up;
/// code that knows its keys should call [`Rpf8::open_with_keys`] instead.
type Defaults = (Option<Arc<Rdr2Keys>>, Option<Arc<crate::rpf8::names::NameIndex>>);

fn defaults() -> &'static std::sync::RwLock<Defaults> {
    static DEFAULTS: std::sync::OnceLock<std::sync::RwLock<Defaults>> = std::sync::OnceLock::new();
    DEFAULTS.get_or_init(Default::default)
}

/// Registers the keys and names [`Rpf8::open_default`] uses, for the whole
/// process. Set it once at start-up.
pub fn set_defaults(keys: Option<Arc<Rdr2Keys>>, names: Option<Arc<crate::rpf8::names::NameIndex>>) {
    if let Ok(mut d) = defaults().write() {
        *d = (keys, names);
    }
}

/// The keys registered with [`set_defaults`].
pub fn default_keys() -> Option<Arc<Rdr2Keys>> {
    defaults().read().ok()?.0.clone()
}

/// The names registered with [`set_defaults`].
pub fn default_names() -> Option<Arc<crate::rpf8::names::NameIndex>> {
    defaults().read().ok()?.1.clone()
}

/// Whether keys were registered with [`set_defaults`].
pub fn has_default_keys() -> bool {
    defaults().read().is_ok_and(|d| d.0.is_some())
}

/// An opened RPF8 archive.
#[derive(Debug)]
pub struct Rpf8 {
    path: PathBuf,
    /// Where the archive starts in the file (non-zero for nested archives).
    base: u64,
    /// The archive's name for messages: the file, plus the entries it is nested in.
    display: String,
    header: Header,
    size: u64,
    /// `None` while the entry table is encrypted and no keys are available.
    entries: Option<Vec<Entry>>,
    keys: Option<Arc<Rdr2Keys>>,
    /// Names found in the game's files, handed on to nested archives.
    names: Option<Arc<crate::rpf8::names::NameIndex>>,
    /// 0 for a file on disk, 1 for an archive inside it, and so on.
    depth: u8,
}

impl Rpf8 {
    /// Whether these bytes start an RPF8 archive.
    pub fn is_rpf8(start: &[u8]) -> bool {
        Header::parse(start).is_some()
    }

    /// Opens an archive. Encrypted entry tables are left unread.
    pub fn open(path: &Path) -> Result<Rpf8, RpfError> {
        Self::open_with_keys(path, None)
    }

    /// Opens an archive with the keys and names registered by [`set_defaults`].
    pub fn open_default(path: &Path) -> Result<Rpf8, RpfError> {
        let (keys, names) = defaults().read().map(|d| d.clone()).unwrap_or_default();
        let mut rpf = Self::open_with_keys(path, keys)?;
        if let Some(n) = names {
            rpf.set_names(n);
        }
        Ok(rpf)
    }

    /// Reads a resource entry as a [`rage_resource::Resource`]: virtual
    /// pages, then physical pages, sized by the entry's flags.
    pub fn read_resource(&self, entry: &Entry) -> Result<rage_resource::Resource, RpfError> {
        let name = format!("{}/{}", self.display, entry.display_name(self.header.platform));
        let Some(version) = entry.resource_version() else {
            return Err(RpfError::NotFound(format!("{name} is not a resource")));
        };
        let mut pages = self.read(entry)?;
        let virtual_len = (entry.size_or_flags & 0xFFFF_FFF0) as usize;
        if pages.len() < virtual_len {
            return Err(RpfError::BadResource { path: name, reason: "shorter than its virtual pages".into() });
        }
        let graphics = pages.split_off(virtual_len);
        Ok(rage_resource::Resource { version, system: pages, graphics })
    }

    /// Whether a file starts with the RPF8 magic.
    pub fn file_is_rpf8(path: &Path) -> bool {
        let mut head = [0u8; HEADER_LEN as usize];
        File::open(path).and_then(|mut f| f.read_exact(&mut head)).is_ok() && Header::parse(&head).is_some()
    }

    /// The display name of entry `i`: its path when known, else `hash/XXXXXXXX.ext`.
    pub fn entry_name(&self, i: usize) -> String {
        let Some(e) = self.entries.as_ref().and_then(|e| e.get(i)) else { return String::new() };
        // The audio archives' files have no extension of their own (their
        // hash covers the whole path): they are audio containers.
        if e.path.is_none() && e.ext_id == 0xFF && !e.is_resource && self.is_audio_archive() {
            return format!("hash/{:08X}.awc", e.hash);
        }
        e.display_name(self.header.platform)
    }

    /// Whether this is one of the game's sound archives (`x64/audio/…`).
    fn is_audio_archive(&self) -> bool {
        let path = self.path.to_string_lossy().replace('\\', "/").to_ascii_lowercase();
        path.contains("/x64/audio/")
    }

    /// The entry at a path (case-insensitive).
    pub fn find(&self, path: &str) -> Option<usize> {
        let entries = self.entries.as_ref()?;
        (0..entries.len()).find(|&i| self.entry_name(i).eq_ignore_ascii_case(path))
    }

    /// Whether `dir` is a folder: some entry's path starts with it. RPF8 has no
    /// directories of its own; they come from the entries' paths.
    pub fn is_dir(&self, dir: &str) -> bool {
        let prefix = format!("{}/", dir.to_ascii_lowercase());
        dir.is_empty()
            || (0..self.entries.as_ref().map_or(0, Vec::len))
                .any(|i| self.entry_name(i).to_ascii_lowercase().starts_with(&prefix))
    }

    /// The folders and files directly in `dir` ("" for the top): folder names,
    /// and entry indices of the files.
    pub fn list_dir(&self, dir: &str) -> (Vec<String>, Vec<usize>) {
        let prefix = if dir.is_empty() { String::new() } else { format!("{}/", dir.to_ascii_lowercase()) };
        let mut dirs: Vec<String> = Vec::new();
        let mut files = Vec::new();
        for i in 0..self.entries.as_ref().map_or(0, Vec::len) {
            let name = self.entry_name(i);
            let Some(rest) = name.to_ascii_lowercase().strip_prefix(&prefix).map(str::to_owned) else { continue };
            match rest.split_once('/') {
                Some((first, _)) => {
                    let first = name[prefix.len()..prefix.len() + first.len()].to_owned();
                    if !dirs.iter().any(|d| d.eq_ignore_ascii_case(&first)) {
                        dirs.push(first);
                    }
                }
                None => files.push(i),
            }
        }
        dirs.sort();
        files.sort_by_key(|&i| self.entry_name(i).to_ascii_lowercase());
        (dirs, files)
    }

    /// Opens an archive, decrypting its entry table when the keys have the one it needs.
    pub fn open_with_keys(path: &Path, keys: Option<Arc<Rdr2Keys>>) -> Result<Rpf8, RpfError> {
        let size = std::fs::metadata(path)?.len();
        Self::open_range(path, 0, size, path.display().to_string(), keys)
    }

    /// Opens an archive nested in this one (an entry with the `.rpf` extension,
    /// stored as is: neither compressed nor encrypted as a whole).
    pub fn open_child(&self, entry: &Entry) -> Result<Rpf8, RpfError> {
        let display = format!("{}/{}", self.display, entry.display_name(self.header.platform));
        if entry.ext_id != 0 || entry.compression != Compression::None || entry.is_encrypted() {
            return Err(RpfError::NotAnArchive(display));
        }
        // Strictly inside this archive: an entry spanning all of it would be
        // this archive again, and walking it would never end.
        if entry.offset == 0 || entry.size_on_disk >= self.size {
            return Err(RpfError::NotAnArchive(display));
        }
        if self.depth >= crate::MAX_NESTING {
            return Err(RpfError::TooDeep(display));
        }
        let mut child =
            Self::open_range(&self.path, self.base + entry.offset, entry.size_on_disk, display, self.keys.clone())?;
        child.depth = self.depth + 1;
        if let Some(names) = &self.names {
            child.set_names(Arc::clone(names));
        }
        Ok(child)
    }

    /// Names entries that the archive's own name table left unnamed; nested
    /// archives opened afterwards get the names too.
    pub fn set_names(&mut self, names: Arc<crate::rpf8::names::NameIndex>) {
        let platform = self.header.platform;
        if let Some(entries) = &mut self.entries {
            for e in entries.iter_mut().filter(|e| e.path.is_none()) {
                e.path = names.name_for(e, platform);
            }
        }
        self.names = Some(names);
    }

    fn open_range(
        path: &Path,
        base: u64,
        size: u64,
        name: String,
        keys: Option<Arc<Rdr2Keys>>,
    ) -> Result<Rpf8, RpfError> {
        let mut f = File::open(path)?;
        let header = read_header(&mut f, base, &name)?;
        let table_end = HEADER_LEN + SIGNATURE_LEN + u64::from(header.entry_count) * ENTRY_LEN as u64;
        if table_end > size || u64::from(header.names_length) > size {
            return Err(RpfError::CorruptToc { archive: name, reason: "entry table larger than the file".into() });
        }
        let table_key = table_key(keys.as_deref(), &header);
        let entries = if header.is_encrypted() && table_key.is_none() {
            None
        } else {
            let src = TableSource { base, size, name: &name, header: &header };
            Some(src.read_entries(&mut f, table_key.zip(keys.as_deref()))?)
        };
        Ok(Rpf8 { path: path.to_path_buf(), base, display: name, header, size, entries, keys, names: None, depth: 0 })
    }

    pub fn header(&self) -> Header {
        self.header
    }

    pub fn size(&self) -> u64 {
        self.size
    }

    /// The platform letter of the archive (`y` for PC); it fills in extensions such as `#dd`.
    pub fn platform(&self) -> char {
        self.header.platform
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    /// The archive's name: the file, plus the entries it is nested in.
    pub fn display_name(&self) -> &str {
        &self.display
    }

    /// The entries, or `None` while the table is encrypted.
    pub fn entries(&self) -> Option<&[Entry]> {
        self.entries.as_deref()
    }

    /// Where an entry's data lies in the file on disk: its byte offset and the
    /// bytes it takes there, as stored. For an entry of a nested archive the
    /// offset counts from the start of the outermost file.
    pub fn file_span(&self, entry: &Entry) -> (u64, u64) {
        (self.base + entry.offset, entry.size_on_disk)
    }

    /// An entry's bytes exactly as stored in the archive (still encrypted,
    /// compressed and signed where the entry is).
    pub fn read_stored(&self, entry: &Entry) -> Result<Vec<u8>, RpfError> {
        self.read_stored_head(entry, entry.size_on_disk)
    }

    /// The first `len` stored bytes of an entry (fewer if it is shorter).
    pub fn read_stored_head(&self, entry: &Entry, len: u64) -> Result<Vec<u8>, RpfError> {
        let mut f = File::open(&self.path)?;
        f.seek(SeekFrom::Start(self.base + entry.offset))?;
        let mut data = vec![0u8; len.min(entry.size_on_disk) as usize];
        f.read_exact(&mut data)?;
        Ok(data)
    }

    /// The archive's own name table (the last `names length` bytes) as stored.
    pub fn read_name_table(&self) -> Result<Vec<u8>, RpfError> {
        let len = u64::from(self.header.names_length);
        let mut f = File::open(&self.path)?;
        f.seek(SeekFrom::Start(self.base + self.size - len))?;
        let mut data = vec![0u8; len as usize];
        f.read_exact(&mut data)?;
        Ok(data)
    }

    /// A resource entry as a file of its own: the 16-byte `RSC8` header
    /// (marked uncompressed) followed by the virtual and physical pages.
    /// [`resource_file_flags`] reads such a file back; the archive editor
    /// stores it as is.
    pub fn resource_file(&self, entry: &Entry) -> Result<Vec<u8>, RpfError> {
        let pages = self.read(entry)?;
        let stored = self.read_stored_head(entry, 16)?;
        let info =
            if stored.len() == 16 && u32::from_le_bytes(stored[0..4].try_into().unwrap_or_default()) == RSC8_MAGIC {
                u32::from_le_bytes(stored[4..8].try_into().unwrap_or_default())
            } else {
                // An encrypted prefix: the version is all that is known.
                entry.resource_version().unwrap_or(0)
            };
        let mut out = Vec::with_capacity(16 + pages.len());
        out.extend(RSC8_MAGIC.to_le_bytes());
        out.extend(uncompressed_info(info).to_le_bytes());
        out.extend(entry.size_or_flags.to_le_bytes());
        out.extend(pages);
        Ok(out)
    }

    /// Reads an entry's data: decrypted and decompressed (deflate or Oodle).
    /// Resources come without their 16-byte on-disk prefix: virtual pages,
    /// then physical pages.
    pub fn read(&self, entry: &Entry) -> Result<Vec<u8>, RpfError> {
        let name = entry.display_name(self.header.platform);
        let key = self.entry_key(entry, &name)?;
        let mut data = self.read_decrypted(entry, key)?;
        match entry.compression {
            Compression::None => {
                if !entry.is_resource {
                    data.truncate(entry.size_or_flags as usize);
                }
                Ok(data)
            }
            Compression::Deflate => self.inflate(entry, name, &data),
            Compression::Oodle => self.oodle(entry, name, &data),
            Compression::Unknown(n) => {
                Err(self.inflate_error(name, std::io::Error::other(format!("unknown compression {n}"))))
            }
        }
    }

    fn inflate_error(&self, entry: String, source: std::io::Error) -> RpfError {
        RpfError::Inflate { archive: self.display.clone(), entry, source }
    }

    /// The keys that decrypt `entry`, `None` for an unencrypted one.
    fn entry_key(&self, entry: &Entry, name: &str) -> Result<Option<(&Rdr2Keys, &rage_tfit2::Key)>, RpfError> {
        if !entry.is_encrypted() {
            return Ok(None);
        }
        let archive = &self.display;
        let k = self.keys.as_ref().ok_or_else(|| RpfError::KeysRequired(format!("{archive}/{name}")))?;
        let key = k
            .keys
            .get(&entry.key_id)
            .ok_or_else(|| RpfError::KeysRequired(format!("{archive}/{name} (key {})", entry.key_id)))?;
        Ok(Some((k, key)))
    }

    /// The entry's bytes as stored, decrypted but not decompressed (resources without their prefix).
    fn read_decrypted(&self, entry: &Entry, key: Option<(&Rdr2Keys, &rage_tfit2::Key)>) -> Result<Vec<u8>, RpfError> {
        let mut f = File::open(&self.path)?;
        f.seek(SeekFrom::Start(self.base + entry.offset))?;
        let mut data = vec![0u8; entry.size_on_disk as usize];
        f.read_exact(&mut data)?;
        // Unverified on real data: Swage places the signature at the end.
        if entry.signed && data.len() >= SIGNATURE_LEN as usize {
            data.truncate(data.len() - SIGNATURE_LEN as usize);
        }
        if entry.is_resource && data.len() >= 16 {
            data.drain(..16);
        }
        if let Some((k, key)) = key {
            let compressed = entry.compression != Compression::None;
            let chunk = rage_tfit2::chunk_size(entry.is_resource, compressed, entry.size());
            let prefix = if entry.is_resource { 16 } else { 0 };
            rage_tfit2::decrypt_file(&k.context, key, k.iv, entry.encryption_config, chunk, prefix, &mut data);
        }
        Ok(data)
    }

    fn inflate(&self, entry: &Entry, name: String, data: &[u8]) -> Result<Vec<u8>, RpfError> {
        let mut out = Vec::new();
        flate2::read::DeflateDecoder::new(data)
            .take(entry.size().min(crate::MAX_UNPACKED))
            .read_to_end(&mut out)
            .map_err(|source| self.inflate_error(name, source))?;
        Ok(out)
    }

    fn oodle(&self, entry: &Entry, name: String, data: &[u8]) -> Result<Vec<u8>, RpfError> {
        let expected = entry.size();
        if expected > crate::MAX_UNPACKED {
            let source = std::io::Error::other(format!("implausible unpacked size {expected}"));
            return Err(self.inflate_error(name, source));
        }
        let expected = expected as usize;
        let mut out = vec![0u8; expected];
        // oozextract panics on some damaged input instead of failing.
        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            oozextract::Extractor::new().read_from_slice(data, &mut out).map_err(|e| e.to_string())
        }))
        .unwrap_or_else(|_| Err("damaged Oodle data".to_owned()));
        let n = result.map_err(|e| self.inflate_error(name.clone(), std::io::Error::other(e)))?;
        if n != expected {
            let source = std::io::Error::other(format!("Oodle gave {n} bytes, expected {expected}"));
            return Err(self.inflate_error(name, source));
        }
        Ok(out)
    }
}

/// Reads the header at `base`; `name` is only for the error.
fn read_header(f: &mut File, base: u64, name: &str) -> Result<Header, RpfError> {
    f.seek(SeekFrom::Start(base))?;
    let mut head = [0u8; HEADER_LEN as usize];
    f.read_exact(&mut head)?;
    Header::parse(&head).ok_or_else(|| {
        RpfError::BadMagic(name.to_owned(), u32::from_le_bytes(head[0..4].try_into().unwrap_or_default()))
    })
}

/// The key that decrypts the entry table, if the table is encrypted and the key is loaded.
fn table_key<'a>(keys: Option<&'a Rdr2Keys>, header: &Header) -> Option<&'a rage_tfit2::Key> {
    match keys {
        Some(k) if header.is_encrypted() => {
            k.keys.get(&(header.decryption_tag as u8)).filter(|_| header.decryption_tag < 0x100)
        }
        _ => None,
    }
}

/// Where the entry table of an archive is and how to check it.
struct TableSource<'a> {
    base: u64,
    size: u64,
    name: &'a str,
    header: &'a Header,
}

impl TableSource<'_> {
    /// Reads (and decrypts, given the table key and the keys it belongs to) the entry table and the name table.
    fn read_entries(
        &self,
        f: &mut File,
        decrypt: Option<(&rage_tfit2::Key, &Rdr2Keys)>,
    ) -> Result<Vec<Entry>, RpfError> {
        let header = self.header;
        f.seek(SeekFrom::Start(self.base + HEADER_LEN + SIGNATURE_LEN))?;
        let mut table = vec![0u8; header.entry_count as usize * ENTRY_LEN];
        f.read_exact(&mut table)?;
        if let Some((key, k)) = decrypt {
            rage_tfit2::Cbc::new(&k.context, key, k.iv).decrypt(&mut table);
            if !plausible_table(&table, self.size) {
                return Err(RpfError::CorruptToc {
                    archive: self.name.to_owned(),
                    reason: "the table does not decrypt with the loaded keys".into(),
                });
            }
        }
        let mut entries: Vec<Entry> = table.as_chunks::<ENTRY_LEN>().0.iter().map(|c| Entry::parse(c)).collect();
        for e in &entries {
            if e.offset + e.size_on_disk > self.size {
                return Err(RpfError::OutOfBounds {
                    archive: self.name.to_owned(),
                    entry: e.display_name(header.platform),
                });
            }
        }
        if header.names_length > 0 {
            f.seek(SeekFrom::Start(self.base + self.size - u64::from(header.names_length)))?;
            let mut names = vec![0u8; header.names_length as usize];
            f.read_exact(&mut names)?;
            apply_names(&mut entries, &names, header.platform);
        }
        Ok(entries)
    }
}

/// The info word of an `RSC8` header with its compressor field (bits 8–12,
/// the compression id minus one) set to "none" (0x1F).
pub fn uncompressed_info(info: u32) -> u32 {
    info | 0x1F << 8
}

/// The page flags of a resource saved as a file of its own (`RSC8` header),
/// which become the entry's [`Entry::size_or_flags`]; `None` if `file` is no
/// such resource or its pages are shorter than the flags say.
pub fn resource_file_flags(file: &[u8]) -> Option<u64> {
    if file.len() < 16 || u32::from_le_bytes(file[0..4].try_into().ok()?) != RSC8_MAGIC {
        return None;
    }
    let flags = u64::from_le_bytes(file[8..16].try_into().ok()?);
    let size = (flags & 0xFFFF_FFF0) + (flags >> 32 & 0xFFFF_FFF0);
    (file.len() as u64 - 16 >= size).then_some(flags)
}

/// Reads a resource saved as a file of its own (`RSC8` header, uncompressed
/// pages, as [`Rpf8::resource_file`] writes it), e.g. a replacement in LML's
/// replace folder.
pub fn parse_resource_file(file: &[u8]) -> Option<rage_resource::Resource> {
    let flags = resource_file_flags(file)?;
    let virtual_len = (flags & 0xFFFF_FFF0) as usize;
    let physical_len = (flags >> 32 & 0xFFFF_FFF0) as usize;
    let version = ((flags as u32 & 0xF) << 4) | ((flags >> 32) as u32 & 0xF);
    let pages = &file[16..];
    Some(rage_resource::Resource {
        version,
        system: pages[..virtual_len].to_vec(),
        graphics: pages[virtual_len..virtual_len + physical_len].to_vec(),
    })
}

/// A resource saved as a file of its own (`RSC8` header, uncompressed pages)
/// with the pages of `res`: `file`'s header, its page sizes replaced by those
/// of `res` (which can be longer than the pages `file` has). `None` if `file`
/// is no such resource or its pages are not 16-byte multiples.
pub fn resource_file_with_pages(file: &[u8], res: &rage_resource::Resource) -> Option<Vec<u8>> {
    let flags = resource_file_flags(file)?;
    if !res.system.len().is_multiple_of(16) || !res.graphics.len().is_multiple_of(16) {
        return None;
    }
    let virtual_flags = res.system.len() as u64 | (flags & 0xF);
    let physical_flags = (res.graphics.len() as u64 | (flags >> 32 & 0xF)) << 32;
    let mut out = file[..8].to_vec();
    out.extend((virtual_flags | physical_flags).to_le_bytes());
    out.extend(&res.system);
    out.extend(&res.graphics);
    Some(out)
}

/// Reads a resource saved as a file of its own: like [`parse_resource_file`], and also the
/// files whose pages are deflated, as the game's streaming folders have them (the version
/// is then the first byte of the info word). A file that does not inflate is read as stored,
/// as other tools write them without the marker of [`stream_file`].
pub fn parse_stream_file(file: &[u8]) -> Option<rage_resource::Resource> {
    let (info, flags) = stream_header(file)?;
    if info >> 8 & 0x1F == 0x1F {
        return parse_resource_file(file);
    }
    inflated_file(file, info, flags).or_else(|| parse_resource_file(file))
}

/// The resource of a file whose pages are deflated.
fn inflated_file(file: &[u8], info: u32, flags: u64) -> Option<rage_resource::Resource> {
    let pages = inflate_pages(&file[16..])?;
    let (virtual_len, physical_len) = ((flags & 0xFFFF_FFF0) as usize, (flags >> 32 & 0xFFFF_FFF0) as usize);
    let graphics = pages.get(virtual_len..virtual_len + physical_len)?.to_vec();
    Some(rage_resource::Resource { version: info & 0xFF, system: pages[..virtual_len].to_vec(), graphics })
}

/// The info word and the page flags of the `RSC8` header.
fn stream_header(file: &[u8]) -> Option<(u32, u64)> {
    let magic = u32::from_le_bytes(file.get(0..4)?.try_into().ok()?);
    let info = u32::from_le_bytes(file.get(4..8)?.try_into().ok()?);
    let flags = u64::from_le_bytes(file.get(8..16)?.try_into().ok()?);
    (magic == RSC8_MAGIC).then_some((info, flags))
}

fn inflate_pages(deflated: &[u8]) -> Option<Vec<u8>> {
    let mut pages = Vec::new();
    flate2::read::DeflateDecoder::new(deflated).take(crate::MAX_UNPACKED).read_to_end(&mut pages).ok()?;
    Some(pages)
}

/// A resource without a graphics segment (an error otherwise) as a file of its own, with the `RSC8` header. With
/// `deflate` the pages are compressed, as in a resource's `stream` folder; without, they are
/// stored as they are (what [`parse_resource_file`] reads and an archive editor stores).
pub fn stream_file(res: &rage_resource::Resource, deflate: bool) -> std::io::Result<Vec<u8>> {
    if !res.graphics.is_empty() {
        return Err(std::io::Error::new(std::io::ErrorKind::InvalidInput, "the resource has a graphics segment"));
    }
    // Sizes are multiples of 16: the lowest four bits of the flags hold half of the version.
    let mut system = res.system.clone();
    system.resize(system.len().next_multiple_of(16), 0);
    let flags = system.len() as u64 | (u64::from(res.version >> 4) & 0xF) | (u64::from(res.version & 0xF) << 32);
    let info = if deflate { res.version } else { res.version | 0x1F << 8 };
    let mut out = Vec::with_capacity(16 + system.len());
    out.extend(RSC8_MAGIC.to_le_bytes());
    out.extend(info.to_le_bytes());
    out.extend(flags.to_le_bytes());
    if !deflate {
        out.extend(&system);
        return Ok(out);
    }
    let mut z = flate2::write::DeflateEncoder::new(out, flate2::Compression::default());
    std::io::Write::write_all(&mut z, &system)?;
    z.finish()
}

/// Matches the NUL-separated paths of a name table to the entries.
fn apply_names(entries: &mut [Entry], names: &[u8], platform: char) {
    for name in names.split(|&b| b == 0).filter(|n| !n.is_empty()) {
        let Ok(name) = std::str::from_utf8(name) else { continue };
        let (hash, ext) = path_hash(name, platform);
        if let Some(e) = entries.iter_mut().find(|e| e.hash == hash && (e.ext_id == ext || ext == 0xFF)) {
            e.path = Some(name.replace('\\', "/"));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stream_files_read_back_stored_and_deflated() {
        let system: Vec<u8> = (0..5008u32).map(|i| (i % 7) as u8).collect();
        let res = rage_resource::Resource { version: 3, system: system.clone(), graphics: Vec::new() };
        for deflate in [false, true] {
            let read = parse_stream_file(&stream_file(&res, deflate).unwrap()).unwrap();
            assert_eq!(read.version, 3, "{deflate}");
            assert!(read.system == system && read.graphics.is_empty(), "{deflate}");
        }
        assert!(stream_file(&res, true).unwrap().len() < 2000);
        assert!(parse_stream_file(b"RSC8").is_none());
        // Stored, but without the marker: it does not inflate, so it is read as stored.
        let mut plain = stream_file(&res, false).unwrap();
        plain[5] = 3;
        plain[6] = 0;
        let read = parse_stream_file(&plain).unwrap();
        assert!(read.version == 3 && read.system == system);
        let with_graphics = rage_resource::Resource { graphics: vec![0; 16], ..res };
        assert!(stream_file(&with_graphics, true).is_err());
    }

    fn entry_bytes(hash: u32, ext: u8, key: u8, offset: u64, disk: u64, comp: u64, size: u64) -> Vec<u8> {
        let q0 = u64::from(hash) | u64::from(key) << 40 | u64::from(ext) << 48;
        let q1 = disk >> 4 | (offset >> 4) << 28 | comp << 59;
        [q0.to_le_bytes(), q1.to_le_bytes(), size.to_le_bytes()].concat()
    }

    fn archive(entries: &[Vec<u8>], data: &[u8], names: &[u8]) -> Vec<u8> {
        let mut out = Vec::new();
        out.extend(MAGIC.to_le_bytes());
        out.extend((entries.len() as u32).to_le_bytes());
        out.extend((names.len() as u32).to_le_bytes());
        out.extend(PLAINTEXT.to_le_bytes());
        out.extend([b'y', 0]);
        out.extend([0u8; 256]);
        for e in entries {
            out.extend(e);
        }
        out.resize(0x200, 0);
        out.extend(data);
        out.extend(names);
        out
    }

    #[test]
    fn reads_a_plaintext_archive_with_names() {
        let text = b"hello rdr";
        let mut deflated = Vec::new();
        {
            use std::io::Write;
            let mut enc = flate2::write::DeflateEncoder::new(&mut deflated, flate2::Compression::default());
            enc.write_all(text).unwrap();
        }
        let mut data = vec![0u8; 0x10];
        data[..text.len()].copy_from_slice(text);
        let second = 0x210;
        data.extend(&deflated);
        data.resize(0x10 + deflated.len().next_multiple_of(16), 0);
        let (h1, x1) = path_hash("common/data/a.txt", 'y');
        let (h2, x2) = path_hash("common/data/b.ymt", 'y');
        assert_eq!(x1, 0xFF);
        assert_eq!(x2, 11);
        let bytes = archive(
            &[
                entry_bytes(h1, x1, 0xFF, 0x200, 0x10, 0, text.len() as u64),
                entry_bytes(h2, x2, 0xFF, second, (deflated.len() as u64).next_multiple_of(16), 1, text.len() as u64),
            ],
            &data,
            b"common/data/a.txt\0common/data/b.ymt\0",
        );
        let dir = std::env::temp_dir().join(format!("openrage-rpf8-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("t.rpf");
        std::fs::write(&path, &bytes).unwrap();
        let rpf = Rpf8::open(&path).unwrap();
        let entries = rpf.entries().unwrap();
        assert_eq!(entries[0].path.as_deref(), Some("common/data/a.txt"));
        assert_eq!(entries[1].path.as_deref(), Some("common/data/b.ymt"));
        // The span in the file holds the bytes as they are stored.
        let (at, stored) = rpf.file_span(&entries[1]);
        assert_eq!((at, stored), (second, (deflated.len() as u64).next_multiple_of(16)));
        assert_eq!(bytes[at as usize..(at + stored) as usize], rpf.read_stored(&entries[1]).unwrap());
        assert!(bytes[at as usize..].starts_with(&deflated));
        assert_eq!(rpf.read(&entries[0]).unwrap(), text);
        assert_eq!(rpf.read(&entries[1]).unwrap(), text);
        std::fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn recognises_plausible_tables() {
        let good = [entry_bytes(1, 5, 3, 0x200, 0x40, 2, 7), entry_bytes(9, 0xFF, 0xFF, 0x240, 0x10, 0, 3)].concat();
        assert!(plausible_table(&good, 0x1000));
        let unsorted = [entry_bytes(9, 5, 3, 0x200, 0x40, 2, 7), entry_bytes(1, 5, 3, 0x240, 0x10, 0, 3)].concat();
        assert!(!plausible_table(&unsorted, 0x1000));
        assert!(!plausible_table(&good, 0x220), "data past the end");
        let bad_ext = entry_bytes(1, 40, 3, 0x200, 0x40, 2, 7);
        assert!(!plausible_table(&bad_ext, 0x1000));
    }

    #[test]
    fn encrypted_tables_stay_closed() {
        let mut bytes = archive(&[entry_bytes(1, 5, 3, 0x200, 0, 0, 0)], &[], b"");
        bytes[12] = 0x44;
        bytes[13] = 0;
        let h = Header::parse(&bytes).unwrap();
        assert!(h.is_encrypted());
        assert_eq!(h.platform, 'y');
        assert_eq!(extension(5, 'y').as_deref(), Some("ytd"));
        let e = Entry::parse(&entry_bytes(0xABCD, 5, 3, 0x1230, 0x40, 2, 7));
        assert_eq!((e.offset, e.size_on_disk, e.compression, e.key_id), (0x1230, 0x40, Compression::Oodle, 3));
        assert_eq!(e.display_name('y'), "hash/0000ABCD.ytd");
    }
    fn resource_file(version: u32, system: &[u8], graphics: &[u8]) -> Vec<u8> {
        let flags =
            (system.len() as u64 | u64::from(version >> 4)) | (graphics.len() as u64 | u64::from(version & 0xF)) << 32;
        let mut file = RSC8_MAGIC.to_le_bytes().to_vec();
        file.extend(uncompressed_info(0x51).to_le_bytes());
        file.extend(flags.to_le_bytes());
        file.extend(system);
        file.extend(graphics);
        file
    }

    #[test]
    fn a_resource_file_takes_pages_of_another_size() {
        let file = resource_file(0xA2, &[1; 32], &[2; 16]);
        let mut res = parse_resource_file(&file).unwrap();
        assert_eq!((res.version, res.system.len(), res.graphics.len()), (0xA2, 32, 16));
        res.system.extend([3; 48]);
        let longer = resource_file_with_pages(&file, &res).unwrap();
        assert_eq!(&longer[..8], &file[..8]);
        let back = parse_resource_file(&longer).unwrap();
        assert_eq!((back.version, back.system.len(), back.graphics.len()), (0xA2, 80, 16));
        assert_eq!(back.system[32..], [3; 48]);
        res.system.push(0);
        assert!(resource_file_with_pages(&file, &res).is_none(), "pages are 16-byte multiples");
        assert!(resource_file_with_pages(b"not a resource", &res).is_none());
    }
}
