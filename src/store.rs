//! Save storage logic: hashing, copying, slots, and launch-time sync.

use serde::{Deserialize, Serialize};
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

pub type Result<T> = std::result::Result<T, String>;

fn e<T: std::fmt::Display>(ctx: &str) -> impl FnOnce(T) -> String + '_ {
    move |err| format!("{ctx}: {err}")
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct SlotMeta {
    pub name: String,
    pub created: i64,
    pub updated: i64,
    pub hash: String,
    pub size: u64,
    pub files: usize,
}

#[derive(Serialize, Deserialize, Default)]
struct State {
    active: Option<String>,
}

#[derive(Serialize, Deserialize, Default)]
struct Config {
    #[serde(default)]
    sources: Vec<PathBuf>,
    /// Folder whose save always wins when syncing (if it has one).
    #[serde(default)]
    primary: Option<PathBuf>,
    /// Legacy single-folder setting, migrated into `sources` on load.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    live_dir: Option<PathBuf>,
}

#[derive(Clone, Debug)]
pub struct Slot {
    pub id: String,
    pub meta: SlotMeta,
}

#[derive(Debug)]
pub enum SyncOutcome {
    /// No slot is currently tracking the live save.
    Untracked,
    InSync(String),
    /// No save source has been chosen yet.
    NoSource,
    /// Live save differed from the tracked slot, so the slot was updated.
    Synced(String),
    LiveMissing,
}

pub struct Store {
    /// Every folder the game saves live in (one per launcher). Kept in sync with each other.
    pub sources: Vec<PathBuf>,
    /// Starred source: its save overrides the others instead of "newest wins".
    pub primary: Option<PathBuf>,
    pub root: PathBuf,
}

pub fn now() -> i64 {
    chrono::Utc::now().timestamp()
}

impl Store {
    pub fn open() -> Result<Self> {
        let roaming = std::env::var_os("APPDATA")
            .map(PathBuf::from)
            .ok_or("APPDATA is not set")?;
        let root = roaming.join("GtaSaveManager");
        fs::create_dir_all(root.join("slots")).map_err(e("creating library folder"))?;
        let cfg_path = root.join("config.json");
        let cfg = fs::read_to_string(&cfg_path)
            .ok()
            .and_then(|s| serde_json::from_str::<Config>(&s).ok())
            .unwrap_or_default();
        let primary = cfg.primary.filter(|p| cfg.sources.contains(p));
        let mut sources = cfg.sources;
        if let Some(d) = cfg.live_dir {
            if !sources.contains(&d) {
                sources.insert(0, d);
            }
        }
        Ok(Self {
            sources,
            primary,
            root,
        })
    }

    /// The source holding the save that wins: the starred one if it has a save,
    /// otherwise the one with the newest file (empty/missing folders are ignored,
    /// ties go to the earliest-listed source).
    fn live(&self) -> Result<&Path> {
        if let Some(p) = self
            .sources
            .iter()
            .find(|d| Some(*d) == self.primary.as_ref())
            && latest_mtime(p).is_some()
        {
            return Ok(p);
        }
        let best = self
            .sources
            .iter()
            .rev()
            .filter(|d| d.is_dir())
            .max_by_key(|d| latest_mtime(d))
            .or(self.sources.first());
        best.map(|p| p.as_path())
            .ok_or_else(|| "Choose your save folder first".to_string())
    }

    fn save_config(&self) -> Result<()> {
        let cfg = serde_json::to_string_pretty(&Config {
            sources: self.sources.clone(),
            primary: self.primary.clone(),
            live_dir: None,
        })
        .unwrap();
        fs::write(self.root.join("config.json"), cfg).map_err(e("saving settings"))
    }

    /// Add a save source. Slots and the active save are untouched; the new
    /// folder is brought in line with the others on the next sync.
    pub fn add_source(&mut self, dir: PathBuf) -> Result<()> {
        if !dir.is_dir() {
            return Err("That folder doesn't exist".into());
        }
        if self.sources.contains(&dir) {
            return Err("That folder is already in the list".into());
        }
        self.sources.push(dir);
        self.save_config()
    }

