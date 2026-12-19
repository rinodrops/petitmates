use super::feed::{CURRENT, ORIGIN, Release};
use std::{fs::OpenOptions, io, os::windows::fs::OpenOptionsExt, path::Path};
use velopack::{UpdateInfo, UpdateManager, VelopackAsset, sources::HttpSource};
use windows_sys::Win32::Storage::FileSystem::FILE_FLAG_DELETE_ON_CLOSE;
use windows_sys::Win32::UI::WindowsAndMessaging::*;

pub(super) type Ready = (UpdateManager, UpdateInfo);
pub(super) enum Preparation {
    ReadOnly,
    Downloaded(Ready),
}

// Velopack can cache a download in LocalAppData even if it cannot replace this copy.
fn probe_folder(dir: &Path) -> io::Result<()> {
    let probe = dir.join(format!(".pm-update-{}", uuid::Uuid::new_v4()));
    OpenOptions::new()
        .write(true)
        .create_new(true)
        .custom_flags(FILE_FLAG_DELETE_ON_CLOSE)
        .open(probe)?;
    Ok(())
}

fn check_folders(current: &Path) -> io::Result<()> {
    let root = current
        .parent()
        .ok_or_else(|| io::Error::other("missing install root"))?;
    if !root.join(".portable").is_file() || current.file_name() != Some("current".as_ref()) {
        return Err(io::Error::other("unexpected portable layout"));
    }
    probe_folder(root)?;
    probe_folder(current)?;
    let packages = root.join("packages");
    if packages.try_exists()? {
        probe_folder(&packages)?;
    }
    Ok(())
}

pub(super) fn writable() -> Result<bool, String> {
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    match check_folders(exe.parent().ok_or("missing executable folder")?) {
        Ok(()) => Ok(true),
        Err(e)
            if matches!(
                e.kind(),
                io::ErrorKind::PermissionDenied | io::ErrorKind::ReadOnlyFilesystem
            ) =>
        {
            Ok(false)
        }
        Err(e) => Err(e.to_string()),
    }
}

pub(super) fn prepare(r: Release) -> Result<Preparation, String> {
    if !writable()? {
        return Ok(Preparation::ReadOnly);
    }
    let source = HttpSource::new(format!("{ORIGIN}/download/v{}/", r.version));
    let manager = UpdateManager::new(source, None, None).map_err(|e| e.to_string())?;
    if manager.get_app_id() != "PetitMates"
        || !manager.get_is_portable()
        || manager.get_current_version_as_string() != CURRENT
    {
        return Err("unexpected portable installation".into());
    }
    let info = UpdateInfo {
        TargetFullRelease: VelopackAsset {
            PackageId: "PetitMates".into(),
            Version: r.version,
            Type: "Full".into(),
            FileName: r.file,
            SHA256: r.sha256,
            Size: r.size,
            SHA1: String::new(),
            NotesMarkdown: r.notes,
            NotesHtml: String::new(),
        },
        BaseRelease: None,
        DeltasToTarget: vec![],
        IsDowngrade: false,
    };
    manager
        .download_updates(&info, None)
        .map_err(|e| e.to_string())?;
    Ok(Preparation::Downloaded((manager, info)))
}
pub(super) fn install((manager, info): Ready) -> Result<(), String> {
    manager
        .apply_updates_and_restart(info)
        .map_err(|e| e.to_string())
}

pub(super) fn dialog(title: &str, detail: &str, ask: bool, ja: bool) -> bool {
    let wide = |s: &str| s.encode_utf16().chain([0]).collect::<Vec<_>>();
    use windows_sys::Win32::UI::Controls::*;
    let heading = wide(title);
    let content = wide(detail);
    if !ask {
        unsafe {
            MessageBoxW(
                std::ptr::null_mut(),
                content.as_ptr(),
                heading.as_ptr(),
                MB_OK | MB_SETFOREGROUND,
            );
        }
        return false;
    }
    let later = wide(if ja { "あとで" } else { "Later" });
    let accept = wide(if ja {
        "ダウンロードして再起動"
    } else {
        "Download and Restart"
    });
    let buttons = [
        TASKDIALOG_BUTTON {
            nButtonID: 101,
            pszButtonText: later.as_ptr(),
        },
        TASKDIALOG_BUTTON {
            nButtonID: 102,
            pszButtonText: accept.as_ptr(),
        },
    ];
    let mut choice = 0;
    // All UTF-16 buffers live through the synchronous call. Escape always defers.
    unsafe {
        let config = TASKDIALOGCONFIG {
            cbSize: std::mem::size_of::<TASKDIALOGCONFIG>() as u32,
            dwFlags: TDF_ALLOW_DIALOG_CANCELLATION,
            pszWindowTitle: heading.as_ptr(),
            pszMainInstruction: heading.as_ptr(),
            pszContent: content.as_ptr(),
            cButtons: buttons.len() as u32,
            pButtons: buttons.as_ptr(),
            nDefaultButton: 101,
            ..std::mem::zeroed()
        };
        TaskDialogIndirect(
            &config,
            &mut choice,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
        ) == 0
            && choice == 102
    }
}

#[test]
fn portable_write_check_never_creates_packages_or_leaves_probes() {
    use std::fs;
    let root = std::env::temp_dir().join(uuid::Uuid::new_v4().to_string());
    let current = root.join("current");
    fs::create_dir_all(&current).unwrap();
    assert!(check_folders(&current).is_err());
    fs::write(root.join(".portable"), b"").unwrap();
    check_folders(&current).unwrap();
    assert_eq!(fs::read_dir(&root).unwrap().count(), 2);
    assert_eq!(fs::read_dir(&current).unwrap().count(), 0);
    let packages = root.join("packages");
    fs::create_dir(&packages).unwrap();
    check_folders(&current).unwrap();
    assert_eq!(fs::read_dir(&packages).unwrap().count(), 0);
    fs::remove_dir_all(root).unwrap();
}
