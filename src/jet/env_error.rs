// SPDX-License-Identifier: CC0-1.0

use std::{error, fmt};

/// Error building a transaction environment.
#[non_exhaustive]
#[derive(Clone, PartialEq, Eq, Debug)]
pub enum EnvError {
    /// The number of UTXOs is not the number of inputs.
    WrongUtxoCount {
        /// The number of inputs.
        inputs: usize,
        /// The number of UTXOs.
        utxos: usize,
    },
    /// The input index is not less than the number of inputs.
    InputIndexOutOfRange {
        /// The input index.
        index: u32,
        /// The number of inputs.
        inputs: usize,
    },
    /// The control block has more than 128 nodes.
    ControlBlockTooLong {
        /// The number of nodes.
        nodes: usize,
    },
    /// The transaction or a UTXO script is larger than `u32::MAX` bytes.
    TransactionTooLarge,
}

impl fmt::Display for EnvError {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        match *self {
            EnvError::WrongUtxoCount { inputs, utxos } => {
                write!(f, "got {} UTXOs for {} inputs", utxos, inputs)
            }
            EnvError::InputIndexOutOfRange { index, inputs } => {
                write!(
                    f,
                    "input index {} is out of range for {} inputs",
                    index, inputs
                )
            }
            EnvError::ControlBlockTooLong { nodes } => {
                write!(f, "control block has {} nodes, more than 128", nodes)
            }
            EnvError::TransactionTooLarge => f.write_str("transaction is too large"),
        }
    }
}

impl error::Error for EnvError {}
