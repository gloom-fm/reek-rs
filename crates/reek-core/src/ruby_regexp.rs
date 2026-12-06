//! Ruby regular expressions, via Oniguruma with Ruby syntax.
//!
//! Reek matches names against patterns from its defaults, `.reek.yml` and
//! source comments, and builds new patterns by interpolation
//! (`/#{candidate}/`). [`RubyRegexp`] compiles Ruby regexp source with
//! Ruby's options (`i`, `m`, `x`), matches UTF-8 bytes, and gives the
//! `Regexp#to_s` form that interpolation embeds.

use onig::{EncodedBytes, Regex, RegexOptions, SearchOptions, Syntax};

#[derive(Debug)]
pub struct RubyRegexp {
    regex: Regex,
    source: String,
    ignore_case: bool,
    extended: bool,
    multiline: bool,
}

impl Clone for RubyRegexp {
    fn clone(&self) -> Self {
        let mut options = String::new();
        if self.ignore_case {
            options.push('i');
        }
        if self.extended {
            options.push('x');
        }
        if self.multiline {
            options.push('m');
        }
        RubyRegexp::new(&self.source, &options).expect("recompiling a valid regexp")
    }
}

impl PartialEq for RubyRegexp {
    /// `Regexp#==`: same source and options.
    fn eq(&self, other: &Self) -> bool {
        self.source == other.source
            && self.ignore_case == other.ignore_case
            && self.extended == other.extended
            && self.multiline == other.multiline
    }
}

fn utf8(bytes: &[u8]) -> EncodedBytes<'_> {
    EncodedBytes::from_parts(bytes, &raw mut onig_sys::OnigEncodingUTF8)
}

impl RubyRegexp {
    /// `Regexp.new(source, options)`; `options` holds any of `i`, `m`, `x`.
    pub fn new(source: &str, options: &str) -> Result<Self, String> {
        let ignore_case = options.contains('i');
        let extended = options.contains('x');
        let multiline = options.contains('m');
        // Ruby's `\w`, `\d` and `\s` match ASCII only.
        let mut flags = RegexOptions::from_bits_retain(
            onig_sys::ONIG_OPTION_WORD_IS_ASCII | onig_sys::ONIG_OPTION_DIGIT_IS_ASCII | onig_sys::ONIG_OPTION_SPACE_IS_ASCII,
        );
        if ignore_case {
            flags |= RegexOptions::REGEX_OPTION_IGNORECASE;
        }
        if extended {
            flags |= RegexOptions::REGEX_OPTION_EXTEND;
        }
        if multiline {
            flags |= RegexOptions::REGEX_OPTION_MULTILINE;
        }
        let regex = Regex::with_options_and_encoding(utf8(source.as_bytes()), flags, Syntax::ruby())
            .map_err(|error| error.description().to_string())?;
        Ok(RubyRegexp { regex, source: source.to_string(), ignore_case, extended, multiline })
    }

    /// `Regexp.new(Regexp.quote(text))`.
    pub fn quoted(text: &str) -> Self {
        RubyRegexp::new(&quote(text), "").expect("a quoted string is a valid regexp")
    }

    /// `Regexp#source`.
    pub fn source(&self) -> &str {
        &self.source
    }

    /// `regexp =~ text` is truthy.
    pub fn is_match(&self, text: &[u8]) -> bool {
        self.find(text).is_some()
    }

    /// The first match's byte range.
    pub fn find(&self, text: &[u8]) -> Option<(usize, usize)> {
        let mut region = onig::Region::new();
        self.regex
            .search_with_encoding(utf8(text), 0, text.len(), SearchOptions::SEARCH_OPTION_NONE, Some(&mut region))
            .and_then(|_| region.pos(0))
    }

    /// The first match's capture groups (`None` for groups that did not
    /// participate), group 0 first.
    pub fn captures(&self, text: &[u8]) -> Option<Vec<Option<(usize, usize)>>> {
        let mut region = onig::Region::new();
        self.regex.search_with_encoding(utf8(text), 0, text.len(), SearchOptions::SEARCH_OPTION_NONE, Some(&mut region))?;
        Some((0..region.len()).map(|index| region.pos(index)).collect())
    }

