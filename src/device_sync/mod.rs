//! Versioned records exchanged through a user-selected, externally replicated folder.
mod cages;
mod desktop;
mod exchange;
mod format;
mod local;
mod profile_traits;
mod profiles;
mod reconcile;
mod settings;
#[cfg(test)]
mod tests;
pub(crate) use desktop::Desktop;
pub(crate) use reconcile::profile_bindings;

#[derive(Clone, Debug, Default, PartialEq, serde::Deserialize, serde::Serialize)]
#[serde(default)]
pub(crate) struct Config {
    pub enabled: bool,
    pub folder: std::path::PathBuf,
}
