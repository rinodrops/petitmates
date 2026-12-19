pub struct Backdrop {
    pub id: &'static str,
    pub ja: &'static str,
    pub en: &'static str,
    pub jpeg: Option<&'static [u8]>,
}

pub static ALL: &[Backdrop] = &[
    Backdrop {
        id: "",
        ja: "透明",
        en: "Transparent",
        jpeg: None,
    },
    Backdrop {
        id: "sandstone_wall",
        ja: "砂岩の岩場",
        en: "Sandstone cliffs",
        jpeg: Some(include_bytes!(
            "../../assets/vivarium/backgrounds/sandstone_wall.jpg"
        )),
    },
    Backdrop {
        id: "forest_floor",
        ja: "木漏れ日の林床",
        en: "Forest floor",
        jpeg: Some(include_bytes!(
            "../../assets/vivarium/backgrounds/forest_floor.jpg"
        )),
    },
    Backdrop {
        id: "australian_woodland",
        ja: "豪州内陸の疎林",
        en: "Australian open woodland",
        jpeg: Some(include_bytes!(
            "../../assets/vivarium/backgrounds/australian_woodland.jpg"
        )),
    },
    Backdrop {
        id: "hubei_pond",
        ja: "湖北の水田脇の浅い池",
        en: "Hubei rice-field pond",
        jpeg: Some(include_bytes!(
            "../../assets/vivarium/backgrounds/hubei_pond.jpg"
        )),
    },
    Backdrop {
        id: "pakistani_scrub",
        ja: "パキスタンの岩と低木地",
        en: "Pakistani rocky scrub",
        jpeg: Some(include_bytes!(
            "../../assets/vivarium/backgrounds/pakistani_scrub.jpg"
        )),
    },
];
