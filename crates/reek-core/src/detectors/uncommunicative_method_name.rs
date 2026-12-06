//! `UncommunicativeMethodName`: a method name matching a `reject` pattern
//! and no `accept` pattern.

use super::{ruby_array, string_match, Detector, Parameter, SniffResult};
use crate::context::ContextError;

pub fn sniff(detector: &Detector) -> SniffResult {
    let name = detector.contexts.name(detector.context).to_s().to_string();
    if is_acceptable_name(detector, &name)? {
        return Ok(Vec::new());
    }
    Ok(vec![detector.smell_warning(
        vec![detector.source_line()?],
        format!("has the name '{name}'"),
        vec![("name", Parameter::String(name))],
    )?])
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
