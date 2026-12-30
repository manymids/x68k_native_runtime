//! Canonical + Dynamic MCP gateway over stdio JSON-RPC 2.0 (`hp1_hub_mcp`, `hp5_dynamic_mcp`).
//!
//! - Always exposes the fixed canonical tools (`vm.act`, `service.search`, `service.describe`,
//!   `service.call`, `job.status`, `job.wait`, `job.cancel`, `macro.register`,
//!   `macro.test`, `macro.promote_trial`, `macro.disable`).
//! - Dynamically projects `Trial` and `Published` MicroPython macros into
//!   `tools/list` and accepts direct `tools/call` invocations by their service ID.
//! - Supports `notifications/tools/list_changed` (when negotiated with MCP
//!   `2026-07-28`) and stateless `subscriptions/listen` cursor queries.
//! - Answers tool calls as they are done, not in the order in which they came, so
//!   that a long one does not hold up the others. `notifications/cancelled` ends one.
//! - By design (T-14), there is NO MCP tool to promote a service to `Published`.

use std::collections::HashMap;
use std::io::{self, BufRead, Write};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;

use serde_json::{json, Value};
use xnr_platform::schema::check_arguments;
use xnr_platform::{
    builtin_contracts, AuditActorKind, CorrelationId, LifecycleState, SemVer, ServiceId,
};

use crate::daemon::Remote;
use crate::events::Topic;
use crate::hub::{Call, Caller, Hub};
use crate::jobs::{lock, Cancel};

const SUPPORTED_VERSIONS: [&str; 2] = ["2026-07-28", "2025-11-25"];
/// Tool calls at one time.
const MAX_CALLS: usize = 32;
const LISTEN: Duration = Duration::from_secs(25);
/// How long to wait before looking for a hub again.
const NO_HUB: Duration = Duration::from_secs(2);

fn write_line(val: &Value) {
    let mut out = io::stdout().lock();
    let _ = writeln!(out, "{val}");
    let _ = out.flush();
}

fn fixed_tools() -> Vec<Value> {
    let act = builtin_contracts()
        .into_iter()
        .find(|contract| contract.service_id.as_str() == "vm.act")
        .expect("a builtin service");
    vec![
        // What is needed at every turn, so that nobody has to look for it.
        json!({
            "name": "vm.act",
            "description": act.title,
            "inputSchema": act.input_schema,
        }),
        json!({
            "name": "service.search",
            "description": "Search registered and built-in platform services.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "query": {"type": "string"},
                    "lifecycle": {"enum": ["draft", "testing", "trial", "published", "disabled"]}
                },
                "additionalProperties": false
            }
        }),
        json!({
            "name": "service.describe",
            "description": "Describe a service contract, schema, test report, and approval record.",
            "inputSchema": {
                "type": "object",
                "required": ["service_id"],
                "properties": {
                    "service_id": {"type": "string"},
                    "version": {"type": "string"}
                },
                "additionalProperties": false
            }
        }),
        json!({
            "name": "service.call",
            "description": "Invoke a Published service (or a Trial version when `version` and `allow_trial: true` are passed). Pictures come back as image content. `service.describe` gives the arguments.",
            "inputSchema": {
                "type": "object",
                "required": ["service_id"],
                "properties": {
                    "service_id": {"type": "string"},
                    "version": {"type": "string"},
                    "allow_trial": {"type": "boolean"},
                    "arguments": {"type": "object"},
                    "detach": {
                        "type": "boolean",
                        "description": "For services with `execution: job` and macros: return a `job_id` at once, for job.wait, job.status and job.cancel."
                    },
                    "correlation_id": {"type": "string"}
                },
                "additionalProperties": false
            }
        }),
        json!({
            "name": "job.status",
            "description": "Inspect a job: its status, how far its VM is, and its result.",
            "inputSchema": {
                "type": "object",
                "required": ["job_id"],
                "properties": {"job_id": {"type": "string"}},
                "additionalProperties": false
            }
        }),
        json!({
            "name": "job.wait",
            "description": "Wait until a job is over, or until the timeout, and return its record as it is then.",
            "inputSchema": {
                "type": "object",
                "required": ["job_id"],
                "properties": {
                    "job_id": {"type": "string"},
                    "timeout": {
                        "type": "object",
                        "required": ["clock", "seconds"],
                        "properties": {
                            "clock": {"enum": ["real"]},
                            "seconds": {"type": "number", "minimum": 0, "maximum": 3600}
                        },
                        "additionalProperties": false
                    }
                },
                "additionalProperties": false
            }
        }),
        json!({
            "name": "job.cancel",
            "description": "Cancel a job. A program on a VM stays where it is, paused, and vm.run_frames goes on with it.",
            "inputSchema": {
                "type": "object",
                "required": ["job_id"],
                "properties": {"job_id": {"type": "string"}},
                "additionalProperties": false
            }
        }),
        json!({
            "name": "macro.register",
            "description": "Register a new Draft MicroPython composite service.",
            "inputSchema": {
                "type": "object",
                "required": ["service_id", "version", "title", "source"],
                "properties": {
                    "service_id": {"type": "string"},
                    "version": {"type": "string"},
                    "title": {"type": "string"},
                    "description": {"type": "string"},
                    "entry": {"type": "string"},
                    "source": {"type": "string"},
                    "capabilities": {"type": "array", "items": {"type": "string"}},
                    "input_schema": {"type": "object"},
                    "output_schema": {"type": "object"}
                },
                "additionalProperties": false
            }
        }),
        json!({
            "name": "macro.test",
            "description": "Run a registered Draft/Testing/Disabled macro against test_args and record test_report.json.",
            "inputSchema": {
                "type": "object",
                "required": ["service_id", "version"],
                "properties": {
                    "service_id": {"type": "string"},
                    "version": {"type": "string"},
                    "test_args": {"type": "object"},
                    "expect_contains": {"type": "string"},
                    "expected_source": {"enum": ["human_baseline", "existing_oracle", "llm_authored"]}
                },
                "additionalProperties": false
            }
        }),
        json!({
            "name": "macro.promote_trial",
            "description": "Promote a tested macro from Testing to Trial (Published requires local human `xnr-hub approve`).",
            "inputSchema": {
                "type": "object",
                "required": ["service_id", "version"],
                "properties": {
                    "service_id": {"type": "string"},
                    "version": {"type": "string"}
                },
                "additionalProperties": false
            }
        }),
        json!({
            "name": "macro.disable",
            "description": "Disable a macro version (rolls back to previous Published version; re-enabling requires macro.test).",
            "inputSchema": {
                "type": "object",
                "required": ["service_id", "version"],
                "properties": {
                    "service_id": {"type": "string"},
                    "version": {"type": "string"}
                },
                "additionalProperties": false
            }
        }),
    ]
}