    /// Star a source (or unstar it if it already is the primary).
    pub fn toggle_primary(&mut self, idx: usize) -> Result<()> {
        let Some(d) = self.sources.get(idx).cloned() else {
            return Ok(());
        };
        self.primary = if self.primary.as_ref() == Some(&d) {
            None
        } else {
            Some(d)
        };
        self.save_config()
    }

    /// Stop managing a source folder. Its files are left as they are.
    pub fn remove_source(&mut self, idx: usize) -> Result<()> {
        if idx < self.sources.len() {
            let d = self.sources.remove(idx);
            if self.primary.as_ref() == Some(&d) {
                self.primary = None;
            }
            self.save_config()?;
        }
        Ok(())
    }

    /// Hashes of each source's contents (None = missing or empty).
    fn source_hashes(&self) -> Vec<Option<String>> {
        self.sources
            .iter()
            .map(|d| match hash_dir(d) {
                Ok((h, _, n)) if n > 0 => Some(h),
                _ => None,
            })
            .collect()
    }

    /// True when the sources don't all hold the same save.
    pub fn sources_differ(&self) -> bool {
        let h = self.source_hashes();
        self.sources.len() > 1 && h.iter().any(|x| x != &h[0])
    }

    /// Mirror the freshest source into all the others. A source holding progress
    /// that isn't in the library yet is backed up to an automatic slot first.
    /// Returns how many sources were updated.
    pub fn sync_sources(&self) -> Result<usize> {
        if self.sources.len() < 2 {
            return Ok(0);
        }
        let src = self.live()?.to_path_buf();
        let Ok((src_hash, _, n)) = hash_dir(&src) else {
            return Ok(0);
        };
        if n == 0 {
            return Ok(0);
        }
        let mut known: Vec<String> = self.list().into_iter().map(|s| s.meta.hash).collect();
        let mut updated = 0;
        for dir in &self.sources {
            if *dir == src {
                continue;
            }
            let (h, _, n) = hash_dir(dir).unwrap_or_default();
            if n > 0 && h == src_hash {
                continue;
            }
            if n > 0 && !known.contains(&h) {
                let label = dir
                    .file_name()
                    .map(|f| f.to_string_lossy().to_string())
                    .unwrap_or_else(|| dir.display().to_string());
                let name = format!(
                    "Auto backup {} ({label})",
                    chrono::Local::now().format("%Y-%m-%d %H:%M:%S")
                );
                self.write_slot(dir, &unique_id(self, &slug(&name)), &name, None)?;
                known.push(h);
            }
            clear_dir(dir).map_err(e("clearing source"))?;
            copy_dir(&src, dir).map_err(e("syncing source"))?;
            updated += 1;
        }
        Ok(updated)
    }

    fn slots_dir(&self) -> PathBuf {
        self.root.join("slots")
    }
    fn slot_dir(&self, id: &str) -> PathBuf {
        self.slots_dir().join(id)
    }
    fn state_path(&self) -> PathBuf {
        self.root.join("state.json")
    }

    fn state(&self) -> State {
        fs::read_to_string(self.state_path())
            .ok()
            .and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or_default()
    }
    fn set_active(&self, id: Option<String>) -> Result<()> {
        let s = serde_json::to_string_pretty(&State { active: id }).unwrap();
        fs::write(self.state_path(), s).map_err(e("writing state"))
    }

    pub fn active(&self) -> Option<String> {
        self.state()
            .active
            .filter(|id| self.slot_dir(id).join("meta.json").exists())
    }

    pub fn list(&self) -> Vec<Slot> {
        let mut out = vec![];
        if let Ok(rd) = fs::read_dir(self.slots_dir()) {
            for ent in rd.flatten() {
                let id = ent.file_name().to_string_lossy().to_string();
                if let Some(meta) = self.read_meta(&id) {
                    out.push(Slot { id, meta });
                }
            }
        }
        out.sort_by_key(|s| std::cmp::Reverse(s.meta.updated));
        out
    }

