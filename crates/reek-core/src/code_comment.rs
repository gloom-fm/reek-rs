//! `Reek::CodeComment`: `:reek:` directives in the comment before a module,
//! class or method (`# :reek:TooManyStatements { max_statements: 10 }`),
//! and whether a comment describes its module (`descriptive?`).

use std::sync::LazyLock;

use indexmap::IndexMap;

use crate::detectors;
use crate::ruby_regexp::RubyRegexp;
use crate::yaml::{self, Value};

/// `CONFIGURATION_REGEX`: the `:reek:` prefix, the detector name, the
/// separator, and options in hash style.
static CONFIGURATION_REGEX: LazyLock<RubyRegexp> =
    LazyLock::new(|| RubyRegexp::new(r":reek:(\w+)(:?\s*)(\{.*?\})?", "").expect("CONFIGURATION_REGEX compiles"));

/// `SANITIZE_REGEX`: runs of `#`, newlines and whitespace.
static SANITIZE_REGEX: LazyLock<RubyRegexp> =
    LazyLock::new(|| RubyRegexp::new(r"(#|\n|\s)+", "").expect("SANITIZE_REGEX compiles"));

/// `DISABLE_DETECTOR_CONFIGURATION`: the options of a directive without any.
const DISABLE_DETECTOR_CONFIGURATION: &str = "{ enabled: false }";

/// `MINIMUM_CONTENT_LENGTH`: the words a descriptive comment has.
const MINIMUM_CONTENT_LENGTH: usize = 2;

/// Options for one detector, keyed by option name.
pub type DetectorOptions = IndexMap<String, Value>;

/// Why a comment's directives could not be read.
#[derive(Clone, Debug, PartialEq)]
pub enum CodeCommentError {
    /// A `Reek::Errors::BaseError` subclass, which the examiner raises as is.
    Reek { class: &'static str, message: String },
    /// Any other `StandardError` (a YAML class `safe_load` does not permit,
    /// an alias, a key without `to_sym`), which the examiner reports as
    /// `Reek::Errors::IncomprehensibleSourceError`.
    Unexpected(String),
}

/// Where a comment is, for error messages.
pub struct CommentLocation<'a> {
    /// The expression's `source` (the file's origin).
    pub source: &'a str,
    /// The line the expression starts on.
    pub line: usize,
}

/// `CodeComment.new(comment:, line:, source:).config`: the options each
/// `:reek:` directive in the comment gives its detector, later directives
/// for the same detector replacing earlier ones.
pub fn config(comment: &str, location: &CommentLocation) -> Result<IndexMap<String, DetectorOptions>, CodeCommentError> {
    let mut config = IndexMap::new();
    for groups in CONFIGURATION_REGEX.scan(comment.as_bytes()) {
        let group = |index: usize| groups[index].map(|(start, end)| &comment[start..end]);
        let detector_name = group(1).expect("the detector name always matches");
        let separator = group(2).expect("the separator always matches");
        let options = group(3);
        escalate_legacy_separator(separator, comment, location)?;
        let parsed_options = parsed_options(detector_name, options, comment, location)?;
        escalate_unknown_configuration_key(detector_name, &parsed_options, comment, location)?;
        config.insert(detector_name.to_string(), parsed_options);
    }
    Ok(config)
}

fn escalate_legacy_separator(separator: &str, comment: &str, location: &CommentLocation) -> Result<(), CodeCommentError> {
    if !separator.starts_with(':') {
        return Ok(());
    }
    let message = LEGACY_COMMENT_SEPARATOR_MESSAGE
        .replace("%<source>s", location.source)
        .replace("%<line>d", &location.line.to_string())
        .replace("%<comment>s", comment);
    Err(CodeCommentError::Reek { class: "Reek::Errors::LegacyCommentSeparatorError", message })
}

