//! YAML loading with Psych's results (`YAML.safe_load`, Psych 5.1): plain
//! scalars are resolved by `Psych::ScalarScanner#tokenize`, quoted scalars
//! are strings, and classes `safe_load` does not permit raise.
//!
//! Reek loads `.reek.yml` with `YAML.load_file` (safe, no aliases) and
//! source-comment options with `YAML.safe_load(options,
//! permitted_classes: [Regexp])`.

use indexmap::IndexMap;
use yaml_rust2::parser::{Event, MarkedEventReceiver, Parser, Tag};
use yaml_rust2::scanner::{Marker, TScalarStyle};

use crate::ruby_regexp::RubyRegexp;

/// A value loaded from YAML.
#[derive(Clone, Debug, PartialEq)]
pub enum Value {
    Nil,
    Bool(bool),
    Int(i64),
    Float(f64),
    Str(String),
    Regexp(RubyRegexp),
    Array(Vec<Value>),
    /// Keys are strings: Reek's configuration keys always are.
    Hash(IndexMap<String, Value>),
}

impl Value {
    /// Ruby truthiness: everything but `nil` and `false`.
    pub fn is_truthy(&self) -> bool {
        !matches!(self, Value::Nil | Value::Bool(false))
    }

    pub fn as_hash(&self) -> Option<&IndexMap<String, Value>> {
        match self {
            Value::Hash(hash) => Some(hash),
            _ => None,
        }
    }

    /// The Ruby class name, for error messages.
    pub fn class_name(&self) -> &'static str {
        match self {
            Value::Nil => "NilClass",
            Value::Bool(true) => "TrueClass",
            Value::Bool(false) => "FalseClass",
            Value::Int(_) => "Integer",
            Value::Float(_) => "Float",
            Value::Str(_) => "String",
            Value::Regexp(_) => "Regexp",
            Value::Array(_) => "Array",
            Value::Hash(_) => "Hash",
        }
    }

    /// `to_s`, as string interpolation (`"#{value}"`) uses it.
    pub fn to_s(&self) -> String {
        match self {
            Value::Nil => String::new(),
            Value::Bool(value) => value.to_string(),
            Value::Int(value) => value.to_string(),
            Value::Float(value) => crate::ruby_format::float_to_s(*value),
            Value::Str(value) => value.clone(),
            Value::Regexp(regexp) => regexp.to_embedded(),
            Value::Array(_) | Value::Hash(_) => self.inspect(),
        }
    }

    /// `inspect` (Ruby 3.3: `{"key"=>value}`).
    pub fn inspect(&self) -> String {
        match self {
            Value::Nil => "nil".to_string(),
            Value::Str(value) => crate::ruby_inspect::string_inspect(value.as_bytes()),
            Value::Regexp(regexp) => regexp.inspect(),
            Value::Array(items) => format!("[{}]", items.iter().map(Value::inspect).collect::<Vec<_>>().join(", ")),
            Value::Hash(hash) => {
                if hash.is_empty() {
                    return "{}".to_string();
                }
                let pairs: Vec<String> = hash
                    .iter()
                    .map(|(key, value)| format!("{}=>{}", crate::ruby_inspect::string_inspect(key.as_bytes()), value.inspect()))
                    .collect();
                format!("{{{}}}", pairs.join(", "))
            }
            other => other.to_s(),
        }
    }
}

/// Why loading failed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum YamlError {
    /// `Psych::SyntaxError`.
    Syntax(String),
    /// `Psych::DisallowedClass`: a Symbol, Date, Time, or a tagged object.
    DisallowedClass(String),
    /// `Psych::AliasesNotEnabled`.
    AliasesNotEnabled,
    /// A mapping key that is not a string. Reek calls `to_sym` on keys,
    /// which only strings (and symbols) have.
    NonStringKey(String),
}

