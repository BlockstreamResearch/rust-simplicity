// SPDX-License-Identifier: CC0-1.0

//! Pruning of redeem programs
//!
//! See [`RedeemNode::prune`] for how a program is pruned.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use crate::bit_machine::{ExecTracker, ExecutionError, FrameIter, NodeOutput, PruneTracker};
use crate::dag::{DagLike, InternalSharing, MaxSharing, PostOrderIterItem};
use crate::jet::JetEnvironment;
use crate::types;
use crate::{BitIter, BitMachine, Ihr, Value};

use super::{
    Construct, ConstructData, ConstructNode, Constructible, Converter, Hide, Inner, Node, Redeem,
    RedeemData, RedeemNode,
};

/// Prunes `program`, as described in [`RedeemNode::prune`].
pub(super) fn prune<JE: JetEnvironment, T: PruneTracker>(
    program: &RedeemNode,
    env: &JE,
    tracker: &mut T,
) -> Result<Arc<RedeemNode>, ExecutionError> {
    // 1) Merge nodes with equal IHRs. The IHR covers the source and target types of a
    // node but not the types inside it, so nodes with equal IHRs can contain case
    // nodes with different IHRs, which the tracker would mark separately, while the
    // encoding of the pruned program has a single node for all of them.
    let program = reduce_to_max_sharing(program);

    // 2) Run the Bit Machine and mark (un)used branches.
    // This is the only fallible step in the pruning process.
    let mut mac = BitMachine::for_program(&program)?;
    mac.exec_with_tracker(&program, env, tracker)?;

    // 3) Find the nodes to keep: those reachable from the root through used branches.
    let tracker = &*tracker;
    let kept = kept_nodes(&program, |ihr| {
        (tracker.contains_left(ihr), tracker.contains_right(ihr))
    });

    // 4) Rebuild the program from the kept nodes and prune out unused case branches.
    let pruned = rebuild(&program, &kept);

    // 5) Give the pruned program one node for each IHR, as its encoding has.
    let pruned = combine_equal_ihrs(pruned);

    // 6) Check the encoding of the pruned program as consensus does (Consensus does
    // not allow any node to be unused).
    let arrow = pruned.arrow();
    // If the pruned program is not unit to unit, it is not a valid redeem program.
    // This can happen through fuzzing or calling pruning on a non-valid program.
    if arrow.source.is_unit() && arrow.target.is_unit() {
        check_encoding(&pruned, env)?;
    }
    Ok(pruned)
}

fn reduce_to_max_sharing(program: &RedeemNode) -> Arc<RedeemNode> {
    program
        .convert::<MaxSharing<Redeem>, _, _>(&mut Identity)
        .expect("copying a program is infallible")
}

/// Converts a redeem program into a copy of itself. Converting with [`MaxSharing`]
/// gives a copy with a single node for each IHR, as in the program's encoding.
struct Identity;

impl Converter<Redeem, Redeem> for Identity {
    type Error = std::convert::Infallible;

    fn convert_witness(
        &mut self,
        _: &PostOrderIterItem<&RedeemNode>,
        witness: &Value,
    ) -> Result<Value, Self::Error> {
        Ok(witness.shallow_clone())
    }

    fn convert_disconnect(
        &mut self,
        _: &PostOrderIterItem<&RedeemNode>,
        right: Option<&Arc<RedeemNode>>,
        _: &Arc<RedeemNode>,
    ) -> Result<Arc<RedeemNode>, Self::Error> {
        Ok(Arc::clone(right.expect(
            "disconnect node in redeem program has a right child",
        )))
    }

    fn convert_data(
        &mut self,
        data: &PostOrderIterItem<&RedeemNode>,
        inner: Inner<&Arc<RedeemNode>, &Arc<RedeemNode>, &Value>,
    ) -> Result<Arc<RedeemData>, Self::Error> {
        let converted_inner = inner
            .map(|node| node.cached_data())
            .map_disconnect(|node| node.cached_data())
            .map_witness(Value::shallow_clone);
        Ok(Arc::new(RedeemData::new(
            data.node.arrow().shallow_clone(),
            converted_inner,
        )))
    }
}

