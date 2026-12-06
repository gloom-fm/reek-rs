//! `MissingSafeMethod`: a bang method (`save!`) without a method of the
//! same name without the bang.

use super::{array_items, line, Detector, Parameter, SniffResult};
use crate::yaml::Value;

pub fn sniff(detector: &Detector) -> SniffResult {
    let tree = detector.tree();
    let methods = detector.contexts.node_instance_methods(detector.context);
    let mut ignore_method_names = None;
    let mut smells = Vec::new();
    for method in &methods {
        let name = tree.name(*method).to_s().to_string();
        // `ends_with_bang?`
        let Some(name_without_bang) = name.strip_suffix('!') else { continue };
        // `ignore_method?`
        if ignore_method_names.is_none() {
            ignore_method_names = Some(array_items(&detector.value("exclude")?, "include?")?);
        }
        if ignore_method_names.as_ref().expect("read above").contains(&Value::Str(name.clone())) {
            continue;
        }
        // `version_without_bang_exists?`
        if methods.iter().any(|other| tree.name(*other).to_s() == name_without_bang) {
            continue;
        }
        smells.push(detector.smell_warning(
            vec![line(tree, *method)?],
            format!("has missing safe method '{name}'"),
            vec![("name", Parameter::String(name))],
        )?);
    }
    Ok(smells)
}
