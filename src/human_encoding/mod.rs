// SPDX-License-Identifier: CC0-1.0

//! The Simplicity Human-Readable Encoding
//!
//! This module provides the ability to decode and encode [`NamedCommitNode`]s
//! in a human-readable format.
//!

mod error;
mod named_node;
mod parse;

use crate::dag::{DagLike, InternalSharing};
use crate::jet::Jet;
use crate::node::{self, CommitNode, NoWitness};
use crate::types;
use crate::{Cmr, ConstructNode, Ihr, Value};

use std::collections::{HashMap, HashSet};
use std::str;
use std::sync::Arc;

pub use self::error::{Error, ErrorSet};
pub use self::named_node::NamedCommitNode;
pub use self::parse::Token;

/// Line/column pair
#[derive(Copy, Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Default, Hash)]
pub struct Position {
    line: usize,
    column: usize,
}

impl Position {
    /// Create a new position from line and column.
    pub fn new(line: usize, column: usize) -> Self {
        Position { line, column }
    }

    /// The line number, starting at 1.
    pub fn line(&self) -> usize {
        self.line
    }

    /// The column number, starting at 1, which counts chars.
    pub fn column(&self) -> usize {
        self.column
    }
}

/// For named construct nodes, we abuse the `witness` combinator to support typed holes.
///
/// We do this because `witness` nodes have free source and target arrows, and
/// allow us to store arbitrary data in them using the generic witness type of
/// the node. Holes are characterized entirely by their source and target type,
/// just like witnesses, and are labelled by their name.
#[derive(Debug, PartialEq, Eq, Clone, Hash)]
pub enum WitnessOrHole {
    /// This witness is an actual witness combinator (with no witness data attached,
    /// that comes later)
    Witness,
    /// This is a typed hole, with the given name.
    TypedHole(Arc<str>),
}

impl WitnessOrHole {
    pub fn shallow_clone(&self) -> Self {
        match self {
            WitnessOrHole::Witness => WitnessOrHole::Witness,
            WitnessOrHole::TypedHole(name) => WitnessOrHole::TypedHole(Arc::clone(name)),
        }
    }
}

