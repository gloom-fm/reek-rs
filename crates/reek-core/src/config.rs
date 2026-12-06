//! Reek's configuration file (`Reek::Configuration::AppConfiguration`):
//! finding `.reek.yml`, loading and validating it as Reek does (Psych's
//! `YAML.load_file`, then Reek's dry-schema schema), turning `/.../`
//! strings into patterns, and choosing the directive for a file.

use std::path::{Path, PathBuf};

use indexmap::IndexMap;

use crate::detectors::DETECTORS;
use crate::examiner::Directive;
use crate::ruby_regexp::RubyRegexp;
use crate::yaml::{self, Value, YamlError};

/// `ConfigurationFileFinder::DEFAULT_FILE_NAME`.
pub const DEFAULT_FILE_NAME: &str = ".reek.yml";

/// An error loading the configuration: usually
/// `Reek::Errors::ConfigFileError`.
#[derive(Clone, Debug, PartialEq)]
pub struct ConfigError {
    /// The Ruby class of the error.
    pub class: &'static str,
    pub message: String,
}

impl ConfigError {
    fn config_file(message: String) -> Self {
        ConfigError { class: "Reek::Errors::ConfigFileError", message }
    }
}

/// The loaded configuration.
#[derive(Clone, Debug, Default)]
pub struct AppConfiguration {
    /// `default_directive`: the `detectors` section, by detector.
    default_directive: Directive,
    /// `directory_directives`: the `directories` section, by directory
    /// (without a trailing `/`), in file order.
    directory_directives: Vec<(String, Directive)>,
    /// The `exclude_paths` patterns, as written. Reek expands them with
    /// `Dir[]` when loading; callers do that themselves.
    exclude_paths: Vec<String>,
}

impl AppConfiguration {
    /// `AppConfiguration.from_default_path`: the `.reek.yml` in the current
    /// directory or the nearest directory above it, else in the home
    /// directory; the default configuration when there is none.
    pub fn from_default_path() -> Result<Self, ConfigError> {
        let current = std::env::current_dir()
            .map_err(|error| ConfigError { class: "Errno::ENOENT", message: error.to_string() })?;
        let home = std::env::var_os("HOME").map(PathBuf::from);
        match find(&current, home.as_deref()) {
            Some(path) => Self::from_path(&path),
            None => Ok(Self::default()),
        }
    }

    /// `AppConfiguration.from_path(path)`.
    pub fn from_path(path: &Path) -> Result<Self, ConfigError> {
        let values = load_from_file(path)?;
        Self::from_values(values)
    }

    /// `AppConfiguration.new(values:)`: `load_values`.
    fn from_values(values: IndexMap<String, Value>) -> Result<Self, ConfigError> {
        let mut configuration = AppConfiguration::default();
        for (key, value) in values {
            match (key.as_str(), value) {
                ("exclude_paths", Value::Array(paths)) => {
                    configuration.exclude_paths.extend(paths.into_iter().map(|path| path.to_s()));
                }
                ("directories", Value::Hash(directories)) => configuration.add_directories(directories)?,
                ("detectors", Value::Hash(detectors)) => {
                    for (name, options) in detectors {
                        let Value::Hash(options) = options else { continue };
                        let directive = configuration.default_directive.entry(name).or_default();
                        directive.extend(options);
                    }
                }
                _ => {}
            }
        }
        Ok(configuration)
    }

    /// `DirectoryDirectives#add`: a directory that is a file is an error.
    fn add_directories(&mut self, directories: IndexMap<String, Value>) -> Result<(), ConfigError> {
        for (path, detector_config) in directories {
            let directory = path.strip_suffix('/').unwrap_or(&path).to_string();
            if Path::new(&directory).is_file() {
                return Err(ConfigError::config_file(format!("`{directory}` is supposed to be a directory but is a file")));
            }
            let Value::Hash(detector_config) = detector_config else { continue };
            let mut directive = Directive::new();
            for (name, options) in detector_config {
                let Value::Hash(options) = options else { continue };
                directive.insert(name, options);
            }
            match self.directory_directives.iter_mut().find(|(existing, _)| *existing == directory) {
                Some((_, existing)) => *existing = directive,
                None => self.directory_directives.push((directory, directive)),
            }
        }
        Ok(())
    }

    /// The `exclude_paths` patterns.
    pub fn exclude_paths(&self) -> &[String] {
        &self.exclude_paths
    }

