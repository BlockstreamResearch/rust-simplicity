// SPDX-License-Identifier: CC0-1.0

//! Pruning with placeholder signatures, end to end.

use std::collections::HashMap;
use std::sync::Arc;

use super::*;
use crate::bit_machine::ExecutionError;
use crate::human_encoding::Forest;
use crate::jet::elements::ElementsEnv;
use crate::jet::{Core, CoreEnv, Elements, ElementsTxEnv};
use crate::{types, BitMachine, RedeemNode, Value};

// BIP-340 test vector 0: public key and all-zero message, then the signature.
const PUBKEY_MSG: &str = "0xf9308a019258c31049344f85f89d5229b531c845836f99b08601f113bce036f90000000000000000000000000000000000000000000000000000000000000000";
const SIG: [u8; 64] = [
    0xe9, 0x07, 0x83, 0x1f, 0x80, 0x84, 0x8d, 0x10, 0x69, 0xa5, 0x37, 0x1b, 0x40, 0x24, 0x10, 0x36,
    0x4b, 0xdf, 0x1c, 0x5f, 0x83, 0x07, 0xb0, 0x08, 0x4c, 0x55, 0xf1, 0xce, 0x2d, 0xca, 0x82, 0x15,
    0x25, 0xf6, 0x6a, 0x4a, 0x85, 0xea, 0x8b, 0x71, 0xe4, 0x82, 0xa7, 0x4f, 0x38, 0x2d, 0x2c, 0xe5,
    0xeb, 0xee, 0xe8, 0xfd, 0xb2, 0x17, 0x2f, 0x47, 0x7d, 0xf4, 0x90, 0x0d, 0x31, 0x05, 0x36, 0xc0,
];

fn single_sig_program() -> String {
    format!(
        "wit_sig := witness : 1 -> 2^512
         pk_msg := const {PUBKEY_MSG} : 1 -> 2^512
         main := comp (pair pk_msg wit_sig) jet_bip_0340_verify : 1 -> 1"
    )
}

/// A witness bit selects which of two signature slots is checked.
fn two_branch_program() -> String {
    format!(
        "wit_branch := witness : 1 -> 2
         wit_sig0 := witness : 1 -> 2^512
         wit_sig1 := witness : 1 -> 2^512
         pk_msg := const {PUBKEY_MSG} : 1 -> 2^512
         check0 := comp (pair (drop pk_msg) (drop wit_sig0)) jet_bip_0340_verify : 1 * 1 -> 1
         check1 := comp (pair (drop pk_msg) (drop wit_sig1)) jet_bip_0340_verify : 1 * 1 -> 1
         main := comp (pair wit_branch unit) (case check0 check1) : 1 -> 1"
    )
}

fn finalize(program: &str, witness: &HashMap<Arc<str>, Value>) -> Arc<RedeemNode> {
    types::Context::with_context(|ctx| {
        Forest::parse::<Elements>(program)
            .expect("program should parse")
            .to_witness_node(&ctx, witness)
            .expect("program should have main")
            .finalize_unpruned()
            .expect("program should finalize")
    })
}

fn sig_witness(sig: Value) -> HashMap<Arc<str>, Value> {
    HashMap::from([(Arc::from("wit_sig"), sig)])
}

fn assert_jet_failed(result: Result<Arc<RedeemNode>, ExecutionError>) {
    assert!(
        matches!(result, Err(ExecutionError::JetFailed(_))),
        "expected a jet failure, got {result:?}"
    );
}

#[test]
fn placeholder_fails_without_wrapper() {
    let env = ElementsEnv::dummy();
    let program = finalize(
        &single_sig_program(),
        &sig_witness(PlaceholderSignature::new(0).to_value()),
    );
    assert_jet_failed(program.prune(&env));
}

#[test]
fn placeholder_prunes_like_real_signature() {
    let env = ElementsEnv::dummy();
    let program = &single_sig_program();

    let with_placeholder = finalize(
        program,
        &sig_witness(PlaceholderSignature::new(0).to_value()),
    )
    .prune(&PlaceholderSigEnv::new(&env))
    .expect("placeholder should pass");
    let with_signature = finalize(program, &sig_witness(Value::u512(SIG)))
        .prune(&env)
        .expect("real signature should pass");

    // Same program bytes; the witness differs only in the signature value, not in length.
    let (placeholder_prog, placeholder_wit) = with_placeholder.to_vec_with_witness();
    let (signature_prog, signature_wit) = with_signature.to_vec_with_witness();
    assert_eq!(placeholder_prog, signature_prog);
    assert_eq!(placeholder_wit.len(), signature_wit.len());
    assert_ne!(placeholder_wit, signature_wit);

    // The pruned program still runs under the wrapper.
    let mut mac = BitMachine::for_program(&with_placeholder).expect("bounds");
    mac.exec(&with_placeholder, &PlaceholderSigEnv::new(&env))
        .expect("pruned program should run");
}

