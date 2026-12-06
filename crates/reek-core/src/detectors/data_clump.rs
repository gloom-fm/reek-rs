//! `DataClump`: the same group of parameters taken by several methods of a
//! class or module.

use super::{at_least, line, Detector, Parameter, SniffResult};
use crate::ast::NodeId;
use crate::context::ContextError;
use crate::node::Name;
use crate::yaml::Value;

pub fn sniff(detector: &Detector) -> SniffResult {
    let tree = detector.tree();
    let candidate_methods = detector.contexts.node_instance_methods(detector.context);
    let arg_names: Vec<Vec<Name>> =
        candidate_methods.iter().map(|method| tree.arg_names(*method)).collect::<Result<_, _>>()?;
    let mut smells = Vec::new();
    for clump in candidate_clumps(detector, &arg_names)? {
        let methods: Vec<NodeId> = candidate_methods
            .iter()
            .zip(&arg_names)
            .filter(|(_, names)| intersection(&clump, names) == clump)
            .map(|(method, _)| *method)
            .collect();
        let count = methods.len();
        let names: Vec<String> = clump.iter().map(|name| name.to_s().to_string()).collect();
        let printed: Vec<String> = names.iter().map(|name| format!("'{name}'")).collect();
        smells.push(detector.smell_warning(
            methods.iter().map(|method| line(tree, *method)).collect::<Result<_, _>>()?,
            format!("takes parameters [{}] to {count} methods", printed.join(", ")),
            vec![("parameters", Parameter::Strings(names)), ("count", Parameter::Integer(count as i64))],
        )?);
    }
    Ok(smells)
}

/// `candidate_clumps`: for each combination of `max_copies + 1` methods,
/// the argument names all of them take (`inject(:&)`) without `nil`,
/// sorted; those with at least `min_clump_size` names, without duplicates.
fn candidate_clumps(detector: &Detector, arg_names: &[Vec<Name>]) -> Result<Vec<Vec<Name>>, ContextError> {
    let size = integer(&detector.value("max_copies")?, "+")? + 1;
    if size == 0 {
        // `[[]].map { [].inject(:&) }` is `nil.compact`.
        return Err(ContextError::Unexpected("undefined method 'compact' for nil".to_string()));
    }
    if size < 0 || size as usize > arg_names.len() {
        return Ok(Vec::new());
    }
    // Reek reads `min_clump_size` when selecting from the first
    // combination; there is at least one.
    let min_clump_size = detector.value("min_clump_size")?;
    let mut search = ClumpSearch { arg_names, size: size as usize, min_clump_size: &min_clump_size, clumps: Vec::new() };
    search.combine(0, &mut Vec::new(), None)?;
    Ok(search.clumps)
}

/// An Integer configuration value (`combination` truncates a Float).
fn integer(value: &Value, method: &str) -> Result<i64, ContextError> {
    match value {
        Value::Int(value) => Ok(*value),
        Value::Float(value) => Ok(*value as i64),
        other => Err(ContextError::Unexpected(format!("undefined method '{method}' for an instance of {}", other.class_name()))),
    }
}

/// Enumerates the combinations in `Array#combination` order, skipping
/// those whose common names (which only shrink as methods are added)
/// already number fewer than `min_clump_size`.
struct ClumpSearch<'a> {
    arg_names: &'a [Vec<Name>],
    size: usize,
    min_clump_size: &'a Value,
    clumps: Vec<Vec<Name>>,
}

impl ClumpSearch<'_> {
    fn combine(&mut self, start: usize, chosen: &mut Vec<usize>, common: Option<&[Name]>) -> Result<(), ContextError> {
        if chosen.len() == self.size {
            // `inject` returns a single method's names as they are.
            let mut clump: Vec<Name> = common.expect("at least one method is chosen").to_vec();
            clump.retain(|name| *name != Name::Nil);
            clump.sort_by(|a, b| a.to_s().as_bytes().cmp(b.to_s().as_bytes()));
            if at_least(clump.len() as i64, self.min_clump_size)? && !self.clumps.contains(&clump) {
                self.clumps.push(clump);
            }
            return Ok(());
        }
        for index in start..=self.arg_names.len() - (self.size - chosen.len()) {
            let names = match common {
                None => self.arg_names[index].clone(),
                Some(common) => intersection(common, &self.arg_names[index]),
            };
            if chosen.len() + 1 < self.size && common.is_some() {
                let named = names.iter().filter(|name| **name != Name::Nil).count();
                if !at_least(named as i64, self.min_clump_size)? {
                    continue;
                }
            }
            chosen.push(index);
            self.combine(index + 1, chosen, Some(&names))?;
            chosen.pop();
        }
        Ok(())
    }
}

/// `Array#&`: the elements of `a` that are in `b`, without duplicates.
fn intersection(a: &[Name], b: &[Name]) -> Vec<Name> {
    let mut out: Vec<Name> = Vec::new();
    for name in a {
        if b.contains(name) && !out.contains(name) {
            out.push(name.clone());
        }
    }
    out
}
