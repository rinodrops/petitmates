//! Only a signed stable release for the running binary's target can become an offer.
use base64::{Engine, engine::general_purpose::STANDARD};
use ed25519_dalek::{Signature, VerifyingKey};
use serde::Deserialize;
use std::time::Duration;

pub(super) const ORIGIN: &str = "https://github.com/rinodrops/petitmates/releases";
pub(super) const CURRENT: &str = env!("CARGO_PKG_VERSION");
const KEY: Option<&str> = option_env!("PM_UPDATE_PUBLIC_KEY");
pub(super) fn enabled() -> bool {
    KEY.is_some_and(|k| !k.is_empty())
}

#[derive(Deserialize)]
struct Envelope {
    payload: String,
    signature: String,
}

#[derive(Deserialize, Debug, Clone)]
pub(super) struct Release {
    pub version: String,
    pub target: String,
    pub file: String,
    pub notes: String,
    #[serde(default)]
    pub notes_ja: String,
    pub sha256: String,
    pub size: u64,
}

pub(super) fn target() -> String {
    format!(
        "{}-{}",
        if cfg!(windows) { "windows" } else { "darwin" },
        if cfg!(target_arch = "aarch64") {
            "arm64"
        } else {
            "x86_64"
        }
    )
}

fn version(s: &str) -> Option<[u32; 3]> {
    let mut parts = s.split('.');
    let mut values = [0; 3];
    for v in &mut values {
        let x = parts.next()?;
        *v = x.parse().ok()?;
        if v.to_string() != x {
            return None;
        }
    }
    parts.next().is_none().then_some(values)
}

fn verify(
    bytes: &[u8],
    key: &str,
    platform: &str,
    current: &str,
) -> Result<Option<Release>, String> {
    let decode = |text: &str| STANDARD.decode(text).map_err(|e| e.to_string());
    let envelope: Envelope = serde_json::from_slice(bytes).map_err(|e| e.to_string())?;
    let payload = decode(&envelope.payload)?;
    let public =
        VerifyingKey::from_bytes(&decode(key)?.try_into().map_err(|_| "invalid key length")?)
            .map_err(|e| e.to_string())?;
    let signature =
        Signature::from_slice(&decode(&envelope.signature)?).map_err(|e| e.to_string())?;
    public
        .verify_strict(&payload, &signature)
        .map_err(|e| e.to_string())?;
    let release: Release = serde_json::from_slice(&payload).map_err(|e| e.to_string())?;
    let v = &release.version;
    let candidate = version(v).ok_or("not a stable version")?;
    let expected = match platform {
        "windows-x86_64" => format!("PetitMates-{v}-win-x64-full.nupkg"),
        "windows-arm64" => format!("PetitMates-{v}-win-arm64-full.nupkg"),
        "darwin-arm64" | "darwin-x86_64" => format!("Petit-Mates-v{v}-{platform}.zip"),
        _ => return Err("unsupported target".into()),
    };
    if release.target != platform
        || release.file != expected
        || release.size == 0
        || release.size > 512 * 1024 * 1024
        || release.sha256.len() != 64
        || !release.sha256.bytes().all(|c| c.is_ascii_hexdigit())
        || release.notes.contains('\0')
        || release.notes_ja.contains('\0')
    {
        return Err("unexpected update metadata".into());
    }
    Ok((candidate > version(current).ok_or("invalid running version")?).then_some(release))
}

pub(super) fn cached() -> Option<Release> {
    let path = crate::user_config::app_support_dir()?.join("update-offer.json");
    if path.metadata().ok()?.len() > 65536 {
        return None;
    }
    verify(&std::fs::read(path).ok()?, KEY?, &target(), CURRENT)
        .ok()
        .flatten()
}

pub(super) fn check() -> Result<Option<Release>, String> {
    let target = target();
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .https_only(true)
        .timeout_connect(Some(Duration::from_secs(10)))
        .timeout_global(Some(Duration::from_secs(30)))
        .build()
        .into();
    let bytes = agent
        .get(format!("{ORIGIN}/latest/download/update-{target}.json"))
        .call()
        .and_then(|mut r| r.body_mut().with_config().limit(65536).read_to_vec())
        .map_err(|e| e.to_string())?;
    let offer = verify(&bytes, KEY.ok_or("no public key")?, &target, CURRENT)?;
    if let Some(root) = crate::user_config::app_support_dir() {
        let _ = crate::storage::atomic_write(&root.join("update-offer.json"), &bytes);
    }
    Ok(offer)
}

#[cfg(test)]
mod tests {
    use super::*;
    use ed25519_dalek::{Signer, SigningKey};
    #[test]
    fn signed_offers_are_bound_to_platform_file_and_stable_version() {
        let key = SigningKey::from_bytes(&[7; 32]);
        let public = STANDARD.encode(key.verifying_key().as_bytes());
        let sign = |v: &str, file: &str| {
            let msg=serde_json::to_vec(&serde_json::json!({"target":"windows-arm64","version":v,"file":file,"notes":"test","size":100,"sha256":"a".repeat(64)})).unwrap();
            serde_json::to_vec(&serde_json::json!({"payload":STANDARD.encode(&msg),"signature":STANDARD.encode(key.sign(&msg).to_bytes())})).unwrap()
        };
        let file = "PetitMates-2.0.10-win-arm64-full.nupkg";
        let good = sign("2.0.10", file);
        let check = |data: &[u8]| verify(data, &public, "windows-arm64", "2.0.9");
        assert!(check(&good).unwrap().is_some());
        for current in ["2.0.10", "2.1.0"] {
            assert!(
                verify(&good, &public, "windows-arm64", current)
                    .unwrap()
                    .is_none()
            )
        }
        assert!(verify(&good, &public, "windows-x86_64", "2.0.9").is_err());
        assert!(check(&sign("2.0.11-beta", file)).is_err());
        assert!(check(&sign("2.0.10", "../other.exe")).is_err());
        assert!(check(&good[..20]).is_err());
        let mut bad = good.clone();
        bad[32] ^= 1;
        assert!(check(&bad).is_err());
    }
}
