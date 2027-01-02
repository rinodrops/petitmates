use super::{
    Config,
    cages::SavedCage,
    reconcile::{Engine, Request, Scan},
    settings::{Action, Host},
};
use crate::{
    user_config,
    vivarium::{
        self, PartCatalog,
        library::{Library, LibraryWindow},
    },
};
use serde::Deserialize;
use serde_json::json;
use std::{
    collections::BTreeSet,
    fs, io,
    path::{Path, PathBuf},
    sync::mpsc,
    time::Duration,
};

#[derive(Default, Deserialize)]
#[serde(default)]
struct Settings {
    sync: Config,
}
fn config(root: &Path) -> io::Result<Config> {
    let s = fs::read_to_string(root.join("user.toml"))?;
    Ok(toml::from_str::<Settings>(&s)
        .map_err(io::Error::other)?
        .sync)
}
fn stamp(path: &Path) -> (u64, Option<std::time::SystemTime>) {
    fs::metadata(path)
        .map(|m| (m.len(), m.modified().ok()))
        .unwrap_or_default()
}
type Stamp = (u64, Option<std::time::SystemTime>);

// Revisions are immutable. Directory timestamps catch additions and removals;
// periodically check individual stamps as well for in-place changes by a replicator.
#[derive(Default)]
struct RevisionWatch {
    dir: PathBuf,
    stamp: Stamp,
    entries: Vec<(PathBuf, Stamp)>,
    remaining: u8,
}

impl RevisionWatch {
    fn changed(&mut self, dir: PathBuf) -> bool {
        let current = fs::symlink_metadata(&dir).ok().filter(|m| m.is_dir());
        let stamp = current
            .as_ref()
            .map(|m| (m.len(), m.modified().ok()))
            .unwrap_or_default();
        let changed = dir != self.dir || stamp != self.stamp;
        if !changed && self.remaining > 0 {
            self.remaining -= 1;
            return false;
        }
        self.dir = dir;
        self.stamp = stamp;
        self.remaining = 9;
        let mut entries = vec![];
        if current.is_some()
            && let Ok(files) = fs::read_dir(&self.dir)
        {
            for item in files.flatten() {
                let path = item.path();
                if path.extension().is_some_and(|e| e == "json") {
                    let meta = item.metadata().ok();
                    entries.push((
                        path,
                        meta.map(|m| (m.len(), m.modified().ok()))
                            .unwrap_or_default(),
                    ));
                }
            }
        }
        entries.sort_unstable();
        let different = changed || entries != self.entries;
        self.entries = entries;
        different
    }
}

// The worker polls file metadata. Animation ticks only inspect the channel until a change arrives.
fn monitor(root: PathBuf) -> mpsc::Receiver<()> {
    let (tx, rx) = mpsc::sync_channel(1);
    std::thread::spawn(move || {
        let mut previous = None;
        let mut config_stamp = None;
        let mut cached = None;
        let mut revisions = RevisionWatch::default();
        loop {
            let user = root.join("user.toml");
            let mut stamps = vec![(user.clone(), stamp(&user))];
            if config_stamp != Some(stamps[0].1) {
                cached = config(&root).ok();
                config_stamp = Some(stamps[0].1);
            }
            let mut remote_change = false;
            if let Some(cfg) = &cached
                && cfg.enabled
                && !cfg.folder.as_os_str().is_empty()
            {
                remote_change = revisions.changed(cfg.folder.join("revisions"));
                let dir = root.join("vivarium/cages");
                stamps.push((dir.clone(), stamp(&dir)));
                if let Ok(entries) = fs::read_dir(dir) {
                    for entry in entries.flatten() {
                        let path = entry.path();
                        if path.extension().is_some_and(|e| e == "toml" || e == "json") {
                            stamps.push((path.clone(), stamp(&path)))
                        }
                    }
                }
                let p = cfg.folder.join(super::exchange::MARKER);
                stamps.push((p.clone(), stamp(&p)));
            }
            stamps.sort();
            if remote_change || previous.as_ref() != Some(&stamps) {
                if matches!(tx.try_send(()), Err(mpsc::TrySendError::Disconnected(_))) {
                    return;
                }
                previous = Some(stamps);
            }
            std::thread::sleep(Duration::from_secs(3));
        }
    });
    rx
}

