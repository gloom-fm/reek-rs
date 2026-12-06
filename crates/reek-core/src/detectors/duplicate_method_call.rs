//! `DuplicateMethodCall`: the same call (or block) made more than
//! `max_calls` times in a method.

use super::{array_items, exceeds, interpolated_match, line, Detector, NodeMap, Parameter, SniffResult};
use crate::ast::NodeId;

pub fn sniff(detector: &Detector) -> SniffResult {
    let tree = detector.tree();
    let max_allowed_calls = detector.value("max_calls")?;
    let allow_calls = detector.value("allow_calls")?;
    let mut smells = Vec::new();
    for (call_node, occurrences) in calls(detector) {
        let occurs = occurrences.len();
        if !exceeds(occurs as i64, &max_allowed_calls)? {
            continue;
        }
        let call = tree.format_to_ruby(call_node);
        if is_allowed_call(&allow_calls, &call)? {
            continue;
        }
        let call = String::from_utf8_lossy(&call).into_owned();
        smells.push(detector.smell_warning(
            occurrences.iter().map(|occurrence| line(tree, *occurrence)).collect::<Result<_, _>>()?,
            format!("calls '{call}' {occurs} times"),
            vec![("name", Parameter::String(call)), ("count", Parameter::Integer(occurs as i64))],
        )?);
    }
    Ok(smells)
}

/// `CallCollector#calls`: equal calls grouped, with their occurrences.
/// Calls to `new` and calls without a receiver or arguments do not count;
/// calls in multiple assignment targets are not searched.
fn calls(detector: &Detector) -> Vec<(NodeId, Vec<NodeId>)> {
    let tree = detector.tree();
    let mut result: NodeMap<Vec<NodeId>> = NodeMap::new();
    for call_node in detector.contexts.local_nodes(detector.context, &["send"], &["mlhs"]) {
        if tree.is_object_creation_call(call_node) || is_simple_method_call(detector, call_node) {
            continue;
        }
        result.entry(tree, call_node, Vec::new).push(call_node);
    }
    for call_node in detector.contexts.local_nodes(detector.context, &["block"], &[]) {
        result.entry(tree, call_node, Vec::new).push(call_node);
    }
    result.into_entries()
}

/// `simple_method_call?`: no receiver and no arguments.
fn is_simple_method_call(detector: &Detector, call_node: NodeId) -> bool {
    let tree = detector.tree();
    tree.receiver(call_node).is_none() && tree.send_args(call_node).is_empty()
}

/// `allow_calls?(method)`: the call matches an `allow_calls` pattern.
fn is_allowed_call(allow_calls: &crate::yaml::Value, call: &[u8]) -> Result<bool, crate::context::ContextError> {
    for allow in array_items(allow_calls, "any?")? {
        if interpolated_match(&allow, call)? {
            return Ok(true);
        }
    }
    Ok(false)
}
