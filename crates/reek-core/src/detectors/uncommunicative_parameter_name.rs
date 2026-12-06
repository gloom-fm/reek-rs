//! `UncommunicativeParameterName`: a parameter name matching a `reject`
//! pattern and no `accept` pattern, unless it is marked unused (`_name`)
//! and not used.

use super::{ruby_array, string_match, Detector, Parameter, SniffResult};
use crate::ast::NodeId;
use crate::context::ContextError;

pub fn sniff(detector: &Detector) -> SniffResult {
    let tree = detector.tree();
    let mut smells = Vec::new();
    for parameter in tree.parameters(detector.expression())? {
        if !is_uncommunicative_parameter(detector, parameter)? {
            continue;
        }
        let name = tree.name(parameter).to_s().to_string();
        smells.push(detector.smell_warning(
            vec![detector.source_line()?],
            format!("has the parameter name '{name}'"),
            vec![("name", Parameter::String(name))],
        )?);
    }
    Ok(smells)
}

/// `uncommunicative_parameter?`.
fn is_uncommunicative_parameter(detector: &Detector, parameter: NodeId) -> Result<bool, ContextError> {
    let tree = detector.tree();
    let plain_name = tree.name(parameter).to_s().to_string();
    if is_acceptable_name(detector, &plain_name)? {
        return Ok(false);
    }
    Ok(detector.contexts.uses_param(detector.context, parameter) || !tree.is_marked_unused(parameter))
}

/// `acceptable_name?`.
fn is_acceptable_name(detector: &Detector, name: &str) -> Result<bool, ContextError> {
    for accept_pattern in ruby_array(detector.value("accept")?) {
        if string_match(name, &accept_pattern)? {
            return Ok(true);
        }
    }
    for reject_pattern in ruby_array(detector.value("reject")?) {
        if string_match(name, &reject_pattern)? {
            return Ok(false);
        }
    }
    Ok(true)
}
