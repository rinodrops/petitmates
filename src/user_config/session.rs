//! Each helper owns one pipe pair. The editor never receives a write path
//! via IPC and the engine never trusts a path supplied by a request.
use super::{live, show_settings_error};
use crate::settings_channel::{self as wire, Request, Response};
use std::{
    io::{self, BufRead, BufReader, Write},
    path::Path,
    process::{Command, Stdio},
    sync::atomic::{AtomicU32, Ordering},
};

static PID: AtomicU32 = AtomicU32::new(0);
pub(super) fn active() -> bool {
    PID.load(Ordering::Acquire) != 0
}

#[cfg(target_os = "macos")]
fn focus(pid: u32) {
    use objc2_app_kit::{NSApplicationActivationOptions, NSRunningApplication};
    if let Some(app) = NSRunningApplication::runningApplicationWithProcessIdentifier(pid as i32) {
        app.activateWithOptions(NSApplicationActivationOptions::ActivateAllWindows);
    }
}

#[cfg(windows)]
fn focus(pid: u32) {
    use windows_sys::Win32::{Foundation::HWND, UI::WindowsAndMessaging::*};
    unsafe extern "system" fn find(hwnd: HWND, target: isize) -> i32 {
        unsafe {
            let mut pid = 0;
            GetWindowThreadProcessId(hwnd, &mut pid);
            if pid != target as u32 || IsWindowVisible(hwnd) == 0 {
                return 1;
            }
            if IsIconic(hwnd) != 0 {
                ShowWindow(hwnd, SW_RESTORE);
            }
            SetForegroundWindow(hwnd);
            0
        }
    }
    unsafe {
        EnumWindows(Some(find), pid as isize);
    }
}

pub(super) fn open(settings: &Path, path: &Path, host_dir: Option<&Path>) {
    let pid = PID.load(Ordering::Acquire);
    if pid != 0 {
        focus(pid);
        return;
    }
    let session = uuid::Uuid::new_v4().to_string();
    let mut launch = Command::new(settings);
    launch
        .arg(path)
        .env(wire::SESSION, &session)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped());
    if let Some(dir) = host_dir {
        launch.arg("--host-dir").arg(dir);
    }
    let Ok(mut child) = launch.spawn() else {
        show_settings_error(
            "Settings",
            "Cannot open Settings. Reinstall Petit Mates.\n設定を開けません。Petit Matesを再インストールしてください。",
        );
        return;
    };
    PID.store(child.id(), Ordering::Release);
    let path = path.to_owned();
    std::thread::spawn(move || {
        let input = BufReader::new(child.stdout.take().unwrap());
        let output = child.stdin.take().unwrap();
        let _ = serve(input, output, &session, |base, draft| {
            live::save(&path, base, draft)
        });
        let status = child.wait();
        PID.store(0, Ordering::Release);
        if !status.is_ok_and(|s| s.success()) {
            show_settings_error(
                "Settings",
                "Settings closed unexpectedly. Check user.toml and reopen Settings.\n設定が終了しました。user.tomlを確認して設定を開き直してください。",
            );
        }
    });
}

fn serve(
    mut input: impl BufRead,
    mut output: impl Write,
    session: &str,
    mut save: impl FnMut(&str, &str) -> Result<(String, bool), live::Error>,
) -> io::Result<()> {
    let mut last: Option<Response> = None;
    while !input.fill_buf()?.is_empty() {
        let request: Request = wire::read(&mut input)?;
        if request.session != session {
            return Err(io::ErrorKind::InvalidData.into());
        }
        if let Some(reply) = &last
            && request.id == reply.id
        {
            wire::send(&mut output, reply)?;
            continue;
        }
        if request.id != last.as_ref().map_or(1, |r| r.id + 1) {
            return Err(io::ErrorKind::InvalidData.into());
        }
        let saved = save(&request.base, &request.draft);
        let pending = matches!(saved, Ok((_, true)));
        let result = saved.map(|(document,_)| document).map_err(|e| match e {
            live::Error::Invalid=>"Check the settings and user.toml for invalid values.\n設定とuser.tomlに無効な値がないか確認してください。",
            live::Error::Conflict=>"The same setting changed elsewhere. Reopen Settings to review it.\n同じ項目が別の場所で変更されました。設定を開き直して確認してください。",
            live::Error::Read=>"Cannot read user.toml. Check access and try again.\nuser.tomlを読み込めません。アクセス権を確認して再試行してください。",
            live::Error::Write=>"Cannot save user.toml. Check file access or recent changes and try again.\nuser.tomlを保存できません。書き込み権限やほかの変更を確認し、再試行してください。",
        }.to_owned());
        let reply = Response {
            session: session.into(),
            id: request.id,
            pending,
            result,
        };
        wire::send(&mut output, &reply)?;
        last = Some(reply);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    fn request(session: &str, id: u64) -> Vec<u8> {
        let mut data = Vec::new();
        wire::send(
            &mut data,
            &Request {
                session: session.into(),
                id,
                base: String::new(),
                draft: "[speech]\nenabled=false\n".into(),
            },
        )
        .unwrap();
        data
    }

    #[test]
    fn replay_returns_the_saved_document_without_applying_twice() {
        let input = [request("A", 1), request("A", 1), request("A", 2)].concat();
        let mut out = Vec::new();
        let mut calls = 0;
        serve(&input[..], &mut out, "A", |_, draft| {
            calls += 1;
            if calls == 1 {
                Ok((draft.into(), true))
            } else {
                Err(live::Error::Write)
            }
        })
        .unwrap();
        assert_eq!(calls, 2);
        let mut input = &out[..];
        for id in [1, 1, 2] {
            let r: Response = wire::read(&mut input).unwrap();
            assert_eq!(r.id, id);
            assert_eq!(r.result.is_ok(), id == 1);
            assert_eq!(r.pending, id == 1);
        }
    }

    #[test]
    fn wrong_session_sequence_or_truncation_cannot_write() {
        for data in [request("B", 1), request("A", 2), b"{".to_vec()] {
            assert!(serve(&data[..], io::sink(), "A", |_, _| panic!("Unexpected save")).is_err());
        }
        serve(&[][..], io::sink(), "A", |_, _| {
            panic!("Closed without edits")
        })
        .unwrap();
    }
}
