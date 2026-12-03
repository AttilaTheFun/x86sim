//! JSON as the Python tools read and write it (their `json.load` / `json.dump`), for the Rust ports of cli/libexec
//! scripts whose files and output must stay byte for byte the same:
//! - objects keep their keys in file order (a Python dict), and a key that is set again stays where it was, so a file
//!   another tool wrote (launcher.json, var/device_pairs.json, claims.json) is written back with its own key order;
//! - [`dumps`] formats as `json.dumps(v)` (", " and ": " separators) or `json.dumps(v, indent=N)`, non-ASCII escaped
//!   (`ensure_ascii`), floats as Python prints them (`30.0`, `1e-05`);
//! - [`Py::py_str`] / [`Py::repr`] are Python's `str()` / `repr()` of the value, for messages that quote one.
use serde::de::{self, Deserialize, Deserializer, MapAccess, SeqAccess, Visitor};
use std::fmt::Write;

#[derive(Debug, Clone, PartialEq)]
pub enum Py {
    Null,
    Bool(bool),
    Int(i64),
    Float(f64),
    Str(String),
    List(Vec<Py>),
    /// keys in insertion order
    Dict(Vec<(String, Py)>),
}

impl Py {
    pub fn dict() -> Py {
        Py::Dict(Vec::new())
    }

    pub fn str(s: impl Into<String>) -> Py {
        Py::Str(s.into())
    }

    /// `d.get(k)` (None for a non-dict)
    pub fn get(&self, k: &str) -> Option<&Py> {
        match self {
            Py::Dict(v) => v.iter().find(|(x, _)| x == k).map(|(_, v)| v),
            _ => None,
        }
    }

    pub fn get_mut(&mut self, k: &str) -> Option<&mut Py> {
        match self {
            Py::Dict(v) => v.iter_mut().find(|(x, _)| x == k).map(|(_, v)| v),
            _ => None,
        }
    }

    /// `d[k] = v`: an existing key keeps its place, a new one goes last. A non-dict becomes an empty dict first.
    pub fn set(&mut self, k: &str, val: Py) {
        if !matches!(self, Py::Dict(_)) {
            *self = Py::dict();
        }
        if let Py::Dict(v) = self {
            match v.iter_mut().find(|(x, _)| x == k) {
                Some(e) => e.1 = val,
                None => v.push((k.to_string(), val)),
            }
        }
    }

    /// `d.pop(k, None)`
    pub fn remove(&mut self, k: &str) -> Option<Py> {
        match self {
            Py::Dict(v) => v.iter().position(|(x, _)| x == k).map(|i| v.remove(i).1),
            _ => None,
        }
    }

    pub fn contains(&self, k: &str) -> bool {
        self.get(k).is_some()
    }

    pub fn keys(&self) -> Vec<&str> {
        match self {
            Py::Dict(v) => v.iter().map(|(k, _)| k.as_str()).collect(),
            _ => vec![],
        }
    }

    pub fn entries(&self) -> &[(String, Py)] {
        match self {
            Py::Dict(v) => v,
            _ => &[],
        }
    }

    pub fn as_str(&self) -> Option<&str> {
        match self {
            Py::Str(s) => Some(s),
            _ => None,
        }
    }

    pub fn as_f64(&self) -> Option<f64> {
        match self {
            Py::Int(i) => Some(*i as f64),
            Py::Float(f) => Some(*f),
            Py::Bool(b) => Some(*b as u8 as f64),
            _ => None,
        }
    }

    /// `int(v)` of a number (a float truncated)
    pub fn as_i64(&self) -> Option<i64> {
        match self {
            Py::Int(i) => Some(*i),
            Py::Float(f) if f.is_finite() => Some(f.trunc() as i64),
            Py::Bool(b) => Some(*b as i64),
            _ => None,
        }
    }

    pub fn is_dict(&self) -> bool {
        matches!(self, Py::Dict(_))
    }

    /// Python's truth value
    pub fn truthy(&self) -> bool {
        match self {
            Py::Null => false,
            Py::Bool(b) => *b,
            Py::Int(i) => *i != 0,
            Py::Float(f) => *f != 0.0,
            Py::Str(s) => !s.is_empty(),
            Py::List(v) => !v.is_empty(),
            Py::Dict(v) => !v.is_empty(),
        }
    }

