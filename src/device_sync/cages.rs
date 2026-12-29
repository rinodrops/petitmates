use super::{
    format::invalid,
    local::{Bindings, Files, Snapshot, bind, order},
};
use crate::vivarium::{
    self as v, AssemblyConfig, BackConfig,
    habitat::Habitat,
    library::{Cage, Library},
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    collections::BTreeSet,
    io,
    path::{Path, PathBuf},
};
use uuid::Uuid;

const INDEX: &str = "vivarium/cages/library.json";
const NAMES: [[&str; 2]; 3] = [
    ["Sand and driftwood", "砂地・流木"],
    ["Pond and basking bank", "浅瀬・陸場"],
    ["Skulls and cork", "頭骨とコルク"],
];
pub(super) fn layout(id: u64) -> PathBuf {
    PathBuf::from(format!("vivarium/cages/{id}.toml"))
}
fn preset(n: u64) -> Uuid {
    Uuid::from_u128(0x891c1a779bcc49a781cd000000000000 + u128::from(n))
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct SavedCage {
    // A null name identifies an untranslated preset title.
    pub name: Option<String>,
    pub habitat: Habitat,
    pub width: u32,
    pub height: u32,
    pub back: BackConfig,
    pub layout: AssemblyConfig,
}

impl SavedCage {
    pub fn parse(value: &Value, assets: &BTreeSet<String>) -> io::Result<Self> {
        let cage: Self = serde_json::from_value(value.clone())?;
        let cfg = &cage.layout;
        let known_back = |id: &str| v::backdrops::ALL.iter().any(|b| b.id == id);
        if !(v::MIN_LOGICAL_W..=v::MAX_LOGICAL_W).contains(&cage.width)
            || !(v::MIN_LOGICAL_H..=v::MAX_LOGICAL_H).contains(&cage.height)
            || cage
                .name
                .as_ref()
                .is_some_and(|s| s.trim().is_empty() || s.chars().count() > 80)
            || !known_back(&cage.back.image)
            || cfg.background.as_deref().is_some_and(|id| !known_back(id))
            || cfg
                .substrate
                .as_ref()
                .is_some_and(|id| !assets.contains(id))
            || !((0.0..=1.0).contains(&cage.back.opacity)
                && (0.0..=4000.).contains(&cfg.water.depth_px))
            || cfg
                .water
                .span
                .is_some_and(|[a, b]| !(0.0..=1.0).contains(&a) || !(a..=1.0).contains(&b))
            || cfg.bank.as_ref().is_some_and(|b| {
                !(0.0..=1.0).contains(&b.start_fraction)
                    || !(b.start_fraction..=1.0).contains(&b.crest_fraction)
                    || b.sand_ramp.as_ref().is_some_and(|s| {
                        !s.valid() || s.required_width() > v::inner_rect(cage.width, cage.height).w as f64 + 1e-6
                    })
                    || b.rise_px > 4096
                    || b.sand_px.is_some_and(|px| px > 4096)
            })
            || cfg.basking_offset.is_some_and(|p| p.abs() > 8192.)
            || cfg.instances.len() > 512
            || cfg.instances.iter().filter(|i| i.part == "basking_lamp").count() > v::layout::MAX_LAMPS
            || cfg.instances.iter().any(|i| {
                !assets.contains(&i.part)
                    || !(0.5..=1.5).contains(&i.scale)
                    || i.x.abs() > 8192.
                    || i.y.abs() > 8192.
                    || [i.center_fraction, i.turtle_landing]
                        .into_iter()
                        .flatten()
                        .any(|n| !(0.0..=1.0).contains(&n))
                    || i.watts > 100
                    || (i.part != "basking_lamp" && i.watts != v::layout::DEFAULT_WATTS)
                    || !(v::layout::BEAM_MIN..=v::layout::BEAM_MAX).contains(&i.beam_deg)
                    || (i.part != "basking_lamp" && i.beam_deg != v::layout::BEAM_DEFAULT)
                    || i.angle_deg.abs() > 180.
            })
        {
            return Err(invalid(
                "Unsupported cage dimensions, artwork, or placement",
            ));
        }
        Ok(cage)
    }
    pub fn default_preset(&self, key: &str) -> bool {
        let (index, width) = match self.habitat {
            Habitat::Dry => (1, 90),
            Habitat::Pond => (2, 120),
            Habitat::Shelters => (3, 60),
            Habitat::Branches => return false,
        };
        key == format!("cage/{}", preset(index))
            && self.name.is_none()
            && self.width == v::habitat::logical_width(width)
            && self.height == v::habitat::logical_width(45)
            && serde_json::to_value(&self.back).ok()
                == serde_json::to_value(BackConfig::default()).ok()
            && toml::from_str::<AssemblyConfig>(self.habitat.builtin())
                .is_ok_and(|a| a == self.layout)
    }
}

pub(super) fn snapshot(root: &Path, files: &mut Files, map: &mut Bindings) -> io::Result<Snapshot> {
    let lib: Library = serde_json::from_str(&files.required(root, Path::new(INDEX))?)?;
    let mut snap = Snapshot {
        records: Default::default(),
        active: String::new(),
    };
    let mut ids = Vec::new();
    for c in lib.cages {
        let key = bind(
            map,
            "cage",
            &c.id.to_string(),
            (1..=3).contains(&c.id).then(|| preset(c.id)),
        );
        let native_title =
            (1..=3).contains(&c.id) && NAMES[c.id as usize - 1].contains(&c.name.as_str());
        if c.id == lib.active {
            snap.active.clone_from(&key);
        }
        let definition = SavedCage {
            name: (!native_title).then_some(c.name),
            habitat: c.habitat,
            width: c.width,
            height: c.height,
            back: c.back,
            layout: toml::from_str(&files.required(root, &layout(c.id))?)
                .map_err(io::Error::other)?,
        };
        ids.push(key.clone());
        snap.records.insert(key, serde_json::to_value(definition)?);
    }
    snap.records.insert("order/cages".into(), json!(ids));
    Ok(snap)
}

pub(super) fn apply(
    root: &Path,
    files: &mut Files,
    map: &mut Bindings,
    key: &str,
    value: Option<&Value>,
    assets: &BTreeSet<String>,
    ja: bool,
) -> io::Result<()> {
    let mut lib: Library = serde_json::from_str(&files.required(root, Path::new(INDEX))?)?;
    if key == "order/cages" {
        let keys = serde_json::from_value::<Vec<String>>(value.cloned().unwrap_or(Value::Null))?;
        order(&mut lib.cages, &keys, map, |c| c.id.to_string());
    } else if let Some(value) = value {
        let cage = SavedCage::parse(value, assets)?;
        let id = match map.get(key) {
            Some(local) => local.parse().map_err(io::Error::other)?,
            None => {
                let next = lib
                    .cages
                    .iter()
                    .map(|c| c.id)
                    .max()
                    .unwrap_or(3)
                    .max(3)
                    .checked_add(1)
                    .ok_or_else(|| invalid("Cage ID exhausted"))?;
                map.insert(key.into(), next.to_string());
                next
            }
        };
        let name = cage.name.unwrap_or_else(|| {
            let i = match cage.habitat {
                Habitat::Branches => return ["Climbing branches", "樹上のすみか"][ja as usize].into(),
                Habitat::Dry => 0,
                Habitat::Pond => 1,
                Habitat::Shelters => 2,
            };
            NAMES[i][ja as usize].into()
        });
        let target = Cage {
            id,
            name,
            habitat: cage.habitat,
            width: cage.width,
            height: cage.height,
            back: cage.back,
        };
        if let Some(existing) = lib.cages.iter_mut().find(|c| c.id == id) {
            *existing = target;
        } else {
            lib.cages.push(target);
        }
        files.set(
            root,
            &layout(id),
            Some(toml::to_string_pretty(&cage.layout).map_err(io::Error::other)?),
        )?;
    } else if let Some(id) = map.get(key).and_then(|s| s.parse::<u64>().ok()) {
        if lib.active == id {
            return Err(invalid("Select another cage before removing this cage"));
        }
        lib.cages.retain(|c| c.id != id);
        files.set(root, &layout(id), None)?;
        map.remove(key);
    }
    files.set(
        root,
        Path::new(INDEX),
        Some(serde_json::to_string_pretty(&lib)?),
    )
}
