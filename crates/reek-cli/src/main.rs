//! `reek-rs`: Reek 6.5.0 results as JSON.
//!
//!   reek-rs --smells [--config FILE] PATHS...
//!   reek-rs --dump-ast PATHS...
//!
//! `--smells` writes one JSON line per file with its smells (`Examiner#smells`)
//! or the error Reek raises for it, in the format `parity/oracle.rb` writes.
//! The configuration is FILE, or the `.reek.yml` Reek would find
//! (`AppConfiguration.from_default_path`).
//!
//! `--dump-ast` writes one JSON line per file with the tree Reek examines
//! (`SourceCode#syntax_tree`, comments attached), in the format
//! `parity/ast_oracle.rb` writes, so the two can be compared as text.
//!
//! Directories are expanded to the `.rb` files under them, sorted. Files are
//! processed in parallel and written in input order.

use std::path::Path;
use std::process::ExitCode;

use rayon::prelude::*;
use reek_core::ast::{Child, NodeId, Tree};
use reek_core::ruby_format::float_to_s;
use reek_core::detectors::{Parameter, SmellWarning};
use reek_core::config::AppConfiguration;
use reek_core::examiner::{examine, ExamineError};
use reek_core::source::{syntax_tree, SourceError};
use serde_json::{json, Map, Value};

enum Mode {
    Smells,
    DumpAst,
}

struct Arguments {
    mode: Option<Mode>,
    config: Option<String>,
    paths: Vec<String>,
}

fn main() -> ExitCode {
    let arguments = match parse_arguments() {
        Ok(arguments) => arguments,
        Err(message) => {
            eprintln!("reek-rs: {message}");
            return ExitCode::from(2);
        }
    };
    let files = expand_paths(&arguments.paths);
    match arguments.mode {
        Some(Mode::Smells) => {
            let configuration = match &arguments.config {
                Some(path) => AppConfiguration::from_path(Path::new(path)),
                None => AppConfiguration::from_default_path(),
            };
            let configuration = match configuration {
                Ok(configuration) => configuration,
                Err(error) => {
                    eprintln!("reek-rs: {}: {}", error.class, error.message);
                    return ExitCode::from(1);
                }
            };
            let lines: Vec<String> =
                files.par_iter().map(|path| smells_record(path, &configuration).to_string()).collect();
            for line in lines {
                println!("{line}");
            }
            ExitCode::SUCCESS
        }
        Some(Mode::DumpAst) => {
            let lines: Vec<String> = files.par_iter().map(|path| dump_ast_record(path).to_string()).collect();
            for line in lines {
                println!("{line}");
            }
            ExitCode::SUCCESS
        }
        None => {
            eprintln!("reek-rs: give --smells or --dump-ast");
            ExitCode::from(2)
        }
    }
}

fn parse_arguments() -> Result<Arguments, String> {
    let mut arguments = Arguments { mode: None, config: None, paths: Vec::new() };
    let mut args = std::env::args().skip(1);
    while let Some(argument) = args.next() {
        match argument.as_str() {
            "--config" => arguments.config = Some(args.next().ok_or("--config needs a file")?),
            "--smells" => arguments.mode = Some(Mode::Smells),
            "--dump-ast" => arguments.mode = Some(Mode::DumpAst),
            other if other.starts_with('-') && other != "-" => return Err(format!("unknown option: {other}")),
            path => arguments.paths.push(path.to_string()),
        }
    }
    Ok(arguments)
}

fn expand_paths(paths: &[String]) -> Vec<String> {
    let mut files = Vec::new();
    for path in paths {
        if Path::new(path).is_dir() {
            let mut found = Vec::new();
            collect_ruby_files(Path::new(path), &mut found);
            found.sort();
            files.extend(found);
        } else {
            files.push(path.clone());
        }
    }
    files
}

fn collect_ruby_files(directory: &Path, found: &mut Vec<String>) {
    let Ok(entries) = std::fs::read_dir(directory) else { return };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            collect_ruby_files(&path, found);
        } else if path.extension().is_some_and(|extension| extension == "rb") {
            found.push(path.to_string_lossy().into_owned());
        }
    }
}