    /// `str(v)`
    pub fn py_str(&self) -> String {
        match self {
            Py::Str(s) => s.clone(),
            _ => self.repr(),
        }
    }

    /// `repr(v)`
    pub fn repr(&self) -> String {
        match self {
            Py::Null => "None".into(),
            Py::Bool(true) => "True".into(),
            Py::Bool(false) => "False".into(),
            Py::Int(i) => i.to_string(),
            Py::Float(f) => float_repr(*f),
            Py::Str(s) => str_repr(s),
            Py::List(v) => format!("[{}]", v.iter().map(Py::repr).collect::<Vec<_>>().join(", ")),
            Py::Dict(v) => format!("{{{}}}", v.iter().map(|(k, v)| format!("{}: {}", str_repr(k), v.repr())).collect::<Vec<_>>().join(", ")),
        }
    }

    pub fn to_value(&self) -> serde_json::Value {
        use serde_json::Value;
        match self {
            Py::Null => Value::Null,
            Py::Bool(b) => Value::Bool(*b),
            Py::Int(i) => Value::from(*i),
            Py::Float(f) => serde_json::Number::from_f64(*f).map(Value::Number).unwrap_or(Value::Null),
            Py::Str(s) => Value::String(s.clone()),
            Py::List(v) => Value::Array(v.iter().map(Py::to_value).collect()),
            Py::Dict(v) => Value::Object(v.iter().map(|(k, v)| (k.clone(), v.to_value())).collect()),
        }
    }

    pub fn from_value(v: &serde_json::Value) -> Py {
        use serde_json::Value;
        match v {
            Value::Null => Py::Null,
            Value::Bool(b) => Py::Bool(*b),
            Value::Number(n) => n.as_i64().map(Py::Int).unwrap_or_else(|| Py::Float(n.as_f64().unwrap_or(0.0))),
            Value::String(s) => Py::Str(s.clone()),
            Value::Array(a) => Py::List(a.iter().map(Py::from_value).collect()),
            Value::Object(o) => Py::Dict(o.iter().map(|(k, v)| (k.clone(), Py::from_value(v))).collect()),
        }
    }
}

impl From<&str> for Py {
    fn from(s: &str) -> Py {
        Py::Str(s.into())
    }
}
impl From<String> for Py {
    fn from(s: String) -> Py {
        Py::Str(s)
    }
}
impl From<bool> for Py {
    fn from(b: bool) -> Py {
        Py::Bool(b)
    }
}
impl From<i64> for Py {
    fn from(i: i64) -> Py {
        Py::Int(i)
    }
}
impl From<f64> for Py {
    fn from(f: f64) -> Py {
        Py::Float(f)
    }
}
impl<T: Into<Py>> From<Vec<T>> for Py {
    fn from(v: Vec<T>) -> Py {
        Py::List(v.into_iter().map(Into::into).collect())
    }
}
impl<T: Into<Py>> From<Option<T>> for Py {
    fn from(v: Option<T>) -> Py {
        v.map(Into::into).unwrap_or(Py::Null)
    }
}

/// A dict from (key, value) pairs, in that order
pub fn dict<const N: usize>(items: [(&str, Py); N]) -> Py {
    Py::Dict(items.into_iter().map(|(k, v)| (k.to_string(), v)).collect())
}

impl<'de> Deserialize<'de> for Py {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Py, D::Error> {
        struct V;
        impl<'de> Visitor<'de> for V {
            type Value = Py;
            fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
                f.write_str("JSON")
            }
            fn visit_unit<E: de::Error>(self) -> Result<Py, E> {
                Ok(Py::Null)
            }
            fn visit_none<E: de::Error>(self) -> Result<Py, E> {
                Ok(Py::Null)
            }
            fn visit_bool<E: de::Error>(self, b: bool) -> Result<Py, E> {
                Ok(Py::Bool(b))
            }
            fn visit_i64<E: de::Error>(self, i: i64) -> Result<Py, E> {
                Ok(Py::Int(i))
            }
            fn visit_u64<E: de::Error>(self, u: u64) -> Result<Py, E> {
                Ok(i64::try_from(u).map(Py::Int).unwrap_or(Py::Float(u as f64)))
            }
            fn visit_f64<E: de::Error>(self, f: f64) -> Result<Py, E> {
                Ok(Py::Float(f))
            }
            fn visit_str<E: de::Error>(self, s: &str) -> Result<Py, E> {
                Ok(Py::Str(s.into()))
            }
            fn visit_string<E: de::Error>(self, s: String) -> Result<Py, E> {
                Ok(Py::Str(s))
            }
            fn visit_seq<A: SeqAccess<'de>>(self, mut a: A) -> Result<Py, A::Error> {
                let mut v = Vec::new();
                while let Some(x) = a.next_element()? {
                    v.push(x);
                }
                Ok(Py::List(v))
            }
            fn visit_map<A: MapAccess<'de>>(self, mut a: A) -> Result<Py, A::Error> {
                // a key given twice: the last value, in the first one's place (as json.loads)
                let mut d = Py::dict();
                while let Some((k, v)) = a.next_entry::<String, Py>()? {
                    d.set(&k, v);
                }
                Ok(d)
            }
        }
        d.deserialize_any(V)
    }
}

