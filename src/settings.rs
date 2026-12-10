//! The user's Claude Code settings (`settings.json`): the two `env` keys that
//! turn beacons on, merged in and taken out with every other key kept, in
//! order.

use std::path::Path;

use serde_json::{Map, Value};

use crate::util;

pub const BEACONS: &str = "GREENBELAY_BEACONS";
pub const ENDPOINT: &str = "GREENBELAY_BEACONS_ENDPOINT";

/// The settings object, or `None` when the file does not exist.
pub fn load(path: &Path) -> Result<Option<Map<String, Value>>, String> {
    let text = match std::fs::read_to_string(path) {
        Ok(t) => t,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(format!("cannot read {}: {e}", path.display())),
    };
    match serde_json::from_str::<Value>(&text) {
        Ok(Value::Object(m)) => Ok(Some(m)),
        Ok(_) => Err(format!(
            "{} is not a JSON object; it was left as it is",
            path.display()
        )),
        Err(e) => Err(format!(
            "{} is not valid JSON ({e}); it was left as it is",
            path.display()
        )),
    }
}

/// The string value of `env.<key>`, if any.
pub fn env_value(settings: &Map<String, Value>, key: &str) -> Option<String> {
    settings
        .get("env")
        .and_then(Value::as_object)
        .and_then(|e| e.get(key))
        .map(|v| match v {
            Value::String(s) => s.clone(),
            other => other.to_string(),
        })
}

/// `settings` with `env.<key> = value` for each pair; `None` when nothing changes.
pub fn with_values(
    settings: &Map<String, Value>,
    pairs: &[(&str, &str)],
) -> Result<Option<Map<String, Value>>, String> {
    if pairs
        .iter()
        .all(|(k, v)| env_value(settings, k).as_deref() == Some(*v))
    {
        return Ok(None);
    }
    let mut out = settings.clone();
    let env = out
        .entry("env")
        .or_insert_with(|| Value::Object(Map::new()));
    let Some(env) = env.as_object_mut() else {
        return Err("the settings' env is not an object; it was left as it is".into());
    };
    for (k, v) in pairs {
        env.insert((*k).to_string(), Value::String((*v).to_string()));
    }
    Ok(Some(out))
}

/// `settings` without each `env.<key>` whose value is still `value`, and
/// without an `env` left empty; `None` when nothing changes.
pub fn without_values(
    settings: &Map<String, Value>,
    pairs: &[(&str, &str)],
) -> Option<Map<String, Value>> {
    let mut out = settings.clone();
    let mut changed = false;
    if let Some(env) = out.get_mut("env").and_then(Value::as_object_mut) {
        for (k, v) in pairs {
            if env.get(*k).and_then(Value::as_str) == Some(*v) {
                env.shift_remove(*k);
                changed = true;
            }
        }
        if changed && env.is_empty() {
            out.shift_remove("env");
        }
    }
    changed.then_some(out)
}

pub fn write(path: &Path, settings: &Map<String, Value>) -> Result<(), String> {
    let mut text = serde_json::to_string_pretty(settings).map_err(|e| e.to_string())?;
    text.push('\n');
    util::write_atomic(path, text.as_bytes())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn obj(v: Value) -> Map<String, Value> {
        v.as_object().unwrap().clone()
    }

    #[test]
    fn merging_keeps_other_keys_in_order() {
        let s = obj(json!({"theme":"dark","env":{"A":"1"},"model":"x"}));
        let out = with_values(&s, &[(BEACONS, "on"), (ENDPOINT, "https://e")])
            .unwrap()
            .unwrap();
        let keys: Vec<_> = out.keys().cloned().collect();
        assert_eq!(keys, ["theme", "env", "model"]);
        let env: Vec<_> = out["env"].as_object().unwrap().keys().cloned().collect();
        assert_eq!(env, ["A", BEACONS, ENDPOINT]);
    }

    #[test]
    fn merging_what_is_already_there_changes_nothing() {
        let s = obj(
            json!({"env":{"GREENBELAY_BEACONS":"on","GREENBELAY_BEACONS_ENDPOINT":"https://e"}}),
        );
        assert!(with_values(&s, &[(BEACONS, "on"), (ENDPOINT, "https://e")])
            .unwrap()
            .is_none());
    }

    #[test]
    fn removing_keeps_a_changed_value_and_drops_an_empty_env() {
        let s = obj(
            json!({"env":{"GREENBELAY_BEACONS":"on","GREENBELAY_BEACONS_ENDPOINT":"https://other"}}),
        );
        let out = without_values(&s, &[(BEACONS, "on"), (ENDPOINT, "https://e")]).unwrap();
        assert_eq!(
            out,
            obj(json!({"env":{"GREENBELAY_BEACONS_ENDPOINT":"https://other"}}))
        );
        let s = obj(json!({"a":1,"env":{"GREENBELAY_BEACONS":"on"}}));
        assert_eq!(
            without_values(&s, &[(BEACONS, "on")]).unwrap(),
            obj(json!({"a":1}))
        );
    }

    #[test]
    fn an_unparseable_file_is_an_error() {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("settings.json");
        std::fs::write(&p, "{oops").unwrap();
        assert!(load(&p).unwrap_err().contains("left as it is"));
        assert_eq!(load(&d.path().join("none.json")).unwrap(), None);
    }
}