    /// `String#scan`: the capture groups of each successive match. After an
    /// empty match the search moves on one character.
    pub fn scan(&self, text: &[u8]) -> Vec<Vec<Option<(usize, usize)>>> {
        let mut out = Vec::new();
        let mut start = 0;
        while start <= text.len() {
            let mut region = onig::Region::new();
            let found = self.regex.search_with_encoding(
                utf8(text),
                start,
                text.len(),
                SearchOptions::SEARCH_OPTION_NONE,
                Some(&mut region),
            );
            if found.is_none() {
                break;
            }
            let (match_start, match_end) = region.pos(0).expect("a match has a range");
            out.push((0..region.len()).map(|index| region.pos(index)).collect());
            start = if match_end > match_start {
                match_end
            } else {
                match_end + text[match_end..].first().map_or(1, |byte| utf8_char_length(*byte))
            };
        }
        out
    }

    /// `String#gsub(regexp, replacement)` with a literal replacement.
    pub fn replace_all(&self, text: &str, replacement: &str) -> String {
        let mut out = String::with_capacity(text.len());
        let mut last = 0;
        for groups in self.scan(text.as_bytes()) {
            let (start, end) = groups[0].expect("a match has a range");
            out.push_str(&text[last..start]);
            out.push_str(replacement);
            last = end;
        }
        out.push_str(&text[last..]);
        out
    }

    /// `Regexp#to_s`, as embedded by `/#{regexp}/`: `(?on-off:source)`.
    pub fn to_embedded(&self) -> String {
        let mut on = String::new();
        let mut off = String::new();
        for (flag, letter) in [(self.multiline, 'm'), (self.ignore_case, 'i'), (self.extended, 'x')] {
            if flag {
                on.push(letter);
            } else {
                off.push(letter);
            }
        }
        if off.is_empty() {
            format!("(?{on}:{})", self.source)
        } else {
            format!("(?{on}-{off}:{})", self.source)
        }
    }

    /// `Regexp#inspect`: `/source/options`.
    pub fn inspect(&self) -> String {
        let mut out = format!("/{}/", self.source.replace('/', "\\/"));
        if self.multiline {
            out.push('m');
        }
        if self.ignore_case {
            out.push('i');
        }
        if self.extended {
            out.push('x');
        }
        out
    }
}

fn utf8_char_length(first_byte: u8) -> usize {
    match first_byte {
        0xc0..=0xdf => 2,
        0xe0..=0xef => 3,
        0xf0..=0xf7 => 4,
        _ => 1,
    }
}

/// `Regexp.quote`.
pub fn quote(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for character in text.chars() {
        match character {
            '[' | ']' | '{' | '}' | '(' | ')' | '|' | '-' | '*' | '.' | '\\' | '?' | '+' | '^' | '$' | '#' => {
                out.push('\\');
                out.push(character);
            }
            ' ' => out.push_str("\\ "),
            '\t' => out.push_str("\\t"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\u{c}' => out.push_str("\\f"),
            '\u{b}' => out.push_str("\\v"),
            other => out.push(other),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ruby_anchors_are_line_anchors() {
        let regexp = RubyRegexp::new("^[a-z]$", "").unwrap();
        assert!(regexp.is_match(b"x"));
        assert!(regexp.is_match(b"ab\nc"));
        assert!(!regexp.is_match(b"ab"));
    }

    #[test]
    fn shorthand_classes_are_ascii() {
        assert!(!RubyRegexp::new(r"\w", "").unwrap().is_match("é".as_bytes()));
        assert!(!RubyRegexp::new(r"\s", "").unwrap().is_match("\u{a0}".as_bytes()));
        assert!(RubyRegexp::new("[[:alpha:]]", "").unwrap().is_match("é".as_bytes()));
        assert!(RubyRegexp::new("é", "i").unwrap().is_match("É".as_bytes()));
    }

    #[test]
    fn embedding_keeps_options() {
        let regexp = RubyRegexp::new("a", "i").unwrap();
        assert_eq!(regexp.to_embedded(), "(?i-mx:a)");
        let embedded = RubyRegexp::new(&regexp.to_embedded(), "").unwrap();
        assert!(embedded.is_match(b"A"));
    }

    #[test]
    fn quote_matches_ruby() {
        assert_eq!(quote("a.b c\t-#?[]{}()|*+^$\\/\n"), "a\\.b\\ c\\t\\-\\#\\?\\[\\]\\{\\}\\(\\)\\|\\*\\+\\^\\$\\\\/\\n");
    }
}
