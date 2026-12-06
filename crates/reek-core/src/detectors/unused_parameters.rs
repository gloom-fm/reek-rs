//! `UnusedParameters`: a parameter the method never uses, unless the
//! method calls `super` without arguments (passing them on).

use super::{Detector, Parameter, SniffResult};

pub fn sniff(detector: &Detector) -> SniffResult {
    let contexts = detector.contexts;
    if contexts.uses_super_with_implicit_arguments(detector.context) {
        return Ok(Vec::new());
    }
    let mut smells = Vec::new();
    for param in contexts.unused_params(detector.context)? {
        let name = detector.tree().name(param).to_s().to_string();
        smells.push(detector.smell_warning(
            vec![detector.source_line()?],
            format!("has unused parameter '{name}'"),
            vec![("name", Parameter::String(name))],
        )?);
    }
    Ok(smells)
}
