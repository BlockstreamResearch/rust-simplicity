// SPDX-License-Identifier: CC0-1.0

use std::sync::Arc;

use crate::jet::elements::{ElementsEnv, ElementsUtxo};
use crate::jet::{Elements, EnvError};
use crate::node::{ConstructNode, CoreConstructible as _};
use crate::types;
use crate::{BitMachine, Cmr, Value};
use elements::taproot::ControlBlock;
use elements::{
    confidential, AssetBlindingNonce, AssetEntropy, AssetId, AssetIssuance, BlockHash, OutPoint,
    PeginWitness, RangeProof, Sequence, SurjectionProof, Transaction, TxIn, TxInWitness, TxOut,
    TxOutWitness, Witness,
};

#[test]
fn test_ffi_env() {
    let asset: [u8; 32] = [
        0x23, 0x0f, 0x4f, 0x5d, 0x4b, 0x7c, 0x6f, 0xa8, 0x45, 0x80, 0x6e, 0xe4, 0xf6, 0x77, 0x13,
        0x45, 0x9e, 0x1b, 0x69, 0xe8, 0xe6, 0x0f, 0xce, 0xe2, 0xe4, 0x94, 0x0c, 0x7a, 0x0d, 0x5d,
        0xe1, 0xb2,
    ];
    let tx_id: [u8; 32] = [
        0xeb, 0x04, 0xb6, 0x8e, 0x9a, 0x26, 0xd1, 0x16, 0x04, 0x6c, 0x76, 0xe8, 0xff, 0x47, 0x33,
        0x2f, 0xb7, 0x1d, 0xda, 0x90, 0xff, 0x4b, 0xef, 0x53, 0x70, 0xf2, 0x52, 0x26, 0xd3, 0xbc,
        0x09, 0xfc,
    ];
    let ctrl_blk: [u8; 33] = [
        0xc0, 0xeb, 0x04, 0xb6, 0x8e, 0x9a, 0x26, 0xd1, 0x16, 0x04, 0x6c, 0x76, 0xe8, 0xff, 0x47,
        0x33, 0x2f, 0xb7, 0x1d, 0xda, 0x90, 0xff, 0x4b, 0xef, 0x53, 0x70, 0xf2, 0x52, 0x26, 0xd3,
        0xbc, 0x09, 0xfc,
    ];
    let asset = confidential::Asset::Explicit(AssetId::from_byte_array(asset));
    let tx = Transaction {
        version: 2,
        lock_time: elements::LockTime::from_consensus(100),
        input: vec![TxIn {
            previous_output: OutPoint {
                txid: elements::Txid::from_byte_array(tx_id),
                vout: 0,
            },
            sequence: Sequence::ENABLE_LOCKTIME_NO_RBF,
            is_pegin: false,
            // perhaps make this an option in elements upstream?
            asset_issuance: AssetIssuance {
                asset_blinding_nonce: AssetBlindingNonce::NEW_ISSUANCE,
                asset_entropy: AssetEntropy::NEW_ISSUANCE,
                amount: confidential::Value::Null,
                inflation_keys: confidential::Value::Null,
            },
            script_sig: elements::Script::new(),
            witness: TxInWitness {
                amount_rangeproof: RangeProof::EMPTY,
                inflation_keys_rangeproof: RangeProof::EMPTY,
                script_witness: Witness::from(vec![ctrl_blk.to_vec()]),
                pegin_witness: PeginWitness::EMPTY,
            },
        }],
        output: vec![
            TxOut {
                asset,
                value: confidential::Value::Explicit(0x00000002540bd71c),
                nonce: confidential::Nonce::Null,
                script_pubkey: hex_script("1976a91448633e2c0ee9495dd3f9c43732c47f4702a362c888ac"),
                witness: TxOutWitness {
                    surjection_proof: SurjectionProof::EMPTY,
                    rangeproof: RangeProof::EMPTY,
                },
            },
            TxOut {
                asset,
                value: confidential::Value::Explicit(0x0000000000000ce4),
                nonce: confidential::Nonce::Null,
                script_pubkey: elements::Script::new(),
                witness: TxOutWitness {
                    surjection_proof: SurjectionProof::EMPTY,
                    rangeproof: RangeProof::EMPTY,
                },
            },
        ],
    };
    let utxo = ElementsUtxo {
        script_pubkey: elements::Script::new(),
        asset,
        value: confidential::Value::Explicit(0x00000002540be400),
    };
    let ctrl_block = ControlBlock::from_slice(&ctrl_blk).expect("ctrl block from slice");
    let script_cmr = Cmr::from_byte_array([0; 32]);
    let env = ElementsEnv::new(
        Arc::new(tx),
        vec![utxo],
        0,
        script_cmr,
        ctrl_block,
        None,
        BlockHash::GENESIS_PREVIOUS_BLOCK_HASH,
    )
    .unwrap();

    types::Context::with_context(|ctx| {
        let prog = Arc::<ConstructNode>::jet(&ctx, &Elements::LockTime);
        assert_eq!(
            BitMachine::test_exec(prog, &env).expect("executing"),
            Value::u32(100),
        );
    });
}