#[test]
fn wrapper_still_verifies_real_signatures() {
    let env = ElementsEnv::dummy();
    let wrapped = PlaceholderSigEnv::new(&env);
    let program = &single_sig_program();

    finalize(program, &sig_witness(Value::u512(SIG)))
        .prune(&wrapped)
        .expect("valid signature should pass");

    assert_jet_failed(finalize(program, &sig_witness(Value::u512([0; 64]))).prune(&wrapped));

    let mut corrupted = SIG;
    corrupted[63] ^= 1;
    assert_jet_failed(finalize(program, &sig_witness(Value::u512(corrupted))).prune(&wrapped));
}

#[test]
fn wrapper_still_runs_verify() {
    let env = ElementsEnv::dummy();
    let program = finalize(
        "false := const 0b0 : 1 -> 2
         main := comp false jet_verify : 1 -> 1",
        &HashMap::new(),
    );
    assert_jet_failed(program.prune(&PlaceholderSigEnv::new(&env)));
}

#[test]
fn tracker_reports_executed_placeholders() {
    let env = ElementsEnv::dummy();
    let program = &two_branch_program();

    for (branch, expected_slot) in [(0u8, 0u64), (1, 1)] {
        let witness = HashMap::from([
            (Arc::from("wit_branch"), Value::u1(branch)),
            (
                Arc::from("wit_sig0"),
                PlaceholderSignature::new(0).to_value(),
            ),
            (
                Arc::from("wit_sig1"),
                PlaceholderSignature::new(1).to_value(),
            ),
        ]);
        let mut tracker = PlaceholderTracker::<ElementsTxEnv>::new();
        let pruned = finalize(program, &witness)
            .prune_with_tracker(&PlaceholderSigEnv::new(&env), &mut tracker)
            .expect("placeholders should pass");

        assert_eq!(
            tracker.placeholders().collect::<Vec<_>>(),
            vec![PlaceholderSignature::new(expected_slot)]
        );

        // Only the executed branch survives pruning; the other becomes a hidden CMR,
        // taking its signature slot with it.
        let kept = match branch {
            0 => "assertl check0 #{check1}",
            _ => "assertr #{check0} check1",
        };
        let expected = format!(
            "wit_branch := witness : 1 -> 2
             wit_sig0 := witness : 1 -> 2^512
             wit_sig1 := witness : 1 -> 2^512
             pk_msg := const {PUBKEY_MSG} : 1 -> 2^512
             check0 := comp (pair (drop pk_msg) (drop wit_sig0)) jet_bip_0340_verify : 1 * 1 -> 1
             check1 := comp (pair (drop pk_msg) (drop wit_sig1)) jet_bip_0340_verify : 1 * 1 -> 1
             main := comp (pair wit_branch unit) ({kept}) : 1 -> 1"
        );
        let expected = finalize(&expected, &witness);
        assert_eq!(pruned.ihr(), expected.ihr());
    }
}

/// Two signature slots, both on the executed path.
fn two_slot_program() -> String {
    format!(
        "wit_sig0 := witness : 1 -> 2^512
         wit_sig1 := witness : 1 -> 2^512
         pk_msg := const {PUBKEY_MSG} : 1 -> 2^512
         check0 := comp (pair pk_msg wit_sig0) jet_bip_0340_verify : 1 -> 1
         check1 := comp (pair pk_msg wit_sig1) jet_bip_0340_verify : 1 -> 1
         main := comp (pair check0 check1) unit : 1 -> 1"
    )
}

fn two_slot_witness(slot0: u64, slot1: u64) -> HashMap<Arc<str>, Value> {
    HashMap::from([
        (
            Arc::from("wit_sig0"),
            PlaceholderSignature::new(slot0).to_value(),
        ),
        (
            Arc::from("wit_sig1"),
            PlaceholderSignature::new(slot1).to_value(),
        ),
    ])
}

