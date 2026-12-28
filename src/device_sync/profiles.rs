use super::{
    format::{Records, SPECIES, invalid},
    local::{Bindings, Files, bind, order},
};
use crate::pet_traits::{FIELDS as OFFSETS, valid_offset};
use serde_json::{Value, json};
use std::{collections::BTreeSet, io, path::Path};
use toml_edit::{ArrayOfTables, DocumentMut, Item, Table};
use uuid::Uuid;

const PATH: &str = "user.toml";
const FIELDS: [&str; 7] = [
    "name",
    "body_color",
    "shell_color",
    "skin_color",
    "hue",
    "shell_hue",
    "skin_hue",
];

fn document(root: &Path, files: &mut Files) -> io::Result<DocumentMut> {
    files
        .get(root, Path::new(PATH))?
        .unwrap_or_default()
        .parse()
        .map_err(io::Error::other)
}
fn rows(doc: &DocumentMut, species: &str) -> io::Result<Vec<Table>> {
    let Some(item) = doc.get("pets").and_then(|p| p.get(species)) else {
        return Ok(vec![]);
    };
    if item.as_array().is_some_and(|a| a.is_empty()) {
        return Ok(vec![]);
    }
    Ok(item
        .clone()
        .into_array_of_tables()
        .map_err(|_| invalid("Invalid local profile list"))?
        .into_iter()
        .collect())
}
fn string<'a>(row: &'a Table, k: &str) -> &'a str {
    row.get(k).and_then(Item::as_str).unwrap_or("")
}
pub(super) fn validate(v: &Value) -> io::Result<()> {
    let Some(obj) = v.as_object() else {
        return Err(invalid("Invalid profile record"));
    };
    if v["name"]
        .as_str()
        .is_none_or(|n| n.trim().is_empty() || n.chars().count() > 256)
        || obj.iter().any(|(k, v)| {
            if OFFSETS.contains(&k.as_str()) {
                v.as_i64().and_then(|n| valid_offset(n as f64)).is_none()
            } else if !FIELDS.contains(&k.as_str()) {
                true
            } else if k.ends_with("hue") {
                v.as_f64().is_none_or(|h| !h.is_finite())
            } else {
                v.as_str().is_none_or(|s| s.len() > 1024)
            }
        })
    {
        return Err(invalid("Unsupported profile field or value"));
    }
    Ok(())
}
pub(super) fn snapshot(
    root: &Path,
    files: &mut Files,
    map: &mut Bindings,
    out: &mut Records,
) -> io::Result<()> {
    let doc = document(root, files)?;
    for species in SPECIES {
        let mut keys = vec![];
        let mut ids = BTreeSet::new();
        for row in rows(&doc, species)? {
            if string(&row, "name").trim().is_empty() {
                continue;
            }
            let id = string(&row, "id");
            if id.trim().is_empty() || !ids.insert(id.to_owned()) {
                return Err(invalid("Repair local profile IDs before synchronizing"));
            }
            let key = bind(map, species, id, None);
            let mut value = json!({});
            for field in FIELDS {
                if let Some(item) = row.get(field) {
                    value[field] = if field.ends_with("hue") {
                        json!(
                            item.as_float()
                                .or_else(|| item.as_integer().map(|n| n as f64))
                                .ok_or_else(|| invalid("Invalid profile hue"))?
                        )
                    } else {
                        json!(
                            item.as_str()
                                .ok_or_else(|| invalid("Invalid profile text"))?
                        )
                    };
                }
            }
            // Keep missing axes absent until the final shared identity is known.
            for field in OFFSETS {
                if let Some(item) = row.get(field)
                    && let Some(n) = item
                        .as_float()
                        .or_else(|| item.as_integer().map(|i| i as f64))
                    && let Some(offset) = valid_offset(n)
                {
                    value[field] = json!(offset);
                }
            }
            validate(&value)?;
            out.insert(key.clone(), value);
            keys.push(key);
        }
        out.insert(format!("order/{species}"), json!(keys));
    }
    Ok(())
}
fn position_tree(table: &mut Table, position: usize) {
    table.set_position(position);
    for (_, item) in table.iter_mut() {
        match item {
            Item::Table(child) => position_tree(child, position),
            Item::ArrayOfTables(children) => {
                for child in children.iter_mut() {
                    position_tree(child, position);
                }
            }
            _ => {}
        }
    }
}

