//! `TooManyInstanceVariables`: a class assigning more than
//! `max_instance_variables` instance variables (outside `||=`).

use super::{exceeds, Detector, Parameter, SniffResult};
use crate::node::Name;

pub fn sniff(detector: &Detector) -> SniffResult {
    let tree = detector.tree();
    let mut variables: Vec<Name> = Vec::new();
    for ivasgn in detector.contexts.local_nodes(detector.context, &["ivasgn"], &["or_asgn"]) {
        let name = tree.name(ivasgn);
        if !variables.contains(&name) {
            variables.push(name);
        }
    }
    let count = variables.len() as i64;
    if !exceeds(count, &detector.value("max_instance_variables")?)? {
        return Ok(Vec::new());
    }
    Ok(vec![detector.smell_warning(
        vec![detector.source_line()?],
        format!("has at least {count} instance variables"),
        vec![("count", Parameter::Integer(count))],
    )?])
}
