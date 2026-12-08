// SPDX-License-Identifier: CC0-1.0

//! # Pruning before signing
//!
//! A Simplicity program must be pruned before it goes on chain, and pruning requires
//! running the program with its final witness against the final transaction. That creates
//! a cycle for wallets:
//!
//! 1. The fee depends on the size of the pruned program.
//! 2. The signatures depend on the transaction, including its fee.
//! 3. Pruning the program needs the signatures, because signature jets abort without them.
//!
//! This module breaks the cycle. Unsigned slots are filled with a [`PlaceholderSignature`]
//! and the program is pruned with [`prune`], which lets signature jets accept placeholders
//! while still verifying every real signature, and reports which placeholders the executed
//! path consumed, so the wallet knows exactly which slots it has to sign. [`PlaceholderSigEnv`]
//! and [`PlaceholderTracker`] are the pieces it is built from.
//!
//! ## Why this is sound
//!
//! Both signature jets, `bip_0340_verify` and `check_sig_verify`, have target type `1`.
//! They write no data; they either succeed or abort the program. Letting a placeholder pass
//! therefore cannot change which branch any later node takes. Pruning with placeholders yields
//! the same program as pruning with the real signatures against the same transaction, and
//! since witness values have fixed-width types, the pruned program encodes to the same size.
//!
//! One rule keeps that true: every slot needs its own placeholder index. Pruning merges nodes
//! with equal IHRs, and an IHR commits to the witness value, so two slots holding the same
//! placeholder would merge into one node while two different real signatures would not. The
//! pruned program would then be smaller than the signed one. [`prune`] refuses such a program
//! with [`Error::DuplicatePlaceholder`], wherever in a witness value the placeholder sits.
//!
//! The transaction itself can still change after pruning, for example when a fee output is
//! added. Branches that inspect the transaction may then flip, so a wallet should prune
//! again with the final transaction before it signs, and compare.
//!
//! ## Workflow
//!
//! 1. Build the program with a distinct [`PlaceholderSignature`] in each slot that is not
//!    signed yet. Slots that already hold a signature, such as an oracle's, keep it.
//! 2. Call [`prune`]. Real signatures are verified here, so a wrong oracle signature fails
//!    now rather than at broadcast.
//! 3. Size the pruned program, set the fee, and finish the transaction.
//! 4. Sign the slots that [`Pruned::placeholders`] lists. Slots in pruned branches need no
//!    signature.
//! 5. Rebuild the program with the real signatures and prune it with the plain environment,
//!    using [`RedeemNode::prune`]. It encodes to the same bytes as the program from step 2,
//!    apart from the signatures themselves.
//!
//! ```
//! use simplicity::jet::{placeholder_sigs, Core, CoreEnv, PlaceholderSignature};
//! use simplicity::node::{CoreConstructible, WitnessConstructible};
//! use simplicity::types::Context;
//! use simplicity::{ConstructNode, Word};
//! use std::sync::Arc;
//!
//! // `comp (pair pubkey_msg sig) bip_0340_verify`, with the signature in a witness slot.
//! // A real program would carry a public key and message here.
//! let pubkey_msg = Word::u512([0; 64]);
//! let unsigned = Context::with_context(|ctx| {
//!     let sig = Arc::<ConstructNode>::witness(&ctx, Some(PlaceholderSignature::new(0).to_value()));
//!     let input = Arc::<ConstructNode>::pair(&Arc::<ConstructNode>::const_word(&ctx, pubkey_msg), &sig)
//!         .unwrap();
//!     let check = Arc::<ConstructNode>::jet(&ctx, &Core::Bip0340Verify);
//!     Arc::<ConstructNode>::comp(&input, &check).unwrap().finalize_unpruned().unwrap()
//! });
//!
//! // Without the wrapper, the placeholder is just an invalid signature.
//! let env = CoreEnv::new();
//! assert!(unsigned.prune(&env).is_err());
//!
//! // With placeholders accepted, pruning succeeds and reports the slot that needs signing.
//! let pruned = placeholder_sigs::prune(&unsigned, &env).unwrap();
//! let slots: Vec<u64> = pruned.placeholders.iter().map(|p| p.index()).collect();
//! assert_eq!(slots, vec![0]);
//!
//! // `pruned.program` now has the final size. Set the fee, sign slot 0, rebuild the program
//! // with the real signature and prune it with `env` alone.
//! ```
//!
//! ## Placeholder format
//!
//! A placeholder is 64 bytes. The first 32 are the tagged hash of
//! `Simplicity\x1fPlaceholder\x1fSignature`, which marks the value as a placeholder; the last 8
//! carry the slot index as a big-endian integer, and the bytes between are zero. Any other
//! 64-byte value is treated as a real signature and verified. Only the signature jets look for
//! placeholders: `verify`, the time lock jets and everything else run unchanged, so a program
//! that fails for a reason other than a missing signature still fails.
//!
//! [`RedeemNode::prune`]: crate::RedeemNode::prune

mod env;
mod signature;
#[cfg(all(test, feature = "elements", feature = "human_encoding"))]
mod tests;
mod tracker;

pub use env::PlaceholderSigEnv;
pub use signature::PlaceholderSignature;
pub use tracker::PlaceholderTracker;

use std::collections::{BTreeSet, HashSet};
use std::fmt;
use std::sync::Arc;

use crate::bit_machine::ExecutionError;
use crate::dag::{DagLike, InternalSharing};
use crate::jet::JetEnvironment;
use crate::node::Inner;
use crate::{RedeemNode, Value};