    fn read_meta(&self, id: &str) -> Option<SlotMeta> {
        let s = fs::read_to_string(self.slot_dir(id).join("meta.json")).ok()?;
        serde_json::from_str(&s).ok()
    }

    /// Hash of the live save (None if the folder is missing or empty).
    pub fn live_hash(&self) -> Result<Option<String>> {
        let live = self.live()?;
        if !live.is_dir() {
            return Ok(None);
        }
        let (h, _, n) = hash_dir(live).map_err(e("hashing live save"))?;
        Ok(if n == 0 { None } else { Some(h) })
    }

    /// Runs on launch: if the live save drifted from the tracked slot, update the slot.
    pub fn sync_on_launch(&self) -> Result<SyncOutcome> {
        if self.sources.is_empty() {
            return Ok(SyncOutcome::NoSource);
        }
        let Some(live) = self.live_hash()? else {
            return Ok(SyncOutcome::LiveMissing);
        };
        let slots = self.list();
        let active = match self.active() {
            Some(a) => a,
            None => {
                // Adopt a slot whose contents match the live save exactly.
                return Ok(match slots.iter().find(|s| s.meta.hash == live) {
                    Some(s) => {
                        self.set_active(Some(s.id.clone()))?;
                        SyncOutcome::InSync(s.meta.name.clone())
                    }
                    None => SyncOutcome::Untracked,
                });
            }
        };
        let slot = slots
            .iter()
            .find(|s| s.id == active)
            .ok_or("active slot vanished")?;
        if slot.meta.hash == live {
            Ok(SyncOutcome::InSync(slot.meta.name.clone()))
        } else {
            self.write_slot(
                self.live()?,
                &active,
                &slot.meta.name,
                Some(slot.meta.created),
            )?;
            Ok(SyncOutcome::Synced(slot.meta.name.clone()))
        }
    }

    /// Copies a save folder into a slot directory and writes its metadata.
    fn write_slot(&self, src: &Path, id: &str, name: &str, created: Option<i64>) -> Result<()> {
        let dir = self.slot_dir(id);
        fs::create_dir_all(&dir).map_err(e("creating slot"))?;
        let tmp = dir.join("data.new");
        let data = dir.join("data");
        let _ = fs::remove_dir_all(&tmp);
        copy_dir(src, &tmp).map_err(e("copying save"))?;
        let (hash, size, files) = hash_dir(&tmp).map_err(e("hashing copy"))?;
        let _ = fs::remove_dir_all(&data);
        fs::rename(&tmp, &data).map_err(e("finalising slot"))?;
        let t = now();
        let meta = SlotMeta {
            name: name.into(),
            created: created.unwrap_or(t),
            updated: t,
            hash,
            size,
            files,
        };
        fs::write(
            dir.join("meta.json"),
            serde_json::to_string_pretty(&meta).unwrap(),
        )
        .map_err(e("writing slot metadata"))
    }

    /// Validate a new slot name and return its unique id.
    fn claim_id(&self, name: &str) -> Result<String> {
        if name.trim().is_empty() {
            return Err("Please enter a name".into());
        }
        let id = slug(name);
        if id.is_empty() {
            return Err("That name has no usable characters".into());
        }
        if self.slot_dir(&id).exists() {
            return Err(format!("A save named \"{}\" already exists", name.trim()));
        }
        Ok(id)
    }

    /// Export the current live save under a new name; it becomes the tracked slot.
    pub fn export(&self, name: &str) -> Result<()> {
        let id = self.claim_id(name)?;
        if self.live_hash()?.is_none() {
            return Err("No save found to export".into());
        }
        self.write_slot(self.live()?, &id, name.trim(), None)?;
        self.set_active(Some(id))
    }

