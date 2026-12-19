use super::feed::{ORIGIN, Release};
use objc2::{MainThreadOnly, msg_send, runtime::AnyClass};
use objc2_app_kit::NSAlert;
use objc2_foundation::{MainThreadMarker, NSBundle, NSString};
fn driver() -> Option<&'static AnyClass> {
    static CLASS: std::sync::OnceLock<Option<&'static AnyClass>> = std::sync::OnceLock::new();
    *CLASS.get_or_init(|| {
        let path = std::env::current_exe()
            .ok()?
            .parent()?
            .parent()?
            .join("PlugIns/Update.bundle");
        let bundle = NSBundle::bundleWithPath(&NSString::from_str(path.to_str()?))?;
        bundle.principalClass()
    })
}
pub(super) fn prepare(r: Release) -> Result<(), String> {
    let class = driver().ok_or("missing update driver")?;
    let url = NSString::from_str(&format!("{ORIGIN}/download/v{}/{}", r.version, r.file));
    let version = NSString::from_str(&r.version);
    let ok: bool = unsafe { msg_send![class, startVersion: &*version, url: &*url] };
    if ok {
        Ok(())
    } else {
        Err("Sparkle start failed".into())
    }
}
pub(super) fn ready() -> Result<bool, String> {
    let class = driver().ok_or("missing update driver")?;
    let status: isize = unsafe { msg_send![class, status] };
    match status {
        1 => Ok(true),
        0 => Ok(false),
        _ => Err("Sparkle transaction failed".into()),
    }
}
pub(super) fn install() {
    if let Some(class) = driver() {
        let _: () = unsafe { msg_send![class, install] };
    }
}
pub(super) fn dialog(title: &str, detail: &str, ask: bool, ja: bool) -> bool {
    let mt = MainThreadMarker::new().unwrap();
    {
        let alert = NSAlert::init(NSAlert::alloc(mt));
        alert.setMessageText(&NSString::from_str(title));
        alert.setInformativeText(&NSString::from_str(detail));
        if ask {
            alert.addButtonWithTitle(&NSString::from_str(if ja { "あとで" } else { "Later" }));
            alert.addButtonWithTitle(&NSString::from_str(if ja {
                "ダウンロードして再起動"
            } else {
                "Download and Restart"
            }));
        } else {
            alert.addButtonWithTitle(&NSString::from_str("OK"));
        }
        alert.runModal() == 1001
    }
}
