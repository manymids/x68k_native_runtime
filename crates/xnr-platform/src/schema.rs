//! Structural checkers against the canonical `spec/platform/*.schema.json`
//! files, following the same lightweight style as `xnr-observe`.

use serde_json::Value;

pub const CONTRACT_SCHEMA: &str = include_str!("../../../spec/platform/contract.schema.json");
pub const ENV_SCHEMA: &str = include_str!("../../../spec/platform/env.schema.json");
pub const JOB_SCHEMA: &str = include_str!("../../../spec/platform/job.schema.json");
pub const AUDIT_SCHEMA: &str = include_str!("../../../spec/platform/audit.schema.json");

pub fn fits_contract_schema(value: &Value) -> bool {
    let schema: Value = serde_json::from_str(CONTRACT_SCHEMA).expect("valid contract schema");
    fits(&schema, value)
}

pub fn fits_env_schema(value: &Value) -> bool {
    let schema: Value = serde_json::from_str(ENV_SCHEMA).expect("valid env schema");
    fits(&schema, value)
}

pub fn fits_job_schema(value: &Value) -> bool {
    let schema: Value = serde_json::from_str(JOB_SCHEMA).expect("valid job schema");
    fits(&schema, value)
}

pub fn fits_audit_schema(value: &Value) -> bool {
    let schema: Value = serde_json::from_str(AUDIT_SCHEMA).expect("valid audit schema");
    fits(&schema, value)
}

fn fits(schema: &Value, value: &Value) -> bool {
    if let Some(expected) = schema.get("const") {
        return value == expected;
    }
    if let Some(allowed) = schema.get("enum").and_then(Value::as_array) {
        return allowed.contains(value);
    }
    if let Some(one_of) = schema.get("oneOf").and_then(Value::as_array) {
        return one_of.iter().filter(|branch| fits(branch, value)).count() == 1;
    }
    match schema.get("type").and_then(Value::as_str) {
        Some("object") => fits_object(schema, value),
        Some("array") => fits_array(schema, value),
        Some("string") => value.is_string(),
        Some("boolean") => value.is_boolean(),
        Some("integer") => value.is_i64() || value.is_u64(),
        Some("number") => value.is_number(),
        None => true,
        Some(_) => false,
    }
}

fn fits_object(schema: &Value, value: &Value) -> bool {
    let Some(object) = value.as_object() else {
        return false;
    };
    let properties = schema.get("properties").and_then(Value::as_object);
    if schema.get("additionalProperties").and_then(Value::as_bool) == Some(false) {
        for key in object.keys() {
            if properties.is_none_or(|props| !props.contains_key(key)) {
                return false;
            }
        }
    }
    if let Some(required) = schema.get("required").and_then(Value::as_array) {
        for req in required {
            let Some(name) = req.as_str() else {
                return false;
            };
            if !object.contains_key(name) {
                return false;
            }
        }
    }
    if let Some(props) = properties {
        for (key, sub_schema) in props {
            if let Some(child) = object.get(key) {
                if !fits(sub_schema, child) {
                    return false;
                }
            }
        }
    }
    true
}

fn fits_array(schema: &Value, value: &Value) -> bool {
    let Some(items) = value.as_array() else {
        return false;
    };
    let Some(item_schema) = schema.get("items") else {
        return true;
    };
    items.iter().all(|item| fits(item_schema, item))
}

/// Most problems named in one refusal.
const PROBLEMS_CAP: usize = 8;

/// Checks the arguments of a call against the `input_schema` of its contract.
///
/// The error is for the caller to put the call right with: it names each wrong
/// argument, and the known name nearest to an unknown one. It never repeats a
/// value. Keywords that this checker does not know do not refuse a call.
pub fn check_arguments(schema: &Value, arguments: &Value) -> Result<(), String> {
    let mut problems = Vec::new();
    check(schema, arguments, "", &mut problems);
    if problems.is_empty() {
        return Ok(());
    }
    let more = problems.len().saturating_sub(PROBLEMS_CAP);
    problems.truncate(PROBLEMS_CAP);
    let mut text = format!("invalid arguments: {}", problems.join("; "));
    if more > 0 {
        text.push_str(&format!("; and {more} more"));
    }
    Err(text)
}

