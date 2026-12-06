//! `UncommunicativeModuleName`: a module or class whose name matches a
//! `reject` pattern, unless its full name matches an `accept` pattern.

use super::{ruby_array, string_match, Detector, Parameter, SniffResult};
use crate::context::ContextError;

pub fn sniff(detector: &Detector) -> SniffResult {
    let fully_qualified_name = detector.contexts.full_name(detector.context)?;
    let module_name = detector.tree().module_simple_name(detector.expression());
    if is_acceptable_name(detector, &module_name, &fully_qualified_name)? {
        return Ok(Vec::new());
    }
    Ok(vec![detector.smell_warning(
        vec![detector.source_line()?],
        format!("has the name '{module_name}'"),
        vec![("name", Parameter::String(module_name))],
    )?])
}

/// `acceptable_name?(module_name:, fully_qualified_name:)`.
fn is_acceptable_name(detector: &Detector, module_name: &str, fully_qualified_name: &str) -> Result<bool, ContextError> {
    for accept_pattern in ruby_array(detector.value("accept")?) {
        if string_match(fully_qualified_name, &accept_pattern)? {
            return Ok(true);
        }
    }
    for reject_pattern in ruby_array(detector.value("reject")?) {
        if string_match(module_name, &reject_pattern)? {
            return Ok(false);
        }
    }
    Ok(true)
}
