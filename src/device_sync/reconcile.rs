use super::{
    cages::{self, SavedCage},
    exchange::{self, Journal},
    format::{History, Revision, invalid},
    local::{Bindings, Files},
    profile_traits, profiles,
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs, io,
    path::{Path, PathBuf},
    time::{SystemTime, UNIX_EPOCH},
};
use uuid::Uuid;

const LOCAL_LIMIT: u64 = 64 * 1024 * 1024;
#[derive(Default, Serialize, Deserialize)]
struct State {
    bindings: Bindings,
    base: BTreeMap<String, Uuid>,
    seen: BTreeMap<Uuid, String>,
    #[serde(default)]
    orders: BTreeMap<String, Value>,
    // Recover missing local axes even before the shared folder becomes available.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    offsets: BTreeMap<String, [i8; 4]>,
    last: u64,
}

#[derive(Default)]
pub(crate) struct ProfileBindings {
    bindings: Bindings,
    offsets: BTreeMap<String, [i8; 4]>,
}

impl ProfileBindings {
    pub fn defaults(&self, species: &str, local: &str) -> [i8; 4] {
        let paired = self.bindings.iter().find_map(|(key, id)| {
            let (kind, shared) = key.split_once('/')?;
            (kind == species && local == id).then_some((key, shared))
        });
        if let Some((key, shared)) = paired {
            if let Some(&saved) = self.offsets.get(key)
                && saved.iter().all(|n| (-20..=20).contains(n))
            {
                return saved;
            }
            return crate::pet_traits::initial_offsets(species, shared);
        }
        crate::pet_traits::initial_offsets(species, local)
    }
}

