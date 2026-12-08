// SPDX-License-Identifier: CC0-1.0

//! The [`PlaceholderTracker`] execution tracker.

use std::collections::BTreeSet;
use std::marker::PhantomData;

use super::env::signature_check;
use super::{read_placeholder, PlaceholderSignature};
use crate::bit_machine::{ExecTracker, NodeOutput, PruneTracker, SetTracker};
use crate::jet::JetEnvironment;
use crate::node::Inner;
use crate::{Ihr, RedeemNode};

/// Tracker that records which placeholder signatures the program consumed.
///
/// It also tracks case branches, so it can drive [`RedeemNode::prune_with_tracker`]
/// directly. [`prune`](super::prune) does that for you.
///
/// # Panics
///
/// Panics if the program's jets are not of the family `E` executes. The type parameter must
/// match the environment the program is run with.
#[derive(Debug)]
pub struct PlaceholderTracker<E> {
    placeholders: BTreeSet<PlaceholderSignature>,
    inner: SetTracker,
    env: PhantomData<E>,
}

impl<E> Default for PlaceholderTracker<E> {
    fn default() -> Self {
        Self {
            placeholders: BTreeSet::new(),
            inner: SetTracker::default(),
            env: PhantomData,
        }
    }
}

impl<E> PlaceholderTracker<E> {
    /// Constructs a new empty tracker.
    pub fn new() -> Self {
        Self::default()
    }

    /// The placeholders consumed by signature jets, in index order.
    pub fn placeholders(&self) -> impl Iterator<Item = PlaceholderSignature> + '_ {
        self.placeholders.iter().copied()
    }
}

impl<E: JetEnvironment> ExecTracker for PlaceholderTracker<E> {
    fn visit_node(
        &mut self,
        node: &RedeemNode,
        input: crate::bit_machine::FrameIter,
        output: NodeOutput,
    ) {
        if let Inner::Jet(jet) = node.inner() {
            // The Bit Machine rejects jets of the wrong family before it reaches the tracker,
            // so a failed downcast means the tracker was typed for the wrong environment.
            let typed_jet = jet.as_any().downcast_ref::<E::Jet>().unwrap_or_else(|| {
                panic!(
                    "PlaceholderTracker<{}> expects jets of family {}, but the program contains `{jet}`",
                    std::any::type_name::<E>(),
                    std::any::type_name::<E::Jet>(),
                )
            });
            if let Some(before_signature) = signature_check::<E>(typed_jet)
                .and_then(|check| check.input_width().checked_sub(512))
            {
                let signature = input.clone().skip(before_signature);
                if let Some(placeholder) = read_placeholder(signature) {
                    self.placeholders.insert(placeholder);
                }
            }
        }
        self.inner.visit_node(node, input, output);
    }
}

impl<E: JetEnvironment> PruneTracker for PlaceholderTracker<E> {
    fn contains_left(&self, ihr: Ihr) -> bool {
        self.inner.contains_left(ihr)
    }

    fn contains_right(&self, ihr: Ihr) -> bool {
        self.inner.contains_right(ihr)
    }
}
