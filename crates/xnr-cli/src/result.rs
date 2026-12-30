//! SVC-002 result JSON. The diff command reads this object.
//! Screen cells stay in `artifacts`, not in `stdout_base64`.

use serde_json::{json, Value};
use xnr_kernel::Observation;

const CELLS: &str = "text-cells";

#[cfg(test)]
const SCHEMA: &str = include_str!("../../../spec/service/result.schema.json");

/// Structural check of the P1 result schema: required keys, closed objects,
/// `const` / `enum` / `type`, and arrays of objects. `minimum` and `minLength`
/// are not applied.
#[cfg(test)]
fn fits_schema(value: &Value) -> bool {
    let schema: Value = serde_json::from_str(SCHEMA).expect("result schema is json");
    fits(&schema, value) && exit_code_matches_status(value)
}

#[cfg(test)]
fn exit_code_matches_status(value: &Value) -> bool {
    let exited = value.get("status").and_then(Value::as_str) == Some("exited");
    match value.get("guest_exit_code") {
        Some(code) if exited => code.as_i64().is_some(),
        Some(code) => code.is_null(),
        None => false,
    }
}

#[cfg(test)]
fn fits(schema: &Value, value: &Value) -> bool {
    if let Some(constant) = schema.get("const") {
        return value == constant;
    }
    if let Some(choices) = schema.get("enum").and_then(Value::as_array) {
        return choices.iter().any(|choice| choice == value);
    }
    let types: Vec<&str> = match schema.get("type") {
        Some(Value::String(one)) => vec![one.as_str()],
        Some(Value::Array(many)) => many.iter().filter_map(Value::as_str).collect(),
        _ => return false,
    };
    if value.is_null() {
        return types.contains(&"null");
    }
    if value.as_str().is_some() {
        return types.contains(&"string");
    }
    if let Some(number) = value.as_number() {
        return types.contains(&"integer") && (number.is_i64() || number.is_u64());
    }
    if let Some(items) = value.as_array() {
        if !types.contains(&"array") {
            return false;
        }
        let Some(item_schema) = schema.get("items") else {
            return true;
        };
        return items.iter().all(|item| fits(item_schema, item));
    }
    if value.as_object().is_some() {
        return types.contains(&"object") && object_fits(schema, value);
    }
    false
}

#[cfg(test)]
fn object_fits(schema: &Value, value: &Value) -> bool {
    let Some(object) = value.as_object() else {
        return false;
    };
    let Some(properties) = schema.get("properties").and_then(Value::as_object) else {
        return false;
    };
    if schema.get("additionalProperties").and_then(Value::as_bool) == Some(false) {
        for key in object.keys() {
            if !properties.contains_key(key) {
                return false;
            }
        }
    }
    let Some(required) = schema.get("required").and_then(Value::as_array) else {
        return false;
    };
    for key in required {
        let Some(name) = key.as_str() else {
            return false;
        };
        let Some(child) = object.get(name) else {
            return false;
        };
        let Some(property) = properties.get(name) else {
            return false;
        };
        if !fits(property, child) {
            return false;
        }
    }
    true
}

pub fn document(
    request_id: &str,
    status: &str,
    exit_code: Option<i32>,
    stdout: &[u8],
    cells: Option<&[u8]>,
    guest_steps: u64,
    diagnostics: &[(&str, &str)],
) -> Value {
    let mut artifacts = Vec::new();
    if let Some(cells) = cells {
        artifacts.push(json!({
            "name": CELLS,
            "media_type": "application/octet-stream",
            "body_base64": encode(cells),
        }));
    }
    json!({
        "schema_version": 1,
        "request_id": request_id,
        "status": status,
        "guest_exit_code": exit_code,
        "stdout_base64": encode(stdout),
        "stderr_base64": "",
        "artifacts": artifacts,
        "diagnostics": diagnostics.iter().map(|(code, message)| json!({
            "code": code,
            "message": message,
        })).collect::<Vec<_>>(),
        "usage": { "guest_steps": guest_steps },
    })
}

pub fn observation(value: &Value) -> Result<Observation, String> {
    let stdout = decode(required_str(value, "stdout_base64")?)?;
    let exit_code = value
        .get("guest_exit_code")
        .and_then(Value::as_i64)
        .ok_or_else(|| "guest_exit_code is missing".to_string())? as i32;
    let cells = match value.get("artifacts").and_then(Value::as_array) {
        None => None,
        Some(items) => {
            let found = items
                .iter()
                .find(|item| item.get("name").and_then(Value::as_str) == Some(CELLS));
            match found {
                None => None,
                Some(item) => Some(decode(required_str(item, "body_base64")?)?),
            }
        }
    };
    Ok(Observation {
        stdout,
        exit_code,
        cells,
    })
}

fn required_str<'a>(value: &'a Value, key: &str) -> Result<&'a str, String> {
    value
        .get(key)
        .and_then(Value::as_str)
        .ok_or_else(|| format!("{key} is missing"))
}