    /// `directive_for(origin)`: the `detectors` section, with each detector
    /// the best matching `directories` entry configures replaced by that
    /// entry's configuration. The best match is the longest directory
    /// pattern matching the file's directory.
    pub fn directive_for(&self, origin: &str) -> Result<Directive, ConfigError> {
        let mut directive = self.default_directive.clone();
        if let Some(hit) = self.best_match_for(&ruby_dirname(origin))? {
            for (name, options) in hit {
                directive.insert(name.clone(), options.clone());
            }
        }
        Ok(directive)
    }

    fn best_match_for(&self, source_base_dir: &str) -> Result<Option<&Directive>, ConfigError> {
        let mut best: Option<(&str, &Directive)> = None;
        for (pathname, directive) in &self.directory_directives {
            let matches = glob_matches(source_base_dir, pathname)? || glob_matches(source_base_dir, &expand_path(pathname))?;
            if matches && best.is_none_or(|(best_path, _)| pathname.chars().count() > best_path.chars().count()) {
                best = Some((pathname, directive));
            }
        }
        Ok(best.map(|(_, directive)| directive))
    }
}

/// `ConfigurationFileFinder.find`: `.reek.yml` in `current` or the nearest
/// directory above it, else in `home`.
pub fn find(current: &Path, home: Option<&Path>) -> Option<PathBuf> {
    current.ancestors().chain(home).map(|dir| dir.join(DEFAULT_FILE_NAME)).find(|file| file.is_file())
}

/// `ConfigurationFileFinder.load_from_file`: the file's values, validated
/// and with `/.../` strings in `accept`, `reject` and `exclude` turned into
/// patterns.
fn load_from_file(path: &Path) -> Result<IndexMap<String, Value>, ConfigError> {
    let shown = path.to_string_lossy();
    let invalid = |error: String| ConfigError::config_file(format!("Invalid configuration file {shown}, error is {error}"));
    let configuration = load_yaml(path).map_err(&invalid)?;
    validate(&configuration).map_err(invalid)?;
    let Value::Hash(mut configuration) = configuration else {
        unreachable!("validation accepts only a mapping or an empty file")
    };
    convert(&mut configuration)?;
    Ok(configuration)
}

/// `YAML.load_file(path) || {}`.
fn load_yaml(path: &Path) -> Result<Value, String> {
    let bytes = std::fs::read(path).map_err(|error| {
        let reason = match error.kind() {
            std::io::ErrorKind::NotFound => "No such file or directory".to_string(),
            std::io::ErrorKind::PermissionDenied => "Permission denied".to_string(),
            _ => error.to_string(),
        };
        format!("{reason} @ rb_sysopen - {}", path.to_string_lossy())
    })?;
    let bytes = bytes.strip_prefix("\u{feff}".as_bytes()).unwrap_or(&bytes);
    let text = String::from_utf8_lossy(bytes);
    match yaml::load_with_key_text(&text, false) {
        Ok(None | Some(Value::Nil | Value::Bool(false))) => Ok(Value::Hash(IndexMap::new())),
        Ok(Some(value)) => Ok(value),
        Err(YamlError::Syntax(message)) => Err(format!("({}): {message}", path.to_string_lossy())),
        Err(error) => Err(error.to_string()),
    }
}

// ----------------------------------------------------------------------
// Validation (`SchemaValidator` with `Schema.schema(directories)`)

/// The type a schema key requires.
#[derive(Clone, Copy)]
enum Rule {
    /// `filled(:bool)`.
    Bool,
    /// `filled(:integer)`.
    Integer,
    /// `array(:string)`.
    Strings,
    /// `array(:string) & filled?`.
    FilledStrings,
    /// `filled(:hash) { required(:initialize).filled(:hash) {
    /// required(:max_params).filled(:integer) } }`.
    Overrides,
}

