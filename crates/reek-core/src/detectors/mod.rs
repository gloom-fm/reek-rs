//! Reek's smell detectors (`Reek::SmellDetectors`), in the order
//! `DetectorRepository.smell_types` runs them: sorted by class name.
//!
//! [`DetectorClass`] holds what Reek's detector classes declare (smell
//! type, context types, default configuration) and the detector's `sniff`.
//! [`Detector`] is a detector instance examining one context, with
//! `BaseDetector`'s `run`, `value` and `smell_warning`.

mod attribute;
mod boolean_parameter;
mod class_variable;
mod control_parameter;
mod data_clump;
mod duplicate_method_call;
mod feature_envy;
mod instance_variable_assumption;
mod irresponsible_module;
mod long_parameter_list;
mod long_yield_list;
mod manual_dispatch;
mod missing_safe_method;
mod module_initialize;
mod nested_iterators;
mod nil_check;
mod repeated_conditional;
mod subclassed_from_core_class;
mod too_many_constants;
mod too_many_instance_variables;
mod too_many_methods;
mod too_many_statements;
mod uncommunicative_method_name;
mod uncommunicative_module_name;
mod uncommunicative_parameter_name;
mod uncommunicative_variable_name;
mod unused_parameters;
mod unused_private_method;
mod utility_function;

use indexmap::IndexMap;

use crate::ast::{NodeId, Tree};
use crate::code_comment::DetectorOptions;
use crate::context::{ContextError, ContextId, ContextTree};
use crate::ruby_regexp::RubyRegexp;
use crate::yaml::Value;

/// A detector's findings in one context, or why examining it failed.
pub type SniffResult = Result<Vec<SmellWarning>, ContextError>;

/// A detector class: its smell type, the context types it examines
/// (`contexts`) and its options beyond `enabled` and `exclude`.
pub struct DetectorClass {
    pub smell_type: &'static str,
    pub contexts: &'static [&'static str],
    /// The `default_config` entries after `enabled` and `exclude`.
    options: fn() -> Vec<(&'static str, Value)>,
    /// `default_config['enabled']`.
    enabled: bool,
    /// `default_config['exclude']`.
    exclude: &'static [&'static str],
    /// `sniff`: the smells in the detector's context.
    sniff: fn(&Detector) -> SniffResult,
}

impl DetectorClass {
    /// `default_config`.
    pub fn default_config(&self) -> IndexMap<String, Value> {
        let mut config = IndexMap::new();
        config.insert("enabled".to_string(), Value::Bool(self.enabled));
        let exclude = self.exclude.iter().map(|name| Value::Str(name.to_string())).collect();
        config.insert("exclude".to_string(), Value::Array(exclude));
        for (key, value) in (self.options)() {
            config.insert(key.to_string(), value);
        }
        config
    }

    /// `configuration_keys`: the `default_config` keys.
    pub fn configuration_keys(&self) -> Vec<String> {
        self.default_config().into_keys().collect()
    }
}

const METHOD_CONTEXTS: &[&str] = &["def", "defs"];

fn no_options() -> Vec<(&'static str, Value)> {
    Vec::new()
}

fn int(value: i64) -> Value {
    Value::Int(value)
}

fn strings(names: &[&str]) -> Value {
    Value::Array(names.iter().map(|name| Value::Str(name.to_string())).collect())
}

fn regexps(sources: &[&str]) -> Value {
    let compile = |source: &&str| Value::Regexp(RubyRegexp::new(source, "").expect("a default pattern compiles"));
    Value::Array(sources.iter().map(compile).collect())
}

const fn detector(
    smell_type: &'static str,
    contexts: &'static [&'static str],
    options: fn() -> Vec<(&'static str, Value)>,
    sniff: fn(&Detector) -> SniffResult,
) -> DetectorClass {
    DetectorClass { smell_type, contexts, options, enabled: true, exclude: &[], sniff }
}

