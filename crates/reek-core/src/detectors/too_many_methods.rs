//! `TooManyMethods`: a class defining more than `max_methods` methods.

use super::{exceeds, Detector, Parameter, SniffResult};

pub fn sniff(detector: &Detector) -> SniffResult {
    let actual = detector.contexts.node_instance_methods(detector.context).len() as i64;
    if !exceeds(actual, &detector.value("max_methods")?)? {
        return Ok(Vec::new());
    }
    Ok(vec![detector.smell_warning(
        vec![detector.source_line()?],
        format!("has at least {actual} methods"),
        vec![("count", Parameter::Integer(actual))],
    )?])
}
