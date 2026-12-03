use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};
use std::io::{self, ErrorKind};
use uuid::Uuid;

pub(super) const VERSION: u16 = 1;
pub(super) const MAX_FILE: u64 = 512 * 1024;
pub(super) const SPECIES: [&str; 3] = ["bearded_dragon", "pond_turtle", "leopard_gecko"];
pub(super) type Records = BTreeMap<String, Value>;

pub(super) fn invalid(message: impl Into<String>) -> io::Error {
    io::Error::new(ErrorKind::InvalidData, message.into())
}

pub(super) fn valid_object(key: &str) -> bool {
    if key == "order/cages" {
        return true;
    }
    if let Some(species) = key.strip_prefix("order/") {
        return SPECIES.contains(&species);
    }
    let Some((kind, id)) = key.split_once('/') else {
        return false;
    };
    (kind == "cage" || SPECIES.contains(&kind))
        && Uuid::parse_str(id).is_ok_and(|u| u.to_string() == id)
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub(super) struct Revision {
    pub version: u16,
    pub library: Uuid,
    pub id: Uuid,
    pub object: String,
    pub parents: BTreeSet<Uuid>,
    /// Null is an explicit deletion. Missing files never represent deletions.
    #[serde(deserialize_with = "Deserialize::deserialize")]
    pub value: Option<Value>,
}

impl Revision {
    fn content_id(
        library: Uuid,
        object: &str,
        parents: &BTreeSet<Uuid>,
        value: &Option<Value>,
    ) -> Uuid {
        // Equal operations on the same parents converge even when two devices
        // independently reconcile the same concurrent heads.
        let bytes = serde_json::to_vec(&(VERSION, library, object, parents, value))
            .expect("JSON revision content");
        let hash = Sha256::digest(bytes);
        uuid::Builder::from_custom_bytes(hash[..16].try_into().unwrap()).into_uuid()
    }
    pub fn new(library: Uuid, object: &str, parents: BTreeSet<Uuid>, value: Option<Value>) -> Self {
        let id = Self::content_id(library, object, &parents, &value);
        Self {
            version: VERSION,
            library,
            object: object.into(),
            id,
            parents,
            value,
        }
    }

    pub fn validate(&self, library: Uuid) -> io::Result<()> {
        if self.version != VERSION
            || self.library != library
            || !valid_object(&self.object)
            || self.parents.contains(&self.id)
            || self.parents.len() > 256
            || self.id != Self::content_id(library, &self.object, &self.parents, &self.value)
        {
            return Err(invalid("Unsupported or invalid revision"));
        }
        if let Some(group) = self.object.strip_prefix("order/") {
            let prefix = if group == "cages" { "cage" } else { group };
            let ids: Vec<String> =
                serde_json::from_value(self.value.clone().unwrap_or(Value::Null))?;
            if ids.len() > 4096
                || ids.iter().collect::<BTreeSet<_>>().len() != ids.len()
                || ids
                    .iter()
                    .any(|id| !valid_object(id) || id.split('/').next() != Some(prefix))
            {
                return Err(invalid("Invalid library order"));
            }
        }
        Ok(())
    }
}

#[derive(Default)]
pub(super) struct History {
    pub revisions: BTreeMap<Uuid, Revision>,
}

impl History {
    /// Validate ancestry before using any tip. Arrival order and device clocks do not matter.
    pub fn heads(&self) -> io::Result<BTreeMap<String, BTreeSet<Uuid>>> {
        let mut heads = BTreeMap::<String, BTreeSet<Uuid>>::new();
        let mut children = BTreeMap::<Uuid, Vec<Uuid>>::new();
        let mut remaining = BTreeMap::<Uuid, usize>::new();
        let mut ready = Vec::new();
        for r in self.revisions.values() {
            heads.entry(r.object.clone()).or_default().insert(r.id);
            remaining.insert(r.id, r.parents.len());
            if r.parents.is_empty() {
                ready.push(r.id);
            }
            for parent in &r.parents {
                if self
                    .revisions
                    .get(parent)
                    .is_none_or(|p| p.object != r.object)
                {
                    return Err(invalid("Waiting for a matching parent revision"));
                }
                children.entry(*parent).or_default().push(r.id);
            }
        }
        let mut visited = 0;
        while let Some(id) = ready.pop() {
            visited += 1;
            if let Some(next) = children.get(&id) {
                heads
                    .get_mut(&self.revisions[&id].object)
                    .unwrap()
                    .remove(&id);
                for child in next {
                    let n = remaining.get_mut(child).unwrap();
                    *n -= 1;
                    if *n == 0 {
                        ready.push(*child);
                    }
                }
            }
        }
        if visited != remaining.len() {
            return Err(invalid("Cyclic revision history"));
        }
        Ok(heads)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn concurrent_edits_and_deletions_are_heads_until_explicitly_resolved() {
        let lib = Uuid::new_v4();
        let key = format!("cage/{}", Uuid::new_v4());
        let base = Revision::new(lib, &key, Default::default(), Some(Value::from("original")));
        let edit = Revision::new(lib, &key, [base.id].into(), Some(Value::from("edited")));
        let delete = Revision::new(lib, &key, [base.id].into(), None);
        let mut graph = History::default();
        graph.revisions.insert(delete.id, delete.clone());
        assert!(graph.heads().is_err());
        for r in [base, edit.clone()] {
            let round_trip: Revision =
                serde_json::from_slice(&serde_json::to_vec(&r).unwrap()).unwrap();
            round_trip.validate(lib).unwrap();
            graph.revisions.insert(r.id, round_trip);
        }
        let tips = graph.heads().unwrap().remove(&key).unwrap();
        assert_eq!(tips, [edit.id, delete.id].into());
        let merged = Revision::new(lib, &key, tips, edit.value);
        let id = merged.id;
        graph.revisions.insert(id, merged);
        assert_eq!(graph.heads().unwrap()[&key], [id].into());
    }
}
