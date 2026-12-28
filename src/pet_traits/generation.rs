//! One distribution for new profiles, migrations, rerolls and anonymous pets.
use sha2::{Digest, Sha256};

pub(crate) const FIELDS: [&str; 4] = [
    "activity_offset",
    "curiosity_offset",
    "boldness_offset",
    "agility_offset",
];

fn sample(byte: u8) -> i8 {
    // Two independent uniform draws from 0 through 15 produce a triangular distribution.
    (byte >> 4) as i8 - (byte & 15) as i8
}

// Keep this mapping stable across launches, platforms and partial migrations.
pub(crate) fn initial_offsets(species: &str, id: &str) -> [i8; 4] {
    let bytes = Sha256::new()
        .chain_update(b"petitmates/traits/v1\0")
        .chain_update(species)
        .chain_update(b"\0")
        .chain_update(id)
        .finalize();
    std::array::from_fn(|axis| sample(bytes[axis]))
}

pub(crate) fn random_offsets(rng: &mut impl rand::Rng) -> [i8; 4] {
    rng.random::<[u8; 4]>().map(sample)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn each_axis_has_an_exact_centered_triangular_distribution() {
        let mut counts = [0; 31];
        for byte in 0..=u8::MAX {
            counts[(sample(byte) + 15) as usize] += 1;
        }
        for (index, count) in counts.into_iter().enumerate() {
            assert_eq!(count, 16 - index.abs_diff(15));
        }
    }
}
