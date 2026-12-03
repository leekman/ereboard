//! Values coming back from `shared_core::port` carry JS `undefined` as the marker
//! `{"$undefined": true}` (rust-anything's wire format). Before deserializing them
//! into app types, strip it: an undefined object property is absent, an undefined
//! array slot or top-level value is `null` — what `JSON.stringify` does.

use serde_json::Value;

pub fn is_undefined(v: &Value) -> bool {
    shared_core::js::is_undefined(v)
}

pub fn strip_undefined(v: Value) -> Value {
    match v {
        Value::Object(m) => {
            if m.len() == 1 && m.get("$undefined") == Some(&Value::Bool(true)) {
                return Value::Null;
            }
            Value::Object(
                m.into_iter()
                    .filter(|(_, x)| !is_undefined(x))
                    .map(|(k, x)| (k, strip_undefined(x)))
                    .collect(),
            )
        }
        Value::Array(a) => Value::Array(a.into_iter().map(strip_undefined).collect()),
        other => other,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn strips_markers() {
        let v = json!({"a": {"$undefined": true}, "b": [1, {"$undefined": true}], "c": {"d": {"$undefined": true}, "e": 2}});
        assert_eq!(strip_undefined(v), json!({"b": [1, null], "c": {"e": 2}}));
        assert_eq!(strip_undefined(json!({"$undefined": true})), Value::Null);
    }
}
