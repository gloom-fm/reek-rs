//! `SubclassedFromCoreClass`: a class inheriting from `Array`, `Hash` or
//! `String`.

use super::{Detector, Parameter, SniffResult};
use crate::node::Name;

/// `CORE_CLASSES`.
const CORE_CLASSES: [&str; 3] = ["Array", "Hash", "String"];

pub fn sniff(detector: &Detector) -> SniffResult {
    let tree = detector.tree();
    let Some(superclass) = tree.superclass(detector.expression()) else { return Ok(Vec::new()) };
    let Name::String(superclass_name) = tree.name(superclass) else { return Ok(Vec::new()) };
    if !CORE_CLASSES.contains(&superclass_name.as_str()) {
        return Ok(Vec::new());
    }
    Ok(vec![detector.smell_warning(
        vec![detector.source_line()?],
        format!("inherits from core class '{superclass_name}'"),
        vec![("ancestor", Parameter::String(superclass_name))],
    )?])
}