pub(super) fn apply(
    root: &Path,
    files: &mut Files,
    map: &mut Bindings,
    key: &str,
    v: Option<&Value>,
) -> io::Result<()> {
    let (kind, id) = key
        .split_once('/')
        .ok_or_else(|| invalid("Invalid profile key"))?;
    let species = if kind == "order" { id } else { kind };
    if !SPECIES.contains(&species) {
        return Err(invalid("Unsupported species"));
    }
    let mut doc = document(root, files)?;
    let mut rows = rows(&doc, species)?;
    if kind == "order" {
        let keys: Vec<String> = serde_json::from_value(v.cloned().unwrap_or(Value::Null))?;
        let mut sorted: Vec<_> = rows
            .iter()
            .filter(|r| !string(r, "name").trim().is_empty())
            .cloned()
            .collect();
        order(&mut sorted, &keys, map, |r| string(r, "id").into());
        let mut sorted = sorted.into_iter();
        for row in rows
            .iter_mut()
            .filter(|r| !string(r, "name").trim().is_empty())
        {
            *row = sorted.next().unwrap();
        }
    } else if let Some(v) = v {
        validate(v)?;
        let local = map
            .entry(key.into())
            .or_insert_with(|| Uuid::new_v4().to_string());
        let index = rows.iter().position(|r| string(r, "id") == local);
        let mut row = index.map(|i| rows[i].clone()).unwrap_or_default();
        row["id"] = toml_edit::value(local.clone());
        for k in FIELDS {
            match v.get(k) {
                None => {
                    row.remove(k);
                }
                Some(v) if k.ends_with("hue") => row[k] = toml_edit::value(v.as_f64().unwrap()),
                Some(v) => row[k] = toml_edit::value(v.as_str().unwrap()),
            }
        }
        for field in OFFSETS {
            if let Some(offset) = v[field].as_i64() {
                row[field] = toml_edit::value(offset);
            }
        }
        if let Some(i) = index {
            rows[i] = row
        } else {
            rows.push(row)
        }
    } else if let Some(local) = map.remove(key) {
        rows.retain(|r| string(r, "id") != local || string(r, "name").trim().is_empty())
    }
    // toml_edit emits parsed array tables by their source position. Preserve their
    // place in the document while letting the new vector order determine the rows.
    if let Some(position) = rows.iter().filter_map(Table::position).min() {
        for row in &mut rows {
            position_tree(row, position);
        }
    }
    let list: ArrayOfTables = rows.into_iter().collect();
    if doc.get("pets").is_none() {
        doc["pets"] = Item::Table(Table::new());
    }
    let inline = doc["pets"].is_inline_table()
        || list.is_empty()
        || doc["pets"].get(species).is_some_and(Item::is_array);
    let item = Item::ArrayOfTables(list);
    doc["pets"][species] = if inline {
        Item::Value(item.into_value().unwrap())
    } else {
        item
    };
    files.set(root, Path::new(PATH), Some(doc.to_string()))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn same_name_profiles_keep_local_identity_and_anonymous_slots() {
        let root = std::env::temp_dir().join(Uuid::new_v4().to_string());
        std::fs::create_dir(&root).unwrap();
        let mut files = Files::default();
        files.set(&root,Path::new(PATH),Some("[display]\nscale=2\n[pets]\npond_turtle=[{id='a',name='Kai',shell_color='green', extra=42},{id='anon',name=''},{id='b',name='Kai'}]\n".into())).unwrap();
        let mut map = Bindings::new();
        let mut out = Records::new();
        snapshot(&root, &mut files, &mut map, &mut out).unwrap();
        let keys = out["order/pond_turtle"].as_array().unwrap();
        assert_ne!(keys[0], keys[1]);
        apply(
            &root,
            &mut files,
            &mut map,
            "order/pond_turtle",
            Some(&json!([keys[1], keys[0]])),
        )
        .unwrap();
        apply(
            &root,
            &mut files,
            &mut map,
            keys[0].as_str().unwrap(),
            Some(&json!({"name":"Kai","shell_color":"amber"})),
        )
        .unwrap();
        let doc = document(&root, &mut files).unwrap();
        let rows = rows(&doc, "pond_turtle").unwrap();
        assert_eq!(
            rows.iter().map(|r| string(r, "id")).collect::<Vec<_>>(),
            ["b", "anon", "a"]
        );
        assert_eq!(rows[2]["extra"].as_integer(), Some(42));
        assert_eq!(doc["display"]["scale"].as_integer(), Some(2));
        std::fs::remove_dir_all(root).unwrap();
    }
}
