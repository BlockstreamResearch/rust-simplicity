// SPDX-License-Identifier: CC0-1.0

//! Building a program from an object.
//!
//! There are two stages. [`ProgramBuilder`] collects a value for each
//! parameter of the object and gives a [`Program`], which fixes the address.
//! [`WitnessBuilder`] collects a value for each witness of that program and
//! gives the program to spend with.
//!
//! Each stage constructs its result in one step, in `finish`, because an
//! object with only some of its parameters filled in is not a Simplicity
//! expression.

use std::collections::BTreeMap;
use std::fmt;
use std::sync::Arc;

use simplicity::dag::{DagLike, NoSharing};
use simplicity::node::{CoreConstructible, Inner, SimpleFinalizer};
use simplicity::types::{self, Final};
use simplicity::{BitIter, Cmr, CommitNode, ConstructNode, FinalizeError, RedeemNode, Value};

use crate::{type_text, BindStrategy, Object};

/// Collects parameter values for an object and builds the program.
///
/// The object dictates the [`BindStrategy`]; the builder cannot change it.
#[derive(Clone, Debug)]
pub struct ProgramBuilder<'a> {
    object: &'a Object,
    params: BTreeMap<String, Value>,
}

impl<'a> ProgramBuilder<'a> {
    /// Creates a builder with no parameter values.
    pub(crate) fn new(object: &'a Object) -> Self {
        ProgramBuilder {
            object,
            params: BTreeMap::new(),
        }
    }

    /// The object this builder was created from.
    pub fn object(&self) -> &'a Object {
        self.object
    }

    /// Sets the value of the parameter with the given name.
    ///
    /// The name and the type of the value are checked by
    /// [`ProgramBuilder::finish`].
    pub fn param(mut self, name: &str, value: Value) -> Self {
        self.params.insert(name.to_owned(), value);
        self
    }

    /// Builds the program with the parameter values filled in.
    ///
    /// Every parameter of the object needs a value of its type. This also
    /// checks the object: that the body decodes, that it has the CMR the
    /// object claims, and that its witness nodes are the witnesses the object
    /// lists.
    pub fn finish(mut self) -> Result<Program<'a>, BuildError> {
        let mut values = Vec::with_capacity(self.object.params().len());
        for param in self.object.params() {
            let value = self
                .params
                .remove(param.name())
                .ok_or_else(|| BuildError::MissingParam(param.name().to_owned()))?;
            check_value(param.name(), param.ty(), &value)?;
            values.push(value);
        }
        if let Some((name, _)) = self.params.pop_first() {
            return Err(BuildError::UnknownName(name));
        }

        let commit = match self.object.bind_strategy() {
            BindStrategy::Const => bind_const(self.object, &values)?,
        };
        check_witnesses(self.object, &commit)?;

        Ok(Program {
            object: self.object,
            commit,
        })
    }
}

/// Checks that a value has the type the object declares for its name.
fn check_value(name: &str, declared: &Final, value: &Value) -> Result<(), BuildError> {
    if value.is_of_type(declared) {
        Ok(())
    } else {
        Err(BuildError::ValueType {
            name: name.to_owned(),
            declared: type_text::write(declared),
            actual: type_text::write(value.ty()),
        })
    }
}

/// The `const` strategy: `comp (scribe p) f`, where `f` is the body.
fn bind_const(object: &Object, values: &[Value]) -> Result<Arc<CommitNode>, BuildError> {
    types::Context::with_context(|ctx| {
        let body = decode_body(object, &ctx)?;
        if let Some(declared) = object.body_cmr() {
            if body.cmr() != declared {
                return Err(BuildError::BodyCmr {
                    declared,
                    actual: body.cmr(),
                });
            }
        }
        let constant = scribe_params(&ctx, values);
        let main = Arc::<ConstructNode>::comp(&constant, &body)?;
        Ok(main.finalize_types()?)
    })
}

