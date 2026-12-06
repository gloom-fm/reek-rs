//! `FeatureEnvy`: a method that refers to another object more than to
//! `self`.

use super::{Detector, Parameter, SniffResult};
use crate::context::ContextError;

pub fn sniff(detector: &Detector) -> SniffResult {
    let contexts = detector.contexts;
    if contexts.is_singleton_method(detector.context) || contexts.is_module_function(detector.context) {
        return Ok(Vec::new());
    }
    if !contexts.references_self(detector.context) {
        return Ok(Vec::new());
    }
    let refs = &contexts.context(detector.context).refs;
    if refs.self_is_max() {
        return Ok(Vec::new());
    }
    let mut smells = Vec::new();
    for (name, lines) in refs.most_popular() {
        let lines = lines
            .iter()
            .map(|line| line.ok_or_else(|| ContextError::Unexpected("a reference without a line".to_string())))
            .collect::<Result<_, _>>()?;
        smells.push(detector.smell_warning(
            lines,
            format!("refers to '{name}' more than self (maybe move it to another class?)"),
            vec![("name", Parameter::String(name.to_string()))],
        )?);
    }
    Ok(smells)
}