/// Use the local pairing cache even when the shared folder is offline.
/// Leave the original user.toml intact while a journal may still need to replay it.
pub(crate) fn profile_bindings(root: &Path, folder: &Path) -> io::Result<ProfileBindings> {
    if folder.as_os_str().is_empty() {
        return Ok(ProfileBindings::default());
    }
    let path = exchange::checked(root, Path::new("device-sync/connections.json"))?;
    let links: BTreeMap<PathBuf, Uuid> =
        exchange::optional(&path, LOCAL_LIMIT)?.unwrap_or_default();
    let library = links.get(folder);
    // The pairing scan stores canonical Windows paths, including the verbatim prefix.
    #[cfg(windows)]
    let library = library.or_else(|| {
        let path = folder.to_str()?.replace('/', r"\");
        let key = match path.strip_prefix(r"\\") {
            Some(network) => format!(r"\\?\UNC\{network}"),
            None => format!(r"\\?\{path}"),
        };
        links.get(Path::new(&key))
    });
    let Some(&lib) = library else {
        return Ok(ProfileBindings::default());
    };
    let dir = exchange::state_dir(lib);
    if exchange::checked(root, &dir.join("pending.json"))?.try_exists()? {
        return Err(io::Error::other("Waiting for pending sync recovery"));
    }
    let path = exchange::checked(root, &dir.join("state.json"))?;
    let state: State = exchange::read(&path, LOCAL_LIMIT)?;
    Ok(ProfileBindings {
        bindings: state.bindings,
        offsets: state.offsets,
    })
}

#[derive(Default, Deserialize)]
#[serde(default)]
pub(crate) struct Request {
    pub action: String,
    // The running application owns this flag. A panel cannot clear the edit guard.
    #[serde(skip)]
    pub settings_open: bool,
    pub token: String,
    pub key: String,
    pub heads: BTreeSet<Uuid>,
    pub choice: Option<Uuid>,
    pub copies: bool,
    pub matches: BTreeMap<String, String>,
}
#[derive(Default)]
pub(crate) struct Engine {
    draft: Option<(PathBuf, Uuid, Bindings)>,
}
pub(crate) struct Outcome {
    pub view: Value,
    pub active: Option<u64>,
    pub changed: bool,
}
fn fingerprint(data: &[u8]) -> String {
    use sha2::{Digest, Sha256};
    format!("{:x}", Sha256::digest(data))
}
fn label(key: &str, v: Option<&Value>) -> String {
    v.and_then(|v| v["name"].as_str().or(v["habitat"].as_str()))
        .unwrap_or(key)
        .to_string()
}
fn revision(
    lib: Uuid,
    key: &str,
    parents: BTreeSet<Uuid>,
    v: Option<Value>,
    out: &mut Vec<Revision>,
    graph: &mut History,
) -> io::Result<Uuid> {
    let r = Revision::new(lib, key, parents, v);
    r.validate(lib)?;
    if serde_json::to_vec(&r)?.len() as u64 > super::format::MAX_FILE {
        return Err(invalid("Record too large"));
    }
    let id = r.id;
    graph.revisions.insert(id, r.clone());
    out.push(r);
    Ok(id)
}
// Concurrent additions and deletions can share an order when both devices
// retained the relative order of all surviving siblings.
fn merge_membership_order(graph: &History, tips: &BTreeSet<Uuid>) -> Option<Value> {
    let mut versions = tips.iter().map(|id| &graph.revisions[id]);
    let parents = &versions.next()?.parents;
    if parents.len() != 1 || versions.any(|r| &r.parents != parents) {
        return None;
    }
    let base = graph.revisions[parents.first()?]
        .value
        .as_ref()?
        .as_array()?;
    let lists: Vec<_> = tips
        .iter()
        .map(|id| graph.revisions[id].value.as_ref()?.as_array())
        .collect::<Option<_>>()?;
    let mut merged: Vec<_> = base
        .iter()
        .filter(|v| lists.iter().all(|l| l.contains(v)))
        .cloned()
        .collect();
    for list in lists {
        let kept: Vec<_> = base.iter().filter(|v| list.contains(v)).collect();
        if !list.iter().filter(|v| base.contains(v)).eq(kept) {
            return None;
        }
        for v in list {
            if !base.contains(v) && !merged.contains(v) {
                merged.push(v.clone());
            }
        }
    }
    Some(Value::Array(merged))
}
fn pristine(key: &str, v: Option<&Value>, assets: &BTreeSet<String>) -> bool {
    v.is_some_and(|v| SavedCage::parse(v, assets).is_ok_and(|c| c.default_preset(key)))
}
fn apply(
    root: &Path,
    f: &mut Files,
    map: &mut Bindings,
    key: &str,
    v: Option<&Value>,
    assets: &BTreeSet<String>,
    ja: bool,
) -> io::Result<()> {
    if key.starts_with("cage/") || key == "order/cages" {
        cages::apply(root, f, map, key, v, assets, ja)
    } else {
        profiles::apply(root, f, map, key, v)
    }
}
/// Immutable remote work. Never hold the local library lock while reading history.
#[derive(Default)]
struct Index {
    graph: History,
    heads: BTreeMap<String, BTreeSet<Uuid>>,
    seen: BTreeMap<Uuid, String>,
}

impl Index {
    fn read(folder: &Path, library: Uuid) -> io::Result<Self> {
        let graph = exchange::history(folder, library)?;
        let heads = graph.heads()?;
        let mut seen = BTreeMap::new();
        for (id, r) in &graph.revisions {
            seen.insert(*id, fingerprint(&serde_json::to_vec(r)?));
        }
        Ok(Self { graph, heads, seen })
    }
}

pub(super) struct Scan {
    folder: PathBuf,
    marker: Option<Uuid>,
    modified: Option<SystemTime>,
    index: io::Result<Index>,
}

fn modified(folder: &Path) -> io::Result<Option<SystemTime>> {
    match fs::symlink_metadata(folder.join("revisions")) {
        Ok(meta) if meta.is_dir() => meta.modified().map(Some),
        Ok(_) => Err(invalid("Expected a revision directory")),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e),
    }
}

impl Scan {
    pub fn read(root: &Path, folder: &Path) -> io::Result<Self> {
        let folder = folder.canonicalize()?;
        let local = root.canonicalize()?;
        if folder.starts_with(&local) || local.starts_with(&folder) {
            return Err(invalid(
                "Choose a dedicated folder outside the application data directory",
            ));
        }
        let marker = exchange::marker(&folder)?;
        let modified = modified(&folder)?;
        // Recovery may complete a partial history. Defer index errors until after replay.
        let index = match marker {
            Some(id) => Index::read(&folder, id),
            None => Ok(Index::default()),
        };
        Ok(Self {
            folder,
            marker,
            modified,
            index,
        })
    }