/// `json.loads(text)`
pub fn loads(text: &str) -> Result<Py, serde_json::Error> {
    serde_json::from_str(text)
}

/// `json.load(open(path))`; None when it cannot be read or is not JSON
pub fn load(path: &std::path::Path) -> Option<Py> {
    loads(&std::fs::read_to_string(path).ok()?).ok()
}

/// `json.dumps(v)` (indent None) or `json.dumps(v, indent=n)`
pub fn dumps(v: &Py, indent: Option<usize>) -> String {
    let mut s = String::new();
    write(&mut s, v, indent, 0);
    s
}

/// Writes `json.dump(v, f, indent=n)` to `path` through `path`+`tmp_suffix`, then renames it over (no newline at the end,
/// as json.dump)
pub fn dump_atomic(path: &std::path::Path, v: &Py, indent: Option<usize>, tmp_suffix: &str) -> std::io::Result<()> {
    let mut tmp = path.as_os_str().to_owned();
    tmp.push(tmp_suffix);
    std::fs::write(&tmp, dumps(v, indent))?;
    std::fs::rename(&tmp, path)
}

fn write(s: &mut String, v: &Py, indent: Option<usize>, level: usize) {
    let nl = |s: &mut String, l: usize| {
        if let Some(n) = indent {
            s.push('\n');
            s.extend(std::iter::repeat_n(' ', n * l));
        }
    };
    let sep = if indent.is_some() { "," } else { ", " };
    match v {
        Py::Null => s.push_str("null"),
        Py::Bool(b) => s.push_str(if *b { "true" } else { "false" }),
        Py::Int(i) => {
            let _ = write!(s, "{i}");
        }
        Py::Float(f) => s.push_str(&float_json(*f)),
        Py::Str(x) => json_str(s, x),
        Py::List(a) if a.is_empty() => s.push_str("[]"),
        Py::Dict(d) if d.is_empty() => s.push_str("{}"),
        Py::List(a) => {
            s.push('[');
            for (i, x) in a.iter().enumerate() {
                if i > 0 {
                    s.push_str(sep);
                }
                nl(s, level + 1);
                write(s, x, indent, level + 1);
            }
            nl(s, level);
            s.push(']');
        }
        Py::Dict(d) => {
            s.push('{');
            for (i, (k, x)) in d.iter().enumerate() {
                if i > 0 {
                    s.push_str(sep);
                }
                nl(s, level + 1);
                json_str(s, k);
                s.push_str(": ");
                write(s, x, indent, level + 1);
            }
            nl(s, level);
            s.push('}');
        }
    }
}

/// A JSON string as json.dumps writes it (ensure_ascii: everything outside space .. ~ escaped)
fn json_str(s: &mut String, x: &str) {
    s.push('"');
    for c in x.chars() {
        match c {
            '"' => s.push_str("\\\""),
            '\\' => s.push_str("\\\\"),
            '\n' => s.push_str("\\n"),
            '\r' => s.push_str("\\r"),
            '\t' => s.push_str("\\t"),
            '\u{8}' => s.push_str("\\b"),
            '\u{c}' => s.push_str("\\f"),
            ' '..='~' => s.push(c),
            _ => {
                let mut b = [0u16; 2];
                for u in c.encode_utf16(&mut b) {
                    let _ = write!(s, "\\u{u:04x}");
                }
            }
        }
    }
    s.push('"');
}