/// Takes the PNG pictures out of a result, wherever they are in it, for them to
/// go as image content: as text a client can only read their letters. In place of
/// `png_base64` stays `png_content_index`, the place in `content`.
fn take_pictures(value: &mut Value, pictures: &mut Vec<String>) {
    match value {
        Value::Object(map) => {
            // The base64 of the eight bytes that every PNG begins with.
            let is_png = |v: &Value| v.as_str().is_some_and(|s| s.starts_with("iVBORw0KGgo"));
            if map.get("png_base64").is_some_and(is_png) {
                if let Some(Value::String(data)) = map.remove("png_base64") {
                    pictures.push(data);
                    map.insert("png_content_index".into(), pictures.len().into());
                }
            }
            map.values_mut().for_each(|v| take_pictures(v, pictures));
        }
        Value::Array(items) => items.iter_mut().for_each(|v| take_pictures(v, pictures)),
        _ => {}
    }
}

fn tool_result(mut body: Value) -> Value {
    let mut pictures = Vec::new();
    take_pictures(&mut body, &mut pictures);
    let mut content = vec![json!({"type": "text", "text": body.to_string()})];
    content.extend(
        pictures
            .into_iter()
            .map(|data| json!({"type": "image", "data": data, "mimeType": "image/png"})),
    );
    json!({"content": content, "structuredContent": body})
}

pub fn all_tools(hub: &Hub) -> Vec<Value> {
    let mut tools = fixed_tools();
    for (_, _, _, dyn_tool) in hub.dynamic_macro_tools() {
        tools.push(dyn_tool);
    }
    tools
}

/// Tool calls that are under way, by a key of their caller.
#[derive(Default)]
pub struct Calls(Mutex<HashMap<String, Arc<Cancel>>>);

impl Calls {
    pub fn run(
        &self,
        hub: &Hub,
        caller: &Caller,
        key: &str,
        name: &str,
        args: Value,
    ) -> Result<Value, String> {
        lock(&self.0).insert(key.into(), Arc::clone(&caller.cancel));
        let outcome = dispatch_tool(hub, caller, name, args);
        lock(&self.0).remove(key);
        outcome
    }

