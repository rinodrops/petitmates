use super::feed::{CURRENT, ORIGIN, Release};
use velopack::{UpdateInfo, UpdateManager, VelopackAsset, sources::HttpSource};
use windows_sys::Win32::UI::WindowsAndMessaging::*;

pub(super) type Ready = (UpdateManager, UpdateInfo);
pub(super) fn prepare(r: Release) -> Result<Ready, String> {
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
    Ok((manager, info))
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