impl From<&'_ NoWitness> for WitnessOrHole {
    fn from(_: &NoWitness) -> Self {
        WitnessOrHole::Witness
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Forest {
    roots: HashMap<Arc<str>, Arc<NamedCommitNode>>,
}

impl Forest {
    /// Parses a forest from a string
    pub fn parse<J: Jet>(s: &str) -> Result<Self, ErrorSet> {
        parse::parse::<J>(s).map(|roots| Forest { roots })
    }

    /// Parses a program from a bytestring
    pub fn from_program(root: Arc<CommitNode>) -> Self {
        let root = NamedCommitNode::from_node(&root);
        let mut roots = HashMap::new();
        roots.insert("main".into(), root);
        Forest { roots }
    }

    /// Accessor for the map of roots of this forest
    pub fn roots(&self) -> &HashMap<Arc<str>, Arc<NamedCommitNode>> {
        &self.roots
    }

    /// Serialize the program in human-readable form
    pub fn string_serialize(&self) -> String {
        struct Print {
            cmr: Cmr,
            ihr: Option<Ihr>,
            expr_str: String,  // The X = Y part
            arrow_str: String, // The :: A -> B part
        }
        fn print_lines(lines: &[Print], skip_before_end: bool) -> String {
            let mut ret = String::new();
            let expr_width = lines.iter().map(|line| line.expr_str.len()).max().unwrap();
            let arrow_width = lines.iter().map(|line| line.arrow_str.len()).max().unwrap();
            let last_line = lines.len();
            for (n, line) in lines.iter().enumerate() {
                ret += "\n";
                if skip_before_end && n == last_line - 1 {
                    ret += "\n";
                }
                ret += &format!("-- CMR: {}\n", line.cmr);
                if let Some(ihr) = line.ihr {
                    ret += &format!("-- IHR: {}\n", ihr);
                } else {
                    ret += "-- IHR: [undetermined]\n";
                }
                ret += &format!(
                    "{0:1$} {2:3$}\n",
                    line.expr_str, expr_width, line.arrow_str, arrow_width,
                );
            }
            ret
        }

        let mut witness_lines = vec![];
        let mut const_lines = vec![];
        let mut program_lines = vec![];
        let mut definitions = HashSet::new();
        // Pass 1: compute string data for every named node. Maximal sharing may
        // skip nodes with different names but identical underlying expressions.
        for root in self.roots.values() {
            for data in root.as_ref().post_order_iter::<InternalSharing>() {
                let node = data.node;
                let name = node.name();
                let mut expr_str = match node.inner() {
                    node::Inner::AssertR(cmr, _) => format!("{} := assertr #{}", name, cmr),
                    node::Inner::Fail(entropy) => format!("{} := fail 0x{}", name, entropy),
                    node::Inner::Jet(ref j) => format!("{} := jet_{}", name, j),
                    node::Inner::Word(ref word) => {
                        format!("{} := const {}", name, word)
                    }
                    inner => format!("{} := {}", name, inner),
                };
                if let Some(child) = node.left_child() {
                    expr_str.push(' ');
                    expr_str.push_str(child.name());
                }
                if let Some(child) = node.right_child() {
                    expr_str.push(' ');
                    expr_str.push_str(child.name());
                } else if let node::Inner::AssertL(_, cmr) = node.inner() {
                    expr_str.push_str(" #");
                    expr_str.push_str(&cmr.to_string());
                } else if let node::Inner::Disconnect(_, hole_name) = node.inner() {
                    expr_str.push_str(&format!(" ?{}", hole_name));
                }

                let arrow = node.arrow();
                let arrow_str = format!(": {} -> {}", arrow.source, arrow.target).replace('×', "*"); // for human-readable encoding stick with ASCII

                // A named expression can be reachable from several roots. Emit
                // identical declarations once, preserving all distinct names and
                // type ascriptions rather than merging by expression alone.
                if !definitions.insert((expr_str.clone(), arrow_str.clone())) {
                    continue;
                }

                let print = Print {
                    cmr: node.cmr(),
                    ihr: node.ihr(),
                    expr_str,
                    arrow_str,
                };
                if let node::Inner::Witness(..) = node.inner() {
                    witness_lines.push(print);
                } else if let node::Inner::Word(..) = node.inner() {
                    const_lines.push(print);
                } else {
                    program_lines.push(print);
                }
            }
        }

        // Pass 2: actually print everything
        let mut ret = String::new();
        if !witness_lines.is_empty() {
            ret += "--------------\n-- Witnesses\n--------------\n";
            ret += &print_lines(&witness_lines, false);
            ret += "\n";
        }
        if !const_lines.is_empty() {
            // FIXME detect scribes
            ret += "--------------\n-- Constants\n--------------\n";
            ret += &print_lines(&const_lines, false);
            ret += "\n";
        }
        if !program_lines.is_empty() {
            ret += "--------------\n-- Program code\n--------------\n";
            ret += &print_lines(&program_lines, true /* add a blank line before main */);
        }
        ret
    }

    /// Convert the forest into a witness node.
    ///
    /// Succeeds if the forest contains a "main" root and returns `None` otherwise.
    pub fn to_witness_node<'brand>(
        &self,
        inference_context: &types::Context<'brand>,
        witness: &HashMap<Arc<str>, Value>,
    ) -> Option<Arc<ConstructNode<'brand>>> {
        let main = self.roots.get("main")?;
        Some(main.to_construct_node(inference_context, witness, self.roots()))
    }
}

#[cfg(test)]
mod tests {
    use crate::human_encoding::Forest;
    use crate::jet::{Core, CoreEnv, JetEnvironment};
    use crate::types;
    use crate::{BitMachine, Value};
    use std::collections::HashMap;
    use std::sync::Arc;

    fn assert_finalize_ok<JE: JetEnvironment>(
        s: &str,
        witness: &HashMap<Arc<str>, Value>,
        env: &JE,
    ) {
        types::Context::with_context(|ctx| {
            let program = Forest::parse::<JE::Jet>(s)
                .expect("Failed to parse human encoding")
                .to_witness_node(&ctx, witness)
                .expect("Forest is missing expected root")
                .finalize_pruned(env)
                .expect("Failed to finalize");
            let mut mac = BitMachine::for_program(&program).expect("program has reasonable bounds");
            mac.exec(&program, env).expect("Failed to run program");
        });
    }