fn named(path: &str) -> String {
    if path.is_empty() {
        "the arguments".into()
    } else {
        format!("`{path}`")
    }
}

fn is_type(name: &str, value: &Value) -> bool {
    match name {
        "object" => value.is_object(),
        "array" => value.is_array(),
        "string" => value.is_string(),
        "boolean" => value.is_boolean(),
        "integer" => value.is_i64() || value.is_u64(),
        "number" => value.is_number(),
        "null" => value.is_null(),
        _ => true,
    }
}

fn check(schema: &Value, value: &Value, path: &str, problems: &mut Vec<String>) {
    if let Some(expected) = schema.get("const") {
        if value != expected {
            problems.push(format!("{} must be {expected}", named(path)));
        }
        return;
    }
    if let Some(allowed) = schema.get("enum").and_then(Value::as_array) {
        if !allowed.contains(value) {
            let names: Vec<String> = allowed.iter().map(Value::to_string).collect();
            problems.push(format!(
                "{} must be one of {}",
                named(path),
                names.join(", ")
            ));
        }
        return;
    }
    let types: Vec<&str> = match schema.get("type") {
        Some(Value::String(one)) => vec![one],
        Some(Value::Array(some)) => some.iter().filter_map(Value::as_str).collect(),
        _ => Vec::new(),
    };
    if !types.is_empty() && !types.iter().any(|name| is_type(name, value)) {
        problems.push(format!(
            "{} must be of type {}",
            named(path),
            types.join(" or ")
        ));
        return;
    }
    match value {
        Value::Object(object) => {
            let known = schema.get("properties").and_then(Value::as_object);
            if schema.get("additionalProperties") == Some(&Value::Bool(false)) {
                for name in object.keys() {
                    if !known.is_some_and(|known| known.contains_key(name)) {
                        let names: Vec<&str> = known
                            .into_iter()
                            .flat_map(|k| k.keys())
                            .map(String::as_str)
                            .collect();
                        problems.push(unknown(&join(path, name), name, &names));
                    }
                }
            }
            for name in schema
                .get("required")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
            {
                if !object.contains_key(name) {
                    problems.push(format!("`{}` is required", join(path, name)));
                }
            }
            for (name, sub_schema) in known.into_iter().flatten() {
                if let Some(child) = object.get(name) {
                    check(sub_schema, child, &join(path, name), problems);
                }
            }
        }
        Value::Array(items) => {
            if let Some(item_schema) = schema.get("items") {
                for (index, item) in items.iter().enumerate() {
                    check(item_schema, item, &format!("{path}[{index}]"), problems);
                }
            }
        }
        Value::String(text) => {
            let length = text.chars().count() as u64;
            let limit = |name: &str| schema.get(name).and_then(Value::as_u64);
            if let Some(least) = limit("minLength").filter(|least| length < *least) {
                problems.push(format!(
                    "{} must have {least} or more characters",
                    named(path)
                ));
            }
            if let Some(most) = limit("maxLength").filter(|most| length > *most) {
                problems.push(format!(
                    "{} must have {most} or fewer characters",
                    named(path)
                ));
            }
        }
        Value::Number(number) => {
            let number = number.as_f64().unwrap_or(f64::NAN);
            let limit = |name: &str| schema.get(name).filter(|limit| limit.is_number());
            if let Some(least) = limit("minimum").filter(|l| l.as_f64() > Some(number)) {
                problems.push(format!("{} must be {least} or more", named(path)));
            }
            if let Some(most) = limit("maximum").filter(|m| m.as_f64() < Some(number)) {
                problems.push(format!("{} must be {most} or less", named(path)));
            }
        }
        Value::Null | Value::Bool(_) => {}
    }
}

fn join(path: &str, name: &str) -> String {
    if path.is_empty() {
        name.to_string()
    } else {
        format!("{path}.{name}")
    }
}

