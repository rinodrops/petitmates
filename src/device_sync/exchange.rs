use super::{
    format::{History, MAX_FILE, Revision, VERSION, invalid},
    local::Change,
};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use std::{
    fs,
    io::{self, Read, Write},
    path::{Path, PathBuf},
};
use uuid::Uuid;

pub(super) const MARKER: &str = "petit-mates-library.json";
#[derive(Serialize, Deserialize)]
pub(super) struct Marker {
    pub version: u16,
    pub id: Uuid,
}

pub(super) fn read<T: DeserializeOwned>(path: &Path, max: u64) -> io::Result<T> {
    let f = fs::File::open(path)?;
    if !f.metadata()?.is_file() {
        return Err(invalid("Expected a regular file"));
    }
    let mut bytes = Vec::new();
    f.take(max + 1).read_to_end(&mut bytes)?;
    if bytes.len() as u64 > max {
        return Err(invalid("Sync file exceeds the size limit"));
    }
    Ok(serde_json::from_slice(&bytes)?)
}
pub(super) fn optional<T: DeserializeOwned>(path: &Path, max: u64) -> io::Result<Option<T>> {
    match read(path, max) {
        Ok(v) => Ok(Some(v)),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e),
    }
}
pub(super) fn save<T: Serialize>(path: &Path, v: &T) -> io::Result<()> {
    fs::create_dir_all(path.parent().unwrap())?;
    crate::user_config::atomic_write(path, &serde_json::to_vec(v)?)
}
// Publish a complete file without replacing an existing revision or racing another creator.
fn publish<T: Serialize>(dir: &Path, name: &str, value: &T) -> io::Result<()> {
    let temporary = dir.join(format!(".{}.tmp", Uuid::new_v4()));
    let mut f = fs::File::create_new(&temporary)?;
    let result = (|| {
        f.write_all(&serde_json::to_vec(value)?)?;
        f.sync_all()?;
        drop(f);
        fs::hard_link(&temporary, dir.join(name))
    })();
    let _ = fs::remove_file(temporary);
    result
}
pub(super) fn marker(folder: &Path) -> io::Result<Option<Uuid>> {
    if let Some(m) = optional::<Marker>(&folder.join(MARKER), 4096)? {
        if m.version != VERSION {
            return Err(invalid("Unsupported library version"));
        }
        Ok(Some(m.id))
    } else {
        for entry in fs::read_dir(folder)? {
            let name = entry?.file_name();
            if !matches!(
                name.to_str(),
                Some(".stfolder" | ".stignore" | ".DS_Store" | "desktop.ini")
            ) {
                return Err(invalid(
                    "Choose an empty dedicated folder or an existing library",
                ));
            }
        }
        Ok(None)
    }
}
pub(super) fn create(folder: &Path, id: Uuid) -> io::Result<()> {
    publish(
        folder,
        MARKER,
        &Marker {
            version: VERSION,
            id,
        },
    )
}
pub(super) fn history(folder: &Path, library: Uuid) -> io::Result<History> {
    let mut history = History::default();
    let dir = folder.join("revisions");
    if !dir.try_exists()? {
        return Ok(history);
    }
    let mut total = 0;
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        let path = entry.path();
        if path.extension().is_none_or(|e| e != "json") {
            continue;
        }
        if !entry.file_type()?.is_file() {
            return Err(invalid("Invalid revision file"));
        }
        if history.revisions.len() >= 65536 {
            return Err(invalid("Library revision limit reached"));
        }
        total += entry.metadata()?.len().min(MAX_FILE + 1);
        if total > 128 * 1024 * 1024 {
            return Err(invalid("Library exceeds the supported history size"));
        }
        let r: Revision = read(&path, MAX_FILE)?;
        r.validate(library)?;
        if path.file_stem().and_then(|s| s.to_str()) != Some(&r.id.to_string()) {
            return Err(invalid("Unexpected revision filename"));
        }
        history.revisions.insert(r.id, r);
    }
    Ok(history)
}

#[derive(Serialize, Deserialize)]
pub(super) struct Journal {
    pub library: Uuid,
    pub revisions: Vec<Revision>,
    pub changes: Vec<Change>,
    pub active: Option<u64>,
}
impl Journal {
    pub fn replay(&self, root: &Path, folder: &Path, path: &Path) -> io::Result<()> {
        if marker(folder)? != Some(self.library) {
            return Err(invalid(
                "Reconnect the original library to finish synchronizing",
            ));
        }
        for change in &self.changes {
            if change
                .path
                .components()
                .any(|c| !matches!(c, std::path::Component::Normal(_)))
            {
                return Err(invalid("Invalid journal path"));
            }
            change.check(root)?;
        }
        let dir = folder.join("revisions");
        fs::create_dir_all(&dir)?;
        for r in &self.revisions {
            r.validate(self.library)?;
            let name = format!("{}.json", r.id);
            match publish(&dir, &name, r) {
                Ok(()) => {}
                Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {
                    if read::<Revision>(&dir.join(name), MAX_FILE)? != *r {
                        return Err(invalid("Published revision differs from the journal"));
                    }
                }
                Err(e) => return Err(e),
            }
        }
        for c in &self.changes {
            c.apply(root)?
        }
        fs::remove_file(path)
    }
}
pub(super) fn state_dir(id: Uuid) -> PathBuf {
    PathBuf::from("device-sync").join(id.to_string())
}
