//! What passes between a script and the bridge: a JavaScript value as plain
//! data (it may cross to another thread), read the way Qt read the bridge's
//! arguments -- a QString from anything, a double that is NaN for undefined,
//! a QVariantMap from an object -- and the project's own JSON made of it.

use wavy_core::project::{Color, Json, Object, Wtf8};

/// A JavaScript value.
#[derive(Clone, Debug, PartialEq)]
pub enum V {
    Undef,
    Null,
    Bool(bool),
    /// A number the engine held whole.
    Int(i32),
    Num(f64),
    Str(Wtf8),
    List(Vec<V>),
    /// An object's own properties, in their order.
    Map(Vec<(Wtf8, V)>),
}

impl From<bool> for V {
    fn from(b: bool) -> V {
        V::Bool(b)
    }
}
impl From<i32> for V {
    fn from(n: i32) -> V {
        V::Int(n)
    }
}
impl From<f64> for V {
    fn from(d: f64) -> V {
        V::Num(d)
    }
}
impl From<&str> for V {
    fn from(s: &str) -> V {
        V::Str(Wtf8::from(s))
    }
}
impl From<String> for V {
    fn from(s: String) -> V {
        V::Str(Wtf8::from(s))
    }
}
impl From<Wtf8> for V {
    fn from(s: Wtf8) -> V {
        V::Str(s)
    }
}
impl From<&Wtf8> for V {
    fn from(s: &Wtf8) -> V {
        V::Str(s.clone())
    }
}
impl<T: Into<V>> From<Vec<T>> for V {
    fn from(items: Vec<T>) -> V {
        V::List(items.into_iter().map(Into::into).collect())
    }
}

/// An object made of pairs,
/// sorted by key, as a QVariantMap holds them.
pub fn map<const N: usize>(pairs: [(&str, V); N]) -> V {
    let mut pairs: Vec<(Wtf8, V)> = pairs.into_iter().map(|(k, v)| (Wtf8::from(k), v)).collect();
    pairs.sort_by(|a, b| a.0.utf16().cmp(&b.0.utf16()));
    V::Map(pairs)
}

/// How JavaScript writes a number (Number.prototype.toString).
pub fn number_text(d: f64) -> String {
    if d.is_nan() {
        return "NaN".into();
    }
    if d.is_infinite() {
        return if d > 0.0 { "Infinity".into() } else { "-Infinity".into() };
    }
    if d == 0.0 {
        return "0".into();
    }
    // The shortest digits that read back, placed as ECMAScript places them.
    let sci = format!("{d:e}");
    let (mantissa, exponent) = sci.split_once('e').unwrap_or((&sci, "0"));
    let exponent: i32 = exponent.parse().unwrap_or(0);
    let negative = mantissa.starts_with('-');
    let digits: String = mantissa.chars().filter(char::is_ascii_digit).collect();
    let k = digits.len() as i32;
    let n = exponent + 1;
    let body = if k <= n && n <= 21 {
        format!("{digits}{}", "0".repeat((n - k) as usize))
    } else if 0 < n && n <= 21 {
        format!("{}.{}", &digits[..n as usize], &digits[n as usize..])
    } else if -6 < n && n <= 0 {
        format!("0.{}{digits}", "0".repeat((-n) as usize))
    } else {
        let e = n - 1;
        let sign = if e < 0 { '-' } else { '+' };
        if k == 1 {
            format!("{digits}e{sign}{}", e.abs())
        } else {
            format!("{}.{}e{sign}{}", &digits[..1], &digits[1..], e.abs())
        }
    };
    if negative {
        format!("-{body}")
    } else {
        body
    }
}