/// Decodes the body with the jets of the object's jet set.
#[cfg_attr(
    not(any(feature = "bitcoin", feature = "elements")),
    allow(unused_variables)
)]
fn decode_body<'brand>(
    object: &Object,
    ctx: &types::Context<'brand>,
) -> Result<Arc<ConstructNode<'brand>>, BuildError> {
    let bits = BitIter::from(object.body());
    match object.jet_set() {
        #[cfg(feature = "bitcoin")]
        "bitcoin" => ConstructNode::decode::<_, simplicity::jet::Bitcoin>(ctx, bits)
            .map_err(BuildError::Decode),
        #[cfg(feature = "elements")]
        "elements" => ConstructNode::decode::<_, simplicity::jet::Elements>(ctx, bits)
            .map_err(BuildError::Decode),
        name => Err(BuildError::JetSet(name.to_owned())),
    }
}

/// The constant for the parameter values:
/// `pair(scribe(p0), pair(scribe(p1), …))`.
///
/// There is one `scribe` for each parameter, so that two word parameters next
/// to each other do not become one larger word.
fn scribe_params<'brand>(
    ctx: &types::Context<'brand>,
    values: &[Value],
) -> Arc<ConstructNode<'brand>> {
    let mut values = values.iter().rev();
    match values.next() {
        None => Arc::<ConstructNode>::unit(ctx),
        Some(last) => values.fold(Arc::<ConstructNode>::scribe(ctx, last), |acc, value| {
            let constant = Arc::<ConstructNode>::scribe(ctx, value);
            Arc::<ConstructNode>::pair(&constant, &acc)
                .expect("the source type of a constant is free")
        }),
    }
}

/// Checks that the witness nodes of the program, in the order they are
/// filled, are the witnesses the object lists.
fn check_witnesses(object: &Object, program: &CommitNode) -> Result<(), BuildError> {
    let nodes: Vec<_> = program
        .post_order_iter::<NoSharing>()
        .filter(|item| matches!(item.node.inner(), Inner::Witness(_)))
        .collect();
    if nodes.len() != object.witnesses().len() {
        return Err(BuildError::WitnessCount {
            declared: object.witnesses().len(),
            actual: nodes.len(),
        });
    }
    for (witness, item) in object.witnesses().iter().zip(nodes) {
        let inferred = &item.node.arrow().target;
        if witness.ty() != inferred {
            return Err(BuildError::WitnessNodeType {
                name: witness.name().to_owned(),
                declared: type_text::write(witness.ty()),
                actual: type_text::write(inferred),
            });
        }
    }
    Ok(())
}

/// A program built from an object, with its parameters filled in.
///
/// The program fixes the CMR, which is enough to derive an address. Spending
/// from that address also needs witness values: see [`Program::satisfy`].
#[derive(Clone, Debug)]
pub struct Program<'a> {
    object: &'a Object,
    commit: Arc<CommitNode>,
}

impl<'a> Program<'a> {
    /// The object this program was built from.
    pub fn object(&self) -> &'a Object {
        self.object
    }

    /// The program without witness values.
    pub fn commit(&self) -> &Arc<CommitNode> {
        &self.commit
    }

    /// The CMR of the program, which its address commits to.
    pub fn cmr(&self) -> Cmr {
        self.commit.cmr()
    }

    /// Starts filling in the witness values of this program.
    pub fn satisfy(&self) -> WitnessBuilder<'_> {
        WitnessBuilder {
            program: self,
            witnesses: BTreeMap::new(),
        }
    }
}

/// Collects witness values for a program and builds the program to spend with.
#[derive(Clone, Debug)]
pub struct WitnessBuilder<'a> {
    program: &'a Program<'a>,
    witnesses: BTreeMap<String, Value>,
}

impl<'a> WitnessBuilder<'a> {
    /// The program this builder was created from.
    pub fn program(&self) -> &'a Program<'a> {
        self.program
    }

    /// Sets the value of the witness with the given name.
    ///
    /// The name and the type of the value are checked by
    /// [`WitnessBuilder::finish`].
    pub fn witness(mut self, name: &str, value: Value) -> Self {
        self.witnesses.insert(name.to_owned(), value);
        self
    }