    /// Whether there is such a call.
    pub fn cancel(&self, key: &str, by: &str) -> bool {
        let call = lock(&self.0).get(key).cloned();
        call.inspect(|call| call.set(by)).is_some()
    }
}

/// Where the tools are.
pub enum Backend {
    /// In this process.
    Here(Arc<Hub>, Calls),
    /// In the hub that stays.
    There(Remote),
}

impl Backend {
    fn tools(&self) -> Result<Vec<Value>, String> {
        match self {
            Self::Here(hub, _) => Ok(all_tools(hub)),
            Self::There(remote) => match remote.request("/api/tools", None)?["tools"].take() {
                Value::Array(tools) => Ok(tools),
                _ => Err("the hub sent no tools".into()),
            },
        }
    }

    fn call(&self, key: &str, corr: CorrelationId, name: &str, args: Value) -> Outcome {
        match self {
            Self::Here(hub, calls) => {
                let caller = Caller::new(AuditActorKind::Mcp, "mcp-stdio", corr);
                calls.run(hub, &caller, key, name, args)
            }
            Self::There(remote) => {
                let body = json!({
                    "as": "mcp", "key": key, "correlation_id": corr,
                    "name": name, "arguments": args
                });
                Ok(remote.request("/api/tool", Some(&body))?["result"].take())
            }
        }
    }

    /// Waits until the tools may have changed after the moment `after`, and says
    /// from when to wait the next time.
    fn wait_for_change(&self, after: u64) -> u64 {
        match self {
            Self::Here(hub, _) => hub.events().wait(after, &[Topic::Services], LISTEN).0,
            Self::There(remote) => {
                let path = format!(
                    "/api/events?after={after}&topics={}",
                    Topic::Services.name()
                );
                match remote.listen(&path) {
                    Some(body) => body["now"].as_u64().unwrap_or(0),
                    None => {
                        // It may be another hub the next time.
                        thread::sleep(NO_HUB);
                        0
                    }
                }
            }
        }
    }

    fn cancel(&self, key: &str) -> bool {
        match self {
            Self::Here(_, calls) => calls.cancel(key, "the MCP client"),
            Self::There(remote) => remote
                .request("/api/tool/cancel", Some(&json!({"key": key})))
                .is_ok_and(|answer| answer["found"] == true),
        }
    }
}

type Outcome = Result<Value, String>;

/// The macros that clients see as tools, and how they changed.
struct Listed {
    tools: Vec<Value>,
    revision: u64,
    notify: bool,
    events: Vec<Value>,
}

impl Listed {
    /// Other clients of the hub can have changed them since the last look.
    fn tools_now(&mut self, backend: &Backend) -> &[Value] {
        self.look(backend);
        &self.tools
    }

    /// Tells the client if the list is another one than before.
    fn look(&mut self, backend: &Backend) {
        let Ok(now) = backend.tools() else { return };
        if now == self.tools {
            return;
        }
        self.tools = now;
        self.revision += 1;
        self.events.push(json!({
            "revision": self.revision,
            "method": "notifications/tools/list_changed"
        }));
        if self.notify {
            write_line(&json!({
                "jsonrpc": "2.0",
                "method": "notifications/tools/list_changed",
                "params": {"revision": self.revision}
            }));
        }
    }
}

/// The ids of requests that are not answered, and whether they were cancelled.
type UnderWay = Mutex<HashMap<String, bool>>;

