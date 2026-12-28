//! Profile adjustments in hundredths. Missing axes are distinct from explicit zeros.
use crate::vivarium::personality::Traits;
use serde::{Deserialize, Serialize};

mod generation;
pub(crate) use generation::{FIELDS, initial_offsets};

#[derive(Clone, Copy, Debug, Default, Deserialize, Serialize, PartialEq, Eq)]
pub(crate) struct Offsets {
    #[serde(default, deserialize_with = "read_offset")]
    activity_offset: Option<i8>,
    #[serde(default, deserialize_with = "read_offset")]
    curiosity_offset: Option<i8>,
    #[serde(default, deserialize_with = "read_offset")]
    boldness_offset: Option<i8>,
    #[serde(default, deserialize_with = "read_offset")]
    agility_offset: Option<i8>,
}

// Settings may write whole numbers as floats. Ignore invalid axes independently.
fn read_offset<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Option<i8>, D::Error> {
    let value = toml::Value::deserialize(d)?;
    let number = value
        .as_float()
        .or_else(|| value.as_integer().map(|i| i as f64));
    Ok(number.and_then(valid_offset))
}

pub(crate) fn valid_offset(n: f64) -> Option<i8> {
    ((-20.0..=20.0).contains(&n) && n.fract() == 0.0).then_some(n as i8)
}

impl Offsets {
    pub fn complete(self) -> bool {
        self.activity_offset.is_some()
            && self.curiosity_offset.is_some()
            && self.boldness_offset.is_some()
            && self.agility_offset.is_some()
    }

    pub fn anonymous(rng: &mut impl rand::Rng) -> Traits {
        let [activity, curiosity, boldness, agility] = generation::random_offsets(rng);
        Self {
            activity_offset: Some(activity),
            curiosity_offset: Some(curiosity),
            boldness_offset: Some(boldness),
            agility_offset: Some(agility),
        }
        .traits()
    }

    /// Derive the same missing axes on retry, even if only some were saved.
    pub fn initialize(&mut self, defaults: [i8; 4], row: &mut toml_edit::Item) {
        let slots = [
            &mut self.activity_offset,
            &mut self.curiosity_offset,
            &mut self.boldness_offset,
            &mut self.agility_offset,
        ];
        for ((key, offset), value) in FIELDS.into_iter().zip(slots).zip(defaults) {
            if offset.is_none() {
                *offset = Some(value);
                row[key] = toml_edit::value(i64::from(value));
            }
        }
    }

    pub fn traits(self) -> Traits {
        let units = |n: Option<i8>| f64::from(n.unwrap_or_default()) / 100.0;
        Traits {
            activity: units(self.activity_offset),
            curiosity: units(self.curiosity_offset),
            boldness: units(self.boldness_offset),
            agility: units(self.agility_offset),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rand::{SeedableRng, rngs::SmallRng};

    #[test]
    fn named_and_anonymous_populations_stay_centered_and_within_bounds() {
        let mut rng = SmallRng::seed_from_u64(1937);
        for species in ["bearded_dragon", "pond_turtle", "leopard_gecko"] {
            let mut sums = [0.; 8];
            for id in 0..10_000 {
                let named = initial_offsets(species, &id.to_string()).map(|n| f64::from(n) / 100.);
                let pet = Offsets::anonymous(&mut rng);
                let anonymous = [pet.activity, pet.curiosity, pet.boldness, pet.agility];
                for (sum, value) in sums.iter_mut().zip(named.into_iter().chain(anonymous)) {
                    assert!((-0.15..=0.15).contains(&value));
                    *sum += value;
                }
            }
            for sum in sums {
                assert!((sum / 10_000.).abs() < 0.003);
            }
        }
    }
}
