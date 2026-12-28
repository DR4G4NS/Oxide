//! Dedicated server MSAV rotation. A separate directory per save file keeps
//! the retention policy away from manual slots and campaign archives.
use super::{write_atomic, PersistenceWorker, SavePermit, ScheduledSave, Snapshot};
use crate::network::world::DynamicWorld;
use crate::state::administration::hosting::Policy;
use std::{
    fs, io,
    path::{Path, PathBuf},
    sync::{atomic::Ordering, Arc, LazyLock},
    time::{SystemTime, UNIX_EPOCH},
};
use tracing::{info, warn};

pub(super) struct Archive {
    bytes: Vec<u8>,
    keep: usize,
    _slot: Arc<()>,
}

fn directory(base: &Path) -> PathBuf {
    base.with_extension("autosaves")
}

/// Use UTC for portable filenames. Bound the calendar to four digits.
fn stamp(time: SystemTime) -> String {
    let seconds = time
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
        .min(253_402_300_799);
    let mut days = seconds / 86400;
    let mut year = 1970 + 400 * (days / 146097);
    days %= 146097;
    let feb = loop {
        let leap =
            year.is_multiple_of(4) && (!year.is_multiple_of(100) || year.is_multiple_of(400));
        let extra = u64::from(leap);
        if days < 365 + extra {
            break 28 + extra;
        }
        days -= 365 + extra;
        year += 1;
    };
    let mut month = 1;
    for length in [31, feb, 31, 30, 31, 30, 31, 31, 30, 31, 30, 31] {
        if days < length {
            break;
        }
        month += 1;
        days -= length;
    }
    format!(
        "{month:02}-{:02}-{year}_{:02}-{:02}-{:02}",
        days + 1,
        seconds / 3600 % 24,
        seconds / 60 % 60,
        seconds % 60
    )
}

fn filename(map: &str, at: SystemTime) -> String {
    let mut stem = String::new();
    for ch in map.chars() {
        if stem.len() >= 96 {
            break;
        }
        stem.push(if ch.is_alphanumeric() || ch == '-' {
            ch
        } else {
            '_'
        });
    }
    if stem.is_empty() {
        stem.push_str("unknown");
    }
    format!("auto_{stem}_{}.msav", stamp(at))
}

fn owned(name: &str) -> bool {
    static PATTERN: LazyLock<regex::Regex> = LazyLock::new(|| {
        regex::Regex::new(r"^auto_[\p{Alphabetic}\p{N}_-]+_[0-9]{2}-[0-9]{2}-[0-9]{4}_[0-9]{2}-[0-9]{2}-[0-9]{2}\.msav$").unwrap()
    });
    PATTERN.is_match(name)
}

struct File {
    name: String,
    modified: f32,
}

/// Keep directory iteration order. Arc sorts and selects through Floatf,
/// including the loss of precision of contemporary epoch milliseconds.
fn entries(dir: &Path) -> io::Result<Vec<File>> {
    match dir.symlink_metadata() {
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(vec![]),
        Err(e) => return Err(e),
        Ok(m) if !m.is_dir() => return Err(io::Error::other("invalid autosave directory")),
        Ok(_) => (),
    }
    let mut files = Vec::new();
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        let Ok(name) = entry.file_name().into_string() else {
            continue;
        };
        if !owned(&name) || !entry.file_type()?.is_file() {
            continue;
        }
        let mtime = entry.metadata()?.modified()?;
        let millis = match mtime.duration_since(UNIX_EPOCH) {
            Ok(elapsed) => elapsed.as_millis() as f32,
            Err(before) => -(before.duration().as_millis() as f32),
        };
        files.push(File {
            name,
            modified: millis,
        });
    }
    Ok(files)
}

pub(crate) fn list(base: &Path) -> io::Result<Vec<String>> {
    Ok(entries(&directory(base))?
        .into_iter()
        .map(|file| format!("auto/{}", file.name))
        .collect())
}

pub(crate) fn named(base: &Path, name: &str) -> io::Result<PathBuf> {
    let dir = directory(base);
    if !entries(&dir)?.iter().any(|f| f.name == name) {
        return Err(io::Error::new(io::ErrorKind::NotFound, "no such autosave"));
    }
    Ok(dir.join(name))
}

pub(crate) fn select(base: &Path) -> io::Result<Option<String>> {
    let dir = directory(base);
    // ServerControl calls Seq.min, which keeps the final equal minimum.
    Ok(entries(&dir)?
        .into_iter()
        .rev()
        .min_by(|a, b| a.modified.total_cmp(&b.modified))
        .map(|entry| entry.name))
}

impl Archive {
    pub(super) fn write(&self, path: &Path, permit: Option<&SavePermit>) -> io::Result<u64> {
        let dir = path
            .parent()
            .ok_or_else(|| io::Error::other("missing autosave directory"))?;
        let mut previous = entries(dir)?;
        match path.symlink_metadata() {
            Ok(meta) if !meta.is_file() => return Err(io::Error::other("invalid autosave target")),
            Err(e) if e.kind() != io::ErrorKind::NotFound => return Err(e),
            _ => (),
        }
        previous.sort_by(|a, b| b.modified.total_cmp(&a.modified));
        // An unsuccessful capture, rename, or superseded round must never
        // prune a still usable recovery point.
        let size = write_atomic(path, &self.bytes, permit)?;
        for old in previous.into_iter().skip(self.keep.saturating_sub(1)) {
            let file = dir.join(old.name);
            if file != path {
                if let Err(e) = fs::remove_file(&file) {
                    warn!("Could not retire {}: {e}", file.display());
                }
            }
        }
        info!("Autosave completed at {} ({size} bytes)", path.display());
        Ok(size)
    }
}

impl PersistenceWorker {
    /// The game loop holds the world transition lock. Capture the native
    /// bytes at the same boundary as the pause decision, before simulation.
    pub(crate) fn update_hosting(&self, world: &DynamicWorld, policy: Policy) -> io::Result<()> {
        let state = &world.game_state;
        if !state.is_hosting.load(Ordering::Acquire) {
            return Ok(());
        }
        let before = state.is_paused.load(Ordering::Relaxed);
        let mut paused = before;
        let now = *state.simulation_time.read();
        let empty = policy.auto_pause && world.player_sessions.is_empty();
        let due = world
            .strategy
            .activity
            .lock()
            .update(policy, now, empty, &mut paused);
        if paused != before {
            state.is_paused.store(paused, Ordering::Relaxed);
        }
        if !due || Arc::strong_count(&self.native_slot) > 1 {
            return Ok(());
        }
        let _guard = world.persistence_lock.lock();
        let path =
            directory(world.save_path()).join(filename(&state.map_name.read(), SystemTime::now()));
        let save = ScheduledSave {
            path,
            permit: Some(SavePermit::new(state)),
            data: Snapshot::Native(Archive {
                bytes: crate::engine::msav_roundtrip::export_msav_world(world)?,
                keep: policy.autosave_amount.max(1) as usize,
                _slot: self.native_slot.clone(),
            }),
        };
        if !self.submit_snapshot(save) {
            return Err(io::Error::other("autosave worker stopped"));
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests;