    /// Start a fresh game: current progress is kept, the live folder is emptied
    /// and a new blank slot becomes the tracked one.
    pub fn new_blank(&self, name: &str) -> Result<()> {
        let id = self.claim_id(name)?;
        self.flush_current()?;
        for dir in &self.sources {
            clear_dir(dir).map_err(e("clearing live save"))?;
        }
        self.write_slot(self.live()?, &id, name.trim(), None)?;
        self.set_active(Some(id))
    }

    /// Copy an existing slot under a new name. Doesn't touch the live save.
    pub fn duplicate(&self, src: &str, name: &str) -> Result<()> {
        let id = self.claim_id(name)?;
        let mut meta = self.read_meta(src).ok_or("Slot not found")?;
        let dir = self.slot_dir(&id);
        fs::create_dir_all(&dir).map_err(e("creating slot"))?;
        copy_dir(&self.slot_dir(src).join("data"), &dir.join("data")).map_err(e("copying slot"))?;
        let t = now();
        meta.name = name.trim().into();
        meta.created = t;
        meta.updated = t;
        fs::write(
            dir.join("meta.json"),
            serde_json::to_string_pretty(&meta).unwrap(),
        )
        .map_err(e("writing slot metadata"))
    }

    /// Make sure the live save's progress is stored in the library before it is replaced.
    fn flush_current(&self) -> Result<()> {
        self.sync_sources()?;
        if let Some(live) = self.live_hash()? {
            let slots = self.list();
            match self.active() {
                Some(a) if slots.iter().any(|s| s.id == a) => {
                    let s = slots.iter().find(|s| s.id == a).unwrap();
                    if s.meta.hash != live {
                        self.write_slot(self.live()?, &a, &s.meta.name, Some(s.meta.created))?;
                    }
                }
                _ if slots.iter().any(|s| s.meta.hash == live) => {}
                _ => {
                    let name = format!(
                        "Auto backup {}",
                        chrono::Local::now().format("%Y-%m-%d %H:%M")
                    );
                    self.write_slot(self.live()?, &slug(&name), &name, None)?;
                }
            }
        }
        Ok(())
    }

    /// Load a slot into the live folder. Unsaved progress is never discarded:
    /// it is flushed to the tracked slot, or to an automatic backup slot.
    pub fn load(&self, id: &str) -> Result<()> {
        if self.read_meta(id).is_none() {
            return Err("Slot not found".into());
        }
        let data = self.slot_dir(id).join("data");
        if !data.is_dir() {
            return Err("Slot data is missing".into());
        }
        self.flush_current()?;
        if self.sources.is_empty() {
            return Err("Choose your save folder first".into());
        }
        for dir in &self.sources {
            clear_dir(dir).map_err(e("clearing live save"))?;
            copy_dir(&data, dir).map_err(e("restoring save"))?;
        }
        self.set_active(Some(id.into()))
    }

    /// Rename a slot. Only the display name changes; the slot's id/folder stays put.
    pub fn rename(&self, id: &str, name: &str) -> Result<()> {
        let name = name.trim();
        if name.is_empty() {
            return Err("Please enter a name".into());
        }
        if slug(name).is_empty() {
            return Err("That name has no usable characters".into());
        }
        let mut meta = self.read_meta(id).ok_or("Slot not found")?;
        let taken = self
            .list()
            .iter()
            .any(|s| s.id != id && s.meta.name.to_lowercase() == name.to_lowercase());
        if taken || (slug(name) != id && self.slot_dir(&slug(name)).exists()) {
            return Err(format!("A save named \"{name}\" already exists"));
        }
        meta.name = name.into();
        fs::write(
            self.slot_dir(id).join("meta.json"),
            serde_json::to_string_pretty(&meta).unwrap(),
        )
        .map_err(e("writing slot metadata"))
    }

    pub fn delete(&self, id: &str) -> Result<()> {
        fs::remove_dir_all(self.slot_dir(id)).map_err(e("deleting slot"))?;
        if self.state().active.as_deref() == Some(id) {
            self.set_active(None)?;
        }
        Ok(())
    }
}

