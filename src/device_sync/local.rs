//! Stage local changes in memory so an import can be journaled and retried.
use super::format::{Records, invalid};
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeMap,
    fs, io,
    path::{Path, PathBuf},
};
use uuid::Uuid;

pub(super) type Bindings = BTreeMap<String, String>;

pub(super) fn bind(map: &mut Bindings, kind: &str, local: &str, preferred: Option<Uuid>) -> String {
    let prefix = format!("{kind}/");
    if let Some((id, _)) = map
        .iter()
        .find(|(id, v)| id.starts_with(&prefix) && v.as_str() == local)
    {
        return id.clone();
    }
    let id = format!("{prefix}{}", preferred.unwrap_or_else(Uuid::new_v4));
    map.insert(id.clone(), local.into());
    id
}

pub(super) fn order<T>(
    rows: &mut [T],
    keys: &[String],
    map: &Bindings,
    local: impl Fn(&T) -> String,
) {
    let positions: BTreeMap<&String, usize> = keys
        .iter()
        .enumerate()
        .filter_map(|(i, key)| Some((map.get(key)?, i)))
        .collect();
    rows.sort_by_key(|row| positions.get(&local(row)).copied().unwrap_or(usize::MAX));
}

#[derive(Default)]
pub(super) struct Files {
    original: BTreeMap<PathBuf, Option<String>>,
    pub writes: BTreeMap<PathBuf, Option<String>>,
}

fn read(root: &Path, path: &Path) -> io::Result<Option<String>> {
    match fs::read_to_string(super::exchange::checked(root, path)?) {
        Ok(value) => Ok(Some(value)),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e),
    }
}

impl Files {
    pub fn paths(&self) -> impl Iterator<Item = &PathBuf> {
        self.original.keys()
    }
    pub fn get(&mut self, root: &Path, path: &Path) -> io::Result<Option<String>> {
        if let Some(data) = self.writes.get(path) {
            return Ok(data.clone());
        }
        if !self.original.contains_key(path) {
            self.original.insert(path.into(), read(root, path)?);
        }
        Ok(self.original[path].clone())
    }

    pub fn required(&mut self, root: &Path, path: &Path) -> io::Result<String> {
        self.get(root, path)?
            .ok_or_else(|| invalid(format!("Missing local file: {}", path.display())))
    }

    pub fn set(&mut self, root: &Path, path: &Path, value: Option<String>) -> io::Result<()> {
        self.get(root, path)?;
        if self.original[path] == value {
            self.writes.remove(path);
        } else {
            self.writes.insert(path.into(), value);
        }
        Ok(())
    }

    pub fn changes(&self) -> Vec<Change> {
        self.writes
            .iter()
            .map(|(path, after)| Change {
                path: path.clone(),
                before: self.original[path].clone(),
                after: after.clone(),
            })
            .collect()
    }
}

#[derive(Serialize, Deserialize)]
pub(super) struct Change {
    pub path: PathBuf,
    pub before: Option<String>,
    pub after: Option<String>,
}

impl Change {
    pub fn check(&self, root: &Path) -> io::Result<bool> {
        let value = read(root, &self.path)?;
        if value == self.after {
            Ok(false)
        } else if value == self.before {
            Ok(true)
        } else {
            Err(invalid(format!(
                "Local file changed: {}",
                self.path.display()
            )))
        }
    }
    pub fn apply(&self, root: &Path) -> io::Result<()> {
        let _guard = (self.path == Path::new("user.toml"))
            .then(|| crate::user_config::WRITER.lock().unwrap());
        if !self.check(root)? {
            return Ok(());
        }
        let path = super::exchange::checked(root, &self.path)?;
        if let Some(data) = &self.after {
            fs::create_dir_all(path.parent().unwrap())?;
            match &self.before {
                Some(before) => crate::storage::replace(&path, before.as_bytes(), data.as_bytes()),
                None => crate::storage::create(&path, data.as_bytes()),
            }
        } else {
            fs::remove_file(path)
        }
    }
}

pub(super) struct Snapshot {
    pub records: Records,
    pub active: String,
}
