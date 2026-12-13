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
    let mut body = detail.to_string();
    if ask {
        body.push_str(if ja {
            "\n\nダウンロードして再起動しますか？"
        } else {
            "\n\nDownload and restart now?"
        });
    }
    let flags = if ask { MB_YESNO | MB_DEFBUTTON2 } else { MB_OK };
    unsafe {
        MessageBoxW(
            std::ptr::null_mut(),
            wide(&body).as_ptr(),
            wide(title).as_ptr(),
            flags | MB_SETFOREGROUND,
        ) == IDYES
    }
}
