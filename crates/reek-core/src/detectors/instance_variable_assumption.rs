//! `InstanceVariableAssumption`: a class reading instance variables that
//! `initialize` does not set.

use super::{Detector, Parameter, SniffResult};
use crate::node::Name;

pub fn sniff(detector: &Detector) -> SniffResult {
    let tree = detector.tree();
    let method_expressions = detector.contexts.node_instance_methods(detector.context);
    // `variables_from_context`: instance variables read, outside `||=`.
    let variables_from_context: Vec<Name> = method_expressions
        .iter()
        .flat_map(|method| tree.each_node(*method, &["ivar"], &["or_asgn"]))
        .map(|ivar| tree.name(ivar))
        .collect();
    // `variables_from_initializers`: instance variables `initialize` sets.
    let variables_from_initializers: Vec<Name> = method_expressions
        .iter()
        .filter(|method| tree.name(**method).is_symbol("initialize"))
        .flat_map(|method| tree.each_node(*method, &["ivasgn"], &[]))
        .map(|ivasgn| tree.name(ivasgn))
        .collect();
    let mut assumptions: Vec<Name> = Vec::new();
    for variable in variables_from_context {
        if !variables_from_initializers.contains(&variable) && !assumptions.contains(&variable) {
            assumptions.push(variable);
        }
    }
    let mut smells = Vec::new();
    for assumption in assumptions {
        let assumption = assumption.to_s().to_string();
        smells.push(detector.smell_warning(
            vec![detector.source_line()?],
            format!("assumes too much for instance variable '{assumption}'"),
            vec![("assumption", Parameter::String(assumption))],
        )?);
    }
    Ok(smells)
}
