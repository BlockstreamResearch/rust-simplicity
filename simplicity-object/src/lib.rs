// SPDX-License-Identifier: CC0-1.0

//! # Simplicity Object Format
//!
//! An object is a compiled Simplicity contract whose parameters are not filled
//! in yet. This crate reads objects, and builds a program from an object and
//! a value for each parameter.
//!
//! The format is a draft and will change. An object has a JSON form, which
//! the examples use, and a binary form, which does not carry the contract
//! yet.
//!
//! ## Getting the address of a contract
//!
//! Read the object, give each parameter a value and build the program. The
//! CMR of the program is the script of a taproot leaf with version `0xbe`.
//! The address also depends on the internal key and the network, which this
//! crate leaves to the caller. The example uses the `bitcoin` crate and a
//! Bitcoin signet; on Liquid the steps are the same with the `elements` crate.
//!
//! The object in the examples is a hash lock: the owner can spend with the
//! preimage of `lock`.
//!
#![cfg_attr(feature = "bitcoin", doc = "```")]
#![cfg_attr(not(feature = "bitcoin"), doc = "```ignore")]
//! use bitcoin::key::{Secp256k1, XOnlyPublicKey};
//! use bitcoin::taproot::{LeafVersion, TaprootBuilder};
//! use bitcoin::{Address, Network, ScriptBuf};
//! use simplicity::Value;
//! use simplicity_object::Object;
//!
//! # fn main() -> Result<(), Box<dyn std::error::Error>> {
//! let object = Object::from_json(
//!     r#"{
//!         "sof_json": 0,
//!         "jet_set": { "name": "bitcoin", "hash": "" },
//!         "body": "4WnVkCHFGq5asQQDAg4VZt0YBAMBs+A4EFTijYwEC0kggA==",
//!         "body_cmr": "77421dc8592095a0fcba61f7a1fe3a47d3dca614b77c1373f6b016ceb6db185f",
//!         "params": [
//!             { "name": "owner", "type": "2^256", "source_type": "Pubkey" },
//!             { "name": "lock", "type": "2^256" }
//!         ],
//!         "witnesses": [
//!             { "name": "preimage", "type": "2^256" },
//!             { "name": "sig", "type": "2^512" }
//!         ]
//!     }"#,
//! )?;
//!
//! // The parameter names and types come from the object.
//! let program = object
//!     .builder()
//!     .param("owner", Value::u256([0x01; 32]))
//!     .param("lock", Value::u256([0x02; 32]))
//!     .finish()?;
//!
//! let script = ScriptBuf::from_bytes(program.cmr().to_byte_array().to_vec());
//! let version = LeafVersion::from_consensus(0xbe)?;
//!
//! // A key nobody can sign for, so the only way to spend is the program.
//! // Everyone who derives the address must use the same key.
//! let internal_key: XOnlyPublicKey =
//!     "50929b74c1a04954b78b4b6035e97a5e078a5a0f28ec96d547bfee9ace803ac0".parse()?;
//!
//! let secp = Secp256k1::verification_only();
//! let spend_info = TaprootBuilder::new()
//!     .add_leaf_with_ver(0, script, version)?
//!     .finalize(&secp, internal_key)
//!     .expect("a tree with one leaf is complete");
//! let address = Address::p2tr_tweaked(spend_info.output_key(), Network::Signet);
//! println!("{}", address);
//! # Ok(())
//! # }
//! ```
//!
//! ## Spending from the contract
//!
//! Build the same program again from the same parameter values, then give
//! each witness a value. The witness values here are placeholders: a real
//! spend needs the preimage and a signature for the transaction.
//!
#![cfg_attr(feature = "bitcoin", doc = "```")]
#![cfg_attr(not(feature = "bitcoin"), doc = "```ignore")]
//! use simplicity::Value;
//! use simplicity_object::Object;
//!
//! # fn main() -> Result<(), Box<dyn std::error::Error>> {
//! let object = Object::from_json(
//!     r#"{
//!         "sof_json": 0,
//!         "jet_set": { "name": "bitcoin", "hash": "" },
//!         "body": "4WnVkCHFGq5asQQDAg4VZt0YBAMBs+A4EFTijYwEC0kggA==",
//!         "body_cmr": "77421dc8592095a0fcba61f7a1fe3a47d3dca614b77c1373f6b016ceb6db185f",
//!         "params": [
//!             { "name": "owner", "type": "2^256", "source_type": "Pubkey" },
//!             { "name": "lock", "type": "2^256" }
//!         ],
//!         "witnesses": [
//!             { "name": "preimage", "type": "2^256" },
//!             { "name": "sig", "type": "2^512" }
//!         ]
//!     }"#,
//! )?;
//! let program = object
//!     .builder()
//!     .param("owner", Value::u256([0x01; 32]))
//!     .param("lock", Value::u256([0x02; 32]))
//!     .finish()?;
//!
//! // The witness names and types come from the object too.
//! let redeem = program
//!     .satisfy()
//!     .witness("preimage", Value::u256([0x03; 32]))
//!     .witness("sig", Value::u512([0x04; 64]))
//!     .finish()?;
//!
//! // The witness values do not change the CMR, so the address is the same.
//! assert_eq!(redeem.cmr(), program.cmr());
//!
//! // Before it goes in a transaction, prune the program with
//! // `RedeemNode::prune` and the transaction environment.
//! let (program_bytes, witness_bytes) = redeem.to_vec_with_witness();
//! # Ok(())
//! # }
//! ```

mod builder;
mod object;
mod type_text;

pub use crate::builder::{BuildError, Program, ProgramBuilder, WitnessBuilder};
pub use crate::object::{BindStrategy, Error, Object, Param, Witness, MAGIC};
pub use crate::type_text::TypeTextError;
