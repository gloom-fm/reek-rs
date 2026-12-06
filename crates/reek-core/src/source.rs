//! `Reek::Source::SourceCode#syntax_tree`: decoding, parsing, comment
//! association and dressing.
//!
//! Reek forces the file's bytes to UTF-8, then `Parser::Source::Buffer`
//! re-encodes them per the magic comment (`reencode_string`), rejects invalid
//! bytes, and replaces `"\r\n"` with `"\n"` before the parser lexes anything.
//! Reek's `Examiner#wrap_exceptions` turns failures into
//! `Reek::Errors::EncodingError`, `Reek::Errors::SyntaxError` and
//! `Reek::Errors::IncomprehensibleSourceError`.

use crate::ast::{Child, Comment, NodeId, Range, Tree};
use crate::comments::{self, ENCODING_RE};
use crate::encodings::ENCODINGS;
use crate::ruby_regexp::RubyRegexp;
use crate::single_byte_encodings::SINGLE_BYTE_ENCODINGS;
use crate::translate::translate;

/// Why Reek could not examine a file.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SourceError {
    /// `Reek::Errors::EncodingError`: Ruby raised `EncodingError` (invalid
    /// bytes for the file's encoding, or bytes with no UTF-8 equivalent).
    Encoding,
    /// `Reek::Errors::SyntaxError`: the parser raised `Parser::SyntaxError`.
    /// Holds Prism's first error message.
    Syntax(String),
    /// `Reek::Errors::IncomprehensibleSourceError`: any other error, such as
    /// `Parser::UnknownEncodingInMagicComment`.
    Incomprehensible(String),
    /// The magic comment names an encoding this port does not transcode
    /// (see DIVERGENCES.md). Reek would transcode the file to UTF-8.
    UnsupportedEncoding(String),
}

impl SourceError {
    /// The `Reek::Errors` class Reek raises.
    pub fn reek_class(&self) -> &'static str {
        match self {
            SourceError::Encoding => "Reek::Errors::EncodingError",
            SourceError::Syntax(_) => "Reek::Errors::SyntaxError",
            SourceError::Incomprehensible(_) | SourceError::UnsupportedEncoding(_) => {
                "Reek::Errors::IncomprehensibleSourceError"
            }
        }
    }

    /// The error's message, as Reek formats it for `origin`.
    pub fn message(&self, origin: &str) -> String {
        match self {
            SourceError::Encoding => format!(
                "Source '{origin}' cannot be processed by Reek due to an encoding error in the source file."
            ),
            SourceError::Syntax(_) => {
                format!("Source '{origin}' cannot be processed by Reek due to a syntax error in the source file.")
            }
            SourceError::Incomprehensible(_) | SourceError::UnsupportedEncoding(_) => {
                format!("Source {origin} cannot be processed by Reek.")
            }
        }
    }
}

/// A file's decoded source, as `Parser::Source::Buffer#source` holds it.
pub struct DecodedSource {
    /// UTF-8 bytes, or the file's own bytes when it is `ASCII-8BIT`.
    pub bytes: Vec<u8>,
    /// The buffer is `ASCII-8BIT`: the parser counts positions in bytes,
    /// not characters.
    pub binary: bool,
    /// The bytes were transcoded to UTF-8 from the encoding the magic
    /// comment names, so the comment no longer describes them.
    pub transcoded: bool,
}

/// Parses `source` as `SourceCode#syntax_tree` does. `origin` is the file
/// name the parser sees (`__FILE__`).
pub fn syntax_tree(source: &[u8], origin: &str) -> Result<Tree, SourceError> {
    let decoded = decode(source)?;
    let mut tree = Tree::new(decoded.bytes);
    tree.binary = decoded.binary;

    let mut options = ruby_prism::Options::default()
        .filepath(origin)
        .partial_script(true)
        .version(ruby_prism::Version::CRuby3_3);
    if decoded.transcoded {
        options = options.encoding("UTF-8").encoding_locked(true);
    }
    let options = options.build();
    let source = tree.source.clone();
    let parse_result = ruby_prism::parse_with_options(&source, &options);
    if let Some(error) = parse_result.errors().next() {
        return Err(SourceError::Syntax(String::from_utf8_lossy(error.message()).into_owned()));
    }

    tree.comments = parse_result
        .comments()
        .map(|comment| {
            let location = comment.location();
            let range = Range::new(location.start(), location.end());
            Comment { range, text: location.as_slice().to_vec() }
        })
        .collect();
    tree.root = translate(&mut tree, &parse_result.node(), origin.as_bytes());
    check_static_regexps(&tree)?;
    comments::associate(&mut tree);
    Ok(tree)
}