fn smells_record(path: &str, configuration: &AppConfiguration) -> Value {
    let directive = match configuration.directive_for(path) {
        Ok(directive) => directive,
        Err(error) => return json!({"path": path, "error": error.class, "message": error.message}),
    };
    let source = match std::fs::read(path) {
        Ok(source) => source,
        Err(error) => return json!({"path": path, "error": "Errno", "message": error.to_string()}),
    };
    match examine(&source, path, &directive, &[]) {
        Ok(smells) => {
            let smells: Vec<Value> = smells.iter().map(smell_json).collect();
            json!({"path": path, "error": null, "smells": smells})
        }
        Err(error) => {
            let mut record = Map::new();
            record.insert("path".into(), json!(path));
            record.insert("error".into(), json!(error.reek_class()));
            record.insert("message".into(), json!(error.message(path)));
            if let ExamineError::Source(SourceError::Incomprehensible(cause) | SourceError::UnsupportedEncoding(cause)) = &error {
                record.insert("cause".into(), json!(cause));
            }
            Value::Object(record)
        }
    }
}

fn smell_json(smell: &SmellWarning) -> Value {
    let parameters: Map<String, Value> = smell
        .parameters
        .iter()
        .map(|(key, value)| {
            let value = match value {
                Parameter::String(text) => json!(text),
                Parameter::Integer(number) => json!(number),
                Parameter::Strings(texts) => json!(texts),
            };
            (key.to_string(), value)
        })
        .collect();
    json!({
        "smell_type": smell.smell_type,
        "context": smell.context,
        "lines": smell.lines,
        "message": smell.message,
        "source": smell.source,
        "parameters": parameters,
    })
}

fn dump_ast_record(path: &str) -> Value {
    let source = match std::fs::read(path) {
        Ok(source) => source,
        Err(error) => return json!({"path": path, "error": format!("Errno: {error}")}),
    };
    match syntax_tree(&source, path) {
        Ok(tree) => {
            let positions = CharPositions::new(&tree);
            let ast = match tree.root {
                Some(root) => dump_node(&tree, &positions, root),
                None => json!(["empty", [], null, []]),
            };
            json!({"path": path, "error": null, "ast": ast})
        }
        Err(error) => {
            let mut record = Map::new();
            record.insert("path".into(), json!(path));
            record.insert("error".into(), json!(error.reek_class()));
            if let SourceError::Incomprehensible(cause) | SourceError::UnsupportedEncoding(cause) = &error {
                record.insert("cause".into(), json!(cause));
            }
            Value::Object(record)
        }
    }
}

/// Converts byte offsets to the parser's positions: characters, or bytes
/// when the buffer is `ASCII-8BIT`.
struct CharPositions {
    /// `chars[byte offset]` = character offset.
    chars: Option<Vec<u32>>,
}

impl CharPositions {
    fn new(tree: &Tree) -> Self {
        if tree.binary || tree.source.is_ascii() {
            return CharPositions { chars: None };
        }
        let mut chars = Vec::with_capacity(tree.source.len() + 1);
        let mut count = 0u32;
        for byte in &tree.source {
            chars.push(count);
            if byte & 0xC0 != 0x80 {
                count += 1;
            }
        }
        chars.push(count);
        CharPositions { chars: Some(chars) }
    }

    fn position(&self, byte: u32) -> u32 {
        match &self.chars {
            Some(chars) => chars[byte as usize],
            None => byte,
        }
    }
}

fn dump_node(tree: &Tree, positions: &CharPositions, id: NodeId) -> Value {
    let node = tree.node(id);
    let children: Vec<Value> = node.children.iter().map(|child| dump_child(tree, positions, child)).collect();
    let location = match tree.expression(id) {
        Some(range) => json!([
            positions.position(range.start),
            positions.position(range.end),
            tree.line(id),
            tree.last_line(id),
            node.loc.as_ref().is_some_and(|loc| loc.heredoc),
        ]),
        None => Value::Null,
    };
    let comments: Vec<Value> = node.comments.iter().map(|index| text(&tree.comments[*index].text)).collect();
    json!([node.ty, children, location, comments])
}

fn dump_child(tree: &Tree, positions: &CharPositions, child: &Child) -> Value {
    match child {
        Child::Node(id) => dump_node(tree, positions, *id),
        Child::Nil => Value::Null,
        Child::Sym(name) => json!({"sym": text(name)}),
        Child::Str(bytes) => match std::str::from_utf8(bytes) {
            Ok(string) => json!({"str": string}),
            Err(_) => json!({"strx": hex(bytes)}),
        },
        Child::Int(value) => json!({"int": value}),
        Child::Float(value) => json!({"float": float_to_s(*value)}),
        Child::Rational(value) => json!({"rational": value}),
        Child::Complex(value) => json!({"complex": value}),
    }
}

/// The oracle's `text`: the string, or its bytes in hex when not UTF-8.
fn text(bytes: &[u8]) -> Value {
    match std::str::from_utf8(bytes) {
        Ok(string) => json!(string),
        Err(_) => json!(hex(bytes)),
    }
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}