pub fn encode(data: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::new();
    let mut index = 0;
    while index + 3 <= data.len() {
        let packed = (u32::from(data[index]) << 16)
            | (u32::from(data[index + 1]) << 8)
            | u32::from(data[index + 2]);
        push4(&mut out, TABLE, packed);
        index += 3;
    }
    let rest = &data[index..];
    if rest.len() == 1 {
        let packed = u32::from(rest[0]) << 16;
        out.push(TABLE[((packed >> 18) & 63) as usize] as char);
        out.push(TABLE[((packed >> 12) & 63) as usize] as char);
        out.push('=');
        out.push('=');
    } else if rest.len() == 2 {
        let packed = (u32::from(rest[0]) << 16) | (u32::from(rest[1]) << 8);
        out.push(TABLE[((packed >> 18) & 63) as usize] as char);
        out.push(TABLE[((packed >> 12) & 63) as usize] as char);
        out.push(TABLE[((packed >> 6) & 63) as usize] as char);
        out.push('=');
    }
    out
}

fn push4(out: &mut String, table: &[u8; 64], packed: u32) {
    for shift in [18, 12, 6, 0] {
        out.push(table[((packed >> shift) & 63) as usize] as char);
    }
}

pub fn decode(text: &str) -> Result<Vec<u8>, String> {
    fn value(byte: u8) -> Result<u8, String> {
        match byte {
            b'A'..=b'Z' => Ok(byte - b'A'),
            b'a'..=b'z' => Ok(byte - b'a' + 26),
            b'0'..=b'9' => Ok(byte - b'0' + 52),
            b'+' => Ok(62),
            b'/' => Ok(63),
            _ => Err("a base64 field is not base64".to_string()),
        }
    }
    if !text.len().is_multiple_of(4) {
        return Err("a base64 field is not base64".to_string());
    }
    let bytes = text.as_bytes();
    let mut out = Vec::new();
    let mut index = 0;
    while index < bytes.len() {
        let pad = [bytes[index + 2], bytes[index + 3]]
            .iter()
            .filter(|byte| **byte == b'=')
            .count();
        if pad > 2 || (pad > 0 && index + 4 != bytes.len()) {
            return Err("a base64 field is not base64".to_string());
        }
        let third = if pad == 2 {
            0
        } else {
            value(bytes[index + 2])?
        };
        let fourth = if pad >= 1 {
            0
        } else {
            value(bytes[index + 3])?
        };
        let packed = (u32::from(value(bytes[index])?) << 18)
            | (u32::from(value(bytes[index + 1])?) << 12)
            | (u32::from(third) << 6)
            | u32::from(fourth);
        out.push((packed >> 16) as u8);
        if pad < 2 {
            out.push((packed >> 8) as u8);
        }
        if pad < 1 {
            out.push(packed as u8);
        }
        index += 4;
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use xnr_kernel::compare;

    #[test]
    fn hello_bytes_round_trip() {
        let doc = document(
            "hello",
            "exited",
            Some(0),
            b"hello\r\n",
            Some(&[9, 8]),
            12,
            &[],
        );
        let back = observation(&doc).expect("observation");
        assert_eq!(back.stdout, b"hello\r\n");
        assert_eq!(back.exit_code, 0);
        assert_eq!(back.cells.as_deref(), Some(&[9, 8][..]));
        assert!(compare(&back, &back).same());
    }

    #[test]
    fn pixels_are_not_stored_as_stdout() {
        let doc = document(
            "hello",
            "exited",
            Some(0),
            b"hello\r\n",
            Some(&[1, 2, 3]),
            1,
            &[],
        );
        assert_eq!(doc["stdout_base64"], "aGVsbG8NCg==");
        assert_ne!(doc["stdout_base64"], doc["artifacts"][0]["body_base64"]);
    }

    #[test]
    fn hello_result_fits_the_schema_the_diff_reads() {
        let file = include_bytes!("../../../tests/guest/hello/hello.x");
        let out = xnr_kernel::run_x(file, xnr_iocs::FontSource::Minimal).expect("hello.x");
        let cells = xnr_iocs::cells_from_stdout(&out.tvram, &out.stdout);
        let doc = document(
            "hello",
            "exited",
            Some(out.exit_code),
            &out.stdout,
            Some(&cells),
            out.steps,
            &[],
        );
        assert!(fits_schema(&doc), "{doc}");
        assert_eq!(doc["stdout_base64"], "aGVsbG8NCg==");
        let back = observation(&doc).expect("observation");
        assert!(compare(&back, &back).same());
    }

    #[test]
    fn an_extra_field_does_not_fit() {
        let mut doc = document("hello", "exited", Some(0), b"", None, 0, &[]);
        doc.as_object_mut()
            .unwrap()
            .insert("host_path".into(), json!("E:/secret"));
        assert!(!fits_schema(&doc));
    }

    #[test]
    fn a_fault_has_no_exit_code() {
        let doc = document(
            "hello",
            "guest_fault",
            None,
            b"",
            None,
            0,
            &[("guest_fault", "pc=00000000 stop")],
        );
        assert!(fits_schema(&doc));
        assert!(doc["guest_exit_code"].is_null());
    }
}