struct Pending {
    request: Option<String>,
    refresh_id: Option<uuid::Uuid>,
    result: mpsc::Receiver<io::Result<Scan>>,
}

impl Pending {
    fn start(
        root: PathBuf,
        folder: PathBuf,
        request: Option<String>,
        refresh_id: Option<uuid::Uuid>,
    ) -> io::Result<Self> {
        let (tx, result) = mpsc::channel();
        std::thread::Builder::new()
            .name("sync-history".into())
            .spawn(move || {
                let _ = tx.send(Scan::read(&root, &folder));
            })?;
        Ok(Self {
            request,
            refresh_id,
            result,
        })
    }
}

#[derive(Default)]
pub(crate) struct Desktop {
    pending: Option<Pending>,
    fallback_ids: Option<BTreeSet<String>>,
    root: Option<PathBuf>,
    window: LibraryWindow,
    engine: Engine,
    events: Option<mpsc::Receiver<()>>,
    host: Option<Host>,
    view: serde_json::Value,
    folder: PathBuf,
    settings_was_open: bool,
    reconfigured: bool,
}
impl Desktop {
    pub(crate) fn reconfigure(&mut self, cfg: &Config, ja: bool) {
        if let Some(pending) = self.pending.take()
            && let (Some(host), Some(id)) = (&mut self.host, pending.refresh_id)
        {
            host.finish(id, Err(io::Error::other(if ja {
                "同期先を変更しました。もう一度同期してください。"
            } else {
                "Sync settings changed. Try syncing again."
            })));
        }
        self.reconfigured = true;
        self.view = if !cfg.enabled {
            json!({"mode":"off"})
        } else if cfg.folder.as_os_str().is_empty() {
            json!({"mode":"folder"})
        } else {
            serde_json::Value::Null
        };
        self.engine = Engine::default();
        if let Some(host) = &mut self.host {
            let _ = host.publish(&self.view, ja, true);
        }
    }

    pub(crate) fn update_blocked(&mut self) -> bool {
        self.pending.is_some() || self.window.running() || user_config::settings_open()
    }

