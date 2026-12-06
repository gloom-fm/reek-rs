//! Ruby's `inspect` for the values `Parser::AST::Node#to_s` prints.
//!
//! Reek falls back to `to_s` (the node's s-expression) for the `name` of
//! nodes it has no extension for, and that text can end up in a smell's
//! context, as in `def (obj).method`.

/// `Symbol#inspect`.
pub fn symbol_inspect(name: &[u8]) -> String {
    if is_simple_symbol(name) {
        format!(":{}", String::from_utf8_lossy(name))
    } else {
        format!(":{}", string_inspect(name))
    }
}

/// Whether `Symbol#inspect` prints the name bare: operators, identifiers
/// (optionally ending in `?`, `!` or `=`), and instance, class and global
/// variable names.
fn is_simple_symbol(name: &[u8]) -> bool {
    const OPERATORS: [&[u8]; 29] = [
        b"[]", b"[]=", b"**", b"!", b"!=", b"!~", b"~", b"+", b"-", b"+@", b"-@", b"*", b"/", b"%", b"==", b"===",
        b"=~", b"<", b"<=", b">", b">=", b"<=>", b"<<", b">>", b"&", b"|", b"^", b"`", b"~@",
    ];
    if OPERATORS.contains(&name) {
        return true;
    }
    if std::str::from_utf8(name).is_err() {
        return false;
    }
    if let Some(rest) = name.strip_prefix(b"@@").or_else(|| name.strip_prefix(b"@")) {
        return is_identifier(rest);
    }
    if let Some(rest) = name.strip_prefix(b"$") {
        return is_global_name(rest);
    }
    let body = match name.last() {
        Some(b'?' | b'!') => &name[..name.len() - 1],
        Some(b'=') => &name[..name.len() - 1],
        _ => name,
    };
    is_identifier(body) && !(name.ends_with(b"=") && body.last().is_some_and(|last| matches!(last, b'?' | b'!')))
}

fn is_identifier(name: &[u8]) -> bool {
    let Some(first) = name.first() else { return false };
    let identifier_byte = |byte: &u8| byte.is_ascii_alphanumeric() || *byte == b'_' || *byte >= 0x80;
    !first.is_ascii_digit() && name.iter().all(identifier_byte)
}

fn is_global_name(rest: &[u8]) -> bool {
    match rest {
        [] => false,
        [special] if b"~*$?!@/\\;,.=:<>\"&`'+0_".contains(special) => true,
        [b'-', letter] if letter.is_ascii_alphanumeric() || *letter == b'_' => true,
        digits if digits.iter().all(u8::is_ascii_digit) => true,
        name => is_identifier(name),
    }
}

/// `String#inspect` for a UTF-8 string (invalid bytes print as `\xHH`).
pub fn string_inspect(bytes: &[u8]) -> String {
    let mut out = String::from("\"");
    let mut index = 0;
    while index < bytes.len() {
        let byte = bytes[index];
        let next = bytes.get(index + 1).copied();
        match byte {
            b'"' => out.push_str("\\\""),
            b'\\' => out.push_str("\\\\"),
            b'#' if matches!(next, Some(b'{' | b'$' | b'@')) => out.push_str("\\#"),
            b'\n' => out.push_str("\\n"),
            b'\r' => out.push_str("\\r"),
            b'\t' => out.push_str("\\t"),
            0x0c => out.push_str("\\f"),
            0x0b => out.push_str("\\v"),
            0x08 => out.push_str("\\b"),
            0x07 => out.push_str("\\a"),
            0x1b => out.push_str("\\e"),
            0x00..=0x1f | 0x7f => out.push_str(&format!("\\u{byte:04X}")),
            0x20..=0x7e => out.push(char::from(byte)),
            _ => {
                let length = utf8_length(&bytes[index..]);
                match length.and_then(|length| std::str::from_utf8(&bytes[index..index + length]).ok()) {
                    Some(character) => {
                        out.push_str(character);
                        index += character.len();
                        continue;
                    }
                    None => out.push_str(&format!("\\x{byte:02X}")),
                }
            }
        }
        index += 1;
    }
    out.push('"');
    out
}

fn utf8_length(bytes: &[u8]) -> Option<usize> {
    let length = match bytes.first()? {
        0xc2..=0xdf => 2,
        0xe0..=0xef => 3,
        0xf0..=0xf4 => 4,
        _ => return None,
    };
    (bytes.len() >= length).then_some(length)
}

/// `Rational#inspect` from `Rational#to_s`.
pub fn rational_inspect(to_s: &str) -> String {
    format!("({to_s})")
}

/// `Complex#inspect` from `Complex#to_s`: a rational imaginary part
/// prints as `(n/d)*i`.
pub fn complex_inspect(to_s: &str) -> String {
    let imaginary_start = to_s[1..].find(['+', '-']).map_or(0, |index| index + 2);
    let (real_and_sign, imaginary) = to_s.split_at(imaginary_start);
    let magnitude = imaginary.strip_suffix('i').unwrap_or(imaginary);
    if magnitude.contains('/') {
        format!("({real_and_sign}({magnitude})*i)")
    } else {
        format!("({to_s})")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn symbols_match_ruby() {
        let cases: [(&[u8], &str); 16] = [
            (b"foo", ":foo"),
            (b"foo?", ":foo?"),
            (b"Foo=", ":Foo="),
            (b"@@b", ":@@b"),
            (b"$1", ":$1"),
            (b"$-w", ":$-w"),
            (b"a b", ":\"a b\""),
            (b"[]=", ":[]="),
            (b"foo?=", ":\"foo?=\""),
            (b"9a", ":\"9a\""),
            ("é".as_bytes(), ":é"),
            (b"", ":\"\""),
            (b"@", ":\"@\""),
            (b"=", ":\"=\""),
            (b"a\nb", ":\"a\\nb\""),
            (b"-@", ":-@"),
        ];
        for (name, expected) in cases {
            assert_eq!(symbol_inspect(name), expected, "{:?}", String::from_utf8_lossy(name));
        }
    }

    #[test]
    fn strings_match_ruby() {
        assert_eq!(
            string_inspect("a\"b\\c#{d} #$e #@f #g\n\t\u{1b}\u{1}\u{7f} é".as_bytes()),
            "\"a\\\"b\\\\c\\#{d} \\#$e \\#@f #g\\n\\t\\e\\u0001\\u007F é\""
        );
        assert_eq!(string_inspect(b"\xff"), "\"\\xFF\"");
    }

    #[test]
    fn numbers_match_ruby() {
        assert_eq!(rational_inspect("3/2"), "(3/2)");
        assert_eq!(complex_inspect("0+3i"), "(0+3i)");
        assert_eq!(complex_inspect("0-2.5i"), "(0-2.5i)");
        assert_eq!(complex_inspect("0+2/1i"), "(0+(2/1)*i)");
    }
}
