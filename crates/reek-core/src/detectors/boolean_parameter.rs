//! `BooleanParameter`: a parameter defaulting to `true` or `false`.

use super::{Detector, Parameter, SniffResult};

pub fn sniff(detector: &Detector) -> SniffResult {
    let tree = detector.tree();
    let mut smells = Vec::new();
    for (parameter, value) in detector.contexts.default_assignments(detector.context)? {
        if !matches!(tree.ty(value), "true" | "false") {
            continue;
        }
        let parameter = parameter.to_s().to_string();
        smells.push(detector.smell_warning(
            vec![detector.source_line()?],
            format!("has boolean parameter '{parameter}'"),
            vec![("parameter", Parameter::String(parameter))],
        )?);
    }
    Ok(smells)
}