/// `CodeCommentValidator#parsed_options`: the options loaded as YAML.
fn parsed_options(
    detector_name: &str,
    options: Option<&str>,
    comment: &str,
    location: &CommentLocation,
) -> Result<DetectorOptions, CodeCommentError> {
    let text = options.unwrap_or(DISABLE_DETECTOR_CONFIGURATION);
    match yaml::load(text, true) {
        Ok(Some(Value::Hash(hash))) => Ok(hash),
        Ok(other) => {
            let class = other.as_ref().map_or("FalseClass", Value::class_name);
            Err(CodeCommentError::Unexpected(format!("undefined method 'keys' for an instance of {class}")))
        }
        Err(yaml::YamlError::Syntax(_)) => Err(CodeCommentError::Reek {
            class: "Reek::Errors::GarbageDetectorConfigurationInCommentError",
            message: detector_message(GARBAGE_DETECTOR_CONFIGURATION_MESSAGE, detector_name, comment, location),
        }),
        Err(error) => Err(CodeCommentError::Unexpected(error.to_string())),
    }
}

/// `CodeCommentValidator#escalate_unknown_configuration_key`: every given
/// key must be one of the detector's `configuration_keys`. An unknown
/// detector raises first.
fn escalate_unknown_configuration_key(
    detector_name: &str,
    parsed_options: &DetectorOptions,
    comment: &str,
    location: &CommentLocation,
) -> Result<(), CodeCommentError> {
    let Some(valid_detector_keys) = detectors::configuration_keys_for(detector_name) else {
        return Err(CodeCommentError::Reek {
            class: "Reek::Errors::BadDetectorInCommentError",
            message: detector_message(BAD_DETECTOR_MESSAGE, detector_name, comment, location),
        });
    };
    let offensive_keys: Vec<String> =
        parsed_options.keys().filter(|key| !valid_detector_keys.contains(key)).map(|key| format!("'{key}'")).collect();
    if offensive_keys.is_empty() {
        return Ok(());
    }
    let message = detector_message(BAD_DETECTOR_CONFIGURATION_KEY_MESSAGE, detector_name, comment, location)
        .replace("%<option>s", &offensive_keys.join(", "));
    Err(CodeCommentError::Reek { class: "Reek::Errors::BadDetectorConfigurationKeyInCommentError", message })
}

fn detector_message(template: &str, detector_name: &str, comment: &str, location: &CommentLocation) -> String {
    // The comment goes in last so that its own text is never substituted.
    template
        .replace("%<detector>s", detector_name)
        .replace("%<source>s", location.source)
        .replace("%<line>d", &location.line.to_string())
        .replace("%<comment>s", comment)
}

/// `CodeComment#descriptive?`: without its directives, `#` signs and
/// extra whitespace, the comment has at least two words.
pub fn is_descriptive(comment: &str) -> bool {
    let without_directives = CONFIGURATION_REGEX.replace_all(comment, "");
    let sanitized = SANITIZE_REGEX.replace_all(&without_directives, " ");
    let sanitized = String::from_utf8_lossy(crate::ast::ruby_strip(sanitized.as_bytes())).into_owned();
    let words = if sanitized.is_empty() { 0 } else { sanitized.split(' ').count() };
    words >= MINIMUM_CONTENT_LENGTH
}

const BAD_DETECTOR_MESSAGE: &str = "
        Error: You are trying to configure an unknown smell detector '%<detector>s' in one
        of your source code comments.
        The source is '%<source>s' and the comment belongs to the expression starting in line %<line>d.
        Here's the original comment:

        %<comment>s

        Please see the Reek docs for:
          * how to configure Reek via source code comments: https://github.com/troessner/reek/blob/v6.5.0/docs/Smell-Suppression.md
          * what smell detectors are available: https://github.com/troessner/reek/blob/v6.5.0/docs/Code-Smells.md
        Update the offensive comment (or remove it if no longer applicable) and re-run Reek.

";

