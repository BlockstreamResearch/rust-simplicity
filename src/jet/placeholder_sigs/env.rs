// SPDX-License-Identifier: CC0-1.0

//! The [`PlaceholderSigEnv`] environment wrapper.

use simplicity_sys::c_jets::frame_ffi::{c_readBit, CFrameItem};
use simplicity_sys::c_jets::jets_wrapper;

use super::{read_placeholder, SignatureCheck};
use crate::jet::{Jet, JetEnvironment};

/// Environment wrapper that makes signature jets accept [`PlaceholderSignature`](super::PlaceholderSignature)s.
///
/// When running a jet that does a signature check, if it is a [`PlaceholderSignature`](super::PlaceholderSignature)
/// it is bypassed. Other signatures, including empty signatures, run the jet as normal.
/// Every other jet is executed by the inner environment.
///
/// # Security
///
/// A program that passes under this environment is not valid: consensus rejects any
/// placeholder. Never use it to validate a witness you are about to broadcast, or one
/// you received from someone else. It is only for sizing a program before signing it.
#[derive(Debug)]
pub struct PlaceholderSigEnv<'e, E> {
    inner: &'e E,
}

impl<'e, E> PlaceholderSigEnv<'e, E> {
    /// Wrap `inner`.
    pub fn new(inner: &'e E) -> Self {
        Self { inner }
    }
}

impl<E: JetEnvironment> JetEnvironment for PlaceholderSigEnv<'_, E> {
    type Jet = E::Jet;
    type CJetEnvironment = E::CJetEnvironment;

    fn c_jet_env(&self) -> &Self::CJetEnvironment {
        self.inner.c_jet_env()
    }

    fn c_jet_ptr(
        jet: &Self::Jet,
    ) -> fn(&mut CFrameItem, CFrameItem, &Self::CJetEnvironment) -> bool {
        match signature_check::<E>(jet) {
            Some(SignatureCheck::Bip0340Verify) => bip_0340_verify_or_placeholder,
            Some(SignatureCheck::CheckSigVerify) => check_sig_verify_or_placeholder,
            None => E::c_jet_ptr(jet),
        }
    }

    fn signature_check(jet: &Self::Jet) -> Option<SignatureCheck> {
        E::signature_check(jet)
    }
}

/// [`JetEnvironment::signature_check`], accepted only if the jet's input is as wide as the
/// check expects.
///
/// The stubs below read `input_width` bits of the jet's input through a raw C frame. The
/// frame is as wide as the jet's source type, so the read is only in bounds if the two widths
/// agree. `signature_check` is a safe method that any jet family can implement, so its answer
/// is verified here rather than trusted. A jet it misreports runs as an ordinary jet.
pub(super) fn signature_check<E: JetEnvironment>(jet: &E::Jet) -> Option<SignatureCheck> {
    let check = E::signature_check(jet)?;
    (jet.source_ty().to_bit_width() == check.input_width()).then_some(check)
}

/// Whether the last 512 bits of a C read frame of `input_width` bits hold a placeholder.
fn frame_holds_placeholder(src: &CFrameItem, input_width: usize) -> bool {
    // `CFrameItem` is a cursor into the Bit Machine's memory. Reading advances the cursor,
    // so read through a copy and leave `src` where the jet expects it.
    let mut cursor = CFrameItem {
        edge: src.edge,
        len: src.len,
    };
    // SAFETY: the Bit Machine built `src` as a read frame holding exactly as many bits as
    // the jet's source type is wide, and `signature_check` above only hands out this stub
    // when that width equals `input_width`. So we read no more than the frame holds. The frame
    // itself cannot tell us: its `len` field is the C `offset`, the cursor position plus
    // padding, not the frame's width.
    let bits = (0..input_width).map(|_| unsafe { c_readBit(&mut cursor) });
    let Some(before_signature) = input_width.checked_sub(512) else {
        return false;
    };
    read_placeholder(bits.skip(before_signature)).is_some()
}

fn bip_0340_verify_or_placeholder<C>(dst: &mut CFrameItem, src: CFrameItem, env: &C) -> bool {
    frame_holds_placeholder(&src, SignatureCheck::Bip0340Verify.input_width())
        || jets_wrapper::bip_0340_verify(dst, src, env)
}

fn check_sig_verify_or_placeholder<C>(dst: &mut CFrameItem, src: CFrameItem, env: &C) -> bool {
    frame_holds_placeholder(&src, SignatureCheck::CheckSigVerify.input_width())
        || jets_wrapper::check_sig_verify(dst, src, env)
}
