//! `ModuleInitialize`: a module defining `initialize`.

use super::{Detector, SniffResult};

pub fn sniff(detector: &Detector) -> SniffResult {
    let contexts = detector.contexts;
    let defines_initialize = contexts
        .defined_instance_methods(detector.context, None)
        .into_iter()
        .any(|method| contexts.name(method).is_symbol("initialize"));
    if !defines_initialize {
        return Ok(Vec::new());
    }
    Ok(vec![detector.smell_warning(vec![detector.source_line()?], "has initialize method".to_string(), Vec::new())?])
}