impl std::fmt::Display for YamlError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            YamlError::Syntax(message) => write!(formatter, "{message}"),
            YamlError::DisallowedClass(class) => write!(formatter, "Tried to load unspecified class: {class}"),
            YamlError::AliasesNotEnabled => write!(formatter, "Alias parsing was not enabled. To enable it, pass `aliases: true` to `Psych::load` or `Psych::safe_load`."),
            YamlError::NonStringKey(key) => write!(formatter, "undefined method 'to_sym' for {key}"),
        }
    }
}

/// Loads the first document; `None` for an empty stream (Psych returns
/// `false` for `safe_load('')` and `nil` documents load as `nil`).
pub fn load(text: &str, permit_regexp: bool) -> Result<Option<Value>, YamlError> {
    load_with(text, permit_regexp, false)
}

/// Like [`load`], but a mapping key that is not a string becomes its `to_s`
/// (Reek's configuration file validation only reads keys as text).
pub fn load_with_key_text(text: &str, permit_regexp: bool) -> Result<Option<Value>, YamlError> {
    load_with(text, permit_regexp, true)
}

fn load_with(text: &str, permit_regexp: bool, keys_as_text: bool) -> Result<Option<Value>, YamlError> {
    let mut collector = Collector { events: Vec::new(), markers: Vec::new() };
    let mut parser = Parser::new_from_str(text);
    parser.load(&mut collector, false).map_err(|error| YamlError::Syntax(error.to_string()))?;
    let chars: Vec<char> = text.chars().collect();
    let first_chars = collector.markers.iter().map(|marker| chars.get(marker.index()).copied()).collect();
    let mut builder =
        Builder { events: collector.events, first_chars, position: 0, flow_depth: 0, permit_regexp, keys_as_text };
    while let Some(event) = builder.next_event() {
        if let Event::DocumentStart = event {
            return builder.build().map(Some);
        }
    }
    Ok(None)
}

struct Collector {
    events: Vec<Event>,
    markers: Vec<Marker>,
}

impl MarkedEventReceiver for Collector {
    fn on_event(&mut self, event: Event, mark: Marker) {
        self.events.push(event);
        self.markers.push(mark);
    }
}

struct Builder {
    events: Vec<Event>,
    /// Per event: the source character it starts at.
    first_chars: Vec<Option<char>>,
    position: usize,
    /// How many flow collections enclose the current event.
    flow_depth: usize,
    permit_regexp: bool,
    /// Mapping keys that are not strings become their `to_s`.
    keys_as_text: bool,
}

impl Builder {
    fn next_event(&mut self) -> Option<Event> {
        let event = self.events.get(self.position).cloned();
        self.position += 1;
        event
    }

