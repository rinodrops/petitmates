//! Labels and identities shared by the native pet menus.
use std::sync::atomic::{AtomicUsize, Ordering};

pub fn new_id() -> usize {
    static NEXT: AtomicUsize = AtomicUsize::new(1);
    NEXT.fetch_add(1, Ordering::Relaxed)
}

pub fn group_titles(japanese: bool) -> [&'static str; 2] {
    if japanese {
        ["全員をケージへ", "全員をデスクトップへ"]
    } else {
        ["Move All to Vivarium", "Return All to Free Roam"]
    }
}

pub fn sections(ja: bool) -> [&'static str; 2] {
    if ja {
        ["ペット", "ケージ"]
    } else {
        ["Pets", "Vivarium"]
    }
}

pub fn vivarium_titles(ja: bool) -> [&'static str; 2] {
    if ja {
        ["ケージを表示", "ケージ一覧…"]
    } else {
        ["Show Vivarium", "Vivarium Library…"]
    }
}

/// Resolve again after a modal dialog. A list index can refer to a different pet by then.
pub fn removal_index<T>(pets: &[T], id: usize, key: impl Fn(&T) -> usize) -> Option<usize> {
    if pets.len() <= 1 {
        return None;
    }
    pets.iter().position(|pet| key(pet) == id)
}

pub const SPECIES: [&str; 3] = ["bearded_dragon", "pond_turtle", "leopard_gecko"];

pub fn species_name(species: &str, ja: bool) -> &str {
    match (species, ja) {
        ("bearded_dragon", true) => "フトアゴ",
        ("pond_turtle", true) => "クサガメ",
        ("leopard_gecko", true) => "レオパ",
        ("bearded_dragon", false) => "Bearded Dragon",
        ("pond_turtle", false) => "Pond Turtle",
        ("leopard_gecko", false) => "Leopard Gecko",
        _ => species,
    }
}

pub fn name<'a>(given: Option<&'a str>, species: &'a str, ja: bool) -> &'a str {
    given
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| species_name(species, ja))
}

pub fn add_label(species: &str, ja: bool) -> String {
    let name = species_name(species, ja);
    if ja {
        format!("{name}を追加")
    } else {
        format!("Add {name}")
    }
}

pub fn move_label(resident: bool, ja: bool) -> &'static str {
    match (resident, ja) {
        (true, true) => "デスクトップに出す",
        (false, true) => "ケージに入れる",
        (true, false) => "Return to Free Roam",
        (false, false) => "Move to Vivarium",
    }
}

pub fn remove_label(ja: bool) -> &'static str {
    if ja {
        "このキャラクターを削除…"
    } else {
        "Remove This Character…"
    }
}

pub fn confirmation(name: &str, ja: bool) -> (String, &'static str) {
    if ja {
        (
            format!("「{name}」を削除しますか？"),
            "起動時のペット設定は保持されます。",
        )
    } else {
        (
            format!("Remove {name}?"),
            "Your startup pet settings will be kept.",
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::vivarium::{LayoutLoader, VivariumConfig, habitat, inner_rect};

    #[test]
    fn removal_follows_the_individual_across_list_changes_and_protects_the_last_pet() {
        let a = new_id();
        let b = new_id();
        let c = new_id();
        let resolve = |pets: &[usize]| removal_index(pets, b, |id| *id);
        assert_eq!(resolve(&[a, b, c]), Some(1));
        assert_eq!(resolve(&[b, c]), Some(0));
        assert_eq!(resolve(&[a, c]), None);
        assert_eq!(resolve(&[b]), None);
    }

    #[test]
    fn menu_names_and_destinations_follow_language_and_residency() {
        assert_eq!(name(Some("A & B"), "pond_turtle", true), "A & B");
        assert_eq!(name(Some("  "), "leopard_gecko", true), "レオパ");
        assert_eq!(name(None, "pond_turtle", false), "Pond Turtle");
        assert_eq!(move_label(false, false), "Move to Vivarium");
        assert_eq!(move_label(true, false), "Return to Free Roam");
        assert_eq!(move_label(false, true), "ケージに入れる");
        assert_eq!(move_label(true, true), "デスクトップに出す");
    }

    #[test]
    fn explicit_entry_uses_available_footing_even_for_a_gecko_in_the_pond() {
        let cfg = VivariumConfig {
            habitat: habitat::Habitat::Pond,
            logical_w: habitat::logical_width(120),
            ..Default::default()
        };
        let mut layout = LayoutLoader::preset(cfg.habitat);
        let (x, y) = layout.menu_foot(&cfg, "leopard_gecko").unwrap();
        let cage = layout.cage(inner_rect(cfg.logical_w, cfg.logical_h));
        assert!(cage.depth_at(x, y) <= 1.);
        let mut flooded = LayoutLoader::preset(cfg.habitat);
        flooded.current.water.span = None;
        flooded.current.water.depth_px = cfg.logical_h as f64;
        flooded.current.bank = None;
        assert!(flooded.menu_foot(&cfg, "leopard_gecko").is_none());
        assert!(flooded.menu_foot(&cfg, "bearded_dragon").is_none());
        assert!(flooded.menu_foot(&cfg, "pond_turtle").is_some());
    }
}
