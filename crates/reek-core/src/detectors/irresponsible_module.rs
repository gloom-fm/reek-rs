//! `IrresponsibleModule`: a class or module without a descriptive comment,
//! unless it only namespaces other modules, classes and constants.

use super::{Detector, SniffResult};

pub fn sniff(detector: &Detector) -> SniffResult {
    let contexts = detector.contexts;
    if contexts.is_descriptively_commented(detector.context)? || contexts.is_namespace_module(detector.context) {
        return Ok(Vec::new());
    }
    Ok(vec![detector.smell_warning(vec![detector.source_line()?], "has no descriptive comment".to_string(), Vec::new())?])
}