    fn assert_finalize_err<JE: JetEnvironment>(
        s: &str,
        witness: &HashMap<Arc<str>, Value>,
        env: &JE,
        err_msg: &'static str,
    ) {
        types::Context::with_context(|ctx| {
            let program = match Forest::parse::<JE::Jet>(s)
                .expect("Failed to parse human encoding")
                .to_witness_node(&ctx, witness)
                .expect("Forest is missing expected root")
                .finalize_pruned(env)
            {
                Ok(program) => program,
                Err(error) => {
                    assert_eq!(&error.to_string(), err_msg);
                    return;
                }
            };
            let mut mac = BitMachine::for_program(&program).expect("program has reasonable bounds");
            match mac.exec(&program, env) {
                Ok(_) => panic!("Execution is expected to fail"),
                Err(error) => assert_eq!(&error.to_string(), err_msg),
            }
        });
    }

    #[test]
    fn executed_witness_with_value() {
        let s = "
            a := witness
            b := witness
            main := comp
                comp
                    pair a b
                    jet_lt_8
                jet_verify
        ";

        let a_less_than_b = HashMap::from([
            (Arc::from("a"), Value::u8(0x00)),
            (Arc::from("b"), Value::u8(0x01)),
        ]);
        assert_finalize_ok::<CoreEnv>(s, &a_less_than_b, &CoreEnv::new());

        let b_greater_equal_a = HashMap::from([
            (Arc::from("a"), Value::u8(0x01)),
            (Arc::from("b"), Value::u8(0x01)),
        ]);
        assert_finalize_err::<CoreEnv>(
            s,
            &b_greater_equal_a,
            &CoreEnv::new(),
            "Jet failed during execution",
        );
    }

    #[test]
    fn executed_witness_without_value() {
        let witness = HashMap::from([(Arc::from("wit1"), Value::u32(1337))]);
        assert_finalize_err::<CoreEnv>(
            "
                wit1 := witness : 1 -> 2^32
                wit2 := witness : 1 -> 2^32

                wits_are_equal := comp (pair wit1 wit2) jet_eq_32 : 1 -> 2
                main := comp wits_are_equal jet_verify            : 1 -> 1
            ",
            &witness,
            &CoreEnv::new(),
            "Jet failed during execution",
        );
    }

    #[test]
    fn pruned_witness_without_value() {
        let s = "
            wit1 := witness : 1 -> 2
            wit2 := witness : 1 -> 2^64
            input := pair wit1 unit : 1 -> 2 * 1
            process := case (drop injr unit) (drop comp wit2 jet_all_64) : 2 * 1 -> 2
            main := comp input comp process jet_verify : 1 -> 1
        ";
        let wit2_is_pruned = HashMap::from([(Arc::from("wit1"), Value::u1(0))]);
        assert_finalize_ok::<CoreEnv>(s, &wit2_is_pruned, &CoreEnv::new());

        let wit2_is_missing = HashMap::from([(Arc::from("wit1"), Value::u1(1))]);
        assert_finalize_err::<CoreEnv>(
            s,
            &wit2_is_missing,
            &CoreEnv::new(),
            "Jet failed during execution",
        );

        let wit2_is_present = HashMap::from([
            (Arc::from("wit1"), Value::u1(1)),
            (Arc::from("wit2"), Value::u64(u64::MAX)),
        ]);
        assert_finalize_ok::<CoreEnv>(s, &wit2_is_present, &CoreEnv::new());
    }

    #[test]
    fn executed_hole_with_value() {
        let empty = HashMap::new();
        assert_finalize_ok::<CoreEnv>(
            "
                id1 := iden : 2^256 * 1 -> 2^256 * 1
                main := comp (disconnect id1 ?hole) unit
                hole := unit
            ",
            &empty,
            &CoreEnv::new(),
        );
    }

    #[test]
    fn executed_hole_without_value() {
        let empty = HashMap::new();
        assert_finalize_err::<CoreEnv>(
            "
                wit1 := witness
                main := comp wit1 comp disconnect iden ?dis2 unit
            ",
            &empty,
            &CoreEnv::new(),
            "disconnect node had one child (redeem time); must have two",
        );
    }

