use super::{
    format::{History, MAX_FILE, Revision, VERSION, invalid},
    local::Change,
};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use std::{
    fs,
    io::{self, Read},
    path::{Path, PathBuf},
};
use uuid::Uuid;

pub(super) const MARKER: &str = "petit-mates-library.json";
#[derive(Serialize, Deserialize)]
pub(super) struct Marker {
    pub version: u16,
    pub id: Uuid,
}

// A selected root can be a user alias. Entries inside it must not redirect I/O.
pub(super) fn checked(root: &Path, relative: &Path) -> io::Result<PathBuf> {
    let mut path = root.to_path_buf();
    let mut parts = relative.components().peekable();
    while let Some(component) = parts.next() {
        let std::path::Component::Normal(name) = component else {
            return Err(invalid("Invalid library path"));
        };
        path.push(name);
        if let Some(meta) = metadata(&path)?
            && parts.peek().is_some()
            && !meta.is_dir()
        {
            return Err(invalid("Expected a library directory"));
        }
    }
    Ok(path)
}

fn metadata(path: &Path) -> io::Result<Option<fs::Metadata>> {
    let meta = match fs::symlink_metadata(path) {
        Ok(meta) => meta,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e),
    };
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        use windows_sys::Win32::Storage::FileSystem::FILE_ATTRIBUTE_REPARSE_POINT;
        if meta.is_dir() && meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
            return Err(invalid("Unexpected directory reparse point"));
        }
    }
    if meta.is_symlink() || !(meta.is_file() || meta.is_dir()) {
        return Err(invalid("Unexpected library entry"));
    }
    Ok(Some(meta))
}

pub(super) fn read<T: DeserializeOwned>(path: &Path, max: u64) -> io::Result<T> {
    metadata(path)?;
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
    crate::storage::atomic_write(path, &serde_json::to_vec(v)?)
}
// Publish a complete file without replacing an existing revision or racing another creator.
fn publish<T: Serialize>(dir: &Path, name: &str, value: &T) -> io::Result<()> {
    crate::storage::create(&dir.join(name), &serde_json::to_vec(value)?)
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
    let dir = checked(folder, Path::new("revisions"))?;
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
        let mut paths = std::collections::BTreeSet::new();
        for change in &self.changes {
            let target = &change.path;
            let layout = target.parent() == Some(Path::new("vivarium/cages"))
                && target
                    .file_stem()
                    .and_then(|s| s.to_str())
                    .and_then(|s| s.parse::<u64>().ok())
                    .is_some_and(|id| *target == super::cages::layout(id));
            let known = target == Path::new("user.toml")
                || target == Path::new("vivarium/cages/library.json")
                || target == Path::new("device-sync/connections.json")
                || *target == state_dir(self.library).join("state.json");
            if (!layout && (!known || change.after.is_none())) || !paths.insert(target) {
                return Err(invalid("Invalid journal destination"));
            }
            change.check(root)?;
        }
        for r in &self.revisions {
            r.validate(self.library)?;
        }
        let dir = checked(folder, Path::new("revisions"))?;
        fs::create_dir_all(&dir)?;
        for r in &self.revisions {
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