/// ToNumber of a string.
fn string_number(s: &str) -> f64 {
    let t = s.trim_matches(|c: char| c.is_whitespace() || c == '\u{FEFF}');
    if t.is_empty() {
        return 0.0;
    }
    for (prefix, radix) in [("0x", 16), ("0X", 16), ("0o", 8), ("0O", 8), ("0b", 2), ("0B", 2)] {
        if let Some(rest) = t.strip_prefix(prefix) {
            return u64::from_str_radix(rest, radix).map_or(f64::NAN, |v| v as f64);
        }
    }
    match t {
        "Infinity" | "+Infinity" => f64::INFINITY,
        "-Infinity" => f64::NEG_INFINITY,
        _ if t.contains(|c: char| c.is_ascii_alphabetic() && c != 'e' && c != 'E') => f64::NAN,
        _ => t.parse::<f64>().unwrap_or(f64::NAN),
    }
}

impl V {
    pub fn is_undef(&self) -> bool {
        matches!(self, V::Undef)
    }

    pub fn is_null(&self) -> bool {
        matches!(self, V::Null)
    }

    /// As a QString parameter takes it: null and undefined empty.
    pub fn text(&self) -> Wtf8 {
        match self {
            V::Str(s) => s.clone(),
            _ => Wtf8::from(self.string()),
        }
    }

    /// ToString, as text (undefined and null empty, as Qt passes them).
    pub fn string(&self) -> String {
        match self {
            V::Undef | V::Null => String::new(),
            V::Bool(b) => b.to_string(),
            V::Int(n) => n.to_string(),
            V::Num(d) => number_text(*d),
            V::Str(s) => s.to_string(),
            V::List(items) => items.iter().map(V::string).collect::<Vec<_>>().join(","),
            V::Map(_) => "[object Object]".into(),
        }
    }

    /// ToNumber: undefined is NaN.
    pub fn num(&self) -> f64 {
        match self {
            V::Undef => f64::NAN,
            V::Null => 0.0,
            V::Bool(b) => f64::from(u8::from(*b)),
            V::Int(n) => f64::from(*n),
            V::Num(d) => *d,
            V::Str(s) => string_number(&s.to_str()),
            V::List(_) => string_number(&self.string()),
            V::Map(_) => f64::NAN,
        }
    }

    /// ToInt32.
    pub fn int(&self) -> i32 {
        if let V::Int(n) = self {
            return *n;
        }
        let d = self.num();
        if !d.is_finite() {
            return 0;
        }
        let m = d.trunc().rem_euclid(4_294_967_296.0);
        (if m >= 2_147_483_648.0 { m - 4_294_967_296.0 } else { m }) as i32
    }

    /// ToBoolean.
    pub fn flag(&self) -> bool {
        match self {
            V::Undef | V::Null => false,
            V::Bool(b) => *b,
            V::Int(n) => *n != 0,
            V::Num(d) => *d != 0.0 && !d.is_nan(),
            V::Str(s) => !s.is_empty(),
            V::List(_) | V::Map(_) => true,
        }
    }

    /// An object's own properties (none for anything else).
    pub fn pairs(&self) -> &[(Wtf8, V)] {
        match self {
            V::Map(pairs) => pairs,
            _ => &[],
        }
    }

    /// A property of an object, if it has it.
    pub fn get(&self, key: &str) -> Option<&V> {
        self.pairs().iter().rev().find(|(k, _)| *k == key).map(|(_, v)| v)
    }

    pub fn has(&self, key: &str) -> bool {
        self.get(key).is_some()
    }

    /// `QVariantMap::value(key, default)`.
    pub fn num_or(&self, key: &str, default: f64) -> f64 {
        self.get(key).map_or(default, V::num)
    }

    pub fn int_or(&self, key: &str, default: i32) -> i32 {
        self.get(key).map_or(default, V::int)
    }

    pub fn flag_or(&self, key: &str, default: bool) -> bool {
        self.get(key).map_or(default, V::flag)
    }

    pub fn text_or(&self, key: &str, default: &str) -> Wtf8 {
        self.get(key).map_or_else(|| Wtf8::from(default), V::text)
    }