    /// Builds the program with the witness values filled in.
    ///
    /// A witness without a value is filled with zeroes. This is for the
    /// witnesses of branches that the spend does not take, which pruning
    /// removes. A zero value on a branch that the spend does take is a wrong
    /// value, and the program fails when it runs.
    ///
    /// The result is not pruned. A transaction needs the pruned program: see
    /// [`RedeemNode::prune`].
    pub fn finish(self) -> Result<Arc<RedeemNode>, BuildError> {
        let declared = self.program.object.witnesses();
        if let Some(name) = self
            .witnesses
            .keys()
            .find(|name| declared.iter().all(|witness| witness.name() != *name))
        {
            return Err(BuildError::UnknownName(name.clone()));
        }

        let mut values = Vec::with_capacity(declared.len());
        for witness in declared {
            let value = match self.witnesses.get(witness.name()) {
                Some(value) => {
                    check_value(witness.name(), witness.ty(), value)?;
                    value.shallow_clone()
                }
                None => Value::zero(witness.ty()),
            };
            values.push(value);
        }

        // The finalizer fills the witness nodes in the order `check_witnesses`
        // walked them, and that check found one node for each value.
        self.program
            .commit
            .finalize(&mut SimpleFinalizer::new(values.into_iter()))
            .map_err(BuildError::Finalize)
    }
}

/// Error building a program from an object.
#[non_exhaustive]
#[derive(Debug)]
pub enum BuildError {
    /// A parameter of the object has no value.
    MissingParam(String),
    /// A value was given for a name that the object does not have.
    UnknownName(String),
    /// A value does not have the type the object declares.
    ValueType {
        /// Name of the parameter or witness.
        name: String,
        /// The type the object declares, in canonical text form.
        declared: String,
        /// The type of the value.
        actual: String,
    },
    /// This build does not have the jet set that the object names.
    JetSet(String),
    /// The body is not a Simplicity expression.
    Decode(simplicity::decode::Error),
    /// The body does not have the CMR the object claims.
    BodyCmr {
        /// The CMR the object claims.
        declared: Cmr,
        /// The CMR of the body.
        actual: Cmr,
    },
    /// The program with its parameters filled in is not well typed.
    Type(types::Error),
    /// The body does not have as many witness nodes as the object lists
    /// witnesses.
    WitnessCount {
        /// How many witnesses the object lists.
        declared: usize,
        /// How many witness nodes the body has.
        actual: usize,
    },
    /// A witness node of the body does not have the type the object declares.
    WitnessNodeType {
        /// Name of the witness.
        name: String,
        /// The type the object declares, in canonical text form.
        declared: String,
        /// The type of the witness node.
        actual: String,
    },
    /// The program with its witnesses filled in could not be finalized.
    Finalize(FinalizeError),
}

impl fmt::Display for BuildError {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        match self {
            BuildError::MissingParam(name) => write!(f, "parameter `{}` has no value", name),
            BuildError::UnknownName(name) => write!(f, "the object has no `{}`", name),
            BuildError::ValueType {
                name,
                declared,
                actual,
            } => write!(
                f,
                "value of `{}` has type {}, expected {}",
                name, actual, declared
            ),
            BuildError::JetSet(name) => write!(f, "jet set `{}` is not available", name),
            BuildError::Decode(ref e) => write!(f, "body: {}", e),
            BuildError::BodyCmr { declared, actual } => write!(
                f,
                "body has CMR {}, but the object claims {}",
                actual, declared
            ),
            BuildError::Type(ref e) => fmt::Display::fmt(e, f),
            BuildError::WitnessCount { declared, actual } => write!(
                f,
                "body has {} witness nodes, but the object lists {} witnesses",
                actual, declared
            ),
            BuildError::WitnessNodeType {
                name,
                declared,
                actual,
            } => write!(
                f,
                "witness node `{}` has type {}, but the object declares {}",
                name, actual, declared
            ),
            BuildError::Finalize(ref e) => fmt::Display::fmt(e, f),
        }
    }
}

impl std::error::Error for BuildError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            BuildError::Decode(ref e) => Some(e),
            BuildError::Type(ref e) => Some(e),
            BuildError::Finalize(ref e) => Some(e),
            BuildError::MissingParam(..)
            | BuildError::UnknownName(..)
            | BuildError::ValueType { .. }
            | BuildError::JetSet(..)
            | BuildError::BodyCmr { .. }
            | BuildError::WitnessCount { .. }
            | BuildError::WitnessNodeType { .. } => None,
        }
    }
}

impl From<types::Error> for BuildError {
    fn from(e: types::Error) -> Self {
        BuildError::Type(e)
    }
}

#[cfg(all(test, feature = "bitcoin"))]
mod tests {
    use super::*;
    use crate::object::tests::HASH_LOCK;

