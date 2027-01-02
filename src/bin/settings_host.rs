//! Settings window with live previews of the selected individual.

#![cfg_attr(target_os = "windows", windows_subsystem = "windows")]

#[path = "../coat.rs"]
mod coat;
#[path = "../coat_mask.rs"]
mod coat_mask;
#[path = "../coat_palette.rs"]
mod coat_palette;
#[path = "../pet_traits/generation.rs"]
mod generation;

use std::collections::HashMap;

use coat_mask::TintPreview;

fn personality_edits(draft: &settings::RecordDraft) -> Vec<(String, settings::RecordValue)> {
    let Some((species, _)) = draft
        .record
        .strip_prefix("pets.")
        .and_then(|path| path.split_once('['))
    else {
        return Vec::new();
    };
    let offsets = match draft.callback.as_str() {
        "initialize_personality" => generation::initial_offsets(species, &draft.id),
        "randomize_personality" => generation::random_offsets(&mut rand::rng()),
        "restore_personality" => [0; 4],
        _ => return Vec::new(),
    };
    generation::FIELDS
        .into_iter()
        .zip(offsets)
        .map(|(key, value)| {
            (
                key.to_owned(),
                settings::RecordValue::Number(f64::from(value)),
            )
        })
        .collect()
}

#[path = "../settings_channel.rs"]
mod settings_channel;

fn save_handler() -> Option<settings::SaveHandler> {
    use settings_channel::*;
    use std::sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
    };
    let session = std::env::var(SESSION).ok()?;
    let sequence = AtomicU64::new(1);
    Some(Arc::new(move |base, draft| {
        let id = sequence.fetch_add(1, Ordering::Relaxed);
        let disconnected = || {
            "Save unconfirmed. Reopen Settings from Petit Mates and check the saved values.\n保存結果を確認できません。Petit Matesから設定を開き直し、保存内容を確認してください。".to_owned()
        };
        let request = Request {
            session: session.clone(),
            id,
            base: base.into(),
            draft: draft.into(),
        };
        send(&mut std::io::stdout().lock(), &request).map_err(|_| disconnected())?;
        let reply: Response = read(&mut std::io::stdin().lock()).map_err(|_| disconnected())?;
        if reply.session != session || reply.id != id {
            return Err(disconnected());
        }
        reply.result.map(|document| settings::Saved {
            document,
            pending: reply.pending,
        })
    }))
}