/// Every detector, sorted by name.
pub static DETECTORS: [DetectorClass; 29] = [
    detector("Attribute", &["sym"], no_options, attribute::sniff),
    detector("BooleanParameter", METHOD_CONTEXTS, no_options, boolean_parameter::sniff),
    detector("ClassVariable", &["class", "module"], no_options, class_variable::sniff),
    detector("ControlParameter", METHOD_CONTEXTS, no_options, control_parameter::sniff),
    detector("DataClump", &["class", "module"], || vec![("max_copies", int(2)), ("min_clump_size", int(2))], data_clump::sniff),
    detector("DuplicateMethodCall", METHOD_CONTEXTS, || vec![("max_calls", int(1)), ("allow_calls", strings(&[]))], duplicate_method_call::sniff),
    detector("FeatureEnvy", METHOD_CONTEXTS, no_options, feature_envy::sniff),
    detector("InstanceVariableAssumption", &["class"], no_options, instance_variable_assumption::sniff),
    detector("IrresponsibleModule", &["casgn", "class", "module"], no_options, irresponsible_module::sniff),
    detector("LongParameterList", METHOD_CONTEXTS, || {
        let mut initialize = IndexMap::new();
        initialize.insert("max_params".to_string(), int(5));
        let mut overrides = IndexMap::new();
        overrides.insert("initialize".to_string(), Value::Hash(initialize));
        vec![("max_params", int(3)), ("overrides", Value::Hash(overrides))]
    }, long_parameter_list::sniff),
    detector("LongYieldList", METHOD_CONTEXTS, || vec![("max_params", int(3))], long_yield_list::sniff),
    detector("ManualDispatch", METHOD_CONTEXTS, no_options, manual_dispatch::sniff),
    detector("MissingSafeMethod", &["class"], no_options, missing_safe_method::sniff),
    detector("ModuleInitialize", &["module"], no_options, module_initialize::sniff),
    detector("NestedIterators", METHOD_CONTEXTS, || {
        vec![("max_allowed_nesting", int(1)), ("ignore_iterators", strings(&["tap", "Tempfile.create"]))]
    }, nested_iterators::sniff),
    detector("NilCheck", METHOD_CONTEXTS, no_options, nil_check::sniff),
    detector("RepeatedConditional", &["class"], || vec![("max_ifs", int(2))], repeated_conditional::sniff),
    detector("SubclassedFromCoreClass", &["class", "casgn"], no_options, subclassed_from_core_class::sniff),
    detector("TooManyConstants", &["class", "module"], || vec![("max_constants", int(5))], too_many_constants::sniff),
    detector("TooManyInstanceVariables", &["class"], || vec![("max_instance_variables", int(4))], too_many_instance_variables::sniff),
    detector("TooManyMethods", &["class"], || vec![("max_methods", int(15))], too_many_methods::sniff),
    DetectorClass {
        exclude: &["initialize"],
        ..detector("TooManyStatements", METHOD_CONTEXTS, || vec![("max_statements", int(5))], too_many_statements::sniff)
    },
    detector("UncommunicativeMethodName", METHOD_CONTEXTS, || {
        vec![("reject", regexps(&["^[a-z]$", "[0-9]$", "[A-Z]"])), ("accept", strings(&[]))]
    }, uncommunicative_method_name::sniff),
    detector("UncommunicativeModuleName", &["module", "class"], || {
        vec![("reject", regexps(&["^.$", "[0-9]$"])), ("accept", strings(&[]))]
    }, uncommunicative_module_name::sniff),
    detector("UncommunicativeParameterName", METHOD_CONTEXTS, || {
        vec![("reject", regexps(&["^.$", "[0-9]$", "[A-Z]", "^_"])), ("accept", strings(&[]))]
    }, uncommunicative_parameter_name::sniff),
    detector("UncommunicativeVariableName", &["module", "class", "def", "defs"], || {
        vec![("reject", regexps(&["^.$", "[0-9]$", "[A-Z]"])), ("accept", regexps(&["^_$"]))]
    }, uncommunicative_variable_name::sniff),
    detector("UnusedParameters", METHOD_CONTEXTS, no_options, unused_parameters::sniff),
    DetectorClass { enabled: false, ..detector("UnusedPrivateMethod", &["class"], no_options, unused_private_method::sniff) },
    detector("UtilityFunction", &["def"], || vec![("public_methods_only", Value::Bool(false))], utility_function::sniff),
];