    pub fn current(&self, folder: &Path) -> io::Result<bool> {
        if self.folder != folder.canonicalize()? || self.marker != exchange::marker(&self.folder)? {
            return Err(invalid(
                "Library changed during refresh. Check the connection and retry.",
            ));
        }
        Ok(self.modified == modified(&self.folder)?)
    }
}

impl Engine {
    #[cfg(test)]
    pub fn run(
        &mut self,
        root: &Path,
        folder: &Path,
        req: &Request,
        assets: &BTreeSet<String>,
        ja: bool,
        validate_active: impl FnMut(&SavedCage) -> io::Result<()>,
    ) -> io::Result<Outcome> {
        self.apply_scan(
            root,
            Scan::read(root, folder)?,
            req,
            assets,
            ja,
            validate_active,
        )
    }

    pub fn apply_scan(
        &mut self,
        root: &Path,
        scan: Scan,
        req: &Request,
        assets: &BTreeSet<String>,
        ja: bool,
        mut validate_active: impl FnMut(&SavedCage) -> io::Result<()>,
    ) -> io::Result<Outcome> {
        let Scan {
            folder,
            marker,
            mut index,
            ..
        } = scan;
        let links_path = Path::new("device-sync/connections.json");
        let mut links: BTreeMap<PathBuf, Uuid> =
            exchange::optional(&exchange::checked(root, links_path)?, LOCAL_LIMIT)?
                .unwrap_or_default();
        if marker.is_none() && links.contains_key(&folder) {
            return Err(invalid("Waiting for the original library marker"));
        }
        let confirmed = marker.is_some() && links.get(&folder) == marker.as_ref();
        if self
            .draft
            .as_ref()
            .is_none_or(|(p, id, _)| p != &folder || marker.is_some_and(|m| m != *id))
        {
            self.draft = Some((
                folder.clone(),
                marker.unwrap_or_else(Uuid::new_v4),
                Bindings::new(),
            ));
        }
        let (_, lib, draft) = self.draft.as_mut().unwrap();
        let lib = *lib;
        let dir = exchange::state_dir(lib);
        let state_path = dir.join("state.json");
        let journal_path = exchange::checked(root, &dir.join("pending.json"))?;
        let lock_path = exchange::checked(root, Path::new("vivarium/cages/library.lock"))?;
        let lock = fs::OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(false)
            .open(lock_path)?;
        lock.lock()?;
        let mut active = None;
        if let Some(j) = exchange::optional::<Journal>(&journal_path, LOCAL_LIMIT)? {
            if j.library != lib {
                return Err(invalid("Pending import belongs to a different library"));
            }
            if req.settings_open && j.changes.iter().any(|c| c.path == Path::new("user.toml")) {
                return Err(io::Error::other(if ja {
                    "設定を閉じると、中断された個体の同期を再開します。"
                } else {
                    "Close Settings to resume an interrupted profile import."
                }));
            }
            active = j.active;
            j.replay(root, &folder, &journal_path)?;
            // A recovered journal can publish revisions missing from the snapshot.
            index = Index::read(&folder, lib);
        }
        let mut files = Files::default();
        let mut state: State = files
            .get(root, &state_path)?
            .map(|s| serde_json::from_str(&s))
            .transpose()?
            .unwrap_or_default();
        for (k, v) in draft.iter() {
            state.bindings.entry(k.clone()).or_insert_with(|| v.clone());
        }
        let mut snap = cages::snapshot(root, &mut files, &mut state.bindings)?;
        profiles::snapshot(root, &mut files, &mut state.bindings, &mut snap.records)?;
        let Index {
            mut graph,
            heads,
            mut seen,
        } = index?;
        if state
            .seen
            .iter()
            .any(|(id, hash)| seen.get(id) != Some(hash))
        {
            return Err(invalid(
                "Waiting for previously received revisions to return unchanged",
            ));
        }
        if !confirmed {
            *draft = state.bindings.clone();
            let token = fingerprint(&serde_json::to_vec(&(lib, &snap.records, &seen))?);
            if req.action != "connect" || req.token != token {
                let local: Vec<_> = snap
                    .records
                    .iter()
                    .filter(|(k, _)| !k.starts_with("order/"))
                    .map(|(k, v)| json!({"key":k,"name":label(k,Some(v))}))
                    .collect();
                let mut remote = vec![];
                for (k, ids) in &heads {
                    if k.starts_with("order/") {
                        continue;
                    }
                    for id in ids {
                        if let Some(v) = &graph.revisions[id].value {
                            remote.push(json!({"key":k,"name":label(k,Some(v)),"same":snap.records.get(k)==Some(v)}));
                        }
                    }
                }
                return Ok(Outcome {
                    view: json!({"mode":"preview","token":token,"local":local,"remote":remote,"create":marker.is_none()}),
                    active,
                    changed: false,
                });
            }
            let mut used = BTreeSet::new();
            for (from, to) in &req.matches {
                if !used.insert(to)
                    || !snap.records.contains_key(from)
                    || heads.contains_key(from)
                    || !heads.contains_key(to)
                    || state.bindings.contains_key(to)
                    || from.starts_with("order/")
                    || from.split('/').next() != to.split('/').next()
                {
                    return Err(invalid("Invalid initial profile or cage match"));
                }
                let id = state
                    .bindings
                    .remove(from)
                    .ok_or_else(|| invalid("Missing local identity"))?;
                state.bindings.insert(to.clone(), id);
            }
            snap = cages::snapshot(root, &mut files, &mut state.bindings)?;
            profiles::snapshot(root, &mut files, &mut state.bindings, &mut snap.records)?;
            if marker.is_none() {
                exchange::create(&folder, lib)?;
            }
            links.insert(folder.clone(), lib);
            files.set(root, links_path, Some(serde_json::to_string(&links)?))?;
            let backup = root.join(dir.join(format!("backup-{}", Uuid::new_v4())));
            for p in files
                .paths()
                .filter(|p| p.starts_with("vivarium") || p.as_path() == Path::new("user.toml"))
            {
                if root.join(p).try_exists()? {
                    fs::create_dir_all(backup.join(p).parent().unwrap())?;
                    fs::copy(root.join(p), backup.join(p))?;
                }
            }
        }
        draft.clear();
        let mut keys: BTreeSet<_> = snap
            .records
            .keys()
            .chain(heads.keys())
            .chain(state.base.keys())
            .cloned()
            .collect();
        let order: Vec<_> = keys
            .iter()
            .filter(|k| k.starts_with("order/"))
            .cloned()
            .collect();
        for k in &order {
            keys.remove(k);
        }
        let mut copies = BTreeMap::<String, Vec<Value>>::new();
        let mut out = vec![];
        let mut pending = vec![];
        let mut updated = false;
        for key in keys.into_iter().chain(order) {
            let editing_profiles =
                req.settings_open && !key.starts_with("cage/") && key != "order/cages";
            let mut local = snap.records.get(&key).cloned();
            if let Some(extra) = copies.remove(&key)
                && let Some(list) = local.as_mut().and_then(Value::as_array_mut)
            {
                list.extend(extra);
            }
            let base = state.base.get(&key).copied();
            let mut tips = heads.get(&key).cloned().unwrap_or_default();
            if let Some(id) = base
                && graph.revisions.get(&id).is_none_or(|r| r.object != key)
            {
                return Err(invalid("Missing local base revision"));
            }
            let profile = profile_traits::is_profile(&key);
            let mut versions = if profile {
                match profile_traits::Versions::read(&graph, &key, base, &tips, local.as_ref()) {
                    Ok(versions) => versions,
                    Err(error) => {
                        pending.push(json!({"kind":"unsupported","key":key,"name":label(&key,local.as_ref()),"reason":error.to_string()}));
                        continue;
                    }
                }
            } else {
                profile_traits::Versions::default()
            };
            let remote = tips.first().and_then(|id| versions.value(&graph, id));
            let initial = base.is_none();
            let mut proposal = local.clone();
            let mut parents: BTreeSet<_> = base.into_iter().collect();
            if profile && let Some(row) = proposal.as_mut() {
                let prior = match base {
                    Some(id) => versions.value(&graph, &id),
                    None if tips.len() == 1 => remote,
                    None => None,
                };
                profile_traits::complete(&key, row, prior);
                if versions.adopt_local {
                    parents = tips.clone();
                }
            }
            if initial && key.starts_with("order/") && tips.len() == 1 {
                let mut joined = remote
                    .and_then(Value::as_array)
                    .cloned()
                    .unwrap_or_default();
                for k in local
                    .as_ref()
                    .and_then(Value::as_array)
                    .into_iter()
                    .flatten()
                {
                    if !joined.contains(k) {
                        joined.push(k.clone())
                    }
                }
                proposal = Some(json!(joined));
                parents = tips.clone();
            } else if initial && tips.len() == 1 && pristine(&key, remote, assets) {
                parents = tips.clone();
            }
            let publish = if let Some(observed) = state.orders.get(&key) {
                Some(observed) != local.as_ref()
            } else if let Some(base) = base {
                versions.value(&graph, &base) != proposal.as_ref()
            } else {
                proposal.is_some()
                    && (tips.is_empty() || proposal.as_ref() != remote)
                    && !(tips.len() == 1 && pristine(&key, local.as_ref(), assets))
            };
            if publish {
                if key.starts_with("cage/")
                    && let Some(v) = &proposal
                {
                    SavedCage::parse(v, assets)?;
                }
                let id = revision(
                    lib,
                    &key,
                    parents.clone(),
                    proposal.clone(),
                    &mut out,
                    &mut graph,
                )?;
                tips.retain(|id| !parents.contains(id));
                tips.insert(id);
                if profile || proposal == local {
                    state.base.insert(key.clone(), id);
                }
            }
            if tips.is_empty() {
                continue;
            }
            let mut chosen = *tips.first().unwrap();
            if tips.len() > 1 {
                versions.preserve_concurrent_offsets(&graph, &tips);
                let same = tips
                    .iter()
                    .all(|id| versions.value(&graph, id) == versions.value(&graph, &chosen));
                let combined = if !same && key.starts_with("order/") {
                    merge_membership_order(&graph, &tips)
                } else {
                    None
                };
                if !same && combined.is_none() {
                    let alternatives: Vec<_> = tips
                        .iter()
                        .map(|id| {
                            let value = versions.value(&graph, id);
                            let saved = if profile {
                                proposal.as_ref()
                            } else {
                                local.as_ref()
                            };
                            let is_local =
                                value == saved || (profile && !publish && base == Some(*id));
                            json!({"id":id,"value":value,"local":is_local})
                        })
                        .collect();
                    if editing_profiles
                        || req.action != "resolve"
                        || req.key != key
                        || req.heads != tips
                        || req.choice.is_none_or(|id| !tips.contains(&id))
                    {
                        pending.push(json!({"kind":"conflict","key":key,"name":label(&key,local.as_ref()),"heads":tips,"versions":alternatives,"editing":editing_profiles}));
                        continue;
                    }
                    chosen = req.choice.unwrap();
                    if req.copies && !key.starts_with("order/") {
                        for id in tips.iter().filter(|id| **id != chosen) {
                            if let Some(mut copy) = versions.value(&graph, id).cloned() {
                                let new_key = format!(
                                    "{}/{}",
                                    key.split('/').next().unwrap(),
                                    Uuid::new_v4()
                                );
                                copy["name"] = json!(format!(
                                    "{} (copy)",
                                    label(&key, Some(&copy))
                                        .chars()
                                        .take(70)
                                        .collect::<String>()
                                ));
                                apply(
                                    root,
                                    &mut files,
                                    &mut state.bindings,
                                    &new_key,
                                    Some(&copy),
                                    assets,
                                    ja,
                                )?;
                                let rev = revision(
                                    lib,
                                    &new_key,
                                    Default::default(),
                                    Some(copy),
                                    &mut out,
                                    &mut graph,
                                )?;
                                let kind = new_key.split('/').next().unwrap();
                                let group = if kind == "cage" { "cages" } else { kind };
                                copies
                                    .entry(format!("order/{group}"))
                                    .or_default()
                                    .push(json!(new_key));
                                state.base.insert(new_key, rev);
                                updated = true;
                            }
                        }
                    }
                }
                let value = combined.or_else(|| versions.value(&graph, &chosen).cloned());
                chosen = revision(lib, &key, tips.clone(), value, &mut out, &mut graph)?;
            }
            let v = versions.value(&graph, &chosen);
            if local.as_ref() != v {
                if editing_profiles {
                    pending.push(json!({"kind":"settings","key":key,"name":label(&key,v.or(local.as_ref()))}));
                    continue;
                }
                if key == snap.active {
                    let reason = if v.is_none() {
                        Some("switch")
                    } else if req.key != key
                        || req.heads != tips
                        || !matches!(req.action.as_str(), "apply" | "resolve")
                    {
                        Some("active")
                    } else {
                        None
                    };
                    if let Some(reason) = reason {
                        pending.push(json!({"kind":reason,"key":key,"name":label(&key,local.as_ref()),"heads":[chosen]}));
                        continue;
                    }
                    if let Err(error) =
                        SavedCage::parse(v.unwrap(), assets).and_then(|c| validate_active(&c))
                    {
                        pending.push(json!({"kind":"active","key":key,"name":label(&key,local.as_ref()),"heads":[chosen],"reason":error.to_string()}));
                        continue;
                    }
                }
                if key.starts_with("order/")
                    && v.and_then(Value::as_array)
                        .into_iter()
                        .flatten()
                        .any(|k| k.as_str().is_none_or(|k| !state.bindings.contains_key(k)))
                {
                    pending.push(json!({"kind":"waiting","key":key}));
                    continue;
                }
                if let Some(value) = v {
                    let checked = if key.starts_with("cage/") {
                        SavedCage::parse(value, assets).map(|_| ())
                    } else if key.starts_with("order/") {
                        Ok(())
                    } else {
                        profiles::validate(value)
                    };
                    if let Err(error) = checked {
                        pending.push(json!({"kind":"unsupported","key":key,"name":label(&key,v),"reason":error.to_string()}));
                        continue;
                    }
                }
                apply(root, &mut files, &mut state.bindings, &key, v, assets, ja)?;
                if key == snap.active {
                    active = state.bindings[&key].parse().ok();
                }
                updated = true;
            }
            state.base.insert(key, chosen);
        }
        // Native lists can grow when an object arrives before its order record.
        // Compare future edits to the actual local order after this import.
        let mut applied = cages::snapshot(root, &mut files, &mut state.bindings)?;
        profiles::snapshot(root, &mut files, &mut state.bindings, &mut applied.records)?;
        state.offsets = applied
            .records
            .iter()
            .filter_map(|(key, value)| {
                if !profile_traits::is_profile(key) {
                    return None;
                }
                let saved =
                    profile_traits::offsets(value).or_else(|| state.offsets.get(key).copied())?;
                Some((key.clone(), saved))
            })
            .collect();
        state.orders = applied
            .records
            .into_iter()
            .filter(|(k, _)| k.starts_with("order/"))
            .collect();
        for r in &out {
            seen.insert(r.id, fingerprint(&serde_json::to_vec(r)?));
        }
        let work = !out.is_empty() || state.seen != seen || !files.writes.is_empty();
        if work || state.last == 0 || req.action == "refresh" {
            state.last = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap_or_default()
                .as_secs();
        }
        state.seen = seen;
        files.set(root, &state_path, Some(serde_json::to_string(&state)?))?;
        if !files.writes.is_empty() || !out.is_empty() {
            let j = Journal {
                library: lib,
                revisions: out,
                changes: files.changes(),
                active,
            };
            exchange::save(&journal_path, &j)?;
            j.replay(root, &folder, &journal_path)?;
        }
        Ok(Outcome {
            view: json!({"mode":"connected","pending":pending,"last":state.last,"library":lib}),
            active,
            changed: updated,
        })
    }
}