fn main() {
    settings::set_record_hook(personality_edits);
    settings::set_legacy_color_resolver(coat::legacy_editor_color);
    let mut previews = HashMap::new();
    settings::set_on_change(move |change| {
        if change.callback != "pet_preview" {
            return None;
        }
        let value = |key: &str| {
            change
                .values
                .iter()
                .find(|(name, _)| name == key)
                .map(|(_, value)| value.as_str())
        };
        let hue = |key| value(key).and_then(|value| value.parse().ok());
        let (species, bytes, coat) = if change.record.starts_with("pets.pond_turtle[") {
            (
                "pond_turtle",
                &include_bytes!("../../assets/pond_turtle/sprite/s-stand.png")[..],
                Some(coat_palette::turtle(
                    value("shell_color"),
                    hue("shell_hue"),
                    value("skin_color"),
                    hue("skin_hue"),
                )),
            )
        } else if change.record.starts_with("pets.leopard_gecko[") {
            (
                "leopard_gecko",
                &include_bytes!("../../assets/leopard_gecko/sprite/s-stand.png")[..],
                None,
            )
        } else {
            (
                "bearded_dragon",
                &include_bytes!("../../assets/bearded_dragon/sprite/s-stand.png")[..],
                Some(coat_palette::dragon(value("body_color"), hue("hue"))),
            )
        };
        if !previews.contains_key(species) {
            previews.insert(species, TintPreview::new(bytes, coat)?);
        }
        let image = previews.get(species)?.render(coat);
        let (width, height) = image.dimensions();
        Some(settings::Preview {
            rgba: image.into_raw(),
            width: width as usize,
            height: height as usize,
        })
    });
    if settings::run_with_save_handler(None, save_handler()).is_err() {
        std::process::exit(1);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use settings::{RecordDraft, RecordValue::Number};

    #[test]
    fn profiles_share_generation_and_only_edit_the_four_offsets() {
        for species in ["bearded_dragon", "pond_turtle", "leopard_gecko"] {
            let mut draft = RecordDraft {
                callback: "initialize_personality".into(),
                record: format!("pets.{species}[1]"),
                id: "profile-42".into(),
                values: vec![
                    ("name".into(), "Pip".into()),
                    ("skin_color".into(), "moss".into()),
                ],
            };
            let expected = |offsets: [i8; 4]| {
                generation::FIELDS
                    .into_iter()
                    .zip(offsets)
                    .map(|(key, value)| (key.to_owned(), Number(f64::from(value))))
                    .collect::<Vec<_>>()
            };
            let initial = expected(generation::initial_offsets(species, &draft.id));
            assert_eq!(personality_edits(&draft), initial);
            draft.record = format!("pets.{species}[0]");
            draft.values[0].1 = "Momo".into();
            assert_eq!(personality_edits(&draft), initial);
            draft.callback = "randomize_personality".into();
            let edits = personality_edits(&draft);
            assert_eq!(edits.len(), 4);
            for ((name, value), key) in edits.into_iter().zip(generation::FIELDS) {
                assert_eq!(key, name);
                assert!(
                    matches!(value, Number(n) if n.fract() == 0.0 && (-15.0..=15.0).contains(&n))
                );
            }
            draft.callback = "restore_personality".into();
            assert_eq!(personality_edits(&draft), expected([0; 4]));
            draft.callback = "pet_preview".into();
            assert!(personality_edits(&draft).is_empty());
        }
    }

    #[test]
    fn every_pet_editor_has_bilingual_actions_and_centered_sliders() {
        let schema: toml::Value = toml::from_str(include_str!("../../schema.toml")).unwrap();
        assert_eq!(schema["save_button"].as_str(), Some("show"));
        let pets = schema["tabs"]
            .as_array()
            .unwrap()
            .iter()
            .find(|tab| tab["id"].as_str() == Some("pets"))
            .unwrap();
        let lists: Vec<_> = pets["fields"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|field| field["widget"].as_str() == Some("record_list"))
            .collect();
        assert_eq!(lists.len(), 3);
        for list in lists {
            assert_eq!(list["on_add"].as_str(), Some("initialize_personality"));
            assert_eq!(list["on_change"].as_str(), Some("pet_preview"));
            assert_eq!(list["record_id_key"].as_str(), Some("id"));
            let actions = list["record_actions"].as_array().unwrap();
            assert_eq!(actions.len(), 2);
            for (action, callback) in actions
                .iter()
                .zip(["randomize_personality", "restore_personality"])
            {
                assert_eq!(action["callback"].as_str(), Some(callback));
                for lang in ["en", "ja"] {
                    assert!(!action["label"][lang].as_str().unwrap().is_empty());
                    assert!(list["hint"][lang].as_str().unwrap().contains('0'));
                }
            }
            let items = list["item_fields"].as_array().unwrap();
            for key in generation::FIELDS {
                let item = items
                    .iter()
                    .find(|item| item["key"].as_str() == Some(key))
                    .unwrap();
                assert_eq!(item["widget"].as_str(), Some("slider"));
                for (attr, n) in [("min", -20), ("max", 20), ("step", 1), ("initial", 0)] {
                    assert_eq!(item[attr].as_integer(), Some(n));
                }
                assert_eq!(item["reset"].as_bool(), Some(true));
                for lang in ["en", "ja"] {
                    assert!(!item["label"][lang].as_str().unwrap().is_empty());
                    assert!(!item["hint"][lang].as_str().unwrap().is_empty());
                }
            }
        }
    }
}