fn slug(name: &str) -> String {
    let s: String = name
        .trim()
        .chars()
        .map(|c| {
            if c.is_alphanumeric() || c == ' ' || c == '-' || c == '_' {
                c
            } else {
                '_'
            }
        })
        .collect();
    s.trim().trim_matches('.').to_lowercase()
}

fn unique_id(store: &Store, base: &str) -> String {
    let mut id = base.to_string();
    let mut n = 2;
    while store.slot_dir(&id).exists() {
        id = format!("{base}-{n}");
        n += 1;
    }
    id
}

/// Newest modification time of any file under `dir` (None if empty/unreadable).
fn latest_mtime(dir: &Path) -> Option<std::time::SystemTime> {
    let mut files = vec![];
    walk(dir, &mut files).ok()?;
    files
        .iter()
        .filter_map(|p| fs::metadata(p).ok()?.modified().ok())
        .max()
}

fn walk(dir: &Path, out: &mut Vec<PathBuf>) -> io::Result<()> {
    for ent in fs::read_dir(dir)? {
        let p = ent?.path();
        if p.is_dir() {
            walk(&p, out)?;
        } else {
            out.push(p);
        }
    }
    Ok(())
}

/// Deterministic content hash of a directory tree (paths + bytes).
pub fn hash_dir(dir: &Path) -> io::Result<(String, u64, usize)> {
    let mut files = vec![];
    walk(dir, &mut files)?;
    let mut rel: Vec<(String, PathBuf)> = files
        .into_iter()
        .map(|p| {
            (
                p.strip_prefix(dir)
                    .unwrap()
                    .to_string_lossy()
                    .replace('\\', "/"),
                p,
            )
        })
        .collect();
    rel.sort();
    let mut h = blake3::Hasher::new();
    let mut total = 0u64;
    for (r, p) in &rel {
        h.update(&(r.len() as u64).to_le_bytes());
        h.update(r.as_bytes());
        let data = fs::read(p)?;
        total += data.len() as u64;
        h.update(&(data.len() as u64).to_le_bytes());
        h.update(&data);
    }
    Ok((h.finalize().to_hex().to_string(), total, rel.len()))
}

fn copy_dir(src: &Path, dst: &Path) -> io::Result<()> {
    fs::create_dir_all(dst)?;
    for ent in fs::read_dir(src)? {
        let ent = ent?;
        let to = dst.join(ent.file_name());
        if ent.path().is_dir() {
            copy_dir(&ent.path(), &to)?;
        } else {
            fs::copy(ent.path(), to)?;
        }
    }
    Ok(())
}