fn unknown(full: &str, name: &str, known: &[&str]) -> String {
    let nearest = known
        .iter()
        .map(|candidate| (distance(name, candidate), *candidate))
        .min()
        .filter(|(far, candidate)| *far <= 2 && *far < candidate.chars().count());
    match nearest {
        Some((_, near)) => format!("unknown argument `{full}` (did you mean `{near}`?)"),
        None if known.is_empty() => format!("unknown argument `{full}` (none are accepted)"),
        None => format!("unknown argument `{full}` (accepted: {})", known.join(", ")),
    }
}

/// How many characters to put in, take out or change to get from one to the other.
fn distance(from: &str, to: &str) -> usize {
    let to: Vec<char> = to.chars().collect();
    let mut row: Vec<usize> = (0..=to.len()).collect();
    for (i, a) in from.chars().take(64).enumerate() {
        let mut corner = row[0];
        row[0] = i + 1;
        for (j, b) in to.iter().enumerate() {
            let changed = corner + usize::from(a != *b);
            corner = row[j + 1];
            row[j + 1] = changed.min(corner + 1).min(row[j] + 1);
        }
    }
    row[to.len()]
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn refusal(schema: &Value, arguments: Value) -> String {
        check_arguments(schema, &arguments).unwrap_err()
    }

    #[test]
    fn arguments_are_checked_and_the_refusal_says_what_to_change() {
        let schema = json!({
            "type": "object",
            "required": ["path"],
            "properties": {
                "path": {"type": "string", "minLength": 1},
                "max_frames": {"type": "integer", "minimum": 0, "maximum": 36000},
                "mode": {"enum": ["a", "b"]},
                "args": {"type": "array", "items": {"type": "string"}},
                "timeout": {
                    "type": "object",
                    "properties": {"seconds": {"type": "number", "minimum": 0.1}},
                    "additionalProperties": false
                }
            },
            "additionalProperties": false
        });
        let good = json!({
            "path": "A.X", "max_frames": 36000, "mode": "b", "args": ["x"],
            "timeout": {"seconds": 1}
        });
        assert_eq!(check_arguments(&schema, &good), Ok(()));

        let typo = refusal(&schema, json!({"path": "A.X", "max_frame": 5}));
        assert!(
            typo.contains("`max_frame` (did you mean `max_frames`?)"),
            "{typo}"
        );
        let far = refusal(&schema, json!({"path": "A.X", "zzzzzzzz": 5}));
        assert!(far.contains("accepted: args, max_frames"), "{far}");
        for (arguments, part) in [
            (json!({}), "`path` is required"),
            (json!({"path": ""}), "`path` must have 1 or more"),
            (json!({"path": 1}), "`path` must be of type string"),
            (json!({"path": "A", "max_frames": -1}), "must be 0 or more"),
            (
                json!({"path": "A", "max_frames": 36001}),
                "must be 36000 or less",
            ),
            (
                json!({"path": "A", "max_frames": 1.5}),
                "must be of type integer",
            ),
            (
                json!({"path": "A", "mode": "c"}),
                "must be one of \"a\", \"b\"",
            ),
            (json!({"path": "A", "args": ["x", 1]}), "`args[1]` must be"),
            (
                json!({"path": "A", "timeout": {"seconds": 0}}),
                "`timeout.seconds` must be 0.1",
            ),
            (
                json!({"path": "A", "timeout": {"second": 1}}),
                "did you mean `seconds`",
            ),
            (json!([]), "the arguments must be of type object"),
        ] {
            let text = refusal(&schema, arguments);
            assert!(text.contains(part), "{text}");
        }
        // Every problem at once, but no value of the caller.
        let both = refusal(&schema, json!({"mode": "SECRET", "args": 7}));
        assert!(both.contains("`path`") && both.contains("`mode`") && both.contains("`args`"));
        assert!(!both.contains("SECRET"));
    }

    #[test]
    fn an_open_schema_refuses_nothing_it_does_not_name() {
        let open = json!({"type": "object"});
        assert_eq!(check_arguments(&open, &json!({"any": [1, null]})), Ok(()));
        let either = json!({"properties": {"x": {"type": ["string", "null"]}}});
        assert_eq!(check_arguments(&either, &json!({"x": null})), Ok(()));
        assert!(check_arguments(&either, &json!({"x": 1})).is_err());
    }
}
