//! Helpers shared by the Python-parity integration tests.
#![allow(dead_code)]

use std::collections::BTreeSet;
use std::path::PathBuf;

use serde_json::Value;

pub fn fixture_dir(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/python")
        .join(name)
}

pub fn read_json(path: &std::path::Path) -> Value {
    serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap()
}

/// Every path where `actual` differs from `expected` (floats compared with 1e-9 tolerance).
pub fn json_diff(actual: &Value, expected: &Value) -> Vec<String> {
    fn walk(a: &Value, e: &Value, path: &str, out: &mut Vec<String>) {
        match (a, e) {
            (Value::Object(ao), Value::Object(eo)) => {
                for k in ao.keys().chain(eo.keys()).collect::<BTreeSet<_>>() {
                    let p = format!("{path}.{k}");
                    match (ao.get(k), eo.get(k)) {
                        (Some(x), Some(y)) => walk(x, y, &p, out),
                        (x, y) => out.push(format!("{p}: rust={x:?} python={y:?}")),
                    }
                }
            }
            (Value::Array(aa), Value::Array(ea)) if aa.len() == ea.len() => {
                for (i, (x, y)) in aa.iter().zip(ea).enumerate() {
                    walk(x, y, &format!("{path}[{i}]"), out);
                }
            }
            (Value::Number(x), Value::Number(y))
                if x.as_f64()
                    .zip(y.as_f64())
                    .is_some_and(|(x, y)| (x - y).abs() < 1e-9) => {}
            _ if a == e => {}
            _ => out.push(format!("{path}: rust={a} python={e}")),
        }
    }
    let mut out = Vec::new();
    walk(actual, expected, "$", &mut out);
    out
}
