//! `ManualDispatch`: a method calling `respond_to?`.

use super::{line, Detector, SniffResult};

pub fn sniff(detector: &Detector) -> SniffResult {
    let tree = detector.tree();
    let smelly_nodes: Vec<_> = detector
        .contexts
        .local_nodes(detector.context, &["send"], &[])
        .into_iter()
        .filter(|node| tree.name(*node).is_symbol("respond_to?"))
        .collect();
    if smelly_nodes.is_empty() {
        return Ok(Vec::new());
    }
    let lines = smelly_nodes.iter().map(|node| line(tree, *node)).collect::<Result<_, _>>()?;
    Ok(vec![detector.smell_warning(lines, "manually dispatches method call".to_string(), Vec::new())?])
}
