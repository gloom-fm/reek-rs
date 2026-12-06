//! `LongYieldList`: a `yield` passing more than `max_params` values.

use super::{exceeds, line, Detector, Parameter, SniffResult};

pub fn sniff(detector: &Detector) -> SniffResult {
    let tree = detector.tree();
    let mut smells = Vec::new();
    for yield_node in detector.contexts.local_nodes(detector.context, &["yield"], &[]) {
        let count = tree.children(yield_node).len() as i64;
        if !exceeds(count, &detector.value("max_params")?)? {
            continue;
        }
        smells.push(detector.smell_warning(
            vec![line(tree, yield_node)?],
            format!("yields {count} parameters"),
            vec![("count", Parameter::Integer(count))],
        )?);
    }
    Ok(smells)
}
