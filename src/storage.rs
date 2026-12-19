//! Stage complete files beside their destination before making them visible.
use std::{
    fs,
    io::{self, Write},
    path::Path,
};
use uuid::Uuid;

fn staged(
    path: &Path,
    bytes: &[u8],
    commit: impl FnOnce(&Path) -> io::Result<()>,
) -> io::Result<()> {
    let tmp = path.with_file_name(format!(".{}.tmp", Uuid::new_v4()));
    let mut options = fs::OpenOptions::new();
    options.create_new(true).write(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    let mut file = options.open(&tmp)?;
    let result = (|| {
        file.write_all(bytes)?;
        file.sync_all()?;
        drop(file);
        commit(&tmp)
    })();
    // A successful rename has already removed the temporary directory entry.
    let _ = fs::remove_file(tmp);
    result
}

pub(crate) fn atomic_write(path: &Path, bytes: &[u8]) -> io::Result<()> {
    staged(path, bytes, |tmp| fs::rename(tmp, path))
}

/// Publish without replacing a concurrent writer's file.
pub(crate) fn create(path: &Path, bytes: &[u8]) -> io::Result<()> {
    staged(path, bytes, |tmp| fs::hard_link(tmp, path))
}

/// Check the original again after staging, so edits made during serialization survive.
pub(crate) fn replace(path: &Path, original: &[u8], bytes: &[u8]) -> io::Result<()> {
    staged(path, bytes, |tmp| {
        if fs::read(path)? != original {
            return Err(io::Error::other(format!(
                "File changed during save: {}",
                path.display()
            )));
        }
        fs::rename(tmp, path)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn failed_or_stale_commits_leave_no_temporary_files() {
        let root = std::env::temp_dir().join(Uuid::new_v4().to_string());
        fs::create_dir(&root).unwrap();
        let file = root.join("config");
        create(&file, b"first").unwrap();
        assert_eq!(
            create(&file, b"duplicate").unwrap_err().kind(),
            io::ErrorKind::AlreadyExists
        );
        assert!(replace(&file, b"stale", b"lost").is_err());
        assert_eq!(fs::read(&file).unwrap(), b"first");
        replace(&file, b"first", b"second").unwrap();
        assert_eq!(fs::read(&file).unwrap(), b"second");
        assert!(atomic_write(&root.join("config-dir"), b"data").is_ok());
        assert_eq!(fs::read_dir(&root).unwrap().count(), 2);
        fs::remove_dir_all(root).unwrap();
    }
}
