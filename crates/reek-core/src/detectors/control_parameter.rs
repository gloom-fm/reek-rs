//! `ControlParameter`: a parameter only used to choose a branch (in the
//! condition of an `if`, `case`, `&&` or `||`).

use super::{line, Detector, Parameter, SniffResult};
use crate::ast::{NodeId, Tree};
use crate::context::ContextError;
use crate::node::Name;

/// `ControlParameterFinder::CONDITIONAL_NODE_TYPES`.
const CONDITIONAL_NODE_TYPES: [&str; 4] = ["if", "case", "and", "or"];

/// `CallInConditionFinder::COMPARISON_METHOD_NAMES`.
const COMPARISON_METHOD_NAMES: [&str; 3] = ["==", "!=", "=~"];

pub fn sniff(detector: &Detector) -> SniffResult {
    let tree = detector.tree();
    let mut smells = Vec::new();
    for parameter in tree.parameter_names(detector.expression())? {
        let finder = ControlParameterFinder { tree, node: detector.expression(), parameter: &parameter };
        let occurrences = finder.find_matches()?;
        if occurrences.is_empty() {
            continue;
        }
        let lines = occurrences.iter().map(|occurrence| line(tree, *occurrence)).collect::<Result<_, _>>()?;
        let argument = parameter.to_s().to_string();
        smells.push(detector.smell_warning(
            lines,
            format!("is controlled by argument '{argument}'"),
            vec![("argument", Parameter::String(argument))],
        )?);
    }
    Ok(smells)
}

/// `ControlParameterHelpers::ControlParameterFinder`: the uses of a
/// parameter in conditions within a node, unless it is used otherwise.
struct ControlParameterFinder<'a> {
    tree: &'a Tree,
    node: NodeId,
    parameter: &'a Name,
}

impl ControlParameterFinder<'_> {
    /// `find_matches`: the parameter's reads in the conditions of nested
    /// conditionals, then in this node's condition.
    fn find_matches(&self) -> Result<Vec<NodeId>, ContextError> {
        if self.has_legitimate_uses()? {
            return Ok(Vec::new());
        }
        let mut matches = Vec::new();
        for finder in self.nested_finders()? {
            matches.extend(finder.find_matches()?);
        }
        matches.extend(self.uses_of_param_in_condition());
        Ok(matches)
    }

    /// `legitimate_uses?`: the parameter is passed to a call in the
    /// condition, used in the body, or used so in a nested conditional.
    fn has_legitimate_uses(&self) -> Result<bool, ContextError> {
        if self.uses_param_in_call_in_condition() {
            return Ok(true);
        }
        if self.is_parameter_used_in_body()? {
            return Ok(true);
        }
        for finder in self.nested_finders()? {
            if finder.has_legitimate_uses()? {
                return Ok(true);
            }
        }
        Ok(false)
    }

    /// `CallInConditionFinder#uses_param_in_call_in_condition?`: a call in
    /// the condition, other than a comparison, involves the parameter.
    fn uses_param_in_call_in_condition(&self) -> bool {
        let Some(condition) = self.tree.condition(self.node) else { return false };
        self.tree.each_node(condition, &["send"], &[]).into_iter().any(|call| {
            let is_comparison = matches!(self.tree.name(call), Name::Symbol(name) if COMPARISON_METHOD_NAMES.contains(&name.as_str()));
            self.involves_parameter(call) && !is_comparison
        })
    }

    fn involves_parameter(&self, node: NodeId) -> bool {
        self.tree.each_node(node, &["lvar"], &[]).into_iter().any(|lvar| self.tree.name(lvar) == *self.parameter)
    }

    /// `parameter_used_in_body?`.
    fn is_parameter_used_in_body(&self) -> Result<bool, ContextError> {
        let nodes = self.tree.body_nodes(self.node, &["lvar"], &CONDITIONAL_NODE_TYPES)?;
        Ok(nodes.into_iter().any(|lvar| self.tree.name(lvar) == *self.parameter))
    }

    /// `nested_finders`: a finder for each conditional in the body.
    fn nested_finders(&self) -> Result<Vec<Self>, ContextError> {
        let conditional_nodes = self.tree.body_nodes(self.node, &CONDITIONAL_NODE_TYPES, &[])?;
        Ok(conditional_nodes
            .into_iter()
            .map(|node| ControlParameterFinder { tree: self.tree, node, parameter: self.parameter })
            .collect())
    }

    /// `uses_of_param_in_condition`.
    fn uses_of_param_in_condition(&self) -> Vec<NodeId> {
        let Some(condition) = self.tree.condition(self.node) else { return Vec::new() };
        let lvars = self.tree.each_node(condition, &["lvar"], &[]);
        lvars.into_iter().filter(|lvar| self.tree.name(*lvar) == *self.parameter).collect()
    }
}