/// The keys `ALL_DETECTORS_SCHEMA` allows for a detector, in schema order.
fn detector_rules(smell_type: &str) -> Vec<(&'static str, Rule)> {
    let mut rules = vec![("enabled", Rule::Bool), ("exclude", Rule::Strings)];
    let extra: &[(&'static str, Rule)] = match smell_type {
        "DataClump" => &[("max_copies", Rule::Integer), ("min_clump_size", Rule::Integer)],
        "DuplicateMethodCall" => &[("max_calls", Rule::Integer), ("allow_calls", Rule::Strings)],
        "LongParameterList" => &[("max_params", Rule::Integer), ("overrides", Rule::Overrides)],
        "LongYieldList" => &[("max_params", Rule::Integer)],
        "NestedIterators" => &[("max_allowed_nesting", Rule::Integer), ("ignore_iterators", Rule::FilledStrings)],
        "RepeatedConditional" => &[("max_ifs", Rule::Integer)],
        "TooManyConstants" => &[("max_constants", Rule::Integer)],
        "TooManyInstanceVariables" => &[("max_instance_variables", Rule::Integer)],
        "TooManyMethods" => &[("max_methods", Rule::Integer)],
        "TooManyStatements" => &[("max_statements", Rule::Integer)],
        "UncommunicativeMethodName"
        | "UncommunicativeModuleName"
        | "UncommunicativeParameterName"
        | "UncommunicativeVariableName" => &[("reject", Rule::Strings), ("accept", Rule::Strings)],
        "UtilityFunction" => &[("public_methods_only", Rule::Bool)],
        _ => &[],
    };
    rules.extend_from_slice(extra);
    rules
}

/// One validation error: a path and dry-schema's text.
struct SchemaError {
    path: Vec<String>,
    text: &'static str,
}

/// `SchemaValidator#validate`, including the lookups Reek makes first.
/// Returns the error text Reek wraps in a `ConfigFileError`.
fn validate(configuration: &Value) -> Result<(), String> {
    let hash = match configuration {
        Value::Hash(hash) => hash,
        // `"text"['directories']` is a substring lookup.
        Value::Str(text) if text.contains("directories") => {
            return Err("undefined method `keys' for an instance of String".to_string());
        }
        Value::Str(_) => return Err("unrecognized configuration data".to_string()),
        Value::Int(_) | Value::Array(_) => return Err("no implicit conversion of String into Integer".to_string()),
        Value::Bool(true) => return Err("undefined method `[]' for true".to_string()),
        other => return Err(format!("undefined method `[]' for an instance of {}", other.class_name())),
    };
    // `configuration['directories']&.keys`
    let directories: Vec<String> = match hash.get("directories") {
        None | Some(Value::Nil) => Vec::new(),
        Some(Value::Hash(directories)) => directories.keys().cloned().collect(),
        Some(other) => return Err(format!("undefined method `keys' for {}", ruby_receiver(other))),
    };
    let key_errors = unexpected_keys(hash, &directories);
    let mut rule_errors = Vec::new();
    rule_errors_for_root(hash, &directories, &mut rule_errors).map_err(|()| "unrecognized configuration data".to_string())?;
    let rule_errors = rule_errors.into_iter().filter(|error| !is_hidden_by_key_errors(error, &key_errors));
    let messages: Vec<String> = key_errors
        .iter()
        .chain(rule_errors.collect::<Vec<_>>().iter())
        .map(|error| format!("[/{}] {}.", error.path.join("/"), error.text))
        .collect();
    if messages.is_empty() {
        Ok(())
    } else {
        Err(format!("\n{}", messages.join("\n")))
    }
}

/// How Ruby names a receiver in `NoMethodError` messages.
fn ruby_receiver(value: &Value) -> String {
    match value {
        Value::Bool(value) => value.to_string(),
        other => format!("an instance of {}", other.class_name()),
    }
}

/// dry-schema reports a rule error only when no unexpected key lies under
/// its path, and reports no rule errors inside a detectors section (the
/// `detectors` mapping or a directory's) when an unexpected key lies inside
/// any detectors section.
fn is_hidden_by_key_errors(error: &SchemaError, key_errors: &[SchemaError]) -> bool {
    let under = |key_error: &SchemaError| {
        key_error.path.len() > error.path.len() && key_error.path[..error.path.len()] == error.path[..]
    };
    let detectors_section_depth = |path: &[String]| match path.first().map(String::as_str) {
        Some("detectors") => Some(1),
        Some("directories") => Some(2),
        _ => None,
    };
    let inside_detectors_section =
        |path: &[String]| detectors_section_depth(path).is_some_and(|depth| path.len() > depth);
    key_errors.iter().any(under)
        || (inside_detectors_section(&error.path) && key_errors.iter().any(|key_error| inside_detectors_section(&key_error.path)))
}

/// `KeyValidator#call`: the paths of input keys the schema does not have,
/// in input order.
fn unexpected_keys(hash: &IndexMap<String, Value>, directories: &[String]) -> Vec<SchemaError> {
    let mut key_paths = schema_key_paths(directories);
    key_paths.sort();
    let mut errors = Vec::new();
    for path in input_key_paths(hash) {
        if let Some(error_path) = validate_path(&key_paths, &path) {
            errors.push(SchemaError { path: error_path, text: "is not allowed" });
        }
    }
    errors
}

/// `key_map.to_dot_notation`.
fn schema_key_paths(directories: &[String]) -> Vec<String> {
    let mut detector_paths = Vec::new();
    for detector in DETECTORS.iter() {
        for (key, rule) in detector_rules(detector.smell_type) {
            match rule {
                Rule::Overrides => detector_paths.push(format!("{}.{key}.initialize.max_params", detector.smell_type)),
                _ => detector_paths.push(format!("{}.{key}", detector.smell_type)),
            }
        }
    }
    let mut paths: Vec<String> = detector_paths.iter().map(|path| format!("detectors.{path}")).collect();
    for directory in directories {
        paths.extend(detector_paths.iter().map(|path| format!("directories.{directory}.{path}")));
    }
    paths.push("exclude_paths".to_string());
    paths
}

/// `KeyValidator#key_paths`: a dotted path for each leaf of the input; an
/// empty mapping or a sequence without mappings or sequences is a leaf, and
/// sequence items are `[index]`.
fn input_key_paths(hash: &IndexMap<String, Value>) -> Vec<String> {
    let mut paths = Vec::new();
    for (key, value) in hash {
        match value {
            Value::Hash(nested) if !nested.is_empty() => {
                paths.extend(input_key_paths(nested).into_iter().map(|path| format!("{key}.{path}")));
            }
            Value::Array(items) if items.iter().any(is_nonempty_collection) => {
                paths.extend(traverse_array(items).into_iter().map(|path| format!("{key}{path}")));
            }
            _ => paths.push(key.clone()),
        }
    }
    paths
}

fn is_nonempty_collection(value: &Value) -> bool {
    match value {
        Value::Hash(hash) => !hash.is_empty(),
        Value::Array(items) => !items.is_empty(),
        _ => false,
    }
}

/// `KeyValidator#traverse_array`.
fn traverse_array(items: &[Value]) -> Vec<String> {
    let mut paths = Vec::new();
    for (index, item) in items.iter().enumerate() {
        match item {
            Value::Hash(hash) => {
                paths.extend(input_key_paths(hash).into_iter().map(|path| format!("[{index}].{path}")));
            }
            Value::Array(nested) => {
                paths.extend(traverse_array(nested).into_iter().map(|path| format!("[{index}]{path}")));
            }
            _ => {}
        }
    }
    paths
}

/// `KeyValidator#validate_path`: the error path for an input path no
/// schema path matches, split into keys (and indexes).
fn validate_path(key_paths: &[String], path: &str) -> Option<Vec<String>> {
    let index_pattern = RubyRegexp::new(r"\[\d+\]", "").expect("index pattern");
    if index_pattern.is_match(path.as_bytes()) {
        let key = index_pattern.replace_all(path, "[]");
        // Consecutive indexes collapse into one `[]` in Ruby's pattern.
        let multi_index = RubyRegexp::new(r"(\[\])+", "").expect("multi-index pattern");
        let key = multi_index.replace_all(&key, "[]");
        if any_key_paths_match(key_paths, &key) {
            return None;
        }
        let dotted = RubyRegexp::new(r"\[(\d+)\]", "").expect("index pattern");
        let mut out = String::new();
        let mut last = 0;
        for groups in dotted.scan(path.as_bytes()) {
            let (start, end) = groups[0].expect("a match has a range");
            let (digits_start, digits_end) = groups[1].expect("the index matched");
            out.push_str(&path[last..start]);
            out.push('.');
            out.push_str(&path[digits_start..digits_end]);
            last = end;
        }
        out.push_str(&path[last..]);
        Some(out.split('.').map(str::to_string).collect())
    } else if any_key_paths_match(key_paths, path) {
        None
    } else {
        Some(path.split('.').map(str::to_string).collect())
    }
}

/// `any_key_paths_match?`: the path itself, or a path under it.
fn any_key_paths_match(key_paths: &[String], path: &str) -> bool {
    find_path(key_paths, path, false)
        || find_path(key_paths, &format!("{path}."), true)
        || find_path(key_paths, &format!("{path}[]"), true)
}

/// `find_path`: the first schema path not less than `path` equals it, or
/// starts with it.
fn find_path(key_paths: &[String], path: &str, prefix_match: bool) -> bool {
    let index = key_paths.partition_point(|key_path| key_path.as_str() < path);
    key_paths.get(index).is_some_and(|key| if prefix_match { key.starts_with(path) } else { key == path })
}

/// The rule errors of the root schema, in schema order. `Err` when
/// dry-schema fails with `NoMethodError` (a detectors section that is not
/// a mapping), which Reek reports as unrecognized data.
fn rule_errors_for_root(hash: &IndexMap<String, Value>, directories: &[String], errors: &mut Vec<SchemaError>) -> Result<(), ()> {
    if let Some(detectors) = hash.get("detectors") {
        detectors_section(detectors, vec!["detectors".to_string()], errors)?;
    }
    if !directories.is_empty() {
        if let Some(Value::Hash(directory_values)) = hash.get("directories") {
            for directory in directories {
                let path = vec!["directories".to_string(), directory.clone()];
                detectors_section(&directory_values[directory], path, errors)?;
            }
        }
    }
    if let Some(exclude_paths) = hash.get("exclude_paths") {
        strings_rule(exclude_paths, &["exclude_paths".to_string()], errors);
    }
    Ok(())
}

/// `filled(ALL_DETECTORS_SCHEMA)`.
fn detectors_section(value: &Value, path: Vec<String>, errors: &mut Vec<SchemaError>) -> Result<(), ()> {
    if !is_filled(value) {
        errors.push(SchemaError { path, text: "must be filled" });
        return Ok(());
    }
    let Value::Hash(detectors) = value else { return Err(()) };
    for detector in DETECTORS.iter() {
        let Some(options) = detectors.get(detector.smell_type) else { continue };
        let mut detector_path = path.clone();
        detector_path.push(detector.smell_type.to_string());
        if !is_filled(options) {
            errors.push(SchemaError { path: detector_path, text: "must be filled" });
            continue;
        }
        let Value::Hash(options) = options else {
            errors.push(SchemaError { path: detector_path, text: "must be a hash" });
            continue;
        };
        for (key, rule) in detector_rules(detector.smell_type) {
            let Some(value) = options.get(key) else { continue };
            let mut key_path = detector_path.clone();
            key_path.push(key.to_string());
            match rule {
                Rule::Bool => filled_rule(value, &key_path, is_params_bool, "must be boolean", errors),
                Rule::Integer => filled_rule(value, &key_path, is_params_integer, "must be an integer", errors),
                Rule::Strings => strings_rule(value, &key_path, errors),
                Rule::FilledStrings => {
                    if matches!(value, Value::Array(items) if items.is_empty()) {
                        errors.push(SchemaError { path: key_path, text: "must be filled" });
                    } else {
                        strings_rule(value, &key_path, errors);
                    }
                }
                Rule::Overrides => overrides_rule(value, key_path, errors),
            }
        }
    }
    Ok(())
}

/// `filled?`: not `nil`, and not an empty string, sequence or mapping.
fn is_filled(value: &Value) -> bool {
    match value {
        Value::Nil => false,
        Value::Str(text) => !text.is_empty(),
        Value::Array(items) => !items.is_empty(),
        Value::Hash(hash) => !hash.is_empty(),
        _ => true,
    }
}

/// `filled(type)`: filled, and of the type after Params coercion.
fn filled_rule(value: &Value, path: &[String], is_type: fn(&Value) -> bool, text: &'static str, errors: &mut Vec<SchemaError>) {
    if !is_filled(value) {
        errors.push(SchemaError { path: path.to_vec(), text: "must be filled" });
    } else if !is_type(value) {
        errors.push(SchemaError { path: path.to_vec(), text });
    }
}

/// `array(:string)`: a sequence (an empty string coerces to one) of
/// strings.
fn strings_rule(value: &Value, path: &[String], errors: &mut Vec<SchemaError>) {
    match value {
        Value::Array(items) => {
            for (index, item) in items.iter().enumerate() {
                if !matches!(item, Value::Str(_)) {
                    let mut item_path = path.to_vec();
                    item_path.push(index.to_string());
                    errors.push(SchemaError { path: item_path, text: "must be a string" });
                }
            }
        }
        Value::Str(text) if text.is_empty() => {}
        _ => errors.push(SchemaError { path: path.to_vec(), text: "must be an array" }),
    }
}

/// `LongParameterList`'s `overrides`.
fn overrides_rule(value: &Value, path: Vec<String>, errors: &mut Vec<SchemaError>) {
    if !is_filled(value) {
        errors.push(SchemaError { path, text: "must be filled" });
        return;
    }
    let Value::Hash(overrides) = value else {
        errors.push(SchemaError { path, text: "must be a hash" });
        return;
    };
    let mut initialize_path = path;
    initialize_path.push("initialize".to_string());
    let Some(initialize) = overrides.get("initialize") else {
        errors.push(SchemaError { path: initialize_path, text: "is missing" });
        return;
    };
    if !is_filled(initialize) {
        errors.push(SchemaError { path: initialize_path, text: "must be filled" });
        return;
    }
    let Value::Hash(initialize) = initialize else {
        errors.push(SchemaError { path: initialize_path, text: "must be a hash" });
        return;
    };
    let mut max_params_path = initialize_path;
    max_params_path.push("max_params".to_string());
    match initialize.get("max_params") {
        None => errors.push(SchemaError { path: max_params_path, text: "is missing" }),
        Some(max_params) => filled_rule(max_params, &max_params_path, is_params_integer, "must be an integer", errors),
    }
}

/// dry-types' Params boolean coercion accepts these.
fn is_params_bool(value: &Value) -> bool {
    const BOOLEAN_STRINGS: [&str; 28] = [
        "1", "on", "On", "ON", "t", "true", "True", "TRUE", "T", "y", "yes", "Yes", "YES", "Y", "0", "off", "Off",
        "OFF", "f", "false", "False", "FALSE", "F", "n", "no", "No", "NO", "N",
    ];
    match value {
        Value::Bool(_) => true,
        Value::Int(number) => *number == 0 || *number == 1,
        Value::Str(text) => BOOLEAN_STRINGS.contains(&text.as_str()),
        _ => false,
    }
}

/// dry-types' Params integer coercion (`Integer(value, 10)` for strings,
/// truncation for finite floats) accepts these.
fn is_params_integer(value: &Value) -> bool {
    match value {
        Value::Int(_) => true,
        Value::Float(number) => number.is_finite(),
        Value::Str(text) => is_base_10_integer(text),
        _ => false,
    }
}

/// `Integer(text, 10)` succeeds: optional whitespace around an optional
/// sign and digits, with single underscores between digits.
fn is_base_10_integer(text: &str) -> bool {
    let trimmed = text.trim_matches(|c: char| matches!(c, ' ' | '\t' | '\n' | '\x0b' | '\x0c' | '\r'));
    let digits = trimmed.strip_prefix(['+', '-']).unwrap_or(trimmed);
    !digits.is_empty()
        && !digits.starts_with('_')
        && !digits.ends_with('_')
        && !digits.contains("__")
        && digits.chars().all(|c| c.is_ascii_digit() || c == '_')
}

// ----------------------------------------------------------------------
// Conversion and directory matching

/// `ConfigurationConverter#convert`: in each detector's `accept`, `reject`
/// and `exclude`, a string between slashes becomes a pattern.
fn convert(configuration: &mut IndexMap<String, Value>) -> Result<(), ConfigError> {
    if let Some(Value::Hash(detectors)) = configuration.get_mut("detectors") {
        for options in detectors.values_mut() {
            convert_detector(options)?;
        }
    }
    if let Some(Value::Hash(directories)) = configuration.get_mut("directories") {
        for detectors in directories.values_mut() {
            let Value::Hash(detectors) = detectors else { continue };
            for options in detectors.values_mut() {
                convert_detector(options)?;
            }
        }
    }
    Ok(())
}

fn convert_detector(options: &mut Value) -> Result<(), ConfigError> {
    let Value::Hash(options) = options else { return Ok(()) };
    for (key, value) in options.iter_mut() {
        if !matches!(key.as_str(), "accept" | "reject" | "exclude") {
            continue;
        }
        let Value::Array(items) = value else { continue };
        for item in items.iter_mut() {
            let Value::Str(text) = item else { continue };
            if text.starts_with('/') && text.ends_with('/') {
                let source = if text.len() >= 2 { &text[1..text.len() - 1] } else { "" };
                let regexp = RubyRegexp::new(source, "")
                    .map_err(|message| ConfigError { class: "RegexpError", message: format!("{message}: /{source}/") })?;
                *item = Value::Regexp(regexp);
            }
        }
    }
    Ok(())
}

/// `DirectoryDirectives#match?`: the directory matches the pattern
/// (`glob_to_regexp`), ignoring case.
fn glob_matches(source_base_dir: &str, glob: &str) -> Result<bool, ConfigError> {
    let regexp = if glob.contains('*') {
        let eol_wildcards = RubyRegexp::new(r"/\*\*$", "").expect("glob pattern");
        eol_wildcards
            .replace_all(glob, "<<to_eol_wildcards>>")
            .replace("**", "<<to_wildcards>>")
            .replace('*', "[^/]*")
            .replace('.', "\\.")
            .replace("<<to_eol_wildcards>>", ".*")
            .replace("<<to_wildcards>>", ".*")
    } else {
        format!("{glob}.*")
    };
    let pattern = RubyRegexp::new(&format!("^{regexp}$"), "i")
        .map_err(|message| ConfigError { class: "RegexpError", message: format!("{message}: /^{regexp}$/") })?;
    Ok(pattern.is_match(source_base_dir.as_bytes()))
}

/// `File.dirname(path)`.
pub fn ruby_dirname(path: &str) -> String {
    let trimmed = path.trim_end_matches('/');
    if trimmed.is_empty() {
        return if path.starts_with('/') { "/".to_string() } else { ".".to_string() };
    }
    match trimmed.rfind('/') {
        None => ".".to_string(),
        Some(index) => {
            let parent = trimmed[..index].trim_end_matches('/');
            if parent.is_empty() { "/".to_string() } else { parent.to_string() }
        }
    }
}

/// `File.expand_path(path)`: absolute, from the current directory (or the
/// home directory for `~`), without `.` and `..` segments.
pub fn expand_path(path: &str) -> String {
    let home = std::env::var("HOME").unwrap_or_default();
    let absolute = if path == "~" || path.starts_with("~/") {
        format!("{home}{}", &path[1..])
    } else if path.starts_with('/') {
        path.to_string()
    } else {
        let current = std::env::current_dir().map(|dir| dir.to_string_lossy().into_owned()).unwrap_or_default();
        format!("{current}/{path}")
    };
    let mut segments: Vec<&str> = Vec::new();
    for segment in absolute.split('/') {
        match segment {
            "" | "." => {}
            ".." => {
                segments.pop();
            }
            other => segments.push(other),
        }
    }
    format!("/{}", segments.join("/"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn load(text: &str) -> Result<AppConfiguration, ConfigError> {
        let directory = std::env::temp_dir().join(format!("reek-rs-config-{}", std::process::id()));
        std::fs::create_dir_all(&directory).unwrap();
        let path = directory.join(format!("{:x}.yml", text.len() * 31 + text.bytes().map(usize::from).sum::<usize>()));
        std::fs::write(&path, text).unwrap();
        let result = AppConfiguration::from_path(&path).map_err(|error| ConfigError {
            message: error.message.replace(&path.to_string_lossy().into_owned(), ".reek.yml"),
            ..error
        });
        std::fs::remove_file(&path).unwrap();
        result
    }

    fn error(text: &str) -> String {
        match load(text) {
            Ok(_) => "ok".to_string(),
            Err(error) => error.message.trim_start_matches("Invalid configuration file .reek.yml, error is ").to_string(),
        }
    }

    #[test]
    fn validation_errors_match_reek() {
        let cases = [
            ("", "ok"),
            ("foo", "unrecognized configuration data"),
            ("- a\n- b", "no implicit conversion of String into Integer"),
            ("foo: 1", "\n[/foo] is not allowed."),
            ("detectors: 1", "unrecognized configuration data"),
            ("detectors:", "\n[/detectors] must be filled."),
            ("detectors:\n  Foo:\n    enabled: false", "\n[/detectors/Foo/enabled] is not allowed."),
            ("detectors:\n  FeatureEnvy: 1", "\n[/detectors/FeatureEnvy] must be a hash."),
            ("detectors:\n  FeatureEnvy: {}", "\n[/detectors/FeatureEnvy] must be filled."),
            ("detectors:\n  FeatureEnvy:\n    enabled: 1", "ok"),
            ("detectors:\n  FeatureEnvy:\n    enabled: 'true'", "ok"),
            ("detectors:\n  FeatureEnvy:\n    max: 1", "\n[/detectors/FeatureEnvy/max] is not allowed."),
            ("detectors:\n  FeatureEnvy:\n    exclude: foo", "\n[/detectors/FeatureEnvy/exclude] must be an array."),
            ("detectors:\n  FeatureEnvy:\n    exclude: [1]", "\n[/detectors/FeatureEnvy/exclude/0] must be a string."),
            ("detectors:\n  TooManyStatements:\n    max_statements: '10'", "ok"),
            ("detectors:\n  TooManyStatements:\n    max_statements: 1.5", "ok"),
            ("detectors:\n  TooManyStatements:\n    max_statements:", "\n[/detectors/TooManyStatements/max_statements] must be filled."),
            (
                "detectors:\n  LongParameterList:\n    overrides:\n      foo:\n        max_params: 2",
                "\n[/detectors/LongParameterList/overrides/foo/max_params] is not allowed.",
            ),
            ("detectors:\n  LongParameterList:\n    overrides: {}", "\n[/detectors/LongParameterList/overrides] must be filled."),
            ("detectors:\n  NestedIterators:\n    ignore_iterators: []", "\n[/detectors/NestedIterators/ignore_iterators] must be filled."),
            ("directories:\n  \"app/x\":\n    Foo:\n      enabled: false", "\n[/directories/app/x/Foo/enabled] is not allowed."),
            ("directories:\n  \"app/x\":", "\n[/directories/app/x] must be filled."),
            ("exclude_paths: foo", "\n[/exclude_paths] must be an array."),
            (
                "detectors:\n  FeatureEnvy:\n    enabled: 1\n    max: 2\nfoo: 3",
                "\n[/detectors/FeatureEnvy/max] is not allowed.\n[/foo] is not allowed.",
            ),
            ("a: &x 1\nb: *x", "Alias parsing was not enabled. To enable it, pass `aliases: true` to `Psych::load` or `Psych::safe_load`."),
            ("1: 2", "\n[/1] is not allowed."),
            (
                "foo: 1\ndetectors:\n  FeatureEnvy:\n    enabled: foo",
                "\n[/foo] is not allowed.\n[/detectors/FeatureEnvy/enabled] must be boolean.",
            ),
            ("detectors:\n  Foo: {}", "\n[/detectors/Foo] is not allowed."),
            ("foo:\n  - a: 1\n  - b: 2", "\n[/foo/0/a] is not allowed.\n[/foo/1/b] is not allowed."),
            ("foo: [1, 2]", "\n[/foo] is not allowed."),
            ("detectors:\n  FeatureEnvy:\n    enabled: 2", "\n[/detectors/FeatureEnvy/enabled] must be boolean."),
            ("detectors:\n  TooManyStatements:\n    max_statements: x", "\n[/detectors/TooManyStatements/max_statements] must be an integer."),
            ("detectors:\n  TooManyStatements:\n    max_statements: ''", "\n[/detectors/TooManyStatements/max_statements] must be filled."),
            (
                "detectors:\n  FeatureEnvy:\n    exclude: [~, 1, a]",
                "\n[/detectors/FeatureEnvy/exclude/0] must be a string.\n[/detectors/FeatureEnvy/exclude/1] must be a string.",
            ),
            ("detectors:\n  FeatureEnvy:\n    exclude: {a: 1}", "\n[/detectors/FeatureEnvy/exclude/a] is not allowed."),
            ("detectors:\n  LongParameterList:\n    overrides: x", "\n[/detectors/LongParameterList/overrides] must be a hash."),
            ("directories: 1", "undefined method `keys' for an instance of Integer"),
            ("directories: {}", "\n[/directories] is not allowed."),
            ("directories:\n  x: 1", "unrecognized configuration data"),
            (
                "detectors:\n  NilCheck:\n    enabled: x\n  FeatureEnvy:\n    exclude: 1",
                "\n[/detectors/FeatureEnvy/exclude] must be an array.\n[/detectors/NilCheck/enabled] must be boolean.",
            ),
            ("---\na: 1\n---\nb: 2\n", "\n[/a] is not allowed."),
            ("detectors:\n  1.5: x", "\n[/detectors/1/5] is not allowed."),
            ("false", "ok"),
            ("~", "ok"),
            ("5", "no implicit conversion of String into Integer"),
            ("detectors:\n  Foo: 1\nexclude_paths: x", "\n[/detectors/Foo] is not allowed.\n[/exclude_paths] must be an array."),
            ("detectors:\n  FeatureEnvy:\n    enabled: x\n    foo: 1", "\n[/detectors/FeatureEnvy/foo] is not allowed."),
        ];
        for (text, expected) in cases {
            assert_eq!(error(text), expected, "{text:?}");
        }
    }

    #[test]
    fn directives_merge_directories_over_detectors() {
        let configuration = load(
            "detectors:\n  FeatureEnvy:\n    enabled: false\n  NilCheck:\n    enabled: false\n\
             directories:\n  \"lib/\":\n    NilCheck:\n      exclude: ['/a/']\n",
        )
        .unwrap();
        let directive = configuration.directive_for("lib/x.rb").unwrap();
        assert_eq!(Value::Hash(directive["FeatureEnvy"].clone()).inspect(), r#"{"enabled"=>false}"#);
        assert_eq!(Value::Hash(directive["NilCheck"].clone()).inspect(), r#"{"exclude"=>[/a/]}"#);
        let directive = configuration.directive_for("app/x.rb").unwrap();
        assert_eq!(Value::Hash(directive["NilCheck"].clone()).inspect(), r#"{"enabled"=>false}"#);
    }

    #[test]
    fn dirname_matches_ruby() {
        for (path, expected) in [("a/b/c.rb", "a/b"), ("c.rb", "."), ("/c.rb", "/"), ("a//b.rb", "a"), ("a/b/", "a"), ("/", "/")] {
            assert_eq!(ruby_dirname(path), expected, "{path}");
        }
    }
}
