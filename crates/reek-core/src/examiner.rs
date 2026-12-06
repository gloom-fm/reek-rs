//! `Reek::Examiner`: a file's smells, sorted and without duplicates.

use indexmap::IndexMap;

use crate::ast::EMPTY;
use crate::code_comment::DetectorOptions;
use crate::config::{AppConfiguration, ConfigError};
use crate::context::{ContextError, ContextTree};
use crate::detectors::{self, SmellWarning};
use crate::source::{syntax_tree, SourceError};

/// A configuration directive for a file: options by detector name
/// (`AppConfiguration#directive_for(origin)`).
pub type Directive = IndexMap<String, DetectorOptions>;

/// Why a file could not be examined.
#[derive(Clone, Debug, PartialEq)]
pub enum ExamineError {
    /// Reading or parsing the source failed.
    Source(SourceError),
    /// A `Reek::Errors::BaseError` subclass raised while examining (a bad
    /// `:reek:` comment directive).
    Reek { class: &'static str, message: String },
}

impl ExamineError {
    /// The `Reek::Errors` class Reek raises.
    pub fn reek_class(&self) -> &'static str {
        match self {
            ExamineError::Source(error) => error.reek_class(),
            ExamineError::Reek { class, .. } => class,
        }
    }

    /// The error's message for `origin`.
    pub fn message(&self, origin: &str) -> String {
        match self {
            ExamineError::Source(error) => error.message(origin),
            ExamineError::Reek { message, .. } => message.clone(),
        }
    }
}

/// `wrap_exceptions`: Reek's own errors pass through; any other error is
/// reported as `IncomprehensibleSourceError`.
impl From<ContextError> for ExamineError {
    fn from(error: ContextError) -> Self {
        match error {
            ContextError::Reek { class, message } => ExamineError::Reek { class, message },
            ContextError::Unexpected(cause) => ExamineError::Source(SourceError::Incomprehensible(cause)),
        }
    }
}

/// `Examiner.new(source, filter_by_smells:, configuration:).smells`: every
/// detector (or only those named in `filter_by_smells`, when given) run on
/// every context, sorted by smell type, context, message and lines, with
/// duplicates removed.
pub fn examine(
    source: &[u8],
    origin: &str,
    directive: &Directive,
    filter_by_smells: &[String],
) -> Result<Vec<SmellWarning>, ExamineError> {
    let mut tree = syntax_tree(source, origin).map_err(ExamineError::Source)?;
    // A file without code is examined as an `(empty)` node.
    let root = match tree.root {
        Some(root) => root,
        None => tree.add(EMPTY, Vec::new(), None),
    };
    let contexts = ContextTree::build(&tree, root, origin)?;
    let mut smells = Vec::new();
    for context in contexts.each() {
        smells.extend(detectors::examine(&contexts, context, directive, filter_by_smells)?);
    }
    smells.sort_by(|a, b| a.identifying_values().cmp(&b.identifying_values()));
    smells.dedup_by(|a, b| a.identifying_values() == b.identifying_values());
    Ok(smells)
}

/// The error `Examiner.new(source, configuration:).smells` raises.
#[derive(Clone, Debug, PartialEq)]
pub struct ExaminerError {
    /// The class Reek raises: a `Reek::Errors` class, or `RegexpError` for a
    /// bad directory pattern in the configuration.
    pub class: String,
    pub message: String,
    /// The message of the exception Reek wrapped (the error's `cause`), if
    /// any.
    pub cause: Option<String>,
}

impl ExaminerError {
    /// `configuration.directive_for(origin)` raised (in `Examiner.new`).
    pub fn from_config(error: ConfigError) -> Self {
        ExaminerError { class: error.class.to_string(), message: error.message, cause: None }
    }

    /// Examining the source for `origin` raised.
    pub fn from_examine(error: ExamineError, origin: &str) -> Self {
        let cause = match &error {
            ExamineError::Source(
                SourceError::Syntax(cause) | SourceError::Incomprehensible(cause) | SourceError::UnsupportedEncoding(cause),
            ) => Some(cause.clone()),
            _ => None,
        };
        ExaminerError { class: error.reek_class().to_string(), message: error.message(origin), cause }
    }
}

/// `Examiner.new(Pathname(path), configuration: configuration,
/// filter_by_smells: filter_by_smells).smells`: chooses the directive for
/// the file, reads it and examines it. As in Reek, a file that cannot be
/// read is an `IncomprehensibleSourceError`.
pub fn examine_file(
    path: &str,
    configuration: &AppConfiguration,
    filter_by_smells: &[String],
) -> Result<Vec<SmellWarning>, ExaminerError> {
    let directive = configuration.directive_for(path).map_err(ExaminerError::from_config)?;
    let source = std::fs::read(path).map_err(|error| {
        ExaminerError::from_examine(ExamineError::Source(SourceError::Incomprehensible(error.to_string())), path)
    })?;
    examine(&source, path, &directive, filter_by_smells).map_err(|error| ExaminerError::from_examine(error, path))
}

#[cfg(test)]
mod examine_file_tests {
    use super::*;

    fn write(name: &str, source: &str) -> String {
        let directory = std::env::temp_dir().join(format!("reek-core-examine-file-{}", std::process::id()));
        std::fs::create_dir_all(&directory).unwrap();
        let path = directory.join(name);
        std::fs::write(&path, source).unwrap();
        path.to_string_lossy().into_owned()
    }

    #[test]
    fn smells_of_a_file() {
        let path = write("module.rb", "class Greeter\nend\n");
        let smells = examine_file(&path, &AppConfiguration::default(), &[]).unwrap();
        assert_eq!(smells.iter().map(|smell| smell.smell_type).collect::<Vec<_>>(), ["IrresponsibleModule"]);
        assert_eq!(smells[0].source, path);
    }

    #[test]
    fn a_syntax_error_wraps_prisms_message() {
        let path = write("syntax.rb", "def a(\n");
        let error = examine_file(&path, &AppConfiguration::default(), &[]).unwrap_err();
        assert_eq!(error.class, "Reek::Errors::SyntaxError");
        assert_eq!(
            error.message,
            format!("Source '{path}' cannot be processed by Reek due to a syntax error in the source file.")
        );
        assert!(error.cause.is_some());
    }

    #[test]
    fn an_unreadable_file_is_incomprehensible() {
        let error = examine_file("/nonexistent/reek-core.rb", &AppConfiguration::default(), &[]).unwrap_err();
        assert_eq!(error.class, "Reek::Errors::IncomprehensibleSourceError");
        assert_eq!(error.message, "Source /nonexistent/reek-core.rb cannot be processed by Reek.");
    }
}