/// `DetectorRepository#examine(context)`: runs each detector for the
/// context's type (among those in `filter_by_smells`, unless it is empty),
/// configured with its default configuration merged with `directive` (the
/// configuration file's settings for the file).
pub fn examine(
    contexts: &ContextTree,
    context: ContextId,
    directive: &IndexMap<String, DetectorOptions>,
    filter_by_smells: &[String],
) -> SniffResult {
    let ty = contexts.ty(context);
    let is_eligible =
        |class: &&DetectorClass| filter_by_smells.is_empty() || filter_by_smells.iter().any(|name| name == class.smell_type);
    let mut smells = Vec::new();
    for class in DETECTORS.iter().filter(is_eligible).filter(|class| class.contexts.contains(&ty)) {
        let mut config = class.default_config();
        if let Some(options) = directive.get(class.smell_type) {
            for (key, value) in options {
                config.insert(key.clone(), value.clone());
            }
        }
        let detector = Detector { class, config, contexts, context };
        smells.extend(detector.run()?);
    }
    Ok(smells)
}

/// A detector examining one context.
pub struct Detector<'a, 'tree> {
    class: &'static DetectorClass,
    /// `config`: the default configuration merged with the directive's.
    config: DetectorOptions,
    pub contexts: &'a ContextTree<'tree>,
    pub context: ContextId,
}

impl<'tree> Detector<'_, 'tree> {
    /// `run`: the smells, unless the detector is disabled or the context
    /// is excluded.
    fn run(&self) -> SniffResult {
        if !self.is_enabled()? {
            return Ok(Vec::new());
        }
        if self.is_exception()? {
            return Ok(Vec::new());
        }
        (self.class.sniff)(self)
    }

    /// `enabled?`: enabled by the configuration, and not disabled by a
    /// comment directive (`enabled: false`).
    fn is_enabled(&self) -> Result<bool, ContextError> {
        if !self.config.get("enabled").is_some_and(Value::is_truthy) {
            return Ok(false);
        }
        let disabled = matches!(self.config_for(self.context)?.get("enabled"), Some(Value::Bool(false)));
        Ok(!disabled)
    }

    /// `exception?`: the context matches `exclude`.
    fn is_exception(&self) -> Result<bool, ContextError> {
        let exclude = self.value("exclude")?;
        self.contexts.matches(self.context, &exclude)
    }

    fn config_for(&self, context: ContextId) -> Result<DetectorOptions, ContextError> {
        self.contexts.config_for(context, self.class.smell_type)
    }

    /// `value(key, context)`: a truthy comment directive value, else the
    /// first override for a context name matching the context, else the
    /// configuration's.
    pub fn value(&self, key: &str) -> Result<Value, ContextError> {
        if let Some(value) = self.config_for(self.context)?.get(key).filter(|value| value.is_truthy()) {
            return Ok(value.clone());
        }
        // `SmellConfiguration#value`
        if let Some(overrides) = self.config.get("overrides") {
            let Value::Hash(overrides) = overrides else {
                return Err(no_method("keys", overrides));
            };
            let mut matching = Vec::new();
            for (context_name, override_config) in overrides {
                if self.contexts.matches(self.context, &Value::Array(vec![Value::Str(context_name.clone())]))? {
                    matching.push(override_config);
                }
            }
            for override_config in matching {
                let Value::Hash(override_config) = override_config else {
                    return Err(no_method("key?", override_config));
                };
                if let Some(value) = override_config.get(key) {
                    return Ok(value.clone());
                }
            }
        }
        self.config.get(key).cloned().ok_or_else(|| ContextError::Unexpected(format!("key not found: {key:?}")))
    }

    pub fn tree(&self) -> &'tree Tree {
        self.contexts.tree
    }

    /// `expression`: the context's node.
    pub fn expression(&self) -> NodeId {
        self.contexts.context(self.context).exp
    }

    /// `source_line`: the context's first line.
    pub fn source_line(&self) -> Result<usize, ContextError> {
        line(self.tree(), self.expression())
    }

    /// `smell_warning(lines:, message:, parameters:)`.
    pub fn smell_warning(
        &self,
        lines: Vec<usize>,
        message: String,
        parameters: Vec<(&'static str, Parameter)>,
    ) -> Result<SmellWarning, ContextError> {
        Ok(SmellWarning {
            smell_type: self.class.smell_type,
            source: self.contexts.origin.to_string(),
            context: self.contexts.full_name(self.context)?,
            lines,
            message,
            parameters,
        })
    }
}