    fn build(&mut self) -> Result<Value, YamlError> {
        // Block collections cannot be nested in flow collections.
        let is_flow = self.flow_depth > 0 || matches!(self.first_chars.get(self.position), Some(Some('{' | '[')));
        match self.next_event() {
            Some(Event::Scalar(text, style, _anchor, tag)) => {
                // libyaml reads `:` in a flow collection as the value
                // indicator, so a plain scalar cannot start with it there.
                if self.flow_depth > 0 && style == TScalarStyle::Plain && text.starts_with(':') {
                    return Err(YamlError::Syntax("did not find expected node content while parsing a flow node".to_string()));
                }
                self.scalar(&text, style, tag.as_ref())
            }
            Some(Event::SequenceStart(_anchor, tag)) => {
                self.check_collection_tag(tag.as_ref(), "seq")?;
                self.flow_depth += usize::from(is_flow);
                let mut items = Vec::new();
                while !self.at(&Event::SequenceEnd) {
                    if self.flow_depth > 0 && self.take_explicit_key_indicator() {
                        // `[ ?b ]`: a single-pair mapping with a `nil` value.
                        let key = self.build()?;
                        items.push(Value::Hash(IndexMap::from([(self.hash_key(key)?, Value::Nil)])));
                        continue;
                    }
                    items.push(self.build()?);
                }
                self.position += 1;
                self.flow_depth -= usize::from(is_flow);
                Ok(Value::Array(items))
            }
            Some(Event::MappingStart(_anchor, tag)) => {
                self.check_collection_tag(tag.as_ref(), "map")?;
                self.flow_depth += usize::from(is_flow);
                let mut hash = IndexMap::new();
                while !self.at(&Event::MappingEnd) {
                    if self.flow_depth > 0 {
                        self.take_explicit_key_indicator();
                        if self.at_empty_node() {
                            return Err(YamlError::Syntax("did not find expected node content while parsing a flow node".to_string()));
                        }
                    }
                    let key = self.build()?;
                    if self.flow_depth > 0 && self.take_explicit_key_indicator() {
                        return Err(YamlError::Syntax("did not find expected node content while parsing a flow node".to_string()));
                    }
                    let value = self.build()?;
                    hash.insert(self.hash_key(key)?, value);
                }
                self.position += 1;
                self.flow_depth -= usize::from(is_flow);
                Ok(Value::Hash(hash))
            }
            Some(Event::Alias(_)) => Err(YamlError::AliasesNotEnabled),
            Some(Event::DocumentEnd) | None => Ok(Value::Nil),
            Some(other) => Err(YamlError::Syntax(format!("unexpected event {other:?}"))),
        }
    }

    /// libyaml reads `?` in a flow collection as the explicit key indicator
    /// even when a non-blank follows, where yaml-rust2 reads a plain scalar
    /// starting with `?`. When the next event is such a scalar, removes the
    /// `?` from it and returns `true`.
    fn take_explicit_key_indicator(&mut self) -> bool {
        match self.events.get_mut(self.position) {
            Some(Event::Scalar(text, TScalarStyle::Plain, _, None)) if text.len() > 1 && text.starts_with('?') => {
                text.remove(0);
                true
            }
            _ => false,
        }
    }

    /// A mapping key: Reek calls `to_sym` on comment option keys, which only
    /// strings have.
    fn hash_key(&self, key: Value) -> Result<String, YamlError> {
        match key {
            Value::Str(key) => Ok(key),
            other if self.keys_as_text => Ok(other.to_s()),
            other => Err(YamlError::NonStringKey(other.inspect())),
        }
    }

    /// Whether the next event is an empty node, which yaml-rust2 emits as an
    /// empty plain scalar. libyaml does not allow empty keys in flow
    /// collections.
    fn at_empty_node(&self) -> bool {
        matches!(self.events.get(self.position), Some(Event::Scalar(text, TScalarStyle::Plain, _, None)) if text.is_empty())
    }

    /// Whether the next event is `event` (the end of a collection).
    fn at(&self, event: &Event) -> bool {
        self.events.get(self.position).is_none_or(|next| next == event)
    }

    fn check_collection_tag(&self, tag: Option<&Tag>, kind: &str) -> Result<(), YamlError> {
        match tag {
            None => Ok(()),
            Some(tag) if tag.handle == "tag:yaml.org,2002:" && tag.suffix == kind => Ok(()),
            Some(tag) if tag.handle == "!!" && tag.suffix == kind => Ok(()),
            Some(tag) => Err(YamlError::DisallowedClass(format!("{}{}", tag.handle, tag.suffix))),
        }
    }