/// Prune `program` with placeholders standing in for the signatures it does not have yet.
///
/// Real signatures are verified as usual. See the [module docs](self) for the workflow.
///
/// # Errors
///
/// [`Error::DuplicatePlaceholder`] if two witness nodes with equal values hold a placeholder,
/// since pruning would merge them and the pruned program would be smaller than the signed one.
/// [`Error::Execution`] if the program fails to run or to prune, for example because a real
/// signature is invalid.
pub fn prune<E: JetEnvironment>(program: &RedeemNode, env: &E) -> Result<Pruned, Error> {
    // Pruning merges nodes with equal IHRs. Two separate witness nodes with the same IHR
    // merge into one, which is only harmless if they would also merge once signed, that is,
    // if neither holds a placeholder.
    let mut witness_ihrs = HashSet::new();
    for data in program.post_order_iter::<InternalSharing>() {
        let Inner::Witness(value) = data.node.inner() else {
            continue;
        };
        if !witness_ihrs.insert(data.node.ihr()) {
            if let Some(placeholder) = find_placeholder(value) {
                return Err(Error::DuplicatePlaceholder(placeholder));
            }
        }
    }

    let mut tracker = PlaceholderTracker::<E>::new();
    let program = program.prune_with_tracker(&PlaceholderSigEnv::new(env), &mut tracker)?;
    Ok(Pruned {
        program,
        placeholders: tracker.placeholders().collect(),
    })
}

/// Find a placeholder anywhere in a witness value, at any bit offset.
///
/// A signature may sit inside a wider witness, such as an optional signature behind a flag
/// bit, so the whole value is scanned rather than only values of type `2^512`.
fn find_placeholder(value: &Value) -> Option<PlaceholderSignature> {
    let bits: Vec<bool> = value.iter_padded().collect();
    let tag: Vec<bool> = PlaceholderSignature::TAG
        .iter()
        .flat_map(|byte| (0..8).rev().map(move |i| (byte >> i) & 1 == 1))
        .collect();
    (0..=bits.len().checked_sub(512)?)
        .filter(|&offset| bits[offset..].starts_with(&tag))
        .find_map(|offset| read_placeholder(bits[offset..].iter().copied()))
}

/// Read a placeholder from the next 512 bits of `bits`.
///
/// Callers position `bits` at the signature, which is the last 512 bits of a signature
/// jet's input.
fn read_placeholder<I: Iterator<Item = bool>>(mut bits: I) -> Option<PlaceholderSignature> {
    let mut bytes = [0u8; 64];
    for byte in bytes.iter_mut() {
        for _ in 0..8 {
            *byte = (*byte << 1) | u8::from(bits.next()?);
        }
    }
    PlaceholderSignature::from_byte_array(bytes)
}

/// The result of [`prune`].
#[derive(Clone, Debug)]
pub struct Pruned {
    /// The pruned program, with placeholders still in its witness.
    pub program: Arc<RedeemNode>,
    /// The placeholders on the executed path: the slots that need a real signature.
    pub placeholders: BTreeSet<PlaceholderSignature>,
}

/// Error returned by [`prune`].
#[derive(Debug)]
pub enum Error {
    /// Two witness nodes with equal values hold this placeholder.
    DuplicatePlaceholder(PlaceholderSignature),
    /// The program failed to run or to prune.
    Execution(ExecutionError),
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        match self {
            Error::DuplicatePlaceholder(placeholder) => write!(
                f,
                "placeholder signature {} is used in more than one witness slot",
                placeholder.index()
            ),
            Error::Execution(e) => write!(f, "{e}"),
        }
    }
}

impl std::error::Error for Error {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Error::DuplicatePlaceholder(_) => None,
            Error::Execution(e) => Some(e),
        }
    }
}

impl From<ExecutionError> for Error {
    fn from(e: ExecutionError) -> Self {
        Error::Execution(e)
    }
}

/// The signature checks a jet family may provide.
///
/// Both jets take a BIP-340 signature as the last 512 bits of their input
/// and have target type `1`.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum SignatureCheck {
    /// `bip_0340_verify : ((pubkey, msg), sig) -> 1`
    Bip0340Verify,
    /// `check_sig_verify : ((pubkey, (prefix, msg)), sig) -> 1`
    CheckSigVerify,
}

impl SignatureCheck {
    /// Bit width of the jet's input.
    pub(crate) const fn input_width(self) -> usize {
        match self {
            // pubkey, msg, sig
            SignatureCheck::Bip0340Verify => 1024,
            // pubkey, prefix, msg, sig
            SignatureCheck::CheckSigVerify => 1280,
        }
    }
}

#[cfg(test)]
mod scan_tests {
    use super::*;

    #[test]
    fn read_and_find() {
        let placeholder = PlaceholderSignature::new(5);
        let input = Value::product(
            Value::product(Value::u256([1; 32]), Value::u256([2; 32])),
            placeholder.to_value(),
        );
        assert_eq!(
            input.iter_padded().count(),
            SignatureCheck::Bip0340Verify.input_width()
        );
        // The signature is the last 512 bits, after the 512 bits of key and message.
        assert_eq!(
            read_placeholder(input.iter_padded().skip(512)),
            Some(placeholder)
        );
        assert_eq!(find_placeholder(&input), Some(placeholder));

        let real = Value::product(
            Value::product(Value::u256([1; 32]), Value::u256([2; 32])),
            Value::u512([0xab; 64]),
        );
        assert_eq!(read_placeholder(real.iter_padded().skip(512)), None);
        assert_eq!(find_placeholder(&real), None);

        // Not byte aligned: a flag bit in front of the placeholder.
        let flagged = Value::product(Value::u1(1), placeholder.to_value());
        assert_eq!(find_placeholder(&flagged), Some(placeholder));
    }
}
