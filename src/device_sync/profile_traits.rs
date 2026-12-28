//! Compare old and current profiles without changing immutable revisions or their IDs.
use super::{
    format::{History, SPECIES, invalid},
    profiles,
};
use crate::pet_traits::{FIELDS, initial_offsets};
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, BTreeSet},
    io,
};
use uuid::Uuid;

pub(super) fn is_profile(key: &str) -> bool {
    key.split_once('/')
        .is_some_and(|(kind, _)| SPECIES.contains(&kind))
}

pub(super) fn offsets(v: &Value) -> Option<[i8; 4]> {
    let mut values = [0; 4];
    for (slot, field) in values.iter_mut().zip(FIELDS) {
        *slot = v.get(field)?.as_i64()?.try_into().ok()?;
    }
    Some(values)
}

/// Inherit omitted fields only. A saved zero has the same priority as any other value.
fn fill(value: &mut Value, prior: &Value) {
    for field in FIELDS {
        if value.get(field).is_none()
            && let Some(n) = prior.get(field)
        {
            value[field] = n.clone();
        }
    }
}

pub(super) fn complete(key: &str, value: &mut Value, prior: Option<&Value>) {
    if let Some(prior) = prior {
        fill(value, prior);
    }
    if offsets(value).is_none() {
        let (species, shared) = key.split_once('/').expect("Validated profile key");
        for (field, n) in FIELDS.into_iter().zip(initial_offsets(species, shared)) {
            if value.get(field).is_none() {
                value[field] = json!(n);
            }
        }
    }
}

// A legacy client can change a name or coat several times without writing any axes.
// Stop at deletions. Never borrow a value from another pet or an unrelated branch.
fn inherit(graph: &History, id: Uuid, value: &mut Value) -> io::Result<()> {
    for field in FIELDS {
        if value.get(field).is_some() {
            continue;
        }
        let mut stack = vec![id];
        let mut visited = BTreeSet::new();
        let mut found = None;
        while let Some(next) = stack.pop() {
            if !visited.insert(next) {
                continue;
            }
            let r = &graph.revisions[&next];
            let Some(v) = &r.value else { continue };
            if let Some(n) = v.get(field) {
                if found.is_some_and(|saved| saved != n) {
                    return Err(invalid("Conflicting inherited personality adjustments"));
                }
                found = Some(n);
            } else {
                stack.extend(r.parents.iter().copied());
            }
        }
        if let Some(n) = found {
            value[field] = n.clone();
        }
    }
    profiles::validate(value)
}

#[derive(Default)]
pub(super) struct Versions {
    // Only legacy profiles need an overlay. Everything else uses the original record.
    legacy: BTreeMap<Uuid, Value>,
    pub adopt_local: bool,
}

impl Versions {
    pub fn read(
        graph: &History,
        key: &str,
        base: Option<Uuid>,
        tips: &BTreeSet<Uuid>,
        local: Option<&Value>,
    ) -> io::Result<Self> {
        let mut versions = Self::default();
        for id in tips
            .iter()
            .copied()
            .chain(base.filter(|id| !tips.contains(id)))
        {
            let Some(v) = &graph.revisions[&id].value else {
                continue;
            };
            profiles::validate(v)?;
            if offsets(v).is_some() {
                continue;
            }
            let mut value = v.clone();
            inherit(graph, id, &mut value)?;
            // On an explicit initial match, a stored local adjustment can fill a
            // gap in an otherwise identical legacy profile without creating a fork.
            if base.is_none()
                && tips.len() == 1
                && let Some(local) = local
            {
                let mut matched = value.clone();
                fill(&mut matched, local);
                let mut candidate = local.clone();
                fill(&mut candidate, &value);
                versions.adopt_local = matched == candidate;
            }
            complete(key, &mut value, None);
            versions.legacy.insert(id, value);
        }
        Ok(versions)
    }

    /// A legacy peer can edit a name while a newer peer edits the offsets.
    /// Keep the conflict for the user, but do not make choosing the name erase
    /// an adjustment that only the newer peer could have supplied.
    pub fn preserve_concurrent_offsets(&mut self, graph: &History, tips: &BTreeSet<Uuid>) {
        if self.legacy.is_empty() {
            return;
        }
        for field in FIELDS {
            let mut saved = tips
                .iter()
                .filter_map(|id| graph.revisions[id].value.as_ref()?.get(field));
            let Some(n) = saved.next() else { continue };
            if saved.any(|other| other != n) {
                continue;
            }
            for id in tips {
                if let Some(row) = self.legacy.get_mut(id)
                    && graph.revisions[id]
                        .value
                        .as_ref()
                        .and_then(|v| v.get(field))
                        .is_none()
                {
                    row[field] = n.clone();
                }
            }
        }
    }

    pub fn value<'a>(&'a self, graph: &'a History, id: &Uuid) -> Option<&'a Value> {
        self.legacy
            .get(id)
            .or_else(|| graph.revisions[id].value.as_ref())
    }
}
