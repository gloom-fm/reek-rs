//! `UtilityFunction`: an instance method that calls methods but does not
//! depend on instance state.

use super::{Detector, SniffResult};

pub fn sniff(detector: &Detector) -> SniffResult {
    let contexts = detector.contexts;
    if contexts.is_singleton_method(detector.context) || contexts.is_module_function(detector.context) {
        return Ok(Vec::new());
    }
    if contexts.references_self(detector.context) {
        return Ok(Vec::new());
    }
    // `num_helper_methods`
    if contexts.local_nodes(detector.context, &["send"], &[]).is_empty() {
        return Ok(Vec::new());
    }
    // `ignore_method?`
    if contexts.has_non_public_visibility(detector.context) && detector.value("public_methods_only")?.is_truthy() {
        return Ok(Vec::new());
    }
    Ok(vec![detector.smell_warning(
        vec![detector.source_line()?],
        "doesn't depend on instance state (maybe move it to another class?)".to_string(),
        Vec::new(),
    )?])
}