fn hex_script(s: &str) -> elements::Script {
    let v = hex::decode_to_vec(s).unwrap();
    elements::Script::from(v)
}

/// Build a two-input environment for input 0, where input 1 has the given witness stack.
fn annex_test_env(witness_1: Vec<Vec<u8>>) -> ElementsEnv<Arc<Transaction>> {
    let asset = confidential::Asset::Explicit(AssetId::from_byte_array([0x23; 32]));
    let ctrl_blk = [0xc0; 33];
    let input = |vout: u32, witness: Vec<Vec<u8>>| TxIn {
        previous_output: OutPoint {
            txid: elements::Txid::from_byte_array([0xeb; 32]),
            vout,
        },
        sequence: Sequence::ENABLE_LOCKTIME_NO_RBF,
        is_pegin: false,
        asset_issuance: AssetIssuance {
            asset_blinding_nonce: AssetBlindingNonce::NEW_ISSUANCE,
            asset_entropy: AssetEntropy::NEW_ISSUANCE,
            amount: confidential::Value::Null,
            inflation_keys: confidential::Value::Null,
        },
        script_sig: elements::Script::new(),
        witness: TxInWitness {
            amount_rangeproof: RangeProof::EMPTY,
            inflation_keys_rangeproof: RangeProof::EMPTY,
            script_witness: Witness::from(witness),
            pegin_witness: PeginWitness::EMPTY,
        },
    };
    let tx = Transaction {
        version: 2,
        lock_time: elements::LockTime::ZERO,
        input: vec![
            input(0, vec![vec![0xaa], vec![0xbb], ctrl_blk.to_vec()]),
            input(1, witness_1),
        ],
        output: vec![TxOut {
            asset,
            value: confidential::Value::Explicit(1000),
            nonce: confidential::Nonce::Null,
            script_pubkey: elements::Script::new(),
            witness: TxOutWitness {
                surjection_proof: SurjectionProof::EMPTY,
                rangeproof: RangeProof::EMPTY,
            },
        }],
    };
    let utxo = ElementsUtxo {
        script_pubkey: elements::Script::new(),
        asset,
        value: confidential::Value::Explicit(1000),
    };
    ElementsEnv::new(
        Arc::new(tx),
        vec![utxo.clone(), utxo],
        0,
        Cmr::from_byte_array([0; 32]),
        ControlBlock::from_slice(&ctrl_blk).expect("ctrl block from slice"),
        None,
        BlockHash::GENESIS_PREVIOUS_BLOCK_HASH,
    )
    .unwrap()
}

#[test]
fn annex_requires_two_witness_items() {
    let exec = |jet: Elements, env: &ElementsEnv<Arc<Transaction>>| {
        types::Context::with_context(|ctx| {
            let prog = Arc::<ConstructNode>::jet(&ctx, &jet);
            BitMachine::test_exec(prog, env).expect("executing")
        })
    };

    // A taproot key-path signature which happens to start with 0x50.
    let mut sig = vec![0x50];
    sig.extend([0x11; 63]);

    let no_annex = annex_test_env(vec![]);
    let one_item = annex_test_env(vec![sig.clone()]);
    let two_items = annex_test_env(vec![vec![0x22], sig]);

    for jet in [Elements::InputAnnexesHash, Elements::SigAllHash] {
        let expected = exec(jet, &no_annex);
        // A single witness item is never an annex (BIP-341).
        assert_eq!(exec(jet, &one_item), expected, "{jet}");
        // With two or more items, a last item starting with 0x50 is an annex.
        assert_ne!(exec(jet, &two_items), expected, "{jet}");
    }
}

#[test]
fn new_checks_its_arguments() {
    let dummy = ElementsEnv::dummy();
    let utxo = ElementsUtxo::from(TxOut::default());
    let new = |utxos: Vec<ElementsUtxo>, ix, control_block| {
        let genesis_hash = dummy.genesis_hash();
        ElementsEnv::new(
            dummy.tx(),
            utxos,
            ix,
            Cmr::unit(),
            control_block,
            None,
            genesis_hash,
        )
        .err()
    };
    let control_block = dummy.control_block().clone();

    assert_eq!(
        new(vec![], 0, control_block.clone()),
        Some(EnvError::WrongUtxoCount {
            inputs: 1,
            utxos: 0
        })
    );
    assert_eq!(
        new(vec![utxo.clone()], 1, control_block.clone()),
        Some(EnvError::InputIndexOutOfRange {
            index: 1,
            inputs: 1
        })
    );

    // rust-elements deserializes a Merkle branch of any length.
    #[cfg(feature = "serde")]
    for (nodes, expected) in [
        (128, None),
        (129, Some(EnvError::ControlBlockTooLong { nodes: 129 })),
    ] {
        let mut control_block = control_block.clone();
        control_block.merkle_branch =
            serde_json::from_value(vec!["00".repeat(32); nodes].into()).unwrap();
        assert_eq!(new(vec![utxo.clone()], 0, control_block), expected);
    }
}