/// Returns which branch of a case node to hide, given whether its left and
/// right branches were used.
fn branch_to_hide(used_left: bool, used_right: bool) -> Hide {
    match (used_left, used_right) {
        (true, true) => Hide::Neither,
        (false, true) => Hide::Left,
        (true, false) => Hide::Right,
        // This is not possible with the default tracker, but if a custom
        // tracker is used with `prune_with_tracker`, we might end up here. It's
        // difficult to know the reason, but it is most likely unintended. 
        (false, false) => panic!("both branches of a case node were unused, which is not possible with the default tracker"),
    }
}

/// Walks the program from the root, descending only into used branches,
/// and returns the IHRs of the nodes to keep together with which branches
/// to hide for each of them. `used` returns whether the left and right
/// branches of the case node with the given IHR were used.
///
/// `root` must have a single node for each IHR, as `reduce_to_max_sharing`
/// gives: nodes are identified by IHR, so a node whose IHR is already kept is
/// the same node, with the same children.
fn kept_nodes(root: &RedeemNode, mut used: impl FnMut(Ihr) -> (bool, bool)) -> HashMap<Ihr, Hide> {
    let mut kept = HashMap::new();
    let mut stack = vec![root];
    while let Some(node) = stack.pop() {
        if kept.contains_key(&node.ihr()) {
            continue;
        }
        let hide = match node.inner() {
            Inner::Case(..) => {
                let (used_left, used_right) = used(node.ihr());
                branch_to_hide(used_left, used_right)
            }
            _ => Hide::Neither,
        };
        kept.insert(node.ihr(), hide);
        match (node.inner(), hide) {
            (Inner::Case(_, right), Hide::Left) => stack.push(right),
            (Inner::Case(left, _), Hide::Right) => stack.push(left),
            _ => {
                stack.extend(node.left_child());
                stack.extend(node.right_child());
            }
        }
    }
    kept
}

/// Rebuilds the program bottom-up from the kept nodes alone, and turns case
/// nodes with an unused branch into assertions.
///
/// `program` must be the program which `kept` came from, with a single node
/// for each IHR.
fn rebuild(program: &RedeemNode, kept: &HashMap<Ihr, Hide>) -> Arc<RedeemNode> {
    // Nodes in hidden branches are never built, so they cannot constrain the
    // types of the pruned program.
    // Because the types of the pruned program may change,
    // we construct a temporary witness program with unfinalized types.
    types::Context::with_context(|inference_context| {
        let mut built: HashMap<Ihr, Arc<ConstructNode>> = HashMap::new();
        for data in program.post_order_iter::<MaxSharing<Redeem>>() {
            let node = data.node;
            let hide = match kept.get(&node.ihr()) {
                Some(&hide) => hide,
                // Inside a hidden branch.
                None => continue,
            };
            // The program has one node for each IHR, so the walk kept the same
            // children, and children are visited before their parents, so they
            // are built.
            let child = |child: &Arc<RedeemNode>| {
                Arc::clone(
                    built
                        .get(&child.ihr())
                        .expect("children of kept nodes are kept"),
                )
            };
            let inner = match (node.inner(), hide) {
                (Inner::Case(left, right), Hide::Left) => Inner::AssertR(left.cmr(), child(right)),
                (Inner::Case(left, right), Hide::Right) => Inner::AssertL(child(left), right.cmr()),
                (inner, _) => inner
                    .as_ref()
                    .map(&child)
                    .map_disconnect(|right| Some(child(right)))
                    // The pruned type is not finalized at this point,
                    // so we cannot prune the witness value.
                    .map_witness(|witness| Some(witness.shallow_clone())),
            };
            let data = ConstructData::from_inner(
                &inference_context,
                inner
                    .as_ref()
                    .map(|node| node.cached_data())
                    .map_witness(Option::<Value>::clone),
            )
            .expect("pruned types should check out if unpruned types check out");
            built.insert(node.ihr(), Arc::new(Node::from_parts(inner, data)));
        }
        let pruned_witness_program = built.remove(&program.ihr()).expect("root is kept");
        // Finalize the types of the witness program.
        // We obtain the pruned redeem program.
        // Once the pruned type is finalized, we can proceed to prune witness values.
        pruned_witness_program
            .convert::<InternalSharing, _, _>(&mut Finalizer)
            .expect("finalization is infallible")
    })
}