/// `node.line`, which every node Reek reports a line for has.
pub fn line(tree: &Tree, node: NodeId) -> Result<usize, ContextError> {
    tree.line(node).ok_or_else(|| ContextError::Unexpected(format!("a {} node without a location", tree.ty(node))))
}

fn no_method(method: &str, receiver: &Value) -> ContextError {
    ContextError::Unexpected(format!("undefined method '{method}' for an instance of {}", receiver.class_name()))
}

/// A smell (`Reek::SmellWarning`).
#[derive(Clone, Debug, PartialEq)]
pub struct SmellWarning {
    pub smell_type: &'static str,
    /// The file's origin.
    pub source: String,
    /// The full name of the context the smell is in.
    pub context: String,
    pub lines: Vec<usize>,
    pub message: String,
    /// Detector-specific details, in the order the detector gives them.
    pub parameters: Vec<(&'static str, Parameter)>,
}

impl SmellWarning {
    /// `identifying_values`, which `<=>`, `eql?` and `hash` compare.
    pub fn identifying_values(&self) -> (&str, &str, &str, &[usize]) {
        (self.smell_type, &self.context, &self.message, &self.lines)
    }
}

/// A value in [`SmellWarning::parameters`].
#[derive(Clone, Debug, PartialEq)]
pub enum Parameter {
    String(String),
    Integer(i64),
    Strings(Vec<String>),
}

/// `count > limit`, with Ruby's `Integer#>`: the limit may be an Integer
/// or a Float; anything else fails.
pub fn exceeds(count: i64, limit: &Value) -> Result<bool, ContextError> {
    compare(count, limit).map(|ordering| ordering == Some(std::cmp::Ordering::Greater))
}

/// `count >= limit`, with Ruby's `Integer#>=`.
pub fn at_least(count: i64, limit: &Value) -> Result<bool, ContextError> {
    compare(count, limit).map(|ordering| matches!(ordering, Some(std::cmp::Ordering::Greater | std::cmp::Ordering::Equal)))
}

/// `None` when the limit is NaN, which no comparison satisfies.
fn compare(count: i64, limit: &Value) -> Result<Option<std::cmp::Ordering>, ContextError> {
    match limit {
        Value::Int(limit) => Ok(Some(count.cmp(limit))),
        Value::Float(limit) => Ok((count as f64).partial_cmp(limit)),
        other => Err(ContextError::Unexpected(format!("comparison of Integer with {} failed", comparison_operand(other)))),
    }
}

fn comparison_operand(value: &Value) -> String {
    match value {
        Value::Nil => "nil".to_string(),
        Value::Bool(value) => value.to_string(),
        other => other.class_name().to_string(),
    }
}

/// `String#match(pattern)` is truthy: a String pattern is compiled as a
/// regexp, a Regexp used as is.
pub fn string_match(text: &str, pattern: &Value) -> Result<bool, ContextError> {
    let regexp = match pattern {
        Value::Str(source) => RubyRegexp::new(source, "").map_err(ContextError::Unexpected)?,
        Value::Regexp(regexp) => regexp.clone(),
        other => {
            return Err(ContextError::Unexpected(format!("wrong argument type {} (expected Regexp)", other.class_name())));
        }
    };
    Ok(regexp.is_match(text.as_bytes()))
}

/// `/#{pattern}/ =~ text` is truthy: the pattern's `to_s` is the source,
/// so a String is a pattern and a Regexp keeps its options.
pub fn interpolated_match(pattern: &Value, text: &[u8]) -> Result<bool, ContextError> {
    let regexp = match pattern {
        Value::Regexp(regexp) => regexp.clone(),
        other => RubyRegexp::new(&other.to_s(), "").map_err(ContextError::Unexpected)?,
    };
    Ok(regexp.is_match(text))
}

/// `Array(value)`.
pub fn ruby_array(value: Value) -> Vec<Value> {
    match value {
        Value::Nil => Vec::new(),
        Value::Array(items) => items,
        Value::Hash(hash) => hash.into_iter().map(|(key, value)| Value::Array(vec![Value::Str(key), value])).collect(),
        other => vec![other],
    }
}

/// The items of a configuration value used as an array (`any?`,
/// `include?`): only Arrays have them here.
pub fn array_items(value: &Value, method: &str) -> Result<Vec<Value>, ContextError> {
    match value {
        Value::Array(items) => Ok(items.clone()),
        other => Err(no_method(method, other)),
    }
}

/// A `Hash` keyed by node (`eql?` and `hash`), in insertion order.
pub struct NodeMap<V> {
    entries: Vec<(NodeId, V)>,
    buckets: std::collections::HashMap<u64, Vec<usize>>,
}

impl<V> Default for NodeMap<V> {
    fn default() -> Self {
        Self::new()
    }
}

impl<V> NodeMap<V> {
    pub fn new() -> Self {
        NodeMap { entries: Vec::new(), buckets: std::collections::HashMap::new() }
    }

