//! Reading and writing database files: the one save both the CLI and the web UI use.
//!
//! A save checks the library, writes a hidden temporary file beside the target, flushes it to
//! disk, gives it the original file's permissions, and renames it over the target. A refused or
//! interrupted save never leaves a half-written database where a good one was.

use std::hash::{Hash, Hasher};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use crate::db::Library;

static COUNTER: AtomicU64 = AtomicU64::new(0);

/// The temporary file a save writes first: hidden (so folder listings skip it), in the same
/// folder (so the rename stays on one filesystem), ending in `.tmp`. The nanosecond stamp and a
/// counter keep two saves apart; wasip2 has no pids.
fn temp_path(path: &Path) -> PathBuf {
    let stamp = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or_default();
    let n = COUNTER.fetch_add(1, Ordering::Relaxed);
    let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| "vault".into());
    path.with_file_name(format!(".{name}.{stamp}-{n}.tmp"))
}

/// Check, then write atomically and durably.
pub fn save(path: &Path, lib: &Library) -> Result<(), String> {
    lib.check()?;
    let text = lib.to_text()?;
    write_text(path, &text)
}

/// The save of an edited database: [`save`], after linking its rows and numbers to the
/// materials and machines SolidCraft keeps beside it (see [`crate::links`]). A new database is
/// saved with [`save_new`].
pub fn save_edited(path: &Path, lib: &Library) -> Result<crate::links::Linked, String> {
    let mut lib = lib.clone();
    let linked = crate::links::link(&mut lib, &crate::links::Known::beside(path));
    save(path, &lib)?;
    Ok(linked)
}

/// The save of a new database: [`save`], with a hidden id when it has none, for machines and
/// designs to link to it by. Without one they would link by its file name, and lose it on a rename.
pub fn save_new(path: &Path, lib: Library) -> Result<(), String> {
    save(path, &lib.with_hidden_id()?)
}

/// The material database's save: the same check-then-write-atomically, for `materials.json`.
pub fn save_materials(path: &Path, db: &crate::materials::Materials) -> Result<(), String> {
    db.check()?;
    let text = db.to_text()?;
    write_text(path, &text)
}

/// The machine library's save: the same, for `machines.json`.
pub fn save_machines(path: &Path, db: &crate::machines::Machines) -> Result<(), String> {
    db.check()?;
    let text = db.to_text()?;
    write_text(path, &text)
}

/// Write text atomically and durably, keeping an existing file's permissions.
pub fn write_text(path: &Path, text: &str) -> Result<(), String> {
    let tmp = temp_path(path);
    let result = (|| -> std::io::Result<()> {
        let mut f = std::fs::File::create(&tmp)?;
        f.write_all(text.as_bytes())?;
        f.sync_all()?;
        drop(f);
        if let Ok(meta) = std::fs::metadata(path) {
            // Best effort: some filesystems (and WASI) can't set permissions.
            let _ = std::fs::set_permissions(&tmp, meta.permissions());
        }
        std::fs::rename(&tmp, path)
    })();
    if let Err(e) = result {
        let _ = std::fs::remove_file(&tmp);
        return Err(format!("{} can't be written: {e}", path.display()));
    }
    Ok(())
}

/// A short fingerprint of a file's text, so a writer can tell whether the file changed since
/// it was read. Not cryptographic; it only has to tell versions of one file apart.
pub fn fingerprint(text: &str) -> String {
    let mut h = std::collections::hash_map::DefaultHasher::new();
    text.hash(&mut h);
    format!("{:016x}", h.finish())
}
