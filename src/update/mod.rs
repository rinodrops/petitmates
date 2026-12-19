//! Desktop update policy. The UI thread owns transitions, workers own network I/O.
mod feed;
#[cfg(windows)]
mod windows;
#[cfg(windows)]
use windows as platform;
#[cfg(target_os = "macos")]
mod mac;
#[cfg(target_os = "macos")]
use mac as platform;

use feed::{CURRENT, Release};
use serde::{Deserialize, Serialize};
use std::{
    cell::RefCell,
    sync::mpsc::{self, Receiver, TryRecvError},
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

const DAY: u64 = 86400;
const RETRY: u64 = 3600;
fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}
#[derive(Serialize, Deserialize, Default)]
struct Preferences {
    disabled: bool,
    last_success: u64,
    #[serde(default)]
    last_attempt: u64,
}
impl Preferences {
    fn due(&self, at: u64) -> bool {
        !self.disabled
            && [(self.last_success, DAY), (self.last_attempt, RETRY)]
                .into_iter()
                .all(|(then, delay)| then == 0 || at < then || at - then >= delay)
    }
    fn save(&self) -> std::io::Result<()> {
        let path = crate::user_config::app_support_dir()
            .ok_or_else(|| std::io::Error::other("no settings folder"))?;
        crate::storage::atomic_write(&path.join("updates.json"), &serde_json::to_vec(self)?)
    }
}
enum Phase {
    Idle,
    Checking(Receiver<Result<Option<Release>, String>>, bool),
    Prompt,
    #[cfg(windows)]
    Downloading(Receiver<Result<platform::Preparation, String>>),
    #[cfg(windows)]
    Ready(platform::Ready),
    #[cfg(target_os = "macos")]
    Downloading,
}
struct State {
    prefs: Preferences,
    phase: Phase,
    offer: Option<Release>,
    next: Instant,
}
impl Default for State {
    fn default() -> Self {
        let prefs = crate::user_config::app_support_dir()
            .and_then(|p| std::fs::read(p.join("updates.json")).ok())
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or_default();
        Self {
            prefs,
            phase: Phase::Idle,
            offer: feed::cached(),
            next: Instant::now() + Duration::from_secs(20),
        }
    }
}
thread_local! {static STATE:RefCell<State>=RefCell::default();}
pub(crate) fn available() -> bool {
    STATE.with_borrow(|s| s.offer.is_some())
}
pub(crate) fn enabled() -> bool {
    feed::enabled()
}
pub(crate) fn automatic() -> bool {
    STATE.with_borrow(|s| !s.prefs.disabled)
}
pub(crate) fn idle() -> bool {
    STATE.with_borrow(|s| matches!(s.phase, Phase::Idle))
}
pub(crate) fn title(ja: bool) -> String {
    STATE.with_borrow(|s| match (&s.phase, &s.offer) {
        (Phase::Checking(..), _) => if ja { "確認中…" } else { "Checking…" }.into(),
        (Phase::Idle, Some(r)) => {
            if ja {
                format!("v{} にアップデート…", r.version)
            } else {
                format!("Update to v{}…", r.version)
            }
        }
        (Phase::Idle, None) => if ja {
            "アップデートを確認…"
        } else {
            "Check for Updates…"
        }
        .into(),
        _ => if ja {
            "アップデート中…"
        } else {
            "Updating…"
        }
        .into(),
    })
}
pub(crate) fn auto_title(ja: bool) -> &'static str {
    if ja {
        "アップデートを自動確認"
    } else {
        "Automatically Check for Updates"
    }
}
pub(crate) fn action(toggle: bool, ja: bool) {
    if !enabled() {
        return;
    }
    let failed = STATE.with_borrow_mut(|s| {
        if toggle {
            s.prefs.disabled = !s.prefs.disabled;
            if s.prefs.save().is_err() {
                s.prefs.disabled = !s.prefs.disabled;
                return true;
            }
        } else if matches!(s.phase, Phase::Idle) {
            if s.offer.is_some() {
                s.phase = Phase::Prompt
            } else {
                s.start(true)
            }
        }
        false
    });
    if failed {
        notice(
            ja,
            "設定を保存できませんでした。",
            "Could not save your preference.",
        )
    }
}
fn worker<T: Send + 'static>(
    f: impl FnOnce() -> Result<T, String> + Send + 'static,
) -> Receiver<Result<T, String>> {
    let (tx, rx) = mpsc::channel();
    let _ = std::thread::Builder::new()
        .name("desktop-update".into())
        .spawn(move || {
            let _ = tx.send(f());
        });
    rx
}
fn receive<T>(rx: &Receiver<Result<T, String>>) -> Result<Option<T>, String> {
    match rx.try_recv() {
        Ok(r) => r.map(Some),
        Err(TryRecvError::Empty) => Ok(None),
        Err(_) => Err("update worker stopped".into()),
    }
}
enum Event {
    None,
    Ask,
    Current,
    Blocked,
    #[cfg(windows)]
    ReadOnly,
    Error,
}
impl State {
    fn start(&mut self, manual: bool) {
        self.prefs.last_attempt = now();
        let _ = self.prefs.save();
        self.phase = Phase::Checking(worker(feed::check), manual);
    }
    fn poll(&mut self, busy: &impl Fn() -> bool) -> Result<Event, String> {
        match &self.phase {
            Phase::Idle if Instant::now() >= self.next => {
                self.next = Instant::now() + Duration::from_secs(30);
                if self.prefs.due(now()) {
                    self.start(false)
                }
            }
            Phase::Checking(rx, manual) => {
                let Some(result) = receive(rx)? else {
                    return Ok(Event::None);
                };
                let manual = *manual;
                self.prefs.last_success = now();
                let _ = self.prefs.save();
                self.offer = result;
                self.phase = Phase::Idle;
                if manual {
                    if self.offer.is_none() {
                        return Ok(Event::Current);
                    }
                    self.phase = Phase::Prompt;
                }
            }
            Phase::Prompt => {
                if busy() {
                    self.phase = Phase::Idle;
                    return Ok(Event::Blocked);
                }
                return Ok(Event::Ask);
            }
            #[cfg(windows)]
            Phase::Downloading(rx) => match receive(rx)? {
                Some(platform::Preparation::Downloaded(ready)) => self.phase = Phase::Ready(ready),
                Some(platform::Preparation::ReadOnly) => {
                    self.phase = Phase::Idle;
                    return Ok(Event::ReadOnly);
                }
                None => {}
            },
            #[cfg(windows)]
            Phase::Ready(_) if !busy() => {
                if let Phase::Ready(ready) = std::mem::replace(&mut self.phase, Phase::Idle) {
                    // An open editor can delay installation after the download.
                    if !platform::writable()? {
                        return Ok(Event::ReadOnly);
                    }
                    platform::install(ready)?
                }
            }
            #[cfg(target_os = "macos")]
            Phase::Downloading => {
                if platform::ready()? && !busy() {
                    platform::install();
                }
            }
            _ => {}
        }
        Ok(Event::None)
    }
    fn decide(&mut self, approved: bool) -> Result<(), String> {
        self.phase = Phase::Idle;
        if approved {
            let offer = self.offer.clone().ok_or("no offer")?;
            #[cfg(windows)]
            {
                self.phase = Phase::Downloading(worker(move || platform::prepare(offer)));
            }
            #[cfg(target_os = "macos")]
            {
                platform::prepare(offer)?;
                self.phase = Phase::Downloading;
            }
        }
        Ok(())
    }
}
fn notice(ja: bool, jp: &str, en: &str) {
    platform::dialog("Petit Mates", if ja { jp } else { en }, false, ja);
}
pub(crate) fn tick(ja: bool, busy: impl Fn() -> bool) {
    if !enabled() {
        return;
    }
    // A native dialog can dispatch another timer or menu event.
    thread_local! {static ACTIVE:std::cell::Cell<bool>=const{std::cell::Cell::new(false)};}
    if ACTIVE.replace(true) {
        return;
    }
    let event = STATE.with_borrow_mut(|s| {
        s.poll(&busy).unwrap_or_else(|e| {
            eprintln!("Update failed: {e}");
            let silent = matches!(s.phase, Phase::Checking(_, false));
            s.phase = Phase::Idle;
            if silent { Event::None } else { Event::Error }
        })
    });
    let error = match event {
        Event::Ask => {
            let r = STATE.with_borrow(|s| s.offer.clone().unwrap());
            let title = format!("Petit Mates  v{CURRENT} → v{}", r.version);
            let notes = if ja && !r.notes_ja.is_empty() {
                &r.notes_ja
            } else {
                &r.notes
            };
            let approved = platform::dialog(&title, notes, true, ja);
            STATE.with_borrow_mut(|s| s.decide(approved)).is_err()
        }
        Event::Blocked => {
            notice(
                ja,
                "設定やケージの編集画面を閉じ、同期の完了後にもう一度お試しください。",
                "Close Settings and cage windows and wait for sync to finish before retrying.",
            );
            false
        }
        Event::Current => {
            notice(ja, "最新バージョンです。", "You’re up to date.");
            false
        }
        #[cfg(windows)]
        Event::ReadOnly => {
            notice(
                ja,
                "インストール先に書き込めません。Petit Mates を終了し、展開したフォルダー全体を書き込める場所に移してから、もう一度お試しください。",
                "Petit Mates cannot write to this installation. Quit the app, move the entire extracted folder to a writable location, then try again.",
            );
            false
        }
        Event::Error => true,
        Event::None => false,
    };
    if error {
        notice(
            ja,
            "更新を完了できませんでした。後でもう一度お試しください。",
            "The update could not be completed. Try again later.",
        )
    }
    ACTIVE.set(false);
}
#[cfg(test)]
mod tests {
    use super::*;
    fn candidate() -> State {
        State {
            prefs: Preferences::default(),
            phase: Phase::Prompt,
            next: Instant::now() + Duration::from_secs(30),
            offer: Some(Release {
                version: "2.0.1".into(),
                target: feed::target(),
                file: "candidate".into(),
                notes: "test".into(),
                notes_ja: "localized".into(),
                sha256: "0".repeat(64),
                size: 100,
            }),
        }
    }

