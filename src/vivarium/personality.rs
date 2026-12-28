//! Species tuning is relative to the routines shipped in v2.1.0.

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct Traits {
    pub activity: f64,
    pub curiosity: f64,
    pub boldness: f64,
    pub agility: f64,
}

impl Traits {
    /// These anchors are independent of the author's editable species defaults.
    pub fn reference(species: &str) -> Self {
        let (activity, curiosity, boldness, agility) = match species {
            "bearded_dragon" => (0.50, 0.50, 0.65, 0.65),
            "pond_turtle" => (0.30, 0.35, 0.40, 0.35),
            "leopard_gecko" => (0.65, 0.75, 0.30, 0.60),
            _ => (0.5, 0.5, 0.5, 0.5),
        };
        Self {
            activity,
            curiosity,
            boldness,
            agility,
        }
    }

    /// Invalid fields must not discard other traits, Free Roam settings or triggers.
    pub fn overlay(&mut self, section: Option<&toml::Value>) {
        let Some(table) = section.and_then(toml::Value::as_table) else {
            return;
        };
        for (key, field) in [
            ("activity", &mut self.activity),
            ("curiosity", &mut self.curiosity),
            ("boldness", &mut self.boldness),
            ("agility", &mut self.agility),
        ] {
            if let Some(v) = table.get(key)
                && let Some(n) = v.as_float().or_else(|| v.as_integer().map(|i| i as f64))
                && (0.0..=1.0).contains(&n)
            {
                *field = n;
            }
        }
    }

    pub fn effects(self, species: &str, individual: Self) -> Effects {
        let reference = Self::reference(species);
        let delta = |setting: f64, offset: f64, anchor: f64| {
            ((setting + offset).clamp(0., 1.) - anchor).clamp(-0.2, 0.2)
        };
        Effects {
            activity: delta(self.activity, individual.activity, reference.activity),
            curiosity: delta(self.curiosity, individual.curiosity, reference.curiosity),
            boldness: delta(self.boldness, individual.boldness, reference.boldness),
            agility: delta(self.agility, individual.agility, reference.agility),
        }
    }
}

/// Bounded differences, cached at load time. Zero preserves the original behavior.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct Effects {
    activity: f64,
    pub curiosity: f64,
    boldness: f64,
    agility: f64,
}

impl Effects {
    pub fn rest(self) -> f64 {
        1.0 - 0.5 * self.activity
    }
    pub fn exposed(self) -> f64 {
        1.0 + 0.5 * self.boldness
    }
    pub fn pace(self) -> f64 {
        1.0 + 0.4 * self.agility
    }
}