/// Finalizes the types of a pruned program, and prunes its witness values to them.
struct Finalizer;

impl<'brand> Converter<Construct<'brand>, Redeem> for Finalizer {
    type Error = std::convert::Infallible;

    fn convert_witness(
        &mut self,
        data: &PostOrderIterItem<&ConstructNode>,
        witness: &Option<Value>,
    ) -> Result<Value, Self::Error> {
        let pruned_target_ty = data
            .node
            .arrow()
            .target
            .finalize()
            .expect("pruned types should check out if unpruned types check out");
        let pruned_witness = witness
            .as_ref()
            .expect("witness node that originally stems from redeem program should be populated")
            .prune(&pruned_target_ty)
            .expect("pruned type should be shrunken version of unpruned type");
        Ok(pruned_witness)
    }

    fn convert_disconnect(
        &mut self,
        _: &PostOrderIterItem<&ConstructNode>,
        right: Option<&Arc<RedeemNode>>,
        _: &Option<Arc<ConstructNode>>,
    ) -> Result<Arc<RedeemNode>, Self::Error> {
        Ok(right.map(Arc::clone).expect(
            "disconnect node that originally stems from redeem program should have all branches",
        ))
    }

    fn convert_data(
        &mut self,
        data: &PostOrderIterItem<&ConstructNode>,
        inner: Inner<&Arc<RedeemNode>, &Arc<RedeemNode>, &Value>,
    ) -> Result<Arc<RedeemData>, Self::Error> {
        // Finalize target types of witness nodes in advance so we can prune their values.
        let final_arrow = data
            .node
            .arrow()
            .finalize()
            .expect("pruned types should check out if unpruned types check out");
        let converted_inner = inner
            .map(|node| node.cached_data())
            .map_disconnect(|node| node.cached_data())
            .map_witness(Value::shallow_clone);
        Ok(Arc::new(RedeemData::new(final_arrow, converted_inner)))
    }
}

/// Replaces nodes which share an IHR by one node which keeps every branch any of them
/// keeps, as the encoding does. Combining can make further IHRs equal, so this repeats.
/// Nodes which no types fit are left for `check_encoding` to reject.
fn combine_equal_ihrs(mut program: Arc<RedeemNode>) -> Arc<RedeemNode> {
    let max_rounds = program
        .as_ref()
        .post_order_iter::<InternalSharing>()
        .count();
    for _ in 0..max_rounds {
        let combined: HashMap<Ihr, Arc<RedeemNode>> = {
            let mut by_ihr: HashMap<Ihr, Vec<&RedeemNode>> = HashMap::new();
            for data in program.as_ref().post_order_iter::<InternalSharing>() {
                by_ihr.entry(data.node.ihr()).or_default().push(data.node);
            }
            by_ihr
                .iter()
                .filter(|(_, nodes)| nodes.len() > 1)
                .filter_map(|(ihr, nodes)| combine(nodes).map(|node| (*ihr, node)))
                .collect()
        };
        if combined.is_empty() {
            break;
        }
        program = substitute(&program, &combined);
    }
    program
}

/// Combines `nodes`, which have equal IHRs, into one node with their source and target
/// types, or returns `None` if no types fit.
fn combine(nodes: &[&RedeemNode]) -> Option<Arc<RedeemNode>> {
    types::Context::with_context(|ctx| {
        let first = nodes.first()?;
        let combined = combine_construct(&ctx, nodes, &mut HashMap::new()).ok()?;
        let arrow = first.arrow();
        ctx.unify(
            &combined.arrow().source,
            &types::Type::complete(&ctx, Arc::clone(&arrow.source)),
            "keeping the source type of nodes with equal IHRs",
        )
        .ok()?;
        ctx.unify(
            &combined.arrow().target,
            &types::Type::complete(&ctx, Arc::clone(&arrow.target)),
            "keeping the target type of nodes with equal IHRs",
        )
        .ok()?;
        let combined = combined
            .convert::<InternalSharing, _, _>(&mut Finalizer)
            .expect("finalization is infallible");
        // Fails only if a branch kept by one node and hidden by another holds a witness.
        (combined.ihr() == first.ihr()).then_some(combined)
    })
}

