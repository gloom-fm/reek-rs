//! `UncommunicativeVariableName`: a local variable, block parameter, or (in
//! a class or module) instance variable whose name, without leading `@`,
//! `*` and `&`, matches a `reject` pattern and no `accept` pattern.

use std::cell::OnceCell;

use indexmap::IndexMap;

use super::{line, ruby_array, string_match, Detector, Parameter, SniffResult};
use crate::ast::{Child, NodeId};
use crate::context::ContextError;
use crate::yaml::Value;

/// The types a variable search does not descend into.
const SCOPE_TYPES: [&str; 4] = ["class", "module", "defs", "def"];

pub fn sniff(detector: &Detector) -> SniffResult {
    let names = Patterns { detector, accept_names: OnceCell::new(), reject_names: OnceCell::new() };
    let mut smells = Vec::new();
    for (name, lines) in variable_names(detector)? {
        if !names.is_uncommunicative_variable_name(&name)? {
            continue;
        }
        smells.push(detector.smell_warning(
            lines,
            format!("has the variable name '{name}'"),
            vec![("name", Parameter::String(name))],
        )?);
    }
    Ok(smells)
}

/// `variable_names`: each name assigned, then each block parameter, with
/// the lines it appears on.
fn variable_names(detector: &Detector) -> Result<IndexMap<String, Vec<usize>>, ContextError> {
    let mut result: IndexMap<String, Vec<usize>> = IndexMap::new();
    find_assignment_variable_names(detector, &mut result)?;
    find_block_argument_variable_names(detector, &mut result)?;
    Ok(result)
}

/// `find_assignment_variable_names`: local variables assigned in the
/// context's own scope, and in a class or module, instance variables
/// assigned anywhere in it outside nested classes and modules.
fn find_assignment_variable_names(detector: &Detector, accumulator: &mut IndexMap<String, Vec<usize>>) -> Result<(), ContextError> {
    let tree = detector.tree();
    let expression = detector.expression();
    let mut assignment_nodes = tree.each_node(expression, &["lvasgn"], &SCOPE_TYPES);
    if matches!(tree.ty(expression), "class" | "module") {
        assignment_nodes.extend(tree.each_node(expression, &["ivasgn"], &["class", "module"]));
    }
    for asgn in assignment_nodes {
        let name = tree.symbol_child(asgn, 0).expect("an assignment names its variable");
        accumulator.entry(name).or_default().push(line(tree, asgn)?);
    }
    Ok(())
}

/// `find_block_argument_variable_names`: the parameters of the blocks in a
/// class or module, or in a method's body, outside nested scopes.
fn find_block_argument_variable_names(detector: &Detector, accumulator: &mut IndexMap<String, Vec<usize>>) -> Result<(), ContextError> {
    let tree = detector.tree();
    let expression = detector.expression();
    let arg_search_exp = match tree.ty(expression) {
        "class" | "module" => Some(expression),
        "defs" | "def" => tree.method_body(expression),
        _ => None,
    };
    let Some(arg_search_exp) = arg_search_exp else { return Ok(()) };
    for args_node in tree.each_node(arg_search_exp, &["args"], &SCOPE_TYPES) {
        recursively_record_variable_names(detector, accumulator, args_node)?;
    }
    Ok(())
}

/// `recursively_record_variable_names`: each parameter's name, recorded on
/// the line of the `args` or `mlhs` node it is in.
fn recursively_record_variable_names(
    detector: &Detector,
    accumulator: &mut IndexMap<String, Vec<usize>>,
    exp: NodeId,
) -> Result<(), ContextError> {
    let tree = detector.tree();
    for subexp in tree.children(exp) {
        let Child::Node(subexp) = subexp else {
            return Err(ContextError::Unexpected("undefined method 'type' for a non-node child".to_string()));
        };
        if tree.ty(*subexp) == "mlhs" {
            recursively_record_variable_names(detector, accumulator, *subexp)?;
        } else {
            // `record_variable_name`
            let name = tree.name(*subexp);
            let varname = name.to_s().strip_prefix('*').unwrap_or(name.to_s());
            if varname.is_empty() {
                continue;
            }
            accumulator.entry(varname.to_string()).or_default().push(line(tree, exp)?);
        }
    }
    Ok(())
}

/// The `accept` and `reject` patterns, read when first needed.
struct Patterns<'a, 'b, 'tree> {
    detector: &'a Detector<'b, 'tree>,
    accept_names: OnceCell<Vec<Value>>,
    reject_names: OnceCell<Vec<Value>>,
}

impl Patterns<'_, '_, '_> {
    /// `uncommunicative_variable_name?`.
    fn is_uncommunicative_variable_name(&self, name: &str) -> Result<bool, ContextError> {
        let sanitized_name = name.trim_start_matches(['@', '*', '&']);
        Ok(!self.is_acceptable_name(sanitized_name)?)
    }

    /// `acceptable_name?`.
    fn is_acceptable_name(&self, name: &str) -> Result<bool, ContextError> {
        for accept_pattern in self.patterns(&self.accept_names, "accept")? {
            if string_match(name, accept_pattern)? {
                return Ok(true);
            }
        }
        for reject_pattern in self.patterns(&self.reject_names, "reject")? {
            if string_match(name, reject_pattern)? {
                return Ok(false);
            }
        }
        Ok(true)
    }

    fn patterns<'c>(&self, cell: &'c OnceCell<Vec<Value>>, key: &str) -> Result<&'c Vec<Value>, ContextError> {
        if cell.get().is_none() {
            let _ = cell.set(ruby_array(self.detector.value(key)?));
        }
        Ok(cell.get().expect("set above"))
    }
}
