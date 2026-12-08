// SPDX-License-Identifier: CC0-1.0

//! The [`PlaceholderSignature`] stand-in value.

use hashes::sha256;

use crate::Value;

/// A 64-byte stand-in for a signature that has not been produced yet.
///
/// The first 32 bytes are the tagged hash of `Simplicity\x1fPlaceholder\x1fSignature`,
/// which identifies the value as a placeholder. The last 32 bytes hold a slot index as a
/// big-endian integer, which [`PlaceholderTracker`](super::PlaceholderTracker) reports back.
#[derive(Copy, Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct PlaceholderSignature {
    index: u64,
}

impl PlaceholderSignature {
    pub(super) const TAG: [u8; 32] =
        sha256::Midstate::hash_tag(b"Simplicity\x1fPlaceholder\x1fSignature")
            .to_parts()
            .0;

    /// A placeholder for signature slot `index`.
    ///
    /// Give every slot its own index. [`prune`](super::prune) rejects a program in which two
    /// witness nodes hold the same placeholder, because pruning would merge them.
    pub const fn new(index: u64) -> Self {
        Self { index }
    }

    /// The slot index this placeholder stands for.
    pub const fn index(self) -> u64 {
        self.index
    }

    /// The 64-byte placeholder.
    pub fn to_byte_array(self) -> [u8; 64] {
        let mut bytes = [0; 64];
        bytes[..32].copy_from_slice(&Self::TAG);
        bytes[56..].copy_from_slice(&self.index.to_be_bytes());
        bytes
    }

    /// The placeholder as a value of type `2^512`, ready for a witness slot.
    pub fn to_value(self) -> Value {
        Value::u512(self.to_byte_array())
    }

    /// Recognise a placeholder, returning `None` for anything else.
    pub fn from_byte_array(bytes: [u8; 64]) -> Option<Self> {
        if bytes[..32] != Self::TAG || bytes[32..56].iter().any(|&b| b != 0) {
            return None;
        }
        let index = u64::from_be_bytes(bytes[56..].try_into().expect("8 bytes"));
        Some(Self { index })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn placeholder_roundtrip() {
        for index in [0, 1, 7, u64::MAX] {
            let placeholder = PlaceholderSignature::new(index);
            let bytes = placeholder.to_byte_array();
            assert_eq!(
                PlaceholderSignature::from_byte_array(bytes),
                Some(placeholder)
            );
            assert_eq!(placeholder.index(), index);
        }
        assert_eq!(PlaceholderSignature::from_byte_array([0; 64]), None);
        let mut bytes = PlaceholderSignature::new(3).to_byte_array();
        bytes[40] = 1; // stray byte between tag and index
        assert_eq!(PlaceholderSignature::from_byte_array(bytes), None);
    }
}
