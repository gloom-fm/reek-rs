//! `ClassVariable`: a class variable read or assigned in a class or
//! module, one smell per variable.

use indexmap::IndexMap;

use super::{line, Detector, Parameter, SniffResult};
use crate::node::Name;

pub fn sniff(detector: &Detector) -> SniffResult {
    let tree = detector.tree();
    let mut occurrences: IndexMap<Name, Vec<usize>> = IndexMap::new();
    for node in detector.contexts.local_nodes(detector.context, &["cvar", "cvasgn", "cvdecl"], &[]) {
        occurrences.entry(tree.name(node)).or_default().push(line(tree, node)?);
    }
    let mut smells = Vec::new();
    for (variable, lines) in occurrences {
        let variable = variable.to_s().to_string();
        smells.push(detector.smell_warning(
            lines,
            format!("declares the class variable '{variable}'"),
            vec![("name", Parameter::String(variable))],
        )?);
    }
    Ok(smells)
}