/// Builds the structure of `nodes` with fresh types, keeping at each case node every
/// branch that any of them keeps. `memo` keeps shared nodes shared.
fn combine_construct<'brand>(
    ctx: &types::Context<'brand>,
    nodes: &[&RedeemNode],
    memo: &mut HashMap<Vec<*const RedeemNode>, Arc<ConstructNode<'brand>>>,
) -> Result<Arc<ConstructNode<'brand>>, types::Error> {
    use super::{CoreConstructible as _, DisconnectConstructible as _, WitnessConstructible as _};
    type ArcNode<'brand> = Arc<ConstructNode<'brand>>;

    let mut key: Vec<*const RedeemNode> = nodes.iter().map(|node| *node as *const _).collect();
    key.sort();
    key.dedup();
    if let Some(built) = memo.get(&key) {
        return Ok(Arc::clone(built));
    }

    let mut lefts: Vec<&RedeemNode> = vec![];
    let mut rights: Vec<&RedeemNode> = vec![];
    let (mut left_cmr, mut right_cmr) = (None, None);
    for node in nodes {
        match node.inner() {
            Inner::Case(left, right)
            | Inner::Comp(left, right)
            | Inner::Pair(left, right)
            | Inner::Disconnect(left, right) => {
                lefts.push(left);
                rights.push(right);
            }
            Inner::AssertL(left, cmr) => {
                lefts.push(left);
                right_cmr = Some(*cmr);
            }
            Inner::AssertR(cmr, right) => {
                left_cmr = Some(*cmr);
                rights.push(right);
            }
            Inner::InjL(child) | Inner::InjR(child) | Inner::Take(child) | Inner::Drop(child) => {
                lefts.push(child)
            }
            Inner::Iden
            | Inner::Unit
            | Inner::Fail(_)
            | Inner::Jet(_)
            | Inner::Word(_)
            | Inner::Witness(_) => {}
        }
    }
    let mut child = |children: &[&RedeemNode]| combine_construct(ctx, children, memo);

    // Not empty: `combine` checks, and nodes of one kind each add a child per side.
    let first = nodes[0];
    let built = match first.inner() {
        // Case nodes and assertions share an IHR, so they mix here.
        Inner::Case(..) | Inner::AssertL(..) | Inner::AssertR(..) => {
            match (lefts.is_empty(), rights.is_empty()) {
                (false, false) => ArcNode::case(&child(&lefts)?, &child(&rights)?)?,
                (false, true) => ArcNode::assertl(
                    &child(&lefts)?,
                    right_cmr.expect("an assertion hides its right branch"),
                )?,
                (true, false) => ArcNode::assertr(
                    left_cmr.expect("an assertion hides its left branch"),
                    &child(&rights)?,
                )?,
                (true, true) => unreachable!("a case node or assertion keeps a branch"),
            }
        }
        Inner::Comp(..) => ArcNode::comp(&child(&lefts)?, &child(&rights)?)?,
        Inner::Pair(..) => ArcNode::pair(&child(&lefts)?, &child(&rights)?)?,
        Inner::Disconnect(..) => ArcNode::disconnect(&child(&lefts)?, &Some(child(&rights)?))?,
        Inner::InjL(..) => ArcNode::injl(&child(&lefts)?),
        Inner::InjR(..) => ArcNode::injr(&child(&lefts)?),
        Inner::Take(..) => ArcNode::take(&child(&lefts)?),
        Inner::Drop(..) => ArcNode::drop_(&child(&lefts)?),
        Inner::Iden => ArcNode::iden(ctx),
        Inner::Unit => ArcNode::unit(ctx),
        Inner::Fail(entropy) => ArcNode::fail(ctx, *entropy),
        Inner::Jet(jet) => ArcNode::jet(ctx, jet.as_ref()),
        Inner::Word(word) => ArcNode::const_word(ctx, word.shallow_clone()),
        Inner::Witness(value) => {
            let witness = ArcNode::witness(ctx, Some(value.shallow_clone()));
            ctx.unify(
                &witness.arrow().target,
                &types::Type::complete(ctx, Arc::clone(&first.arrow().target)),
                "keeping the type of a witness node",
            )?;
            witness
        }
    };
    memo.insert(key, Arc::clone(&built));
    Ok(built)
}