    #[test]
    fn string_serialize_round_trip() {
        // Regression test for issue #394: the type `Display` shorthand `A?`
        // (meaning `1 + A`) was not accepted by the parser, so re-parsing
        // serialized programs failed whenever a free type variable was
        // resolved to unit, making the source type `1 + 2`, displayed `2?`.
        let program = Forest::parse::<Core>("- := ?\na: v+2 -> v\n").expect("parse");
        let reserialize = program.string_serialize();
        let round_trip = Forest::parse::<Core>(&reserialize).unwrap_or_else(|e| {
            panic!("serialized program should re-parse: {}\n{}", e, reserialize)
        });
        assert_eq!(program, round_trip);

        // Same shorthand in nested and compound positions.
        for ty in ["(v + 2) * 2^2", "v + (1 + w)", "v + (1 + (1 + w))"] {
            let s = format!("- := ?h : {} -> 1\n", ty);
            let program = Forest::parse::<Core>(&s).expect("parse");
            let reserialize = program.string_serialize();
            let round_trip = Forest::parse::<Core>(&reserialize).unwrap_or_else(|e| {
                panic!("serialized program should re-parse: {}\n{}", e, reserialize)
            });
            assert_eq!(program, round_trip);
        }

        // Fail nodes serialize their entropy with a `0x` prefix, which the
        // lexer requires; previously they emitted bare hex and did not re-parse.
        let s = "- := fail 0x000102030405060708090a0b0c0d0e0f101112131415161718191a1b1c1d1e1f\n";
        let program = Forest::parse::<Core>(s).expect("parse");
        let reserialize = program.string_serialize();
        assert!(
            reserialize.contains("fail 0x00010203"),
            "serialized program should contain 0x-prefixed entropy:\n{}",
            reserialize,
        );
        let round_trip = Forest::parse::<Core>(&reserialize).unwrap_or_else(|e| {
            panic!("serialized program should re-parse: {}\n{}", e, reserialize)
        });
        assert_eq!(program, round_trip);
    }

    #[test]
    fn string_serialize_named_forest_round_trip() {
        let cases = [
            (
                "node := unit : 1 -> 1\nmain := comp node node\nout := pair node node\n",
                &["node", "main", "out"][..],
            ),
            (
                "alpha := unit : 1 -> 1\nbeta := unit : 1 -> 1\nmain := comp alpha beta\n",
                &["alpha", "beta", "main"][..],
            ),
            (
                "main := comp unit iden\nout := comp unit iden : 1 -> 1\n",
                &["ut1", "id2", "main", "out"][..],
            ),
            (
                "alpha := unit : 1 -> 1\nbeta := unit : 1 -> 1\nmain := comp alpha alpha\nout := pair beta beta\n",
                &["alpha", "beta", "main", "out"][..],
            ),
            (
                "node := unit : 1 -> 1\nmain := comp node node\n",
                &["node", "main"][..],
            ),
        ];

        for (source, names) in cases {
            let program = Forest::parse::<Core>(source).expect("parse");
            let serialized = program.string_serialize();
            let definitions: Vec<_> = serialized
                .lines()
                .filter_map(|line| line.split_once(":=").map(|(name, _)| name.trim()))
                .collect();
            assert_eq!(definitions.len(), names.len(), "{}", serialized);
            for name in names {
                assert_eq!(
                    definitions
                        .iter()
                        .filter(|definition| definition == &name)
                        .count(),
                    1,
                    "{} must be declared once:\n{}",
                    name,
                    serialized,
                );
            }
            let round_trip = Forest::parse::<Core>(&serialized).unwrap_or_else(|err| {
                panic!(
                    "serialized program should re-parse: {}\n{}",
                    err, serialized
                )
            });
            assert_eq!(program, round_trip);
        }
    }

    #[test]
    fn witness_name_override() {
        let s = "
            wit1 := witness : 1 -> 2
            wit2 := wit1 : 1 -> 2
            main := comp wit2 jet_verify : 1 -> 1
        ";
        let wit1_populated = HashMap::from([(Arc::from("wit1"), Value::u1(1))]);
        assert_finalize_err::<CoreEnv>(
            s,
            &wit1_populated,
            &CoreEnv::new(),
            "Jet failed during execution",
        );

        let wit2_populated = HashMap::from([(Arc::from("wit2"), Value::u1(1))]);
        assert_finalize_ok::<CoreEnv>(s, &wit2_populated, &CoreEnv::new());
    }
}
