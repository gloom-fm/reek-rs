//! `UnusedPrivateMethod` (disabled by default): a private instance method
//! the class's instance methods never call (directly or with `method`).

use super::{array_items, line, Detector, Parameter, SniffResult};
use crate::context::{ContextError, ContextId, Visibility};
use crate::node::Name;
use crate::yaml::Value;

pub fn sniff(detector: &Detector) -> SniffResult {
    let contexts = detector.contexts;
    let mut smells = Vec::new();
    for defined_method in unused_private_methods(detector) {
        if is_ignored_method(detector, defined_method)? {
            continue;
        }
        let name = contexts.name(defined_method).to_s().to_string();
        let line = line(detector.tree(), contexts.context(defined_method).exp)?;
        smells.push(detector.smell_warning(
            vec![line],
            format!("has the unused private instance method '{name}'"),
            vec![("name", Parameter::String(name))],
        )?);
    }
    Ok(smells)
}

/// `unused_private_methods`.
fn unused_private_methods(detector: &Detector) -> Vec<ContextId> {
    let contexts = detector.contexts;
    let defined_private_methods = contexts.defined_instance_methods(detector.context, Some(Visibility::Private));
    let mut called_method_names: Vec<Name> =
        contexts.instance_method_calls(detector.context).into_iter().map(|call| contexts.name(call)).collect();
    called_method_names.extend(contexts.instance_method_names_via_to_call(detector.context));
    defined_private_methods
        .into_iter()
        .filter(|defined_method| !called_method_names.contains(&contexts.name(*defined_method)))
        .collect()
}

/// `ignore_method?`: `Parent#name` contains an `exclude` string or matches
/// an `exclude` pattern.
fn is_ignored_method(detector: &Detector, method: ContextId) -> Result<bool, ContextError> {
    let contexts = detector.contexts;
    for ignore_context in array_items(&detector.value("exclude")?, "any?")? {
        let parent = contexts.context(method).parent.expect("a method has a parent");
        let full_name = format!("{}#{}", contexts.full_name(parent)?, contexts.name(method).to_s());
        let matched = match &ignore_context {
            Value::Str(text) => full_name.contains(text.as_str()),
            Value::Regexp(regexp) => regexp.is_match(full_name.as_bytes()),
            other => {
                return Err(ContextError::Unexpected(format!("no implicit conversion of {} into Integer", other.class_name())));
            }
        };
        if matched {
            return Ok(true);
        }
    }
    Ok(false)
}