    /// The value for `node`'s key, created with `default` when new.
    pub fn entry(&mut self, tree: &Tree, node: NodeId, default: impl FnOnce() -> V) -> &mut V {
        let bucket = self.buckets.entry(tree.node_hash(node)).or_default();
        let index = match bucket.iter().find(|index| tree.eql(self.entries[**index].0, node)) {
            Some(index) => *index,
            None => {
                self.entries.push((node, default()));
                bucket.push(self.entries.len() - 1);
                self.entries.len() - 1
            }
        };
        &mut self.entries[index].1
    }

    pub fn into_entries(self) -> Vec<(NodeId, V)> {
        self.entries
    }
}

/// `BaseDetector.to_detector(name).configuration_keys` for the names
/// `SmellDetectors.const_get` resolves to a detector class: the detectors
/// and `BaseDetector` itself.
pub fn configuration_keys_for(name: &str) -> Option<Vec<String>> {
    if name == "BaseDetector" {
        return Some(vec!["enabled".to_string(), "exclude".to_string()]);
    }
    find(name).map(DetectorClass::configuration_keys)
}

/// The detector with this smell type.
pub fn find(smell_type: &str) -> Option<&'static DetectorClass> {
    DETECTORS.iter().find(|detector| detector.smell_type == smell_type)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detectors_are_sorted_by_name() {
        let names: Vec<&str> = DETECTORS.iter().map(|detector| detector.smell_type).collect();
        let mut sorted = names.clone();
        sorted.sort();
        assert_eq!(names, sorted);
    }

    #[test]
    fn default_configs_match_reek() {
        let config = find("LongParameterList").unwrap().default_config();
        assert_eq!(
            Value::Hash(config).inspect(),
            r#"{"enabled"=>true, "exclude"=>[], "max_params"=>3, "overrides"=>{"initialize"=>{"max_params"=>5}}}"#
        );
        let config = find("UncommunicativeVariableName").unwrap().default_config();
        assert_eq!(
            Value::Hash(config).inspect(),
            r#"{"enabled"=>true, "exclude"=>[], "reject"=>[/^.$/, /[0-9]$/, /[A-Z]/], "accept"=>[/^_$/]}"#
        );
    }
}
