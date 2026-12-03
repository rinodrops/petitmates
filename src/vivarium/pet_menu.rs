//! Labels and identities shared by the native pet menus.
use std::sync::atomic::{AtomicUsize, Ordering};

pub fn new_id() -> usize {
    static NEXT: AtomicUsize = AtomicUsize::new(1);
    NEXT.fetch_add(1, Ordering::Relaxed)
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
        (false, false) => "Move into the Cage",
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
