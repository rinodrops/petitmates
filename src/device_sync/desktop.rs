use super::{
    Config,
    cages::SavedCage,
    reconcile::{Engine, Request},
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
    deferred: bool,
}
impl Desktop {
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
        let root = self.root.as_ref()?;
        let rx = self.events.get_or_insert_with(|| monitor(root.clone()));
        let change = rx.try_recv().is_ok();
        let request = self.window.request_line();
        if !change && request.is_none() && !self.deferred {
            return None;
        }
        if user_config::settings_open() {
            self.deferred = true;
            if request.is_some() {
                let _ = self.window.send(&json!({"mode":"settings"}));
            }
            return None;
        }
        self.deferred = false;
        let result = (|| {
            let req: Request = request
                .as_deref()
                .map(serde_json::from_str)
                .transpose()?
                .unwrap_or_default();
            let cfg = config(&root)?;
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
                let _ = self.window.send(&view);
                Some((active, changed))
            }
            Err(e) => {
                self.error(&e);
                None
            }
        }
    }
    pub fn error(&mut self, e: &io::Error) {
        let _ = self
            .window
            .send(&json!({"mode":"error","error":e.to_string()}));
    }
}
