//! `TooManyStatements`: a method with more than `max_statements`
//! statements, as `ContextBuilder` counts them.

use super::{exceeds, Detector, Parameter, SniffResult};

pub fn sniff(detector: &Detector) -> SniffResult {
    let count = detector.contexts.number_of_statements(detector.context);
    if !exceeds(count, &detector.value("max_statements")?)? {
        return Ok(Vec::new());
    }
    Ok(vec![detector.smell_warning(
        vec![detector.source_line()?],
        format!("has approx {count} statements"),
        vec![("count", Parameter::Integer(count))],
    )?])
}
