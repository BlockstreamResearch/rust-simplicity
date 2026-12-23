# Unreleased

* Fix stack overflow in the `human_encoding` parser on deeply nested input by returning the new `Error::NestingTooDeep` [#397](https://github.com/BlockstreamResearch/rust-simplicity/issues/397).
* Fix `LimitError::MaxFramesExceeded` to report `MAX_FRAMES` [#424](https://github.com/BlockstreamResearch/rust-simplicity/issues/424).
* Fix `NodeBounds` overflow that could let `BitMachine::for_program` accept programs exceeding its cell limit.
  `Cost::of_type` now saturates at `u32::MAX` instead of truncating larger widths [#427](https://github.com/BlockstreamResearch/rust-simplicity/pull/427).
* Add `bit_machine::Limits` and `BitMachine::for_program_with_limits` with an Elements consensus preset [#417](https://github.com/BlockstreamResearch/rust-simplicity/issues/417), [#424](https://github.com/BlockstreamResearch/rust-simplicity/issues/424).
* Add `Limits::with_max_cost` and `LimitError::MaxCostExceeded`, set to `Cost::CONSENSUS_MAX` in `Limits::ELEMENTS_CONSENSUS` [#416](https://github.com/BlockstreamResearch/rust-simplicity/issues/416).

# 0.10.0 - 2026-11-25

* Update `simplicity-sys` to `0.9.0`, which fixes the `test-utils` binding of `evalTCOExpression` [#411](https://github.com/BlockstreamResearch/rust-simplicity/pull/411), [#413](https://github.com/BlockstreamResearch/rust-simplicity/pull/413).
* Require `bitcoin` `0.32.4` or later, which has `Witness::taproot_annex` [#411](https://github.com/BlockstreamResearch/rust-simplicity/pull/411).
* Add the Bitcoin transaction environment, so that Bitcoin jets that read the transaction can run. `BitcoinEnv::new` takes the transaction, the UTXOs it spends, the input index, the script CMR and the control block.
  `BitcoinEnv` is now generic over how it holds the transaction, exposes it through `tx()` instead of a public field, and no longer implements `Default`.
  `ElementsEnv::dummy` and `ElementsEnv::dummy_with` are available with the `test-utils` feature [#385](https://github.com/BlockstreamResearch/rust-simplicity/pull/385).
* `ElementsEnv` takes any `T: Borrow<elements::Transaction>` instead of `T: Deref<Target = elements::Transaction>` [#385](https://github.com/BlockstreamResearch/rust-simplicity/pull/385).
* Only treat the last witness item as the annex of an Elements input when there are at least two items [#384](https://github.com/BlockstreamResearch/rust-simplicity/pull/384).
* Fix `RedeemNode::prune` producing programs that consensus rejects, and add `ExecutionError::PruningFailed` [#391](https://github.com/BlockstreamResearch/rust-simplicity/issues/391).
* Update libsimplicity to `4e0beb5`, so that `Bitcoin::cmr()` and `Bitcoin::cost()` no longer panic [#405](https://github.com/BlockstreamResearch/rust-simplicity/pull/405).
* Add `Cost::get_annex_padding_size`, and make `Cost::get_padding` return the shortest annex [#405](https://github.com/BlockstreamResearch/rust-simplicity/pull/405).
* `Cost::get_padding` and `Cost::is_budget_valid` now take `&[Vec<u8>]` instead of `&Vec<Vec<u8>>`, and `Cost::is_budget_valid` is available with the `bitcoin` feature [#405](https://github.com/BlockstreamResearch/rust-simplicity/pull/405).
* Fix two human encoding round-tripping bugs: `fail` entropy is printed with its `0x` prefix, and the `A?` notation for `1 + A` parses [#395](https://github.com/BlockstreamResearch/rust-simplicity/pull/395).
* Speed up `Value::from_byte_array` [#398](https://github.com/BlockstreamResearch/rust-simplicity/pull/398), and stop `Value::from_padded_bits` from allocating an unused byte [#399](https://github.com/BlockstreamResearch/rust-simplicity/pull/399).

# 0.9.0 - 2026-09-16

* Update `elements` to `0.27.0`, `bitcoin_hashes` to `1.2.0`, and `hex-conservative` to `1.2.0` [#368](https://github.com/BlockstreamResearch/rust-simplicity/pull/368), [#373](https://github.com/BlockstreamResearch/rust-simplicity/pull/373), [#376](https://github.com/BlockstreamResearch/rust-simplicity/pull/376).
* Add `Value` and `types::Final` constructors for variable-length byte buffers and SHA256 `Ctx8` contexts. `Final::two_two_n` now returns a `Result` when `n` is too large.
  `Final::two_two_n_fixed` accepts a size known at compile time [#372](https://github.com/BlockstreamResearch/rust-simplicity/pull/372).
* Add `Value::ctx8_from_hash_engine`, `TypeName::tmr`, and constant Merkle root constructors.
  Store Merkle roots as byte arrays instead of SHA256 midstates [#373](https://github.com/BlockstreamResearch/rust-simplicity/pull/373), [#374](https://github.com/BlockstreamResearch/rust-simplicity/pull/374), [#376](https://github.com/BlockstreamResearch/rust-simplicity/pull/376).
* Move `jet` into `CoreConstructible`, replacing the `JetConstructible` trait.  Remove `Policy::Assembly` and `AssemblyConstructible`. 
  `Policy::commit` now returns `Arc<CommitNode>` directly. Replace `Satisfier::lookup_tap_leaf_script_sig` with
  `lookup_signature`, which takes the public key without a `TapLeafHash` [#376](https://github.com/BlockstreamResearch/rust-simplicity/pull/376).
* Require `CoreConstructible` implementations to expose their type arrow through `arrow()`, with `inference_context()` now derived from it.
  Remove the `CoreConstructible` and `WitnessConstructible` implementations for `types::Arrow` in favor of inherent constructors,
  dropping unused parameters from `assertl`, `assertr`, `fail`, and `witness`, and borrowing the `Word` in `const_word`.
  Re-export `Arrow` from `types` and add `Arrow::hidden` and `Arrow::program` [#377](https://github.com/BlockstreamResearch/rust-simplicity/pull/377).
* Preserve type sharing during finalization, bound the display of incomplete types, and drop nodes and incomplete types without recursion [#375](https://github.com/BlockstreamResearch/rust-simplicity/pull/375).
* Fix `CoreConstructible::injl` constructing a right injection [#369](https://github.com/BlockstreamResearch/rust-simplicity/pull/369).
* Prevent silent allocation-size overflow in `simplicity-sys` [#370](https://github.com/BlockstreamResearch/rust-simplicity/pull/370).
* Use maximal sharing when pruning programs [#379](https://github.com/BlockstreamResearch/rust-simplicity/pull/379).

# 0.8.0 - 2026-05-28

* Add runtime jet type check in `Context` [#361](https://github.com/BlockstreamResearch/rust-simplicity/pull/361)
* Migrate execution to dynamic dispatch [#360](https://github.com/BlockstreamResearch/rust-simplicity/pull/360)
* Move the `Jet` codec and parser towards object-safety [#358](https://github.com/BlockstreamResearch/rust-simplicity/pull/358)
* Lock `human_encoding` module behind a feature flag [#357](https://github.com/BlockstreamResearch/rust-simplicity/pull/357)
* Fix `get_padding` for larger costs and padding lengths [#356](https://github.com/BlockstreamResearch/rust-simplicity/pull/356)
* Rewrite the `human_encoding` lexer and parser using `logos` [#354](https://github.com/BlockstreamResearch/rust-simplicity/pull/354)
* Separate `Jet` env from the `Jet` trait [#351](https://github.com/BlockstreamResearch/rust-simplicity/pull/351)
* Fix value bit corruption in `right_shift` [#348](https://github.com/BlockstreamResearch/rust-simplicity/pull/348)
* Fix FFI type layout for Android [#347](https://github.com/BlockstreamResearch/rust-simplicity/pull/347)
* Add API to output programs as Graphviz and Mermaid diagrams [#344](https://github.com/BlockstreamResearch/rust-simplicity/pull/344)
* Fix FFI for platform-specific `uint_fast` types on macOS and Android [#334](https://github.com/BlockstreamResearch/rust-simplicity/pull/334)

# 0.7.0 - 2025-12-11

* Improve `Display` for `Value` in several ways [#328](https://github.com/BlockstreamResearch/rust-simplicity/pull/328)
* Replace `ExecTracker` trait with a more general API and add `PruneTracker` extension trait [#325](https://github.com/BlockstreamResearch/rust-simplicity/pull/325)
* Add `CONTRIBUTING.md` [#321](https://github.com/BlockstreamResearch/rust-simplicity/pull/321)

# 0.6.0 - 2025-09-17

* Improve FFI API and fix soundness issues [#307](https://github.com/BlockstreamResearch/rust-simplicity/pull/288)
* Decrease MSRV to 1.74.0, matching rust-bitcoin [#308](https://github.com/BlockstreamResearch/rust-simplicity/pull/308)
* Use `ghost_cell` within `types::Context`, requiring users to construct programs within a single Rust lexical scope [#305](https://github.com/BlockstreamResearch/rust-simplicity/pull/305)

# 0.5.0 - 2025-07-29

* Add generic `CaseTracker` in bit machine for debugging [#288](https://github.com/BlockstreamResearch/rust-simplicity/pull/288)
* Add debugging support to `ExecTracker` [#293](https://github.com/BlockstreamResearch/rust-simplicity/pull/293)
* Separate linker symbols to allow multiple simplicity-sys versions in same tree [#297](https://github.com/BlockstreamResearch/rust-simplicity/pull/297)
* Add base64 encoding and decoding support to programs [#299](https://github.com/BlockstreamResearch/rust-simplicity/pull/299)