/// Until the end of the input, and of what was asked before it.
pub fn serve_stdio(backend: Backend) -> Result<(), String> {
    let backend = Arc::new(backend);
    let stdin = io::stdin();
    let mut seq = 0u64;
    // Unique among all of the clients that a hub has.
    let me = format!("{}-{}", std::process::id(), crate::hub::now_ms());
    let listed = Arc::new(Mutex::new(Listed {
        tools: backend.tools()?,
        revision: 1,
        notify: false,
        events: Vec::new(),
    }));
    {
        // Others change the tools too. It ends with the process.
        let (backend, listed) = (Arc::clone(&backend), Arc::clone(&listed));
        thread::spawn(move || {
            let mut after = 0;
            loop {
                after = backend.wait_for_change(after);
                if after != 0 {
                    lock(&listed).look(&backend);
                }
            }
        });
    }
    let under_way = Arc::new(UnderWay::default());
    let mut calls = Vec::new();

    for line in stdin.lock().lines() {
        let Ok(line) = line else { break };
        if line.trim().is_empty() {
            continue;
        }
        let msg: Value = match serde_json::from_str(&line) {
            Ok(v) => v,
            Err(_) => {
                write_line(&json!({
                    "jsonrpc": "2.0",
                    "id": Value::Null,
                    "error": {"code": -32700, "message": "parse error"}
                }));
                continue;
            }
        };
        let id = msg["id"].clone();
        let has_id = id.is_string() || id.is_number();
        let Some(method) = msg["method"].as_str() else {
            continue;
        };
        let params = &msg["params"];
        if !has_id {
            if method == "notifications/cancelled" {
                let id = params["requestId"].to_string();
                if let Some(cancelled) = lock(&under_way).get_mut(&id) {
                    *cancelled = true;
                    let (backend, under_way) = (Arc::clone(&backend), Arc::clone(&under_way));
                    let key = format!("{me}-{id}");
                    // The call may still be on its way to the hub.
                    thread::spawn(move || {
                        while !backend.cancel(&key) && lock(&under_way).contains_key(&id) {
                            thread::sleep(Duration::from_millis(20));
                        }
                    });
                }
            }
            continue;
        }
        match method {
            "initialize" => {
                let wanted = params["protocolVersion"].as_str().unwrap_or("");
                let chosen = SUPPORTED_VERSIONS
                    .iter()
                    .copied()
                    .find(|v| *v == wanted)
                    .unwrap_or(SUPPORTED_VERSIONS[0]);
                write_line(&json!({
                    "jsonrpc": "2.0",
                    "id": id,
                    "result": {
                        "protocolVersion": chosen,
                        "capabilities": {
                            "tools": {"listChanged": true},
                            "subscriptions": {"listen": true}
                        },
                        "serverInfo": {"name": "xnr-hub", "version": env!("CARGO_PKG_VERSION")}
                    }
                }));
                lock(&listed).notify = true;
            }
            "ping" => {
                write_line(&json!({"jsonrpc": "2.0", "id": id, "result": {}}));
            }
            "tools/list" => {
                write_line(&json!({
                    "jsonrpc": "2.0",
                    "id": id,
                    "result": {"tools": lock(&listed).tools_now(&backend)}
                }));
            }
            "subscriptions/listen" => {
                let cursor = params["cursor"].as_u64().unwrap_or(0);
                let mut listed = lock(&listed);
                let count = listed.tools_now(&backend).len();
                let pending: Vec<Value> = listed
                    .events
                    .iter()
                    .filter(|ev| ev["revision"].as_u64().unwrap_or(0) > cursor)
                    .cloned()
                    .collect();
                write_line(&json!({
                    "jsonrpc": "2.0",
                    "id": id,
                    "result": {
                        "cursor": listed.revision,
                        "events": pending,
                        "tools_count": count
                    }
                }));
            }
            "tools/call" => {
                seq += 1;
                let name = params["name"].as_str().unwrap_or_default();
                let args = match &params["arguments"] {
                    Value::Null => json!({}),
                    given => given.clone(),
                };
                let name = name.to_string();
                let corr_str = args
                    .get("correlation_id")
                    .and_then(Value::as_str)
                    .map(str::to_string)
                    .unwrap_or_else(|| format!("mcp-{seq}"));
                let corr = CorrelationId::new(corr_str)
                    .unwrap_or_else(|_| CorrelationId::new(format!("mcp-{seq}")).unwrap());

                calls.retain(|call: &thread::JoinHandle<()>| !call.is_finished());
                if calls.len() >= MAX_CALLS {
                    let why = format!("too many calls at one time (limit: {MAX_CALLS})");
                    write_line(&answer(&id, Err(why)));
                    continue;
                }
                let (at, key) = (id.to_string(), format!("{me}-{id}"));
                lock(&under_way).insert(at.clone(), false);
                let (backend, listed, under_way) = (
                    Arc::clone(&backend),
                    Arc::clone(&listed),
                    Arc::clone(&under_way),
                );
                calls.push(thread::spawn(move || {
                    let outcome = backend.call(&key, corr, &name, args);
                    // Who cancelled a request does not expect an answer to it.
                    if lock(&under_way).remove(&at) != Some(true) {
                        write_line(&answer(&id, outcome));
                    }
                    lock(&listed).look(&backend);
                }));
            }
            _ => {
                write_line(&json!({
                    "jsonrpc": "2.0",
                    "id": id,
                    "error": {"code": -32601, "message": "method not found"}
                }));
            }
        }
    }
    for call in calls {
        let _ = call.join();
    }
    Ok(())
}

