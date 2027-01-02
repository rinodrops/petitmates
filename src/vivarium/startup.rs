//! Only startup pets have remembered affiliations. Free Roam positions remain ephemeral.
use super::{Affiliation, CageLayout, VivariumConfig, habitat, layout::BankSpec};
use std::{collections::BTreeMap, fs, io, path::PathBuf};

#[derive(Default)]
pub struct History(BTreeMap<String, Affiliation>);

fn path() -> io::Result<PathBuf> {
    Ok(crate::user_config::app_support_dir()
        .ok_or_else(|| io::Error::other("No application data directory"))?
        .join("startup-pets.json"))
}

impl History {
    fn read(path: &std::path::Path) -> io::Result<Self> {
        match fs::read(path) {
            Ok(bytes) => Ok(Self(serde_json::from_slice(&bytes)?)),
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(Self::default()),
            Err(e) => Err(e),
        }
    }

    pub fn load() -> Self {
        path().and_then(|p| Self::read(&p)).unwrap_or_else(|e| {
            eprintln!("Cannot read startup pet placements: {e}");
            Self::default()
        })
    }

    fn wants_cage(
        &self,
        key: Option<&str>,
        species: &str,
        cfg: &VivariumConfig,
        cage: &CageLayout,
    ) -> bool {
        if cfg.restore_startup_placement {
            if let Some(saved) = key.and_then(|k| self.0.get(k)) {
                return *saved == Affiliation::Vivarium;
            }
        }
        match cfg.habitat {
            habitat::Habitat::Branches => true,
            habitat::Habitat::Dry => species != "pond_turtle",
            habitat::Habitat::Shelters => species == "leopard_gecko",
            habitat::Habitat::Pond => {
                species == "pond_turtle" || (species == "bearded_dragon" && cage.bank.is_some())
            }
        }
    }

    pub fn startup_foot(
        &self,
        key: Option<&str>,
        species: &str,
        cfg: &VivariumConfig,
        cage: &CageLayout,
        bank: Option<&BankSpec>,
    ) -> Option<(f64, f64)> {
        if !self.wants_cage(key, species, cfg, cage) {
            remember(key, Affiliation::Desktop);
            return None;
        }
        let foot = foothold(species, cfg, cage, bank);
        if foot.is_none() {
            fallback(key);
        }
        foot
    }
}

pub fn foothold(
    species: &str,
    cfg: &VivariumConfig,
    cage: &CageLayout,
    bank: Option<&BankSpec>,
) -> Option<(f64, f64)> {
    if species == "pond_turtle" && bank.is_some_and(|b| b.sand_ramp.is_some())
        && let Some(rest) = cage.pool_rest_x
    {
        return habitat::foothold(cage, species, rest);
    }
    let fraction = if species == "pond_turtle" {
        0.30
    } else if cfg.habitat == habitat::Habitat::Pond && cage.bank.is_some() {
        0.82
    } else if cfg.habitat == habitat::Habitat::Shelters {
        0.34
    } else {
        0.55
    };
    let fraction = bank.map_or(fraction, |b| b.from_pool_side(fraction));
    habitat::foothold(
        cage,
        species,
        cage.inner.x as f64 + cage.inner.w as f64 * fraction,
    )
}

/// Called by the save worker. Keep placement for every other startup pet.
pub(crate) fn forget(root: &std::path::Path, keys: &[String]) -> io::Result<()> {
    let path = root.join("startup-pets.json");
    if keys.is_empty() || !path.exists() { return Ok(()); }
    let lock = fs::OpenOptions::new().create(true).truncate(false).write(true)
        .open(path.with_extension("lock"))?;
    lock.lock()?;
    let mut history = History::read(&path)?;
    let count = history.0.len();
    history.0.retain(|key, _| !keys.contains(key));
    if history.0.len() != count {
        crate::storage::atomic_write(&path, &serde_json::to_vec_pretty(&history.0)?)?;
    }
    Ok(())
}

pub fn remember(key: Option<&str>, placement: Affiliation) {
    record(key, placement, false);
}

/// A hidden cage or missing foothold is temporary for an existing resident.
pub fn fallback(key: Option<&str>) {
    record(key, Affiliation::Desktop, true);
}

fn record(key: Option<&str>, placement: Affiliation, only_new: bool) {
    let Some(key) = key else { return };
    let result = path().and_then(|path| {
        let lock = fs::OpenOptions::new()
            .create(true)
            .truncate(false)
            .write(true)
            .open(path.with_extension("lock"))?;
        lock.lock()?;
        let mut history = History::read(&path)?;
        if only_new && history.0.contains_key(key) {
            return Ok(());
        }
        if history.0.insert(key.to_owned(), placement) != Some(placement) {
            crate::storage::atomic_write(&path, &serde_json::to_vec_pretty(&history.0)?)?;
        }
        Ok(())
    });
    if let Err(e) = result {
        eprintln!("Cannot remember startup pet placement: {e}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::vivarium::{LayoutLoader, inner_rect};

    #[test]
    fn remembered_individuals_override_automatic_species_placement() {
        let mut cfg = VivariumConfig {
            habitat: habitat::Habitat::Pond,
            ..Default::default()
        };
        let mut loader = LayoutLoader::preset(cfg.habitat);
        let cage = loader.cage(inner_rect(cfg.logical_w, cfg.logical_h));
        let history = History(BTreeMap::from([
            ("a".into(), Affiliation::Vivarium),
            ("b".into(), Affiliation::Desktop),
        ]));
        assert!(!history.wants_cage(Some("a"), "leopard_gecko", &cfg, &cage));
        assert!(history.wants_cage(Some("b"), "pond_turtle", &cfg, &cage));
        cfg.restore_startup_placement = true;
        assert!(history.wants_cage(Some("a"), "leopard_gecko", &cfg, &cage));
        assert!(!history.wants_cage(Some("b"), "pond_turtle", &cfg, &cage));
        assert!(history.wants_cage(Some("new"), "pond_turtle", &cfg, &cage));
    }
}