/// The encoding checks of the parser gem's `static_regexp`, which
/// `regexp_compose` runs on every regexp whose parts are all strings: the
/// source is encoded as the `n` option asks, then compiled. Encoding invalid
/// bytes raises `EncodingError`; an unencodable character
/// (`Encoding::UndefinedConversionError`) or an invalid multibyte character
/// (`RegexpError`) is reported as a syntax error. Other `RegexpError`s are
/// left to Prism's own regexp checks.
fn check_static_regexps(tree: &Tree) -> Result<(), SourceError> {
    if tree.binary {
        return Ok(());
    }
    let mut regexps: Vec<NodeId> = (0..tree.nodes.len() as u32).map(NodeId).filter(|id| tree.ty(*id) == "regexp").collect();
    regexps.sort_by_key(|id| tree.expression(*id).map(|range| range.start));
    for regexp in regexps {
        let children = tree.children(regexp);
        let (options, parts) = children.split_last().expect("a regexp has options");
        let options = tree.children(options.node().expect("regopt node"));
        let string_values: Option<Vec<&[u8]>> = parts
            .iter()
            .map(|part| match tree.children(part.node()?) {
                [Child::Str(value)] if tree.ty(part.node()?) == "str" => Some(&**value),
                _ => None,
            })
            .collect();
        let Some(string_values) = string_values else { continue };
        let source = string_values.concat();
        let has_option = |letter: &[u8]| options.iter().any(|option| option.sym() == Some(letter));
        let valid_utf8 = std::str::from_utf8(&source).is_ok();
        if has_option(b"u") || !(has_option(b"e") || has_option(b"s") || has_option(b"n")) {
            if !valid_utf8 {
                return Err(SourceError::Syntax("invalid multibyte character".to_string()));
            }
        } else if has_option(b"n") && !has_option(b"e") && !has_option(b"s") {
            if !valid_utf8 {
                return Err(SourceError::Encoding);
            }
            if !source.is_ascii() {
                return Err(SourceError::Syntax("unencodable character in a /n regexp".to_string()));
            }
        }
    }
    Ok(())
}

/// `Buffer#source=`: `reencode_string`, the `valid_encoding?` check and the
/// `"\r\n"` replacement.
pub fn decode(source: &[u8]) -> Result<DecodedSource, SourceError> {
    let decoded = match recognize_encoding(source)? {
        None | Some("UTF-8") => DecodedSource { bytes: validate_utf8(source)?, binary: false, transcoded: false },
        Some("ASCII-8BIT") => DecodedSource { bytes: source.to_vec(), binary: true, transcoded: false },
        Some(_) if source.is_ascii() => DecodedSource { bytes: source.to_vec(), binary: false, transcoded: false },
        Some("US-ASCII") => return Err(SourceError::Encoding),
        Some(name) => DecodedSource { bytes: transcode_to_utf8(source, name)?, binary: false, transcoded: true },
    };
    Ok(DecodedSource { bytes: replace_crlf(&decoded.bytes), ..decoded })
}

/// `force_encoding(encoding).encode(Encoding::UTF_8)`. Bytes that are
/// invalid in the encoding, or have no UTF-8 equivalent, raise an
/// `EncodingError`. Single-byte encodings use Ruby's own tables; the
/// multibyte ones use the WHATWG Encoding Standard's (see DIVERGENCES.md).
fn transcode_to_utf8(source: &[u8], ruby_name: &str) -> Result<Vec<u8>, SourceError> {
    if let Some((_, characters)) = SINGLE_BYTE_ENCODINGS.iter().find(|(name, _)| *name == ruby_name) {
        return transcode_single_byte(source, characters);
    }
    let encoding = match ruby_name {
        "Shift_JIS" | "Windows-31J" => encoding_rs::SHIFT_JIS,
        "EUC-JP" => encoding_rs::EUC_JP,
        "GBK" => encoding_rs::GBK,
        "GB18030" => encoding_rs::GB18030,
        "Big5" => encoding_rs::BIG5,
        "EUC-KR" => encoding_rs::EUC_KR,
        other => return Err(SourceError::UnsupportedEncoding(other.to_string())),
    };
    match encoding.decode_without_bom_handling_and_without_replacement(source) {
        Some(decoded) => Ok(decoded.into_owned().into_bytes()),
        None => Err(SourceError::Encoding),
    }
}

