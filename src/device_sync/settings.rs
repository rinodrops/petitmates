//! Per-window exchange with the standalone Settings process.
use super::exchange;
use chrono::{DateTime, Local};
use serde::Deserialize;
use serde_json::{Value, json};
use std::{
    collections::BTreeMap,
    fs, io,
    path::PathBuf,
    time::{Duration, Instant},
};
use uuid::Uuid;

const OPEN: &str = "sync.open_status";
const SYNC: &str = "sync.now";

#[derive(Deserialize)]
struct Request {
    version: u32,
    session: Uuid,
    id: Uuid,
    action: String,
}
pub(super) enum Action {
    Open,
    Sync,
}

pub(super) struct Host {
    pub dir: PathBuf,
    session: Uuid,
    results: BTreeMap<Uuid, Value>,
    poll_at: Instant,
    publish_at: Instant,
}

impl Host {
    pub fn new() -> io::Result<Self> {
        let session = Uuid::new_v4();
        let dir = std::env::temp_dir().join(format!("petitmates-settings-{session}"));
        let builder = &mut fs::DirBuilder::new();
        #[cfg(unix)]
        {
            use std::os::unix::fs::DirBuilderExt;
            builder.mode(0o700);
        }
        builder.create(&dir)?;
        let now = Instant::now();
        Ok(Self {
            dir,
            session,
            results: BTreeMap::new(),
            poll_at: now,
            publish_at: now,
        })
    }

    pub fn publish(&mut self, view: &Value, ja: bool, force: bool) -> io::Result<()> {
        let now = Instant::now();
        if !force && now < self.publish_at {
            return Ok(());
        }
        self.publish_at = now + Duration::from_secs(1);
        let pending = view["pending"].as_array();
        let conflicts =
            pending.map(|list| list.iter().filter(|row| row["kind"] == "conflict").count());
        let last = view["last"]
            .as_i64()
            .filter(|t| *t > 0)
            .and_then(|t| DateTime::from_timestamp(t, 0))
            .map(|t| {
                t.with_timezone(&Local)
                    .format("%Y-%m-%d %H:%M:%S")
                    .to_string()
            })
            .unwrap_or_else(|| "—".into());
        let status = match view["mode"].as_str() {
            Some("connected") => {
                if ja {
                    "接続中"
                } else {
                    "Connected"
                }
            }
            Some("off") => {
                if ja {
                    "オフ"
                } else {
                    "Off"
                }
            }
            Some("folder") => {
                if ja {
                    "共有フォルダーを選択してください"
                } else {
                    "Choose a shared folder"
                }
            }
            Some("preview") => {
                if ja {
                    "初回確認待ち"
                } else {
                    "Awaiting confirmation"
                }
            }
            Some("error") => view["error"].as_str().unwrap_or(if ja {
                "同期を保留中"
            } else {
                "Sync paused"
            }),
            _ => {
                if ja {
                    "確認中"
                } else {
                    "Checking"
                }
            }
        };
        let mut actions = vec![OPEN];
        if view["mode"] == "connected" || view["mode"] == "error" {
            actions.push(SYNC);
        }
        let count = |n: Option<usize>| n.map(|n| n.to_string()).unwrap_or_else(|| "—".into());
        exchange::save(
            &self.dir.join("state.json"),
            &json!({
                "version":1, "session":self.session, "actions":actions, "results":self.results,
                "values":{"sync.state":status, "sync.last":last,
                    "sync.pending":count(pending.map(Vec::len)), "sync.conflicts":count(conflicts)}
            }),
        )
    }

    pub fn next(&mut self, view: &Value) -> io::Result<Option<(Uuid, Action)>> {
        let now = Instant::now();
        if now < self.poll_at {
            return Ok(None);
        }
        self.poll_at = now + Duration::from_millis(180);
        for item in fs::read_dir(&self.dir)? {
            let item = item?;
            let file = item.file_name();
            let Some(id) = file
                .to_str()
                .and_then(|s| s.strip_prefix("request-"))
                .and_then(|s| s.strip_suffix(".json"))
                .and_then(|s| Uuid::parse_str(s).ok())
            else {
                continue;
            };
            if !item.file_type()?.is_file() {
                continue;
            }
            let request = exchange::read::<Request>(&item.path(), 4096);
            fs::remove_file(item.path())?;
            let Ok(r) = request else { continue };
            if r.version != 1
                || r.session != self.session
                || r.id != id
                || self.results.contains_key(&id)
            {
                continue;
            }
            match r.action.as_str() {
                OPEN => return Ok(Some((id, Action::Open))),
                SYNC if view["mode"] == "connected" || view["mode"] == "error" => {
                    return Ok(Some((id, Action::Sync)));
                }
                _ => self.finish(id, Err(io::Error::other("Action unavailable"))),
            }
        }
        Ok(None)
    }

    pub fn finish(&mut self, id: Uuid, result: io::Result<()>) {
        let result = match result {
            Ok(()) => json!({"ok":true,"message":""}),
            Err(e) => json!({"ok":false,"message":e.to_string()}),
        };
        self.results.insert(id, result);
        self.publish_at = Instant::now();
    }
}
impl Drop for Host {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.dir);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn requests_are_session_scoped_and_completed_once() {
        let mut host = Host::new().unwrap();
        let view = json!({"mode":"connected", "pending":[{"kind":"conflict"}, {"kind":"active"}], "last":120});
        host.publish(&view, false, true).unwrap();
        let published: Value = exchange::read(&host.dir.join("state.json"), 8192).unwrap();
        assert_eq!(published["values"]["sync.pending"], "2");
        assert_eq!(published["values"]["sync.conflicts"], "1");
        assert_eq!(published["actions"], json!([OPEN, SYNC]));
        let id = Uuid::new_v4();
        let path = host.dir.join(format!("request-{id}.json"));
        let req = |session| json!({"version":1,"session":session,"id":id,"action":SYNC});
        exchange::save(&path, &req(Uuid::new_v4())).unwrap();
        assert!(host.next(&view).unwrap().is_none());
        exchange::save(&path, &req(host.session)).unwrap();
        host.poll_at = Instant::now();
        assert!(matches!(host.next(&view).unwrap(), Some((i, Action::Sync)) if i == id));
        host.finish(id, Ok(()));
        exchange::save(&path, &req(host.session)).unwrap();
        host.poll_at = Instant::now();
        assert!(host.next(&view).unwrap().is_none());
        host.publish(&json!({"mode":"off"}), true, true).unwrap();
        let published: Value = exchange::read(&host.dir.join("state.json"), 8192).unwrap();
        assert_eq!(published["actions"], json!([OPEN]));
        assert_eq!(published["results"][id.to_string()]["ok"], true);
    }
}
