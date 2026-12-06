//! `NilCheck`: a method calling `nil?`, comparing with `nil` (`==`,
//! `===`), or with `when nil`.

use super::{line, Detector, SniffResult};
use crate::ast::{Child, NodeId, Tree};

pub fn sniff(detector: &Detector) -> SniffResult {
    let tree = detector.tree();
    let contexts = detector.contexts;
    let calls = contexts.local_nodes(detector.context, &["send"], &[]).into_iter().filter(|call| is_nil_call(tree, *call));
    let whens = contexts.local_nodes(detector.context, &["when"], &[]).into_iter().filter(|when| is_nil_when(tree, *when));
    let lines: Vec<usize> = calls.chain(whens).map(|node| line(tree, node)).collect::<Result<_, _>>()?;
    if lines.is_empty() {
        return Ok(Vec::new());
    }
    Ok(vec![detector.smell_warning(lines, "performs a nil-check".to_string(), Vec::new())?])
}

/// `NilCallNodeDetector.detect`: `nil?`, or `==`/`===` with a `nil`
/// receiver or argument.
fn is_nil_call(tree: &Tree, call: NodeId) -> bool {
    let name = tree.name(call);
    if name.is_symbol("nil?") {
        return true;
    }
    let is_comparison = name.is_symbol("==") || name.is_symbol("===");
    is_comparison && participants(tree, call).any(|participant| tree.ty(participant) == "nil")
}

/// `participants`: the receiver and the arguments.
fn participants(tree: &Tree, call: NodeId) -> impl Iterator<Item = NodeId> + '_ {
    tree.receiver(call).into_iter().chain(tree.send_args(call).iter().filter_map(Child::node))
}

/// `NilWhenNodeDetector.detect`: a `when` with a `nil` condition.
fn is_nil_when(tree: &Tree, when: NodeId) -> bool {
    let children = tree.children(when);
    let condition_list = &children[..children.len().saturating_sub(1)];
    condition_list.iter().filter_map(Child::node).any(|condition| tree.ty(condition) == "nil")
}