/// Each byte is the character in `characters`, else the code point with the
/// same number.
fn transcode_single_byte(source: &[u8], characters: &[(u8, Option<char>)]) -> Result<Vec<u8>, SourceError> {
    let mut table: [Option<char>; 256] = std::array::from_fn(|byte| char::from_u32(byte as u32));
    for (byte, character) in characters {
        table[usize::from(*byte)] = *character;
    }
    let text: Option<String> = source.iter().map(|byte| table[usize::from(*byte)]).collect();
    text.map(String::into_bytes).ok_or(SourceError::Encoding)
}

/// `Buffer.recognize_encoding`: the encoding named by a BOM or by an
/// encoding comment on the first line (the second after a shebang).
fn recognize_encoding(source: &[u8]) -> Result<Option<&'static str>, SourceError> {
    if source.is_empty() {
        return Ok(None);
    }
    // `string =~ /\A(.*)\n?(.*\n)?/`
    let (first_line, rest) = match source.iter().position(|byte| *byte == b'\n') {
        Some(index) => (&source[..index], &source[index + 1..]),
        None => (source, &source[source.len()..]),
    };
    let second_line = rest.iter().position(|byte| *byte == b'\n').map(|index| &rest[..=index]);

    if first_line.starts_with(b"\xef\xbb\xbf") {
        return Ok(Some("UTF-8"));
    }
    let encoding_line = if first_line.starts_with(b"#!") { second_line } else { Some(first_line) };
    let Some(encoding_line) = encoding_line else { return Ok(None) };
    if encoding_line.first() != Some(&b'#') {
        return Ok(None);
    }

    let encoding_re = RubyRegexp::new(ENCODING_RE, "x").expect("encoding regexp");
    let Some(groups) = encoding_re.captures(encoding_line) else { return Ok(None) };
    // `result[3] || result[4] || result[6]`
    let (start, end) = groups[3].or(groups[4]).or(groups[6]).expect("ENCODING_RE captures a name");
    let name = String::from_utf8_lossy(&encoding_line[start..end]).to_lowercase();
    match ENCODINGS.iter().find(|(alias, _, _)| *alias == name) {
        Some((_, canonical, _)) => Ok(Some(canonical)),
        // `Encoding.find` raises `ArgumentError`, re-raised as
        // `Parser::UnknownEncodingInMagicComment`.
        None => Err(SourceError::Incomprehensible(format!("unknown encoding name - {name}"))),
    }
}

fn validate_utf8(source: &[u8]) -> Result<Vec<u8>, SourceError> {
    match std::str::from_utf8(source) {
        Ok(_) => Ok(source.to_vec()),
        Err(_) => Err(SourceError::Encoding),
    }
}

fn replace_crlf(source: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(source.len());
    let mut index = 0;
    while index < source.len() {
        if source[index] == b'\r' && source.get(index + 1) == Some(&b'\n') {
            index += 1;
            continue;
        }
        out.push(source[index]);
        index += 1;
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recognizes_magic_comments() {
        assert_eq!(recognize_encoding(b"# encoding: binary\n"), Ok(Some("ASCII-8BIT")));
        assert_eq!(recognize_encoding(b"#!/usr/bin/env ruby\n# -*- coding: utf-8 -*-\n"), Ok(Some("UTF-8")));
        assert_eq!(recognize_encoding(b"#!/usr/bin/env ruby\n# coding: utf-8"), Ok(None));
        assert_eq!(recognize_encoding(b"x = 1 # encoding: binary\n"), Ok(None));
        assert!(matches!(recognize_encoding(b"# encoding: utf8\n"), Err(SourceError::Incomprehensible(_))));
    }

    #[test]
    fn invalid_utf8_is_an_encoding_error() {
        assert!(matches!(decode(b"x = \"\xff\"\n"), Err(SourceError::Encoding)));
        assert!(decode(b"# encoding: binary\nx = \"\xff\"\n").unwrap().binary);
    }

    #[test]
    fn crlf_becomes_lf() {
        assert_eq!(decode(b"a\r\nb\r\r\n").unwrap().bytes, b"a\nb\r\n");
    }
}