fn clear_dir(dir: &Path) -> io::Result<()> {
    if !dir.exists() {
        return fs::create_dir_all(dir);
    }
    for ent in fs::read_dir(dir)? {
        let p = ent?.path();
        if p.is_dir() {
            fs::remove_dir_all(p)?;
        } else {
            fs::remove_file(p)?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmp(tag: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("gsm-{tag}-{}-{}", std::process::id(), now()));
        let _ = fs::remove_dir_all(&d);
        fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn export_sync_and_switch() {
        let base = tmp("t");
        let live = base.join("live");
        let store = Store {
            sources: vec![live.clone()],
            primary: None,
            root: base.join("lib"),
        };
        fs::create_dir_all(store.root.join("slots")).unwrap();
        fs::create_dir_all(live.join("sub")).unwrap();
        fs::write(live.join("sub/a"), b"coop").unwrap();

        store.export("Coop").unwrap();
        assert!(store.export("coop").is_err());
        assert!(matches!(
            store.sync_on_launch().unwrap(),
            SyncOutcome::InSync(_)
        ));

        // Progress made while the app was closed gets synced to the slot.
        fs::write(live.join("sub/a"), b"coop2").unwrap();
        assert!(matches!(
            store.sync_on_launch().unwrap(),
            SyncOutcome::Synced(_)
        ));

        // Export a personal save, then switch back to coop.
        store
            .load(&store.list().iter().find(|s| s.id == "coop").unwrap().id)
            .unwrap();
        fs::write(live.join("sub/a"), b"solo").unwrap();
        store.export("Solo").unwrap();
        store.load("coop").unwrap();
        assert_eq!(fs::read(live.join("sub/a")).unwrap(), b"coop2");
        store.load("solo").unwrap();
        assert_eq!(fs::read(live.join("sub/a")).unwrap(), b"solo");

        // Duplicate leaves the live save alone.
        store.duplicate("solo", "Solo copy").unwrap();
        assert!(store.duplicate("solo", "solo copy").is_err());
        assert_eq!(store.list().len(), 3);
        assert_eq!(fs::read(live.join("sub/a")).unwrap(), b"solo");
        store.load("solo copy").unwrap();
        assert_eq!(fs::read(live.join("sub/a")).unwrap(), b"solo");

        // New blank save: empty live folder, previous progress preserved.
        fs::write(live.join("sub/a"), b"solo-progress").unwrap();
        store.new_blank("Fresh").unwrap();
        assert!(store.live_hash().unwrap().is_none());
        assert_eq!(store.active().as_deref(), Some("fresh"));
        store.load("solo copy").unwrap();
        assert_eq!(fs::read(live.join("sub/a")).unwrap(), b"solo-progress");
        let _ = fs::remove_dir_all(base);
    }

    #[test]
    fn multiple_sources_sync() {
        let base = tmp("multi");
        let (a, b, c) = (base.join("a"), base.join("b"), base.join("c"));
        for d in [&a, &b, &c] {
            fs::create_dir_all(d).unwrap();
        }
        let mut store = Store {
            sources: vec![a.clone(), b.clone(), c.clone()],
            primary: None,
            root: base.join("lib"),
        };
        fs::create_dir_all(store.root.join("slots")).unwrap();

        // Only one launcher has a save: it is mirrored to the others.
        fs::write(a.join("s.sav"), b"v1").unwrap();
        assert!(store.sources_differ());
        assert_eq!(store.sync_sources().unwrap(), 2);
        assert!(!store.sources_differ());
        assert_eq!(fs::read(c.join("s.sav")).unwrap(), b"v1");
        assert_eq!(store.sync_sources().unwrap(), 0);

        // Progress in b (newer) wins; a's unsaved state is backed up first.
        std::thread::sleep(std::time::Duration::from_millis(50));
        fs::write(b.join("s.sav"), b"v2").unwrap();
        fs::write(a.join("extra.sav"), b"only-a").unwrap();
        std::thread::sleep(std::time::Duration::from_millis(50));
        fs::write(b.join("s.sav"), b"v3").unwrap();
        assert_eq!(store.sync_sources().unwrap(), 2);
        assert_eq!(fs::read(a.join("s.sav")).unwrap(), b"v3");
        assert!(!a.join("extra.sav").exists());
        assert!(
            store
                .list()
                .iter()
                .any(|s| s.meta.name.starts_with("Auto backup"))
        );

        // A starred source wins even when another one is newer.
        std::thread::sleep(std::time::Duration::from_millis(50));
        fs::write(b.join("s.sav"), b"newer-b").unwrap();
        store.primary = Some(a.clone());
        assert_eq!(store.sync_sources().unwrap(), 1);
        assert_eq!(fs::read(b.join("s.sav")).unwrap(), b"v3");
        store.primary = None;

        // Export/swap/new write to every source.
        store.export("One").unwrap();
        fs::write(a.join("s.sav"), b"other").unwrap();
        store.export("Two").unwrap();
        store.load("one").unwrap();
        for d in [&a, &b, &c] {
            assert_eq!(fs::read(d.join("s.sav")).unwrap(), b"v3");
        }
        store.new_blank("Fresh").unwrap();
        assert!(store.live_hash().unwrap().is_none());
        assert!(!store.sources_differ());
        let _ = fs::remove_dir_all(base);
    }
}
