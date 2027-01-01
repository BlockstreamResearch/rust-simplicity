// SPDX-License-Identifier: CC0-1.0

use crate::jet::EnvError;
use crate::Cmr;

use bitcoin::taproot::{ControlBlock, TAPROOT_CONTROL_MAX_NODE_COUNT};
use simplicity_sys::c_jets::c_env::bitcoin as c_bitcoin;

use super::c_env;

/// Environment for Bitcoin Simplicity
pub struct BitcoinEnv<T> {
    /// The CTxEnv struct
    c_tx_env: c_bitcoin::CTxEnv,
    tx: T,
    ix: u32,
}

impl<T> BitcoinEnv<T>
where
    T: core::borrow::Borrow<bitcoin::Transaction>,
{
    pub fn new(
        tx: T,
        utxos: &[bitcoin::TxOut],
        ix: u32,
        script_cmr: Cmr,
        control_block: ControlBlock,
    ) -> Result<Self, EnvError> {
        let tx_ref: &bitcoin::Transaction = tx.borrow();
        let inputs = tx_ref.input.len();
        if utxos.len() != inputs {
            return Err(EnvError::WrongUtxoCount {
                inputs,
                utxos: utxos.len(),
            });
        }
        if ix as usize >= inputs {
            return Err(EnvError::InputIndexOutOfRange { index: ix, inputs });
        }
        let nodes = control_block.merkle_branch.len();
        if nodes > TAPROOT_CONTROL_MAX_NODE_COUNT {
            return Err(EnvError::ControlBlockTooLong { nodes });
        }
        // libsimplicity takes counts and lengths as `u32`s, and each is at most
        // the size of the transaction or of a UTXO script.
        let size = utxos
            .iter()
            .map(|utxo| utxo.script_pubkey.len())
            .fold(tx_ref.total_size(), usize::max);
        if u32::try_from(size).is_err() {
            return Err(EnvError::TransactionTooLarge);
        }

        let c_tx = c_env::new_tx(tx_ref, utxos);
        let c_tap_env = c_env::new_tap_env(&control_block, script_cmr);
        let c_tx_env = c_env::new_tx_env(c_tx, c_tap_env, ix);

        Ok(BitcoinEnv { c_tx_env, tx, ix })
    }

    /// The transaction of this environment
    pub fn tx(&self) -> &bitcoin::Transaction {
        self.tx.borrow()
    }

    /// The input index of this environment
    pub fn ix(&self) -> u32 {
        self.ix
    }

    /// A version of this environment used by the C implementation of the Bit Machine.
    pub fn c_tx_env(&self) -> &c_bitcoin::CTxEnv {
        &self.c_tx_env
    }
}
