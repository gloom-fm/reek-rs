//! `TooManyConstants`: a class or module assigning more than
//! `max_constants` constants (not counting module definitions).

use super::{exceeds, Detector, Parameter, SniffResult};

pub fn sniff(detector: &Detector) -> SniffResult {
    let tree = detector.tree();
    let casgns = detector.contexts.local_nodes(detector.context, &["casgn"], &[]);
    let count = casgns.into_iter().filter(|casgn| !tree.defines_module(*casgn)).count() as i64;
    if !exceeds(count, &detector.value("max_constants")?)? {
        return Ok(Vec::new());
    }
    Ok(vec![detector.smell_warning(
        vec![detector.source_line()?],
        format!("has {count} constants"),
        vec![("count", Parameter::Integer(count))],
    )?])
}