#[test]
fn prune_reports_every_slot_on_the_path() {
    let env = ElementsEnv::dummy();
    let program = finalize(&two_slot_program(), &two_slot_witness(0, 1));
    let pruned = prune(&program, &env).expect("distinct placeholders should pass");
    assert_eq!(
        pruned.placeholders.into_iter().collect::<Vec<_>>(),
        vec![PlaceholderSignature::new(0), PlaceholderSignature::new(1)]
    );
    // Both slots survive in the witness.
    assert_eq!(pruned.program.to_vec_with_witness().1.len(), 128);
}

#[test]
fn prune_rejects_duplicate_placeholders() {
    let env = ElementsEnv::dummy();
    let program = finalize(&two_slot_program(), &two_slot_witness(7, 7));
    match prune(&program, &env) {
        Err(Error::DuplicatePlaceholder(placeholder)) => {
            assert_eq!(placeholder, PlaceholderSignature::new(7));
        }
        other => panic!("expected a duplicate placeholder error, got {other:?}"),
    }
    // The merged program really is smaller, which is why the duplicate is refused.
    let merged = program
        .prune(&PlaceholderSigEnv::new(&env))
        .expect("the wrapper alone accepts duplicates");
    assert_eq!(merged.to_vec_with_witness().1.len(), 64);
}

#[test]
fn prune_passes_through_execution_errors() {
    let env = ElementsEnv::dummy();
    let program = finalize(&single_sig_program(), &sig_witness(Value::u512([0; 64])));
    assert!(matches!(
        prune(&program, &env),
        Err(Error::Execution(ExecutionError::JetFailed(_)))
    ));
}

/// An optional signature: a flag bit the program asserts, then the signature.
fn wide_slot_program() -> String {
    format!(
        "wit0 := witness : 1 -> 2 * 2^512
         wit1 := witness : 1 -> 2 * 2^512
         pk_msg := const {PUBKEY_MSG} : 1 -> 2^512
         flag := comp (take iden) jet_verify : 2 * 2^512 -> 1
         sig := comp (pair (comp unit pk_msg) (drop iden)) jet_bip_0340_verify : 2 * 2^512 -> 1
         body := comp (pair flag sig) unit : 2 * 2^512 -> 1
         check0 := comp wit0 body : 1 -> 1
         check1 := comp wit1 body : 1 -> 1
         main := comp (pair check0 check1) unit : 1 -> 1"
    )
}

fn wide_slot_witness(slot0: u64, slot1: u64) -> HashMap<Arc<str>, Value> {
    let wrap = |slot| Value::product(Value::u1(1), PlaceholderSignature::new(slot).to_value());
    HashMap::from([
        (Arc::from("wit0"), wrap(slot0)),
        (Arc::from("wit1"), wrap(slot1)),
    ])
}

#[test]
fn prune_finds_placeholders_inside_wider_witnesses() {
    let env = ElementsEnv::dummy();

    let program = finalize(&wide_slot_program(), &wide_slot_witness(0, 1));
    let pruned = prune(&program, &env).expect("distinct placeholders should pass");
    assert_eq!(
        pruned.placeholders.into_iter().collect::<Vec<_>>(),
        vec![PlaceholderSignature::new(0), PlaceholderSignature::new(1)]
    );

    let program = finalize(&wide_slot_program(), &wide_slot_witness(5, 5));
    assert!(matches!(
        prune(&program, &env),
        Err(Error::DuplicatePlaceholder(p)) if p == PlaceholderSignature::new(5)
    ));
}

#[test]
fn prune_allows_equal_witnesses_without_placeholders() {
    let env = ElementsEnv::dummy();
    let program = finalize(
        "wit_a := witness : 1 -> 2
         wit_b := witness : 1 -> 2
         main := comp (pair (comp wit_a jet_verify) (comp wit_b jet_verify)) unit : 1 -> 1",
        &HashMap::from([
            (Arc::from("wit_a"), Value::u1(1)),
            (Arc::from("wit_b"), Value::u1(1)),
        ]),
    );
    prune(&program, &env).expect("equal witnesses merge the same way once signed");
}

#[test]
#[should_panic(expected = "but the program contains `bip_0340_verify`")]
fn tracker_panics_on_wrong_jet_family() {
    let core_program = types::Context::with_context(|ctx| {
        Forest::parse::<Core>(&single_sig_program())
            .expect("program should parse")
            .to_witness_node(&ctx, &sig_witness(PlaceholderSignature::new(0).to_value()))
            .expect("program should have main")
            .finalize_unpruned()
            .expect("program should finalize")
    });
    let env = CoreEnv::new();
    let mut tracker = PlaceholderTracker::<ElementsTxEnv>::new();
    let _ = core_program.prune_with_tracker(&PlaceholderSigEnv::new(&env), &mut tracker);
}