    /// An array's items (none for anything else).
    pub fn items(&self) -> &[V] {
        match self {
            V::List(items) => items,
            _ => &[],
        }
    }

    /// As a QStringList parameter takes it.
    pub fn texts(&self) -> Vec<Wtf8> {
        match self {
            V::List(items) => items.iter().map(V::text).collect(),
            V::Undef | V::Null => Vec::new(),
            other => vec![other.text()],
        }
    }

    /// QJsonValue::fromVariant.
    pub fn to_json(&self) -> Json {
        match self {
            V::Undef | V::Null => Json::Null,
            V::Bool(b) => Json::Bool(*b),
            V::Int(n) => Json::Integer(i64::from(*n)),
            V::Num(d) => Json::Double(*d),
            V::Str(s) => Json::String(s.clone()),
            V::List(items) => Json::Array(items.iter().map(V::to_json).collect()),
            V::Map(_) => Json::Object(self.to_object()),
        }
    }

    /// QJsonObject::fromVariantMap.
    pub fn to_object(&self) -> Object {
        let mut o = Object::new();
        for (k, v) in self.pairs() {
            o.insert(&k.to_str(), v.to_json());
        }
        o
    }

    /// QJsonValue::toVariant.
    pub fn from_json(j: &Json) -> V {
        match j {
            Json::Null => V::Null,
            Json::Bool(b) => V::Bool(*b),
            Json::Integer(i) => match i32::try_from(*i) {
                Ok(n) => V::Int(n),
                Err(_) => V::Num(*i as f64),
            },
            Json::Double(d) => V::Num(*d),
            Json::String(s) => V::Str(s.clone()),
            Json::Array(items) => V::List(items.iter().map(V::from_json).collect()),
            Json::Object(o) => V::from_object(o),
        }
    }

    pub fn from_object(o: &Object) -> V {
        V::Map(o.members().iter().map(|m| (m.key.clone(), V::from_json(&m.value))).collect())
    }
}

/// colorList: [r, g, b, a] from 0 to 1.
pub fn color_list(c: &Color) -> V {
    V::List(c.rgba_f().iter().map(|&f| V::Num(f64::from(f))).collect())
}

/// colorFrom: a name ("#ff8800", "red") or [r, g, b(, a)] from 0 to 1;
/// anything else an invalid colour.
pub fn color_from(v: &V) -> Color {
    match v {
        V::Str(s) => Color::from_name(&s.utf16()),
        V::List(items) if items.len() >= 3 => {
            let channel = |i: usize, default: f64| -> u16 {
                let f = items.get(i).map_or(default, V::num).clamp(0.0, 1.0) as f32;
                (f * 65535.0).round() as u16
            };
            Color { valid: true, red: channel(0, 0.0), green: channel(1, 0.0), blue: channel(2, 0.0), alpha: channel(3, 1.0) }
        }
        _ => Color::INVALID,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers_written_as_javascript_writes_them() {
        for (d, t) in [(1.0, "1"), (0.5, "0.5"), (-2.25, "-2.25"), (1e21, "1e+21"), (1e-7, "1e-7"), (123456.789, "123456.789"), (0.000001, "0.000001"), (100.0, "100")] {
            assert_eq!(number_text(d), t);
        }
    }

    #[test]
    fn read_as_qt_reads_arguments() {
        assert!(V::Undef.num().is_nan());
        assert_eq!(V::Undef.text(), "");
        assert_eq!(V::Num(4294967297.0).int(), 1);
        assert_eq!(V::from("12").num(), 12.0);
        assert_eq!(V::List(vec![V::Int(1), V::Int(2)]).string(), "1,2");
        let c = color_from(&V::List(vec![V::Num(1.0), V::Num(0.5), V::Num(0.0)]));
        assert_eq!((c.red, c.green, c.blue, c.alpha), (65535, 32768, 0, 65535));
    }
}
