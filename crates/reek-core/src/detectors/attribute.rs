//! `Attribute`: a public attribute writer (`attr_writer`, `attr_accessor`,
//! `attr ..., true`).

use super::{line, Detector, SniffResult};
use crate::context::Visibility;

pub fn sniff(detector: &Detector) -> SniffResult {
    if detector.contexts.context(detector.context).visibility != Visibility::Public {
        return Ok(Vec::new());
    }
    let line = line(detector.tree(), detector.expression())?;
    Ok(vec![detector.smell_warning(vec![line], "is a writable attribute".to_string(), Vec::new())?])
}