    fn scalar(&self, text: &str, style: TScalarStyle, tag: Option<&Tag>) -> Result<Value, YamlError> {
        if let Some(tag) = tag {
            let name = format!("{}{}", tag.handle, tag.suffix);
            return match name.as_str() {
                "!ruby/regexp" if self.permit_regexp => regexp_from_tag(text),
                "!ruby/regexp" => Err(YamlError::DisallowedClass("Regexp".to_string())),
                "!!str" | "tag:yaml.org,2002:str" | "!" => Ok(Value::Str(text.to_string())),
                "!!int" | "tag:yaml.org,2002:int" => match tokenize(text)? {
                    Value::Int(value) => Ok(Value::Int(value)),
                    _ => Ok(Value::Str(text.to_string())),
                },
                "!!float" | "tag:yaml.org,2002:float" => Ok(match tokenize(text)? {
                    Value::Int(value) => Value::Float(value as f64),
                    other => other,
                }),
                _ => Err(YamlError::DisallowedClass(name)),
            };
        }
        match style {
            TScalarStyle::Plain => tokenize(text),
            _ => Ok(Value::Str(text.to_string())),
        }
    }
}


/// `!ruby/regexp /source/options`.
fn regexp_from_tag(text: &str) -> Result<Value, YamlError> {
    let pattern = RubyRegexp::new(r"\A/(.*)/([mixn]*)\z", "m").expect("tag pattern");
    let Some(groups) = pattern.captures(text.as_bytes()) else {
        return Err(YamlError::Syntax(format!("invalid regexp tag {text}")));
    };
    let slice = |group: Option<(usize, usize)>| group.map_or("", |(start, end)| &text[start..end]);
    let source = slice(groups[1]);
    let options: String = slice(groups[2]).chars().filter(|option| "mix".contains(*option)).collect();
    RubyRegexp::new(source, &options).map(Value::Regexp).map_err(YamlError::Syntax)
}

fn matches(pattern: &str, options: &str, text: &str) -> bool {
    RubyRegexp::new(pattern, options).expect("Psych pattern").is_match(text.as_bytes())
}

/// `Psych::ScalarScanner#tokenize` for a plain scalar, with the safe class
/// loader (Symbols, Dates and Times are disallowed).
pub fn tokenize(string: &str) -> Result<Value, YamlError> {
    const TIME: &str = r"^-?\d{4}-\d{1,2}-\d{1,2}(?:[Tt]|\s+)\d{1,2}:\d\d:\d\d(?:\.\d*)?(?:\s*(?:Z|[-+]\d{1,2}:?(?:\d\d)?))?$";
    const FLOAT: &str = r"^(?:[-+]?([0-9][0-9_,]*)?\.[0-9]*([eE][-+][0-9]+)?)$";
    const INTEGER_LEGACY: &str =
        r"^(?:[-+]?0b[0-1_,]+|[-+]?0[0-7_,]+|[-+]?(?:0|[1-9](?:[0-9]|,[0-9]|_[0-9])*)|[-+]?0x[0-9a-fA-F_,]+)$";
    if string.is_empty() {
        return Ok(Value::Nil);
    }
    if matches(r"^[^\d.:-]?[[:alpha:]_\s!@#$%\^&*(){}<>|/\\~;=]+", "", string) || string.contains('\n') {
        if string.chars().count() > 5 {
            return Ok(Value::Str(string.to_string()));
        }
        return Ok(if matches(r"^[^ytonf~]", "i", string) {
            Value::Str(string.to_string())
        } else if string == "~" || matches(r"^null$", "i", string) {
            Value::Nil
        } else if matches(r"^(yes|true|on)$", "i", string) {
            Value::Bool(true)
        } else if matches(r"^(no|false|off)$", "i", string) {
            Value::Bool(false)
        } else {
            Value::Str(string.to_string())
        });
    }
    if matches(TIME, "", string) {
        return Err(YamlError::DisallowedClass("Time".to_string()));
    }
    if matches(r"^\d{4}-(?:1[012]|0\d|\d)-(?:[12]\d|3[01]|0\d|\d)$", "", string) {
        return Err(YamlError::DisallowedClass("Date".to_string()));
    }
    if matches(r"^\+?\.inf$", "i", string) {
        return Ok(Value::Float(f64::INFINITY));
    }
    if matches(r"^-\.inf$", "i", string) {
        return Ok(Value::Float(f64::NEG_INFINITY));
    }
    if matches(r"^\.nan$", "i", string) {
        return Ok(Value::Float(f64::NAN));
    }
    if matches(r"^:.", "", string) {
        return Err(YamlError::DisallowedClass("Symbol".to_string()));
    }
    if matches(r"^[-+]?[0-9][0-9_]*(:[0-5]?[0-9]){1,2}$", "", string) {
        return Ok(Value::Int(sexagesimal(string) as i64));
    }
    if matches(r"^[-+]?[0-9][0-9_]*(:[0-5]?[0-9]){1,2}\.[0-9_]*$", "", string) {
        return Ok(Value::Float(sexagesimal(string)));
    }
    if matches(FLOAT, "", string) {
        if matches(r"\A[-+]?\.\Z", "", string) {
            return Ok(Value::Str(string.to_string()));
        }
        let cleaned: String = string.chars().filter(|character| !matches!(character, ',' | '_')).collect();
        // `.gsub(/\.([Ee]|$)/, '\1')`
        let cleaned = cleaned.replace(".e", "e").replace(".E", "E");
        let cleaned = cleaned.strip_suffix('.').unwrap_or(&cleaned);
        return cleaned.parse::<f64>().map(Value::Float).map_err(|_| YamlError::Syntax(format!("invalid value for Float(): {string:?}")));
    }
    if matches(INTEGER_LEGACY, "", string) {
        return parse_int(string);
    }
    Ok(Value::Str(string.to_string()))
}

