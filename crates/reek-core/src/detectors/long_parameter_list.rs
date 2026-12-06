//! `LongParameterList`: a method taking more than `max_params` arguments
//! (`initialize` may take 5).

use super::{exceeds, Detector, Parameter, SniffResult};

pub fn sniff(detector: &Detector) -> SniffResult {
    let count = detector.tree().arg_names(detector.expression())?.len() as i64;
    if !exceeds(count, &detector.value("max_params")?)? {
        return Ok(Vec::new());
    }
    Ok(vec![detector.smell_warning(
        vec![detector.source_line()?],
        format!("has {count} parameters"),
        vec![("count", Parameter::Integer(count))],
    )?])
}