    #[test]
    fn editing_or_deferring_keeps_the_offer_without_starting_install() {
        let mut s = candidate();
        assert!(matches!(s.poll(&|| true).unwrap(), Event::Blocked));
        assert!(matches!(s.phase, Phase::Idle));
        s.phase = Phase::Prompt;
        assert!(matches!(s.poll(&|| false).unwrap(), Event::Ask));
        s.decide(false).unwrap();
        assert!(s.offer.is_some());
        assert!(matches!(s.phase, Phase::Idle));
    }

    #[cfg(windows)]
    #[test]
    fn read_only_installation_preserves_the_offer_for_retry() {
        let mut s = candidate();
        let (tx, rx) = mpsc::channel();
        tx.send(Ok(platform::Preparation::ReadOnly)).unwrap();
        s.phase = Phase::Downloading(rx);
        assert!(matches!(s.poll(&|| false).unwrap(), Event::ReadOnly));
        assert!(matches!(s.phase, Phase::Idle));
        assert!(s.offer.is_some());
        assert!(matches!(s.poll(&|| false).unwrap(), Event::None));
    }

    #[test]
    fn interrupted_check_cannot_trigger_installation() {
        let (tx, rx) = mpsc::channel();
        drop(tx);
        let mut s = candidate();
        s.phase = Phase::Checking(rx, false);
        assert!(s.poll(&|| false).is_err());
        assert_eq!(s.prefs.last_success, 0);
    }

    #[test]
    fn schedule_respects_success_backoff_and_local_opt_out() {
        let mut p = Preferences::default();
        assert!(p.due(123));
        p.last_attempt = 123;
        assert!(!p.due(123 + RETRY - 1));
        assert!(p.due(123 + RETRY));
        p.last_success = 200;
        assert!(!p.due(200 + DAY - 1));
        assert!(p.due(200 + DAY));
        p.disabled = true;
        assert!(!p.due(200 + DAY));
    }
}