    fn owner() -> Value {
        Value::u256([0x01; 32])
    }

    fn lock() -> Value {
        Value::u256([0x02; 32])
    }

    #[test]
    fn binds_parameters() {
        let object = Object::from_json(HASH_LOCK).unwrap();
        let program = object
            .builder()
            .param("lock", lock())
            .param("owner", owner())
            .finish()
            .unwrap();

        // comp (pair (scribe owner) (scribe lock)) body
        let constant = Cmr::pair(
            Cmr::const_word(&owner().to_word().unwrap()),
            Cmr::const_word(&lock().to_word().unwrap()),
        );
        let expected = Cmr::comp(constant, object.body_cmr().unwrap());
        assert_eq!(program.cmr(), expected);

        // Different values, different program.
        let other = object
            .builder()
            .param("owner", lock())
            .param("lock", owner())
            .finish()
            .unwrap();
        assert_ne!(other.cmr(), program.cmr());
    }

    #[test]
    fn rejects_bad_parameters() {
        let object = Object::from_json(HASH_LOCK).unwrap();
        assert!(matches!(
            object.builder().param("owner", owner()).finish(),
            Err(BuildError::MissingParam(name)) if name == "lock"
        ));
        assert!(matches!(
            object
                .builder()
                .param("owner", owner())
                .param("lock", lock())
                .param("extra", lock())
                .finish(),
            Err(BuildError::UnknownName(name)) if name == "extra"
        ));
        assert!(matches!(
            object
                .builder()
                .param("owner", owner())
                .param("lock", Value::u32(7))
                .finish(),
            Err(BuildError::ValueType { name, .. }) if name == "lock"
        ));
    }

    #[test]
    fn rejects_bad_objects() {
        let build = |from: &str, to: &str| {
            assert!(HASH_LOCK.contains(from));
            let object = Object::from_json(&HASH_LOCK.replace(from, to)).unwrap();
            let result = object
                .builder()
                .param("owner", owner())
                .param("lock", lock())
                .finish();
            result.map(|program| program.cmr())
        };
        assert!(matches!(
            build("\"bitcoin\"", "\"dogecoin\""),
            Err(BuildError::JetSet(name)) if name == "dogecoin"
        ));
        assert!(matches!(
            build("4WnVkCHF", "AAAAAAAA"),
            Err(BuildError::Decode(_))
        ));
        assert!(matches!(
            build("77421dc8", "00000000"),
            Err(BuildError::BodyCmr { .. })
        ));
        assert!(matches!(
            build("{ \"name\": \"preimage\", \"type\": \"2^256\" },", ""),
            Err(BuildError::WitnessCount {
                declared: 1,
                actual: 2
            })
        ));
        assert!(matches!(
            build("\"sig\", \"type\": \"2^512\"", "\"sig\", \"type\": \"2^256\""),
            Err(BuildError::WitnessNodeType { name, .. }) if name == "sig"
        ));
    }

    #[test]
    fn fills_witnesses() {
        let object = Object::from_json(HASH_LOCK).unwrap();
        let program = object
            .builder()
            .param("owner", owner())
            .param("lock", lock())
            .finish()
            .unwrap();

        let preimage = Value::u256([0x03; 32]);
        let sig = Value::u512([0x04; 64]);
        let redeem = program
            .satisfy()
            .witness("sig", sig.shallow_clone())
            .witness("preimage", preimage.shallow_clone())
            .finish()
            .unwrap();
        assert_eq!(redeem.cmr(), program.cmr());

        let filled: Vec<Value> = redeem
            .post_order_iter::<NoSharing>()
            .filter_map(|item| match item.node.inner() {
                Inner::Witness(value) => Some(value.shallow_clone()),
                _ => None,
            })
            .collect();
        assert_eq!(filled, [preimage, sig]);

        // A witness without a value is zero.
        let redeem = program.satisfy().finish().unwrap();
        assert_eq!(redeem.cmr(), program.cmr());

        assert!(matches!(
            program.satisfy().witness("owner", owner()).finish(),
            Err(BuildError::UnknownName(name)) if name == "owner"
        ));
        assert!(matches!(
            program.satisfy().witness("sig", owner()).finish(),
            Err(BuildError::ValueType { name, .. }) if name == "sig"
        ));
    }
}
