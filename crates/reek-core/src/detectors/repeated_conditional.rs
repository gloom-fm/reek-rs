//! `RepeatedConditional`: a class testing the same condition (in `if` or
//! `case`) more than `max_ifs` times.

use super::{exceeds, line, Detector, NodeMap, Parameter, SniffResult};
use crate::ast::{Child, NodeId, Tree};

pub fn sniff(detector: &Detector) -> SniffResult {
    let tree = detector.tree();
    let mut max_identical_ifs = None;
    let mut smells = Vec::new();
    for (condition, lines) in conditional_counts(detector)? {
        if max_identical_ifs.is_none() {
            max_identical_ifs = Some(detector.value("max_ifs")?);
        }
        let occurs = lines.len();
        if !exceeds(occurs as i64, max_identical_ifs.as_ref().expect("read above"))? {
            continue;
        }
        let expression = String::from_utf8_lossy(&tree.format_to_ruby(condition)).into_owned();
        smells.push(detector.smell_warning(
            lines,
            format!("tests '{expression}' at least {occurs} times"),
            vec![("name", Parameter::String(expression)), ("count", Parameter::Integer(occurs as i64))],
        )?);
    }
    Ok(smells)
}

/// `conditional_counts`: the lines of each condition of the `if`s, then
/// of the `case`s; `block_given?` does not count.
fn conditional_counts(detector: &Detector) -> Result<Vec<(NodeId, Vec<usize>)>, crate::context::ContextError> {
    let tree = detector.tree();
    let mut result: NodeMap<Vec<usize>> = NodeMap::new();
    for statement in ["if", "case"] {
        for node in detector.contexts.local_nodes(detector.context, &[statement], &[]) {
            let Some(condition) = tree.condition(node) else { continue };
            if is_block_given_condition(tree, condition) {
                continue;
            }
            let line = line(tree, condition)?;
            result.entry(tree, condition, Vec::new).push(line);
        }
    }
    Ok(result.into_entries())
}

/// `condition == BLOCK_GIVEN_CONDITION`: `(send nil :block_given?)`.
fn is_block_given_condition(tree: &Tree, condition: NodeId) -> bool {
    tree.ty(condition) == "send"
        && matches!(tree.children(condition), [Child::Nil, Child::Sym(name)] if &**name == b"block_given?")
}
