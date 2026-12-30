//! What a plug-in says, from its printf format (ofx_host.cpp's note(), which
//! handed the format and its va_list to vsnprintf). Rust has no vsnprintf to
//! hand varargs to, so the part of printf messages use is done here: the
//! flags `- + space # 0`, a width and a precision (either may be `*`), the
//! length modifiers, and the conversions `d i u o x X c s f F e E g G a A p`
//! and `%%`. Each conversion takes the next 64-bit slot the plug-in passed
//! (ffi::MessageFn): an int in its low half, a pointer, or a double's bits.
//! A format asking for more than there are slots is written as it stands
//! from there on.

/// `format` with `slots` put in its conversions, as printf would.
///
/// # Safety
/// A `%s` slot is read as a C string (a `%ls` one as a wide string), as
/// printf reads it: the plug-in's format must say what it passed.
pub(crate) unsafe fn printf(format: &[u8], slots: &[u64]) -> String {
    let mut out: Vec<u8> = Vec::with_capacity(format.len() + 16);
    let mut next = 0usize;
    let mut i = 0usize;
    let n = format.len();
    'text: while i < n {
        let c = format[i];
        if c != b'%' {
            out.push(c);
            i += 1;
            continue;
        }
        let start = i;
        i += 1;
        if i < n && format[i] == b'%' {
            out.push(b'%');
            i += 1;
            continue;
        }
        let mut spec = Spec::default();
        while i < n {
            match format[i] {
                b'-' => spec.left = true,
                b'+' => spec.plus = true,
                b' ' => spec.space = true,
                b'#' => spec.alt = true,
                b'0' => spec.zero = true,
                _ => break,
            }
            i += 1;
        }
        if i < n && format[i] == b'*' {
            let Some(&w) = slots.get(next) else {
                out.extend_from_slice(&format[start..]);
                break 'text;
            };
            next += 1;
            let w = w as u32 as i32;
            if w < 0 {
                spec.left = true;
            }
            spec.width = w.unsigned_abs() as usize;
            i += 1;
        } else {
            while i < n && format[i].is_ascii_digit() {
                spec.width = spec.width.saturating_mul(10).saturating_add(usize::from(format[i] - b'0'));
                i += 1;
            }
        }
        if i < n && format[i] == b'.' {
            i += 1;
            if i < n && format[i] == b'*' {
                let Some(&p) = slots.get(next) else {
                    out.extend_from_slice(&format[start..]);
                    break 'text;
                };
                next += 1;
                let p = p as u32 as i32;
                spec.precision = if p >= 0 { Some(p as usize) } else { None };
                i += 1;
            } else {
                let mut p = 0usize;
                while i < n && format[i].is_ascii_digit() {
                    p = p.saturating_mul(10).saturating_add(usize::from(format[i] - b'0'));
                    i += 1;
                }
                spec.precision = Some(p);
            }
        }
        // Length: what size the integer is (a long is 32 bits on Windows),
        // and whether a character or string is wide.
        let mut size = Size::Int;
        let mut wide = false;
        loop {
            if i >= n {
                break;
            }
            match format[i] {
                b'h' => {
                    size = if size == Size::Short { Size::Char } else { Size::Short };
                    i += 1;
                }
                b'l' => {
                    if wide {
                        size = Size::Long64;
                    }
                    wide = true;
                    i += 1;
                }
                b'w' => {
                    wide = true;
                    i += 1;
                }
                b'L' => i += 1,
                b'z' | b'j' | b't' => {
                    size = Size::Long64;
                    i += 1;
                }
                b'I' => {
                    i += 1;
                    if format[i..].starts_with(b"64") {
                        size = Size::Long64;
                        i += 2;
                    } else if format[i..].starts_with(b"32") {
                        size = Size::Int;
                        i += 2;
                    } else {
                        size = Size::Long64;
                    }
                }
                b'q' => {
                    size = Size::Long64;
                    i += 1;
                }
                _ => break,
            }
        }
        let Some(&conversion) = format.get(i) else {
            out.extend_from_slice(&format[start..]);
            break;
        };
        i += 1;
        if !b"diuoxXcsSCfFeEgGaApn".contains(&conversion) {
            // Not a conversion printf knows: written as it stands.
            out.extend_from_slice(&format[start..i]);
            continue;
        }
        let Some(&slot) = slots.get(next) else {
            out.extend_from_slice(&format[start..]);
            break;
        };
        next += 1;
        match conversion {
            b'n' => {}
            b'd' | b'i' => {
                let v: i64 = match size {
                    Size::Char => slot as u8 as i8 as i64,
                    Size::Short => slot as u16 as i16 as i64,
                    Size::Int => slot as u32 as i32 as i64,
                    Size::Long64 => slot as i64,
                };
                let sign = if v < 0 {
                    "-"
                } else if spec.plus {
                    "+"
                } else if spec.space {
                    " "
                } else {
                    ""
                };
                let digits = whole(v.unsigned_abs().to_string(), spec.precision);
                pad_number(&mut out, &spec, sign, &digits, spec.precision.is_none());
            }
            b'u' | b'o' | b'x' | b'X' => {
                let v: u64 = match size {
                    Size::Char => slot as u8 as u64,
                    Size::Short => slot as u16 as u64,
                    Size::Int => slot as u32 as u64,
                    Size::Long64 => slot,
                };
                let (text, prefix) = match conversion {
                    b'o' => {
                        let t = format!("{v:o}");
                        (t, if spec.alt { "0" } else { "" })
                    }
                    b'x' => (format!("{v:x}"), if spec.alt && v != 0 { "0x" } else { "" }),
                    b'X' => (format!("{v:X}"), if spec.alt && v != 0 { "0X" } else { "" }),
                    _ => (v.to_string(), ""),
                };
                let mut digits = whole(text, spec.precision);
                let mut prefix = prefix;
                if prefix == "0" && digits.starts_with('0') {
                    prefix = "";
                }
                if prefix == "0" {
                    digits.insert(0, '0');
                    prefix = "";
                }
                pad_number(&mut out, &spec, prefix, &digits, spec.precision.is_none());
            }
            b'c' | b'C' => {
                let text = if wide || conversion == b'C' {
                    char::from_u32(slot as u16 as u32).unwrap_or('\u{fffd}').to_string().into_bytes()
                } else {
                    vec![slot as u8]
                };
                pad_text(&mut out, &spec, &text);
            }
            b's' | b'S' => {
                let pointer = slot as usize;
                let text: Vec<u8> = if pointer == 0 {
                    b"(null)".to_vec()
                } else if wide || conversion == b'S' {
                    let mut units = Vec::new();
                    let at = pointer as *const u16;
                    let most = spec.precision.unwrap_or(1 << 20);
                    while units.len() < most {
                        let u = *at.add(units.len());
                        if u == 0 {
                            break;
                        }
                        units.push(u);
                    }
                    String::from_utf16_lossy(&units).into_bytes()
                } else {
                    let mut bytes = Vec::new();
                    let at = pointer as *const u8;
                    let most = spec.precision.unwrap_or(1 << 20);
                    while bytes.len() < most {
                        let b = *at.add(bytes.len());
                        if b == 0 {
                            break;
                        }
                        bytes.push(b);
                    }
                    bytes
                };
                pad_text(&mut out, &spec, &text);
            }
            b'p' => {
                let text = format!("{:016X}", slot);
                pad_text(&mut out, &spec, text.as_bytes());
            }
            _ => {
                let v = f64::from_bits(slot);
                let sign = if v.is_sign_negative() && !v.is_nan() {
                    "-"
                } else if spec.plus {
                    "+"
                } else if spec.space {
                    " "
                } else {
                    ""
                };
                let digits = float(v.abs(), conversion, spec.precision, spec.alt);
                pad_number(&mut out, &spec, sign, &digits, v.is_finite());
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// `v` as `%.{precision}g` writes it: what a number kept as text is
/// (ofx_host.cpp's valueText, `%.17g`).
pub(crate) fn format_g(v: f64, precision: usize) -> String {
    let sign = if v.is_sign_negative() && !v.is_nan() { "-" } else { "" };
    format!("{sign}{}", float(v.abs(), b'g', Some(precision), false))
}

#[derive(Default)]
struct Spec {
    left: bool,
    plus: bool,
    space: bool,
    alt: bool,
    zero: bool,
    width: usize,
    precision: Option<usize>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Size {
    Char,
    Short,
    Int,
    Long64,
}

/// An integer's digits with at least `precision` of them; none at all for
/// a zero with a precision of zero.
fn whole(digits: String, precision: Option<usize>) -> String {
    match precision {
        Some(0) if digits == "0" => String::new(),
        Some(p) if digits.len() < p => format!("{}{}", "0".repeat(p - digits.len()), digits),
        _ => digits,
    }
}

/// A number with its sign (or prefix) out to the width: padded with spaces,
/// or with zeros after the sign when asked for and `zeros_allowed`.
fn pad_number(out: &mut Vec<u8>, spec: &Spec, sign: &str, digits: &str, zeros_allowed: bool) {
    let len = sign.len() + digits.len();
    let fill = spec.width.saturating_sub(len);
    if spec.left {
        out.extend_from_slice(sign.as_bytes());
        out.extend_from_slice(digits.as_bytes());
        out.extend(std::iter::repeat_n(b' ', fill));
    } else if spec.zero && zeros_allowed {
        out.extend_from_slice(sign.as_bytes());
        out.extend(std::iter::repeat_n(b'0', fill));
        out.extend_from_slice(digits.as_bytes());
    } else {
        out.extend(std::iter::repeat_n(b' ', fill));
        out.extend_from_slice(sign.as_bytes());
        out.extend_from_slice(digits.as_bytes());
    }
}

fn pad_text(out: &mut Vec<u8>, spec: &Spec, text: &[u8]) {
    let fill = spec.width.saturating_sub(text.len());
    if !spec.left {
        out.extend(std::iter::repeat_n(b' ', fill));
    }
    out.extend_from_slice(text);
    if spec.left {
        out.extend(std::iter::repeat_n(b' ', fill));
    }
}

/// A finite or infinite non-negative `v` as `conversion` writes it.
fn float(v: f64, conversion: u8, precision: Option<usize>, alt: bool) -> String {
    let upper = conversion.is_ascii_uppercase();
    let text = if v.is_nan() {
        "nan".to_string()
    } else if v.is_infinite() {
        "inf".to_string()
    } else {
        match conversion.to_ascii_lowercase() {
            b'f' => {
                let p = precision.unwrap_or(6);
                let mut t = format!("{v:.p$}");
                if alt && p == 0 {
                    t.push('.');
                }
                t
            }
            b'g' => {
                let p = match precision.unwrap_or(6) {
                    0 => 1,
                    p => p,
                };
                let exponent = if v == 0.0 { 0 } else { exponent_of(&format!("{:.*e}", p - 1, v)) };
                let mut t = if exponent < p as i64 && exponent >= -4 {
                    let decimals = (p as i64 - 1 - exponent) as usize;
                    format!("{v:.decimals$}")
                } else {
                    scientific(v, p - 1, false)
                };
                if !alt {
                    t = without_trailing_zeros(&t);
                } else if !t.contains('.') {
                    match t.find('e') {
                        Some(at) => t.insert(at, '.'),
                        None => t.push('.'),
                    }
                }
                t
            }
            // Hexadecimal floats are rare in a message: written as %e.
            _ => scientific(v, precision.unwrap_or(6), alt),
        }
    };
    if upper {
        text.to_ascii_uppercase()
    } else {
        text
    }
}

/// `v` as `%.{p}e`: one digit, the point, `p` more, and an exponent of at
/// least two digits with its sign.
fn scientific(v: f64, p: usize, alt: bool) -> String {
    let rust = format!("{v:.p$e}");
    let (mantissa, exponent) = rust.split_once('e').unwrap_or((&rust, "0"));
    let exponent: i64 = exponent.parse().unwrap_or(0);
    let point = if alt && p == 0 { "." } else { "" };
    let sign = if exponent < 0 { '-' } else { '+' };
    format!("{mantissa}{point}e{sign}{:02}", exponent.unsigned_abs())
}

fn exponent_of(rust: &str) -> i64 {
    rust.split_once('e').and_then(|(_, e)| e.parse().ok()).unwrap_or(0)
}

/// `%g`'s tidying: the fraction's trailing zeros gone, and its point with
/// them when nothing is left after it.
fn without_trailing_zeros(t: &str) -> String {
    let (number, exponent) = match t.find('e') {
        Some(at) => (&t[..at], &t[at..]),
        None => (t, ""),
    };
    let number = if number.contains('.') { number.trim_end_matches('0').trim_end_matches('.') } else { number };
    format!("{number}{exponent}")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(format: &str, slots: &[u64]) -> String {
        unsafe { printf(format.as_bytes(), slots) }
    }

    #[test]
    fn printf_as_c_has_it() {
        assert_eq!(run("showing frame %g", &[5f64.to_bits()]), "showing frame 5");
        assert_eq!(run("Source time %g is before", &[(-5f64).to_bits()]), "Source time -5 is before");
        assert_eq!(run("stopped at step %d", &[2]), "stopped at step 2");
        assert_eq!(run("%d %i", &[(-3i32) as u32 as u64 | 0xdead_0000_0000_0000, 7]), "-3 7");
        assert_eq!(run("%5.2f|%-6d|%06.1f", &[3.14159f64.to_bits(), 42, (-2.26f64).to_bits()]), " 3.14|42    |-002.3");
        assert_eq!(run("%e", &[12345.678f64.to_bits()]), "1.234568e+04");
        assert_eq!(run("%g %g %g", &[0.0001f64.to_bits(), 1e-5f64.to_bits(), 123456789f64.to_bits()]), "0.0001 1e-05 1.23457e+08");
        assert_eq!(run("%x %X %#x %o", &[255, 255, 255, 8]), "ff FF 0xff 10");
        let text = c"words";
        assert_eq!(run("[%s] [%.2s] [%8s]", &[text.as_ptr() as u64; 3]), "[words] [wo] [   words]");
        assert_eq!(run("%s", &[0]), "(null)");
        assert_eq!(run("100%% %c", &[b'x' as u64]), "100% x");
        assert_eq!(run("%d and %d", &[1]), "1 and %d");
        assert_eq!(run("%*d", &[4, 9]), "   9");
        assert_eq!(format_g(0.25, 17), "0.25");
        assert_eq!(format_g(1.0, 17), "1");
        assert_eq!(format_g(0.1, 17), "0.10000000000000001");
        assert_eq!(format_g(1e300, 17), "1.0000000000000001e+300");
    }
}
