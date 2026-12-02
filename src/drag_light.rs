//! Visual feedback for the object that owns a modified drag.

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum DragLight {
    #[default]
    Off,
    Hover,
    Held,
    Landing,
}

impl DragLight {
    pub fn brightness(self) -> u8 {
        match self {
            Self::Off => 0,
            Self::Hover => 38,
            Self::Held => 78,
            Self::Landing => 102,
        }
    }
}