fn answer(id: &Value, outcome: Result<Value, String>) -> Value {
    let result = match outcome {
        Ok(body) => tool_result(body),
        Err(why) => json!({"isError": true, "content": [{"type": "text", "text": why}]}),
    };
    json!({"jsonrpc": "2.0", "id": id, "result": result})
}

fn dispatch_tool(hub: &Hub, caller: &Caller, name: &str, args: Value) -> Result<Value, String> {
    if let Some(tool) = fixed_tools().iter().find(|tool| tool["name"] == name) {
        check_arguments(&tool["inputSchema"], &args)?;
    }
    match name {
        "service.search" => {
            let q = args.get("query").and_then(Value::as_str);
            let lc = args
                .get("lifecycle")
                .and_then(|v| serde_json::from_value::<LifecycleState>(v.clone()).ok());
            Ok(hub.search(q, lc))
        }
        "service.describe" => {
            let sid = args
                .get("service_id")
                .and_then(Value::as_str)
                .ok_or("`service_id` is required")?;
            let sid = ServiceId::new(sid).map_err(|e| e.to_string())?;
            let ver = args
                .get("version")
                .and_then(Value::as_str)
                .map(SemVer::parse)
                .transpose()
                .map_err(|e| e.to_string())?;
            hub.describe(&sid, ver)
        }
        "service.call" => {
            let sid = args
                .get("service_id")
                .and_then(Value::as_str)
                .ok_or("`service_id` is required")?;
            let sid = ServiceId::new(sid).map_err(|e| e.to_string())?;
            let ver = args
                .get("version")
                .and_then(Value::as_str)
                .map(SemVer::parse)
                .transpose()
                .map_err(|e| e.to_string())?;
            let allow_trial = args.get("allow_trial") == Some(&Value::Bool(true));
            let call_args = args.get("arguments").cloned().unwrap_or_else(|| json!({}));
            let call = Call {
                service_id: &sid,
                version: ver,
                allow_trial,
                detach: args.get("detach") == Some(&Value::Bool(true)),
                arguments: call_args,
            };
            hub.call_service(caller, call)
        }
        "vm.act"
        | "job.status"
        | "job.wait"
        | "job.cancel"
        | "macro.register"
        | "macro.promote_trial"
        | "macro.disable" => {
            let sid = ServiceId::new(name).map_err(|e| e.to_string())?;
            hub.call_service(caller, Call::new(&sid, args))
        }
        "macro.test" => hub.handle_macro_test(caller, args),
        dynamic_name => {
            // Direct invocation of a dynamically projected Trial/Published macro tool.
            let found = hub
                .dynamic_macro_tools()
                .into_iter()
                .find(|(n, _, _, _)| n == dynamic_name);
            let Some((_, ver, lc, _)) = found else {
                return Err(format!("unknown MCP tool `{dynamic_name}`"));
            };
            let sid = ServiceId::new(dynamic_name).map_err(|e| e.to_string())?;
            let allow_trial = lc == LifecycleState::Trial;
            let call = Call {
                version: Some(ver),
                allow_trial,
                ..Call::new(&sid, args)
            };
            hub.call_service(caller, call)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pictures_leave_the_text_and_become_image_content() {
        let result = tool_result(json!({
            "width": 8,
            "png_base64": "iVBORw0KGgoAAA",
            "nested": [{"png_base64": "iVBORw0KGgoBBB"}, {"png_base64": "not a picture"}]
        }));
        assert_eq!(result["content"].as_array().unwrap().len(), 3);
        for (index, data) in [(1, "iVBORw0KGgoAAA"), (2, "iVBORw0KGgoBBB")] {
            assert_eq!(
                result["content"][index],
                json!({"type": "image", "data": data, "mimeType": "image/png"})
            );
        }
        let body = &result["structuredContent"];
        assert_eq!(body["png_content_index"], 1);
        assert_eq!(body["nested"][0]["png_content_index"], 2);
        assert_eq!(body["nested"][1]["png_base64"], "not a picture");
        assert_eq!(result["content"][0]["text"], body.to_string());
        assert!(!body.to_string().contains("iVBOR"));
    }
}
