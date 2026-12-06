//! `NestedIterators`: blocks nested more than `max_allowed_nesting` deep.
//! Blocks without arguments and calls matching `ignore_iterators` do not
//! add a level.

use std::cell::OnceCell;

use indexmap::IndexMap;

use super::{array_items, exceeds, interpolated_match, line, Detector, Parameter, SniffResult};
use crate::ast::NodeId;
use crate::context::ContextError;
use crate::yaml::Value;

pub fn sniff(detector: &Detector) -> SniffResult {
    let tree = detector.tree();
    let scout = Scout { detector, ignore_iterators: OnceCell::new() };
    let candidates = scout.scout(Some(detector.expression()), 0)?;
    // `find_violations`
    let mut max_allowed_nesting = None;
    let mut violations: IndexMap<i64, Vec<usize>> = IndexMap::new();
    for (iterator, depth) in candidates {
        if max_allowed_nesting.is_none() {
            max_allowed_nesting = Some(detector.value("max_allowed_nesting")?);
        }
        if exceeds(depth, max_allowed_nesting.as_ref().expect("read above"))? {
            violations.entry(depth).or_default().push(line(tree, iterator)?);
        }
    }
    let mut smells = Vec::new();
    for (depth, lines) in violations {
        smells.push(detector.smell_warning(
            lines,
            format!("contains iterators nested {depth} deep"),
            vec![("depth", Parameter::Integer(depth))],
        )?);
    }
    Ok(smells)
}

struct Scout<'a, 'b, 'tree> {
    detector: &'a Detector<'b, 'tree>,
    /// `ignore_iterators`, read when the first block is found.
    ignore_iterators: OnceCell<Vec<Value>>,
}

impl Scout<'_, '_, '_> {
    /// `scout(exp:, depth:)`: the innermost blocks under the node with
    /// their depths. A block's body is a level deeper; its call is not.
    fn scout(&self, exp: Option<NodeId>, depth: i64) -> Result<Vec<(NodeId, i64)>, ContextError> {
        let Some(exp) = exp else { return Ok(Vec::new()) };
        let tree = self.detector.tree();
        let mut out = Vec::new();
        for iterator in tree.each_node(exp, &["block"], &["block"]) {
            let new_depth = if self.is_ignored_iterator(iterator)? { depth } else { depth + 1 };
            let mut nested_iterators = self.scout(tree.child_node(iterator, 2), new_depth)?;
            nested_iterators.extend(self.scout(tree.child_node(iterator, 0), depth)?);
            if nested_iterators.is_empty() {
                out.push((iterator, new_depth));
            } else {
                out.extend(nested_iterators);
            }
        }
        Ok(out)
    }

    /// `ignored_iterator?`: the call matches an `ignore_iterators` pattern,
    /// or the block takes no arguments.
    fn is_ignored_iterator(&self, iterator: NodeId) -> Result<bool, ContextError> {
        let tree = self.detector.tree();
        if self.ignore_iterators.get().is_none() {
            let value = self.detector.value("ignore_iterators")?;
            let _ = self.ignore_iterators.set(array_items(&value, "any?")?);
        }
        let call = tree.format_to_ruby(tree.child_node(iterator, 0).expect("a block has a call"));
        for pattern in self.ignore_iterators.get().expect("read above") {
            if interpolated_match(pattern, &call)? {
                return Ok(true);
            }
        }
        Ok(tree.is_block_without_arguments(iterator)?)
    }
}