/// `n.to_i * 60 ** (e - 2).abs` summed over the `:`-separated parts.
fn sexagesimal(string: &str) -> f64 {
    let parts: Vec<&str> = string.split(':').collect();
    parts
        .iter()
        .enumerate()
        .map(|(index, part)| {
            let digits: String = part.chars().filter(|character| *character != '_').collect();
            let value: f64 = leading_number(&digits);
            value * 60f64.powi((index as i32 - 2).abs())
        })
        .sum()
}

/// `String#to_f` (and `to_i`) of a leading number.
fn leading_number(text: &str) -> f64 {
    let end = text
        .char_indices()
        .find(|(index, character)| !(character.is_ascii_digit() || *character == '.' || (*index == 0 && "+-".contains(*character))))
        .map_or(text.len(), |(index, _)| index);
    text[..end].parse().unwrap_or(0.0)
}

/// `Integer(string.delete(',_'))`: decimal, `0b`, `0x`, or octal with a
/// leading `0`.
fn parse_int(string: &str) -> Result<Value, YamlError> {
    let cleaned: String = string.chars().filter(|character| !matches!(character, ',' | '_')).collect();
    let (negative, digits) = match cleaned.strip_prefix('-') {
        Some(rest) => (true, rest),
        None => (false, cleaned.strip_prefix('+').unwrap_or(&cleaned)),
    };
    let parsed = if let Some(binary) = digits.strip_prefix("0b") {
        i64::from_str_radix(binary, 2)
    } else if let Some(hex) = digits.strip_prefix("0x") {
        i64::from_str_radix(hex, 16)
    } else if digits.len() > 1 && digits.starts_with('0') {
        i64::from_str_radix(&digits[1..], 8)
    } else {
        digits.parse()
    };
    match parsed {
        Ok(value) => Ok(Value::Int(if negative { -value } else { value })),
        Err(_) => Err(YamlError::Syntax(format!("invalid value for Integer(): {string:?}"))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn token(text: &str) -> String {
        match tokenize(text) {
            Ok(value) => format!("{}:{}", value.class_name(), value.inspect()),
            Err(error) => format!("error:{error}"),
        }
    }

    #[test]
    fn scalars_resolve_as_psych_does() {
        let cases = [
            ("yes", "TrueClass:true"),
            ("NO", "FalseClass:false"),
            ("Off", "FalseClass:false"),
            ("y", "String:\"y\""),
            ("~", "NilClass:nil"),
            ("Null", "NilClass:nil"),
            ("0x1f", "Integer:31"),
            ("0o17", "String:\"0o17\""),
            ("017", "Integer:15"),
            ("0b101", "Integer:5"),
            ("1_000", "Integer:1000"),
            ("1,000", "Integer:1000"),
            ("+5", "Integer:5"),
            ("1.5", "Float:1.5"),
            (".5", "Float:0.5"),
            ("1e3", "String:\"1e3\""),
            ("12:30:45", "Integer:45045"),
            ("08", "String:\"08\""),
            ("/foo/", "String:\"/foo/\""),
            ("enabled", "String:\"enabled\""),
            (":sym", "error:Tried to load unspecified class: Symbol"),
            ("2020-01-01", "error:Tried to load unspecified class: Date"),
        ];
        for (text, expected) in cases {
            assert_eq!(token(text), expected, "{text}");
        }
    }

    #[test]
    fn loads_flow_mappings() {
        let value = load("{ max_statements: 6, exclude: [foo, '/bar/'] }", true).unwrap().unwrap();
        assert_eq!(value.inspect(), "{\"max_statements\"=>6, \"exclude\"=>[\"foo\", \"/bar/\"]}");
        let value = load("{ accept: !ruby/regexp /^x/i }", true).unwrap().unwrap();
        assert_eq!(value.inspect(), "{\"accept\"=>/^x/i}");
        assert!(load("{ a: [", true).is_err());
        assert!(load("", true).unwrap().is_none());
    }

    #[test]
    fn flow_collections_load_as_psych_does() {
        let cases: [(&str, &str); 23] = [
        ("{ :a }", "SyntaxError"),
        ("{ :a: 1 }", "SyntaxError"),
        ("[ :a ]", "SyntaxError"),
        ("{ a: [:b, c] }", "SyntaxError"),
        ("{ ?a: 1 }", "{\"a\"=>1}"),
        ("{ a: ?b }", "SyntaxError"),
        ("[ ?b ]", "[{\"b\"=>nil}]"),
        ("[ ?b: c ]", "[{\"b\"=>\"c\"}]"),
        ("{ : b }", "SyntaxError"),
        ("[ : b ]", "SyntaxError"),
        ("{ a: }", "{\"a\"=>nil}"),
        ("{ a, ~: 1 }", "NonStringKey(\"nil\")"),
        ("{ a: b, :c }", "SyntaxError"),
        ("{ a: :}", "SyntaxError"),
        ("[a, :]", "SyntaxError"),
        ("{ a: 1, ? b : c }", "{\"a\"=>1, \"b\"=>\"c\"}"),
        ("{ a: x:y }", "{\"a\"=>\"x:y\"}"),
        ("{a: b :c}", "{\"a\"=>\"b :c\"}"),
        ("{ a: -:x }", "{\"a\"=>\"-:x\"}"),
        ("{ enabled: false }", "{\"enabled\"=>false}"),
        ("{ max: 0x1f, b: 1_000, c: 1.5, d: .inf, e: ~, f: yes, g: no, h: 012 }", "{\"max\"=>31, \"b\"=>1000, \"c\"=>1.5, \"d\"=>Infinity, \"e\"=>nil, \"f\"=>true, \"g\"=>false, \"h\"=>10}"),
        ("{ a: \"x\" }", "{\"a\"=>\"x\"}"),
        ("{ a: [1, [2, 3]] }", "{\"a\"=>[1, [2, 3]]}"),
        ];
        for (text, expected) in cases {
            let actual = match load(text, true) {
                Ok(value) => value.map_or("nil".to_string(), |value| value.inspect()),
                Err(YamlError::Syntax(_)) => "SyntaxError".to_string(),
                Err(error) => format!("{error:?}"),
            };
            assert_eq!(actual, expected, "{text}");
        }
    }
}
