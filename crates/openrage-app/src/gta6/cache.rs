//! What is read once per game folder and kept: the guns, the wardrobe and
//! the gun materials.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};

/// One slot per game folder; the reading of one game waits only for that game.
type Slot<T> = Arc<Mutex<Option<Arc<T>>>>;

/// A value read per game folder, kept once it has something in it.
pub(crate) struct PerGame<T>(OnceLock<Mutex<HashMap<PathBuf, Slot<T>>>>);

impl<T> PerGame<T> {
    pub(crate) const fn new() -> Self {
        PerGame(OnceLock::new())
    }

    /// The value of `game`: the one kept, else what `read` gives. That is
    /// kept only when `usable` says so: an empty or failed read is tried
    /// again on the next use.
    pub(crate) fn get(&self, game: &Path, read: impl FnOnce() -> T, usable: impl Fn(&T) -> bool) -> Arc<T> {
        let slot = {
            let mut all = self.0.get_or_init(Default::default).lock().unwrap_or_else(|e| e.into_inner());
            Arc::clone(all.entry(game.to_path_buf()).or_default())
        };
        let mut kept = slot.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(value) = kept.as_ref() {
            return Arc::clone(value);
        }
        let value = Arc::new(read());
        if usable(&value) {
            *kept = Some(Arc::clone(&value));
        }
        value
    }
}

#[cfg(test)]
mod tests;