    pub fn open_settings(&mut self, lang: &str) {
        if !user_config::settings_open() {
            self.host = Host::new()
                .and_then(|mut host| {
                    host.publish(&self.view, lang == "ja", true)?;
                    Ok(host)
                })
                .map_err(|e| eprintln!("[device_sync] Settings connection unavailable: {e}"))
                .ok();
        }
        user_config::launch_settings_ui(self.host.as_ref().map(|h| h.dir.as_path()));
    }
    pub fn open(&mut self, lang: &str) -> io::Result<()> {
        self.window.open_panel(lang, "--sync-status")
    }
    pub fn tick<'a>(
        &mut self,
        lang: &str,
        parts: Option<&PartCatalog>,
        draft: bool,
        mut residents: impl Iterator<Item = (&'a str, &'a str, f64)>,
    ) -> Option<(Option<u64>, bool)> {
        if self.root.is_none() {
            self.root = user_config::app_support_dir();
        }
        let settings_open = user_config::settings_open();
        let closed = self.settings_was_open && !settings_open;
        self.settings_was_open = settings_open;
        if !settings_open {
            self.host = None;
            if let Some(pending) = &mut self.pending {
                pending.refresh_id = None;
            }
        }
        // Settings checks the timestamp even while a remote volume is slow.
        if let Some(host) = &mut self.host
            && let Err(e) = host.publish(&self.view, lang == "ja", false)
        {
            eprintln!("[device_sync] Cannot publish Settings status: {e}");
        }
        // Only one scan can be in flight. Keep panel requests and monitor changes
        // queued until completion, then sample current occupants and editor state.
        let (mut request, mut refresh_id, ready) = if let Some(pending) = &self.pending {
            let result = match pending.result.try_recv() {
                Ok(result) => result,
                Err(mpsc::TryRecvError::Empty) => return None,
                Err(mpsc::TryRecvError::Disconnected) => {
                    Err(io::Error::other("Sync worker stopped"))
                }
            };
            let done = self.pending.take()?;
            (done.request, done.refresh_id, Some(result))
        } else {
            (self.window.request_line(), None, None)
        };
        if ready.is_none()
            && request.is_none()
            && let Some(host) = &mut self.host
        {
            match host.next(&self.view) {
                Ok(Some((id, Action::Open))) => {
                    host.finish(id, self.window.open_panel(lang, "--sync-status"))
                }
                Ok(Some((id, Action::Sync))) => {
                    refresh_id = Some(id);
                    request = Some(json!({"action":"refresh"}).to_string());
                }
                Ok(None) => {}
                Err(e) => eprintln!("[device_sync] Cannot read Settings request: {e}"),
            }
        }
        let root = self.root.as_ref()?;
        let rx = self.events.get_or_insert_with(|| monitor(root.clone()));
        let reconfigured = std::mem::take(&mut self.reconfigured);
        let change = reconfigured || ready.is_some() || rx.try_recv().is_ok();
        if !change && request.is_none() && !closed {
            return None;
        }
        let result = (|| {
            let cfg = config(root)?;
            let switched = reconfigured || self.folder != cfg.folder;
            if switched {
                self.engine = Engine::default();
                self.view = serde_json::Value::Null;
                self.folder.clone_from(&cfg.folder);
            }
            if !cfg.enabled || cfg.folder.as_os_str().is_empty() {
                self.engine = Engine::default();
                return Ok(Some((
                    json!({"mode":if cfg.enabled{"folder"}else{"off"}}),
                    None,
                    false,
                )));
            }
            let scan = if switched {
                // Never replay a command (including a conflict resolution) in another folder.
                request = None;
                None
            } else {
                ready.transpose()?
            };
            let scan = match scan {
                Some(scan) if scan.current(&cfg.folder)? => scan,
                _ => {
                    self.pending = Some(Pending::start(
                        root.clone(),
                        cfg.folder,
                        request,
                        refresh_id,
                    )?);
                    return Ok(None);
                }
            };
            let mut req: Request = request
                .as_deref()
                .map(serde_json::from_str)
                .transpose()?
                .unwrap_or_default();
            req.settings_open = settings_open;
            // Initialize presets on first use only. Reconciliation reads the current
            // library under its own lock, so there is no need to read it twice.
            if !root.join("vivarium/cages/library.json").try_exists()? {
                Library::read()?;
            }
            let live_ids;
            let ids = if let Some(parts) = parts {
                live_ids = parts.keys().cloned().collect();
                &live_ids
            } else {
                self.fallback_ids
                    .get_or_insert_with(|| vivarium::load_part_catalog().into_keys().collect())
            };
            let result =
                self.engine
                    .apply_scan(root, scan, &req, ids, lang == "ja", |c: &SavedCage| {
                        let Some(parts) = parts else {
                            return Err(io::Error::other(if lang == "ja" {
                                "ケージを表示してから適用してください。"
                            } else {
                                "Open the cage before applying this update."
                            }));
                        };
                        if draft {
                            return Err(io::Error::other(if lang == "ja" {
                                "編集中の配置を確定またはキャンセルしてください。"
                            } else {
                                "Apply or cancel the current cage edit first."
                            }));
                        }
                        let layout = vivarium::resolve_layout(
                            vivarium::inner_rect(c.width, c.height),
                            &c.layout,
                            parts,
                        );
                        for (species, name, x) in &mut residents {
                            if vivarium::habitat::foothold(&layout, species, x).is_none() {
                                return Err(io::Error::other(if lang == "ja" {
                                    format!("{name} の足場がありません。")
                                } else {
                                    format!("No suitable foothold for {name}.")
                                }));
                            }
                        }
                        Ok(())
                    })?;
            Ok::<_, io::Error>(Some((result.view, result.active, result.changed)))
        })();
        match result {
            Ok(None) => None,
            Ok(Some((view, active, changed))) => {
                if let (Some(host), Some(id)) = (&mut self.host, refresh_id) {
                    let sync_result = if view["mode"] == "connected" {
                        Ok(())
                    } else {
                        Err(io::Error::other(if lang == "ja" {
                            "接続状態を確認してください。"
                        } else {
                            "Check the saved sync connection."
                        }))
                    };
                    host.finish(id, sync_result);
                }
                let _ = self.window.send(&view);
                self.view = view;
                Some((active, changed))
            }
            Err(e) => {
                if let (Some(host), Some(id)) = (&mut self.host, refresh_id) {
                    host.finish(id, Err(io::Error::other(e.to_string())));
                }
                self.error(&e);
                None
            }
        }
    }
    pub fn error(&mut self, e: &io::Error) {
        self.view = json!({"mode":"error","error":e.to_string(),"last":self.view["last"]});
        let _ = self.window.send(&self.view);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::device_sync::{exchange, tests::fixture};
    use uuid::Uuid;

    #[test]
    fn revision_watch_rechecks_immutable_entries_periodically() {
        let dir = std::env::temp_dir().join(Uuid::new_v4().to_string());
        fs::create_dir(&dir).unwrap();
        let path = dir.join("a.json");
        fs::write(&path, "old").unwrap();
        let mut watch = RevisionWatch::default();
        assert!(watch.changed(dir.clone()));
        assert!(!watch.changed(dir.clone()));
        fs::write(&path, "changed in place").unwrap();
        assert!((0..10).any(|_| watch.changed(dir.clone())));
        fs::remove_dir_all(&dir).unwrap();
        assert!(watch.changed(dir));
    }

    #[test]
    fn a_changed_library_invalidates_the_worker_result() {
        let base = std::env::temp_dir().join(Uuid::new_v4().to_string());
        let root = base.join("local");
        let folder = base.join("shared");
        fs::create_dir_all(&root).unwrap();
        fs::create_dir_all(&folder).unwrap();
        exchange::create(&folder, Uuid::new_v4()).unwrap();
        let pending = Pending::start(root, folder.clone(), None, None).unwrap();
        let scan = pending
            .result
            .recv_timeout(Duration::from_secs(10))
            .unwrap()
            .unwrap();
        assert!(scan.current(&folder).unwrap());
        fs::create_dir(folder.join("revisions")).unwrap();
        assert!(!scan.current(&folder).unwrap());
        fs::remove_file(folder.join(exchange::MARKER)).unwrap();
        assert!(scan.current(&folder).is_err());
        fs::remove_dir_all(base).unwrap();
    }

    #[test]
    fn switching_folders_retires_the_previous_scan_and_command() {
        let (tx, result) = mpsc::channel();
        let mut app = Desktop {
            folder: "first".into(),
            pending: Some(Pending { request: Some("old resolution".into()), refresh_id:None, result }),
            ..Default::default()
        };
        app.reconfigure(&Config { enabled:true, folder:"second".into() },false);
        assert!(tx.send(Err(io::Error::other("late"))).is_err());
        assert!(app.pending.is_none() && app.reconfigured && app.view.is_null());
        app.reconfigure(&Config::default(), false);
        assert_eq!(app.view["mode"],"off");
    }

    #[test]
    fn desktop_queues_changes_and_discards_results_after_disabling_sync() {
        let base = std::env::temp_dir().join(Uuid::new_v4().to_string());
        let root = base.join("local");
        let folder = base.join("shared");
        fs::create_dir_all(&folder).unwrap();
        fixture(&root, 1);
        let user = root.join("user.toml");
        fs::write(
            &user,
            format!("[sync]\nenabled=true\nfolder='{}'\n", folder.display()),
        )
        .unwrap();
        let (tx, events) = mpsc::channel();
        let mut app = Desktop {
            root: Some(root.clone()),
            events: Some(events),
            ..Desktop::default()
        };
        let ids = PartCatalog::default();
        let tick = |app: &mut Desktop| app.tick("en", Some(&ids), false, std::iter::empty());
        tx.send(()).unwrap();
        assert!(tick(&mut app).is_none());
        assert!(app.pending.is_some());
        tx.send(()).unwrap();
        let wait = |app: &mut Desktop| {
            let start = std::time::Instant::now();
            while app.pending.is_some() {
                tick(app);
                assert!(start.elapsed() < Duration::from_secs(10));
                std::thread::yield_now();
            }
        };
        wait(&mut app);
        assert_eq!(app.view["mode"], "preview");
        tick(&mut app);
        assert!(app.pending.is_some());
        fs::write(&user, "[sync]\nenabled=false\n").unwrap();
        wait(&mut app);
        assert_eq!(app.view["mode"], "off");
        assert!(!folder.join(exchange::MARKER).exists());
        fs::remove_dir_all(base).unwrap();
    }
}
