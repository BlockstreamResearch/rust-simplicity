// SPDX-License-Identifier: CC0-1.0

mod c_env;
mod environment;
#[cfg(test)]
mod spec_tests;
#[cfg(test)]
mod tests;

pub use environment::BitcoinEnv;

use super::init::bitcoin::Bitcoin;
use super::{JetEnvironment, SignatureCheck};
use simplicity_sys::c_jets::frame_ffi::CFrameItem;
use simplicity_sys::CBitcoinTxEnv;

impl<T: core::borrow::Borrow<bitcoin::Transaction>> JetEnvironment for BitcoinEnv<T> {
    type Jet = Bitcoin;
    type CJetEnvironment = CBitcoinTxEnv;

    fn c_jet_env(&self) -> &Self::CJetEnvironment {
        self.c_tx_env()
    }

    fn c_jet_ptr(
        jet: &Self::Jet,
    ) -> fn(&mut CFrameItem, CFrameItem, &Self::CJetEnvironment) -> bool {
        super::init::bitcoin::c_jet_ptr(jet)
    }

    fn signature_check(jet: &Self::Jet) -> Option<SignatureCheck> {
        match jet {
            Bitcoin::Bip0340Verify => Some(SignatureCheck::Bip0340Verify),
            Bitcoin::CheckSigVerify => Some(SignatureCheck::CheckSigVerify),
            _ => None,
        }
    }
}