fn float_json(f: f64) -> String {
    if f.is_nan() {
        "NaN".into()
    } else if f.is_infinite() {
        if f > 0.0 { "Infinity".into() } else { "-Infinity".into() }
    } else {
        float_repr(f)
    }
}

/// `repr(f)` of a Python float: the shortest form that reads back, ".0" on whole numbers, an exponent (`1e-05`,
/// `1e+16`) below 1e-4 and from 1e16 on
pub fn float_repr(f: f64) -> String {
    if f.is_nan() {
        return "nan".into();
    }
    if f.is_infinite() {
        return if f > 0.0 { "inf".into() } else { "-inf".into() };
    }
    let a = f.abs();
    if a != 0.0 && !(1e-4..1e16).contains(&a) {
        // Rust's shortest "1.5e-5" -> Python's "1.5e-05"
        let e = format!("{f:e}");
        let (m, x) = e.split_once('e').unwrap_or((&e, "0"));
        let (sign, digits) = x.strip_prefix('-').map(|d| ('-', d)).unwrap_or(('+', x));
        return format!("{m}e{sign}{digits:0>2}");
    }
    let s = format!("{f}");
    if s.contains('.') { s } else { format!("{s}.0") }
}

/// `repr(s)` of a Python str: single quotes unless the text has one and no double quote
pub fn str_repr(x: &str) -> String {
    let q = if x.contains('\'') && !x.contains('"') { '"' } else { '\'' };
    let mut s = String::new();
    s.push(q);
    for c in x.chars() {
        match c {
            '\\' => s.push_str("\\\\"),
            '\n' => s.push_str("\\n"),
            '\r' => s.push_str("\\r"),
            '\t' => s.push_str("\\t"),
            c if c == q => {
                s.push('\\');
                s.push(c);
            }
            c if (c as u32) < 0x20 || c as u32 == 0x7f => {
                let _ = write!(s, "\\x{:02x}", c as u32);
            }
            c => s.push(c),
        }
    }
    s.push(q);
    s
}

/// Python's `round(x, n)` for the few digits the tools show (ties to even, as Python's)
pub fn round(x: f64, n: i32) -> f64 {
    let m = 10f64.powi(n);
    let r = (x * m).round_ties_even() / m;
    // x * m can land just off a tie Python sees exactly: take the decimal form's rounding when they disagree
    format!("{x:.*}", n.max(0) as usize).parse().unwrap_or(r)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dumps_as_python() {
        let v = loads(r#"{"b": 1, "a": [1.5, 30.0, "é\n", true, null], "e": {}, "l": []}"#).unwrap();
        assert_eq!(dumps(&v, None), "{\"b\": 1, \"a\": [1.5, 30.0, \"\\u00e9\\n\", true, null], \"e\": {}, \"l\": []}");
        assert_eq!(dumps(&v, Some(1)), "{\n \"b\": 1,\n \"a\": [\n  1.5,\n  30.0,\n  \"\\u00e9\\n\",\n  true,\n  null\n ],\n \"e\": {},\n \"l\": []\n}");
        assert_eq!(dumps(&Py::str("😀"), None), "\"\\ud83d\\ude00\"");
    }

    #[test]
    fn order_kept() {
        let mut v = loads(r#"{"z": 1, "a": 2}"#).unwrap();
        v.set("z", Py::Int(3));
        v.set("m", Py::Int(4));
        assert_eq!(v.keys(), ["z", "a", "m"]);
        v.remove("z");
        v.set("z", Py::Int(5));
        assert_eq!(v.keys(), ["a", "m", "z"]);
    }

    #[test]
    fn floats_and_reprs() {
        assert_eq!(float_repr(30.0), "30.0");
        assert_eq!(float_repr(0.1), "0.1");
        assert_eq!(float_repr(1e-5), "1e-05");
        assert_eq!(float_repr(1.5e16), "1.5e+16");
        assert_eq!(float_repr(-2.0), "-2.0");
        assert_eq!(str_repr("1; id"), "'1; id'");
        assert_eq!(str_repr("it's"), "\"it's\"");
        assert_eq!(dict([("action", Py::str("x")), ("bundle_id", Py::Null)]).repr(), "{'action': 'x', 'bundle_id': None}");
        assert_eq!(round(2.5, 0), 2.0);
        assert_eq!(round(8.215, 2), 8.21);
        assert_eq!(round(31.96, 1), 32.0);
    }
}
