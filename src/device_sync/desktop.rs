use super::{
    Config,
    cages::SavedCage,
    reconcile::{Engine, Request},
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
// The worker polls file metadata. Animation ticks only inspect the channel until a change arrives.
fn monitor(root: PathBuf) -> mpsc::Receiver<()> {
    let (tx, rx) = mpsc::sync_channel(1);
    std::thread::spawn(move || {
        let mut previous = None;
        let mut config_stamp = None;
        let mut cached = None;
        loop {
            let user = root.join("user.toml");
            let mut stamps = vec![(user.clone(), stamp(&user))];
            if config_stamp != Some(stamps[0].1) {
                cached = config(&root).ok();
                config_stamp = Some(stamps[0].1);
            }
            if let Some(cfg) = &cached {
                if cfg.enabled && !cfg.folder.as_os_str().is_empty() {
                    for dir in [root.join("vivarium/cages"), cfg.folder.join("revisions")] {
                        stamps.push((dir.clone(), stamp(&dir)));
                        if let Ok(entries) = fs::read_dir(dir) {
                            for entry in entries.flatten() {
                                let path = entry.path();
                                if path.extension().is_some_and(|e| e == "toml" || e == "json") {
                                    stamps.push((path.clone(), stamp(&path)))
                                }
                            }
                        }
                    }
                    let p = cfg.folder.join(super::exchange::MARKER);
                    stamps.push((p.clone(), stamp(&p)));
                }
            }
            stamps.sort();
            if previous.as_ref() != Some(&stamps) {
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

#[derive(Default)]
pub(crate) struct Desktop {
    root: Option<PathBuf>,
    window: LibraryWindow,
    engine: Engine,
    events: Option<mpsc::Receiver<()>>,
    host: Option<Host>,
    view: serde_json::Value,
    folder: PathBuf,
    settings_was_open: bool,
}
impl Desktop {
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
        }
        let mut request = self.window.request_line();
        let mut refresh_id = None;
        if let Some(host) = &mut self.host {
            if let Err(e) = host.publish(&self.view, lang == "ja", false) {
                eprintln!("[device_sync] Cannot publish Settings status: {e}");
            }
            if request.is_none() {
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
        }
        let root = self.root.as_ref()?;
        let rx = self.events.get_or_insert_with(|| monitor(root.clone()));
        let change = rx.try_recv().is_ok();
        if !change && request.is_none() && !closed {
            return None;
        }
        let result = (|| {
            let mut req: Request = request
                .as_deref()
                .map(serde_json::from_str)
                .transpose()?
                .unwrap_or_default();
            req.settings_open = settings_open;
            let cfg = config(root)?;
            if self.folder != cfg.folder {
                self.view = serde_json::Value::Null;
                self.folder.clone_from(&cfg.folder);
            }
            if !cfg.enabled || cfg.folder.as_os_str().is_empty() {
                self.engine = Engine::default();
                return Ok((
                    json!({"mode":if cfg.enabled{"folder"}else{"off"}}),
                    None,
                    false,
                ));
            }
            Library::read()?;
            let available = parts.is_some();
            let fallback;
            let parts = if let Some(parts) = parts {
                parts
            } else {
                fallback = vivarium::load_part_catalog();
                &fallback
            };
            let ids: BTreeSet<_> = parts.keys().cloned().collect();
            let result = self.engine.run(
                &root,
                &cfg.folder,
                &req,
                &ids,
                lang == "ja",
                |c: &SavedCage| {
                    if !available {
                        return Err(io::Error::other(if lang == "ja" {
                            "ケージを表示してから適用してください。"
                        } else {
                            "Open the cage before applying this update."
                        }));
                    }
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
                },
            )?;
            Ok::<_, io::Error>((result.view, result.active, result.changed))
        })();
        match result {
            Ok((view, active, changed)) => {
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
