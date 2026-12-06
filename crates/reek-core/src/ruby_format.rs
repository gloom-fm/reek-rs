//! Text formatting that matches Ruby's `to_s`.

/// Formats a float exactly as Ruby's `Float#to_s` does.
///
/// Ruby prints the shortest digit string that round-trips. It uses fixed
/// notation when `-4 < decpt <= 16` and the value has a fraction, or when
/// `0 < decpt <= 15` and the value is integral; otherwise `d.ddde+XX`.
pub fn float_to_s(value: f64) -> String {
    if value.is_nan() {
        return "NaN".to_string();
    }
    if value.is_infinite() {
        return if value > 0.0 { "Infinity" } else { "-Infinity" }.to_string();
    }
    if value == 0.0 {
        return if value.is_sign_negative() { "-0.0" } else { "0.0" }.to_string();
    }

    // Rust's `{:e}` gives the shortest round-trip digits, e.g. "1.2345e6".
    let formatted = format!("{:e}", value.abs());
    let (mantissa, exponent) = formatted.split_once('e').expect("exponent form");
    let digits: String = mantissa.chars().filter(|c| *c != '.').collect();
    let exponent: i32 = exponent.parse().expect("exponent digits");
    let decpt = exponent + 1;
    let digit_count = digits.len() as i32;

    let mut out = String::new();
    if value < 0.0 {
        out.push('-');
    }

    let fixed_with_fraction = decpt > 0 && decpt < digit_count && decpt <= 16;
    let fixed_integral = decpt > 0 && decpt >= digit_count && decpt <= 15;

    if fixed_with_fraction || fixed_integral {
        if decpt >= digit_count {
            out.push_str(&digits);
            out.extend(std::iter::repeat_n('0', (decpt - digit_count) as usize));
            out.push_str(".0");
        } else {
            out.push_str(&digits[..decpt as usize]);
            out.push('.');
            out.push_str(&digits[decpt as usize..]);
        }
    } else if decpt <= 0 && decpt > -4 {
        out.push_str("0.");
        out.extend(std::iter::repeat_n('0', (-decpt) as usize));
        out.push_str(&digits);
    } else {
        out.push_str(&digits[..1]);
        out.push('.');
        if digit_count > 1 {
            out.push_str(&digits[1..]);
        } else {
            out.push('0');
        }
        out.push_str(&format!("e{:+03}", decpt - 1));
    }
    out
}
