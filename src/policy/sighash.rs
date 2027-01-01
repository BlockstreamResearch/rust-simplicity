// SPDX-License-Identifier: CC0-1.0

use std::borrow::Borrow;
use std::ops::Deref;

use hashes::sha256;

use crate::jet::elements::ElementsUtxo;
use crate::jet::EnvError;
use crate::Cmr;

pub struct SighashCache<T: Deref<Target = elements::Transaction>> {
    tx: T,
    fallback: elements::sighash::SighashCache<T>,
}

impl<T: Deref<Target = elements::Transaction> + Clone> SighashCache<T> {
    pub fn new(tx: T) -> Self {
        Self {
            tx: tx.clone(),
            fallback: elements::sighash::SighashCache::new(tx),
        }
    }

    pub fn taproot_key_spend_signature_hash<O>(
        &mut self,
        input_index: usize,
        prevouts: &elements::sighash::Prevouts<O>,
        sighash_type: elements::sighash::SchnorrSighashType,
        genesis_hash: elements::BlockHash,
    ) -> Result<elements::taproot::TapSighashHash, elements::sighash::Error>
    where
        O: Borrow<elements::TxOut>,
    {
        self.fallback.taproot_key_spend_signature_hash(
            input_index,
            prevouts,
            sighash_type,
            genesis_hash,
        )
    }

    pub fn taproot_script_spend_signature_hash<S, O>(
        &mut self,
        input_index: usize,
        prevouts: &elements::sighash::Prevouts<O>,
        leaf_hash: S,
        sighash_type: elements::sighash::SchnorrSighashType,
        genesis_hash: elements::BlockHash,
    ) -> Result<elements::taproot::TapSighashHash, elements::sighash::Error>
    where
        S: Into<elements::taproot::TapLeafHash>,
        O: Borrow<elements::TxOut>,
    {
        self.fallback.taproot_script_spend_signature_hash(
            input_index,
            prevouts,
            leaf_hash,
            sighash_type,
            genesis_hash,
        )
    }

    pub fn simplicity_spend_signature_hash<O>(
        &mut self,
        input_index: usize,
        prevouts: &elements::sighash::Prevouts<O>,
        script_cmr: Cmr,
        control_block: elements::taproot::ControlBlock,
        genesis_hash: elements::BlockHash,
    ) -> Result<sha256::Hash, elements::sighash::Error>
    where
        O: Borrow<elements::TxOut>,
    {
        let all = match prevouts {
            elements::sighash::Prevouts::All(prevouts) => *prevouts,
            _ => return Err(elements::sighash::Error::PrevoutKind),
        };
        let utxos: Vec<_> = all
            .iter()
            .map(|o| ElementsUtxo::from(O::borrow(o).clone()))
            .collect();
        let ix = u32::try_from(input_index).map_err(|_| {
            elements::sighash::Error::IndexOutOfInputsBounds {
                index: input_index,
                inputs_size: self.tx.input.len(),
            }
        })?;

        let simplicity_env = crate::jet::elements::ElementsEnv::new(
            (*self.tx).borrow(),
            utxos,
            ix,
            script_cmr,
            control_block,
            None,
            genesis_hash,
        )
        .map_err(|e| match e {
            EnvError::WrongUtxoCount { .. } => elements::sighash::Error::PrevoutsSize,
            EnvError::InputIndexOutOfRange { inputs, .. } => {
                elements::sighash::Error::IndexOutOfInputsBounds {
                    index: input_index,
                    inputs_size: inputs,
                }
            }
            _ => elements::sighash::Error::Encode(elements::encode::Error::ParseFailed(
                "invalid Simplicity spending environment",
            )),
        })?;
        let simplicity_sighash = simplicity_env.c_tx_env().sighash_all();

        Ok(simplicity_sighash)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::jet::elements::ElementsEnv;
    use elements::sighash::{Error, Prevouts};
    use elements::taproot::ControlBlock;
    use elements::TxOut;

    /// Computes the signature hash of input `index` of the one-input dummy transaction.
    fn sighash(
        index: usize,
        utxos: &[TxOut],
        control_block: ControlBlock,
    ) -> Result<sha256::Hash, Error> {
        let env = ElementsEnv::dummy();
        SighashCache::new(env.tx()).simplicity_spend_signature_hash(
            index,
            &Prevouts::All(utxos),
            Cmr::unit(),
            control_block,
            env.genesis_hash(),
        )
    }

    fn control_block() -> ControlBlock {
        ElementsEnv::dummy().control_block().clone()
    }

    #[test]
    fn wrong_utxo_count() {
        let utxos = vec![TxOut::default(); 2];
        assert!(sighash(0, &utxos[..1], control_block()).is_ok());
        for n in [0, 2] {
            let result = sighash(0, &utxos[..n], control_block());
            assert!(matches!(result, Err(Error::PrevoutsSize)), "{:?}", result);
        }
    }

    #[test]
    fn input_index_out_of_range() {
        let utxos = [TxOut::default()];
        let result = sighash(1, &utxos, control_block());
        assert!(
            matches!(
                result,
                Err(Error::IndexOutOfInputsBounds {
                    index: 1,
                    inputs_size: 1
                })
            ),
            "{:?}",
            result
        );
        // An index past `u32::MAX` must not wrap around to input 0.
        #[cfg(target_pointer_width = "64")]
        {
            let result = sighash(1 << 32, &utxos, control_block());
            assert!(
                matches!(result, Err(Error::IndexOutOfInputsBounds { index, .. }) if index == 1 << 32),
                "{:?}",
                result
            );
        }
    }

    #[test]
    #[cfg(feature = "serde")]
    fn control_block_too_long() {
        // rust-elements deserializes a Merkle branch of any length.
        let mut control_block = control_block();
        control_block.merkle_branch =
            serde_json::from_value(vec!["00".repeat(32); 129].into()).unwrap();

        let result = sighash(0, &[TxOut::default()], control_block);
        assert!(matches!(result, Err(Error::Encode(_))), "{:?}", result);
    }
}
