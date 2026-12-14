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

#[derive(Serialize, Deserialize)]
struct Config {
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
    pub live_dir: Option<PathBuf>,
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
        let live_dir = fs::read_to_string(&cfg_path)
            .ok()
            .and_then(|s| serde_json::from_str::<Config>(&s).ok())
            .and_then(|c| c.live_dir);
        Ok(Self { live_dir, root })
    }

    fn live(&self) -> Result<&Path> {
        self.live_dir
            .as_deref()
            .ok_or_else(|| "Choose your save folder first".to_string())
    }

    /// Set the save source folder. Slots stay, but nothing is tracked until the next export/load.
    pub fn set_live_dir(&mut self, dir: PathBuf) -> Result<()> {
        if !dir.is_dir() {
            return Err("That folder doesn't exist".into());
        }
        let cfg = serde_json::to_string_pretty(&Config {
            live_dir: Some(dir.clone()),
        })
        .unwrap();
        fs::write(self.root.join("config.json"), cfg).map_err(e("saving settings"))?;
        self.live_dir = Some(dir);
        self.set_active(None)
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
        if self.live_dir.is_none() {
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
            self.write_slot(&active, &slot.meta.name, Some(slot.meta.created))?;
            Ok(SyncOutcome::Synced(slot.meta.name.clone()))
        }
    }

    /// Copies the live save into a slot directory and writes its metadata.
    fn write_slot(&self, id: &str, name: &str, created: Option<i64>) -> Result<()> {
        let dir = self.slot_dir(id);
        fs::create_dir_all(&dir).map_err(e("creating slot"))?;
        let tmp = dir.join("data.new");
        let data = dir.join("data");
        let _ = fs::remove_dir_all(&tmp);
        copy_dir(self.live()?, &tmp).map_err(e("copying save"))?;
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
        self.write_slot(&id, name.trim(), None)?;
        self.set_active(Some(id))
    }

    /// Start a fresh game: current progress is kept, the live folder is emptied
    /// and a new blank slot becomes the tracked one.
    pub fn new_blank(&self, name: &str) -> Result<()> {
        let id = self.claim_id(name)?;
        self.flush_current()?;
        clear_dir(self.live()?).map_err(e("clearing live save"))?;
        self.write_slot(&id, name.trim(), None)?;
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
        if let Some(live) = self.live_hash()? {
            let slots = self.list();
            match self.active() {
                Some(a) if slots.iter().any(|s| s.id == a) => {
                    let s = slots.iter().find(|s| s.id == a).unwrap();
                    if s.meta.hash != live {
                        self.write_slot(&a, &s.meta.name, Some(s.meta.created))?;
                    }
                }
                _ if slots.iter().any(|s| s.meta.hash == live) => {}
                _ => {
                    let name = format!(
                        "Auto backup {}",
                        chrono::Local::now().format("%Y-%m-%d %H:%M")
                    );
                    self.write_slot(&slug(&name), &name, None)?;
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
        let live_dir = self.live()?;
        clear_dir(live_dir).map_err(e("clearing live save"))?;
        copy_dir(&data, live_dir).map_err(e("restoring save"))?;
        self.set_active(Some(id.into()))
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
            live_dir: Some(live.clone()),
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
}