/// Rebuilds `program`, replacing each node whose IHR is in `combined`.
fn substitute(program: &RedeemNode, combined: &HashMap<Ihr, Arc<RedeemNode>>) -> Arc<RedeemNode> {
    let mut built: HashMap<*const RedeemNode, Arc<RedeemNode>> = HashMap::new();
    let mut root = None;
    for data in program.post_order_iter::<InternalSharing>() {
        let node = data.node;
        let new = match combined.get(&node.ihr()) {
            Some(combined) => Arc::clone(combined),
            None => {
                let child = |child: &Arc<RedeemNode>| Arc::clone(&built[&Arc::as_ptr(child)]);
                let inner = node
                    .inner()
                    .as_ref()
                    .map(&child)
                    .map_disconnect(child)
                    .map_witness(Value::shallow_clone);
                let data = RedeemData::new(
                    node.arrow().shallow_clone(),
                    inner
                        .as_ref()
                        .map(|node| node.cached_data())
                        .map_disconnect(|node| node.cached_data())
                        .map_witness(Value::shallow_clone),
                );
                Arc::new(Node::from_parts(inner, Arc::new(data)))
            }
        };
        built.insert(node as *const RedeemNode, Arc::clone(&new));
        root = Some(new);
    }
    root.expect("a program has a root")
}

/// Records which nodes ran, and which branches of each case node ran.
#[derive(Default)]
struct AntiDosTracker {
    ran: HashSet<Ihr>,
    left: HashSet<Ihr>,
    right: HashSet<Ihr>,
}

impl ExecTracker for AntiDosTracker {
    fn visit_node(&mut self, node: &RedeemNode, mut input: FrameIter, _: NodeOutput) {
        self.ran.insert(node.ihr());
        if let Inner::Case(..) = node.inner() {
            match input.next() {
                Some(false) => self.left.insert(node.ihr()),
                Some(true) => self.right.insert(node.ihr()),
                None => false,
            };
        }
    }
}

/// Checks the encoding of a pruned program as consensus does: that it decodes,
/// runs, and runs every node and both branches of every case node.
fn check_encoding<JE: JetEnvironment>(pruned: &RedeemNode, env: &JE) -> Result<(), ExecutionError> {
    let (program, witness) = pruned.to_vec_with_witness();
    let decoded = RedeemNode::decode::<_, _, JE::Jet>(
        BitIter::from(&program[..]),
        BitIter::from(&witness[..]),
    )
    .map_err(|_| ExecutionError::PruningFailed)?;
    // A decoder infers the types from the encoding, so different types
    // would mean that the witness data is read differently. The AMR covers
    // every node and type, so this also rejects a program which is not the
    // one its encoding decodes to.
    if decoded.ihr() != pruned.ihr() || decoded.amr() != pruned.amr() {
        return Err(ExecutionError::PruningFailed);
    }
    let mut tracker = AntiDosTracker::default();
    BitMachine::for_program(&decoded)?
        .exec_with_tracker(&decoded, env, &mut tracker)
        .map_err(|_| ExecutionError::PruningFailed)?;
    for data in decoded.as_ref().post_order_iter::<InternalSharing>() {
        let ihr = data.node.ihr();
        let ran = match data.node.inner() {
            Inner::Case(..) => tracker.left.contains(&ihr) && tracker.right.contains(&ihr),
            _ => tracker.ran.contains(&ihr),
        };
        if !ran {
            return Err(ExecutionError::PruningFailed);
        }
    }
    Ok(())
}