const BAD_DETECTOR_CONFIGURATION_KEY_MESSAGE: &str = "
        Error: You are trying to configure the smell detector '%<detector>s'
        in one of your source code comments with the unknown option %<option>s.
        The source is '%<source>s' and the comment belongs to the expression starting in line %<line>d.
        Here's the original comment:

        %<comment>s

        Please see the Reek docs for:
          * how to configure Reek via source code comments: https://github.com/troessner/reek/blob/v6.5.0/docs/Smell-Suppression.md
          * what basic options are available: https://github.com/troessner/reek/blob/v6.5.0/docs/Basic-Smell-Options.md
          * what custom options are available by checking the detector specific documentation in /docs
        Update the offensive comment (or remove it if no longer applicable) and re-run Reek.

";

const GARBAGE_DETECTOR_CONFIGURATION_MESSAGE: &str = "
        Error: You are trying to configure the smell detector '%<detector>s'.
        Unfortunately we cannot parse the configuration you have given.
        The source is '%<source>s' and the comment belongs to the expression starting in line %<line>d.
        Here's the original comment:

        %<comment>s

        Please see the Reek docs for:
          * how to configure Reek via source code comments: https://github.com/troessner/reek/blob/v6.5.0/docs/Smell-Suppression.md
          * what smell detectors are available: https://github.com/troessner/reek/blob/v6.5.0/docs/Code-Smells.md
        Update the offensive comment (or remove it if no longer applicable) and re-run Reek.

";

const LEGACY_COMMENT_SEPARATOR_MESSAGE: &str = "        Error: You are using the legacy configuration format (including three
        colons) to configure Reek in one your source code comments.

        The source is '%<source>s' and the comment belongs to the expression
        starting in line %<line>d.

        Here's the original comment:

        %<comment>s

        Please see the Reek docs for information on how to configure Reek via
        source code comments: https://github.com/troessner/reek/blob/v6.5.0/docs/Smell-Suppression.md

        Update the offensive comment and re-run Reek.

";

#[cfg(test)]
mod tests {
    use super::*;

    const LOCATION: CommentLocation = CommentLocation { source: "a.rb", line: 3 };

    #[test]
    fn directives_give_detector_options() {
        let config = config("# :reek:TooManyStatements { max_statements: 10 }\n# :reek:FeatureEnvy", &LOCATION).unwrap();
        assert_eq!(Value::Hash(config["TooManyStatements"].clone()).inspect(), r#"{"max_statements"=>10}"#);
        assert_eq!(Value::Hash(config["FeatureEnvy"].clone()).inspect(), r#"{"enabled"=>false}"#);
    }

    #[test]
    fn errors_match_reek() {
        let error = |comment: &str| match config(comment, &LOCATION) {
            Err(CodeCommentError::Reek { class, .. }) => class.to_string(),
            Err(CodeCommentError::Unexpected(_)) => "Unexpected".to_string(),
            Ok(_) => "ok".to_string(),
        };
        assert_eq!(error("# :reek:FeatureEnvy: { enabled: false }"), "Reek::Errors::LegacyCommentSeparatorError");
        assert_eq!(error("# :reek::FeatureEnvy"), "ok");
        assert_eq!(error("# :reek:Nope { a: [ }"), "Reek::Errors::GarbageDetectorConfigurationInCommentError");
        assert_eq!(error("# :reek:Nope"), "Reek::Errors::BadDetectorInCommentError");
        assert_eq!(error("# :reek:FeatureEnvy { max: 1 }"), "Reek::Errors::BadDetectorConfigurationKeyInCommentError");
        assert_eq!(error("# :reek:FeatureEnvy { enabled: :no }"), "Reek::Errors::GarbageDetectorConfigurationInCommentError");
        assert_eq!(error("# :reek:FeatureEnvy { enabled: 2020-01-01 }"), "Unexpected");
        assert_eq!(error("# :reek:BaseDetector { exclude: [] }"), "ok");
    }

    #[test]
    fn descriptive_comments_have_two_words() {
        assert!(is_descriptive("# Does things\n"));
        assert!(!is_descriptive("# Things :reek:FeatureEnvy"));
        assert!(!is_descriptive("#\n#   \n"));
        assert!(!is_descriptive(""));
    }
}
