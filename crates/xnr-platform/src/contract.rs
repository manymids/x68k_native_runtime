//! Unified `ServiceContract` shared by CLI, GUI, Human68k (`XNRSVC`),
//! MicroPython (`mpy-worker`), and MCP.

use std::fmt;

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::id::{Capability, SemVer, ServiceId};
use crate::lifecycle::LifecycleState;
use crate::SCHEMA_VERSION;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ServiceTarget {
    Env,
    Vm,
    Host,
    Bus,
    Job,
    Macro,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ExecutionMode {
    Sync,
    Job,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Implementation {
    Builtin,
    Macro {
        runtime: MacroRuntime,
        entry: String,
        #[serde(skip_serializing_if = "Option::is_none")]
        source_sha256: Option<String>,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MacroRuntime {
    Micropython,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ServiceContract {
    pub schema_version: u32,
    pub service_id: ServiceId,
    pub version: SemVer,
    pub title: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    pub target: ServiceTarget,
    pub execution: ExecutionMode,
    pub mutates_state: bool,
    pub capabilities: Vec<Capability>,
    pub input_schema: Value,
    pub output_schema: Value,
    pub lifecycle: LifecycleState,
    pub implementation: Implementation,
}

/// Wrapper marking data originating from a guest VM or external artifact as
/// untrusted so LLM callers do not mistake it for control instructions.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct UntrustedData {
    pub untrusted_data: bool,
    pub source: String,
    pub payload: Value,
}

impl UntrustedData {
    pub fn from_vm(vm_id: &str, payload: Value) -> Self {
        Self {
            untrusted_data: true,
            source: format!("vm:{vm_id}"),
            payload,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ContractError {
    UnsupportedSchemaVersion(u32),
    EmptyTitle,
    InputSchemaNotObject,
    OutputSchemaNotObject,
    MissingRequiredVmField,
    InvalidMacroEntry,
    InvalidSha256,
}

impl fmt::Display for ContractError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::UnsupportedSchemaVersion(v) => write!(f, "unsupported schema_version {v}"),
            Self::EmptyTitle => write!(f, "contract title must not be empty"),
            Self::InputSchemaNotObject => write!(f, "input_schema must be a JSON object"),
            Self::OutputSchemaNotObject => write!(f, "output_schema must be a JSON object"),
            Self::MissingRequiredVmField => write!(
                f,
                "vm-targeted service must require string property `vm` in input_schema"
            ),
            Self::InvalidMacroEntry => write!(f, "macro entry must be non-empty"),
            Self::InvalidSha256 => write!(f, "source_sha256 must be 64 lowercase hex characters"),
        }
    }
}

impl std::error::Error for ContractError {}

impl ServiceContract {
    /// Validates structural invariants beyond serde deserialization, notably
    /// that every `target == ServiceTarget::Vm` contract requires `vm` even in
    /// single-VM configurations.
    pub fn validate(&self) -> Result<(), ContractError> {
        if self.schema_version != SCHEMA_VERSION {
            return Err(ContractError::UnsupportedSchemaVersion(self.schema_version));
        }
        if self.title.trim().is_empty() {
            return Err(ContractError::EmptyTitle);
        }
        let Some(input) = self.input_schema.as_object() else {
            return Err(ContractError::InputSchemaNotObject);
        };
        if !self.output_schema.is_object() {
            return Err(ContractError::OutputSchemaNotObject);
        }
        if self.target == ServiceTarget::Vm {
            let required_has_vm = input
                .get("required")
                .and_then(Value::as_array)
                .is_some_and(|arr| arr.iter().any(|v| v.as_str() == Some("vm")));
            let vm_is_string = input
                .get("properties")
                .and_then(Value::as_object)
                .and_then(|p| p.get("vm"))
                .and_then(Value::as_object)
                .and_then(|vm| vm.get("type"))
                .and_then(Value::as_str)
                == Some("string");
            if !(required_has_vm && vm_is_string) {
                return Err(ContractError::MissingRequiredVmField);
            }
        }
        if let Implementation::Macro {
            entry,
            source_sha256,
            ..
        } = &self.implementation
        {
            if entry.trim().is_empty() || entry.len() > 128 {
                return Err(ContractError::InvalidMacroEntry);
            }
            if let Some(hash) = source_sha256 {
                let valid = hash.len() == 64
                    && hash
                        .bytes()
                        .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b));
                if !valid {
                    return Err(ContractError::InvalidSha256);
                }
            }
        }
        Ok(())
    }
}

/// Helper to construct the canonical built-in `ServiceContract` catalog for
/// Phase 1 (Section 4.2 of `docs/hle-service-platform-design.md`).
pub fn builtin_contracts() -> Vec<ServiceContract> {
    let v1 = SemVer::new(1, 0, 0);
    let vm_input = |mut props: serde_json::Map<String, Value>, extra_req: &[&str]| {
        props.insert(
            "vm".into(),
            json!({"type": "string", "description": "Target VM ID (required even for single-VM setups)"}),
        );
        let mut req: Vec<Value> = vec![json!("vm")];
        req.extend(extra_req.iter().map(|r| json!(r)));
        json!({
            "type": "object",
            "required": req,
            "properties": Value::Object(props),
            "additionalProperties": false
        })
    };
    let obj_input = |props: Value, req: &[&str]| {
        json!({
            "type": "object",
            "required": req,
            "properties": props,
            "additionalProperties": false
        })
    };
    let vm_output = json!({
        "type": "object",
        "required": ["vm_virtual_cycles", "vm_frame"],
        "properties": {
            "vm_virtual_cycles": {"type": "integer", "minimum": 0},
            "vm_frame": {"type": "integer", "minimum": 0}
        }
    });
    let timeout_prop = json!({
        "type": "object",
        "required": ["clock", "seconds"],
        "properties": {
            "clock": {"enum": ["real", "virtual"]},
            "seconds": {"type": "number", "minimum": 0.1}
        },
        "additionalProperties": false
    });

    let make = |id: &str,
                title: &str,
                target: ServiceTarget,
                execution: ExecutionMode,
                mutates_state: bool,
                caps: &[&str],
                input_schema: Value,
                output_schema: Value| ServiceContract {
        schema_version: SCHEMA_VERSION,
        service_id: ServiceId::new(id).expect("valid builtin service_id"),
        version: v1,
        title: title.to_string(),
        description: None,
        target,
        execution,
        mutates_state,
        capabilities: caps
            .iter()
            .map(|c| Capability::new(*c).expect("valid builtin capability"))
            .collect(),
        input_schema,
        output_schema,
        lifecycle: LifecycleState::Published,
        implementation: Implementation::Builtin,
    };

    let mut run_props = serde_json::Map::new();
    run_props.insert("path".into(), json!({"type": "string"}));
    run_props.insert(
        "args".into(),
        json!({"type": "array", "items": {"type": "string"}}),
    );
    run_props.insert(
        "max_frames".into(),
        json!({
            "type": "integer", "minimum": 0, "maximum": 36000,
            "description": "Frames to run before the call returns with state `paused` (default 600); go on with vm.run_frames, vm.wait_until or vm.input.*"
        }),
    );
    run_props.insert("timeout".into(), timeout_prop.clone());

    let mut frames_props = serde_json::Map::new();
    frames_props.insert(
        "frames".into(),
        json!({"type": "integer", "minimum": 1, "maximum": 36000}),
    );
    frames_props.insert("timeout".into(), timeout_prop.clone());

    let mut wait_props = serde_json::Map::new();
    wait_props.insert(
        "condition".into(),
        json!({
            "enum": ["ready", "text", "still", "changed", "screen_stable", "console_match", "job_exit", "virtual_cycles"],
            "description": "`ready`: the program waits for a key; games look for keys and do not wait. `text`: `value` is in a line that was not there when the wait began. `still`: the picture without the text cursor is the same for `stable_frames`. `changed`: it is another than when the wait began. `screen_stable` is not `still`, as a cursor that blinks counts, and `console_match` also finds old lines"
        }),
    );
    wait_props.insert(
        "value".into(),
        json!({"type": "string", "description": "Text to find; required for `text` and `console_match`"}),
    );
    wait_props.insert(
        "target_cycles".into(),
        json!({"type": "integer", "minimum": 0, "description": "Required for `virtual_cycles`"}),
    );
    wait_props.insert(
        "stable_frames".into(),
        json!({"type": "integer", "minimum": 1, "description": "For `still` (default 30) and `screen_stable` (default 5)"}),
    );
    wait_props.insert("timeout".into(), timeout_prop);

    let until = "When to go on: \"ready\" (the program waits for a key; not for games), {\"text\": \"...\"} (in a line that came after the last key), {\"still\": FRAMES} (the picture is the same, but for the text cursor) or \"changed\" (another picture than before the last key). With a list the first that is so ends it, and so does the end of the program";
    let act_props = json!({
        "start": {
            "type": "object",
            "required": ["path"],
            "properties": {
                "path": {"type": "string"},
                "args": {"type": "array", "items": {"type": "string"}}
            },
            "additionalProperties": false,
            "description": "Start this program first, in place of the one that runs. Keys that come next wait until it is ready for them"
        },
        "steps": {
            "type": "array",
            "description": "Up to 64, one after the other. Each has one of `type`, `key`, `pad` and `until`, or only `frames` to let time go by. When an `until` is not met, the steps after it are not done",
            "items": {
                "type": "object",
                "properties": {
                    "type": {"type": "string", "minLength": 1, "description": "ASCII characters; \n is RETURN and \t is TAB"},
                    "key": {"type": "string", "minLength": 1, "description": "A key of vm.input.key, such as return, escape, up, f1"},
                    "pad": {"type": "array", "items": {"enum": ["up", "down", "left", "right", "a", "b"]}, "description": "Held together"},
                    "port": {"type": "integer", "minimum": 0, "maximum": 1, "description": "For `pad` (default 0)"},
                    "frames": {"type": "integer", "minimum": 1, "maximum": 36000, "description": "Alone: frames to go on. With `type`, `key` and `pad`: how long to hold it (default 2). A second has about 55"},
                    "until": {"type": ["string", "object", "array"], "description": until}
                },
                "additionalProperties": false
            }
        },
        "until": {
            "type": ["string", "object", "array"],
            "description": format!("{until}. Default after `start`, `type` and `key`: [\"ready\", {{\"still\": 30}}]; after others there is no wait")
        },
        "limit_frames": {"type": "integer", "minimum": 1, "maximum": 36000, "description": "For all of it (default: what the steps take and 600 for waits)"},
        "look": {
            "type": "object",
            "properties": {
                "picture": {"type": "boolean", "description": "Default true"},
                "scale": {"type": "integer", "minimum": 1, "maximum": 16},
                "text": {"enum": ["new", "all", "none"], "description": "Lines that came since the call began (default), or all lines"}
            },
            "additionalProperties": false
        },
        "timeout": {
            "type": "object",
            "required": ["clock", "seconds"],
            "properties": {
                "clock": {"enum": ["real"]},
                "seconds": {"type": "number", "minimum": 0.1}
            },
            "additionalProperties": false
        }
    });

    let capture_props = json!({
        "x": {"type": "integer", "minimum": 0},
        "y": {"type": "integer", "minimum": 0},
        "w": {"type": "integer", "minimum": 1},
        "h": {"type": "integer", "minimum": 1},
        "scale": {"type": "integer", "minimum": 1, "maximum": 16},
        "path": {"type": "string", "minLength": 1, "description": "Also save the PNG under this name in the VM's snapshots folder"},
        "inline": {"type": "boolean", "description": "Return the picture itself (default true)"}
    });
    let trace_props = json!({
        "count": {"type": "integer", "minimum": 1, "maximum": 500},
        "from": {"type": "integer", "minimum": 0},
        "unanswered": {"type": "boolean"}
    });
    let hold_frames = |most: u64, what: &str| json!({"type": "integer", "minimum": 1, "maximum": most, "description": what});
    let tap = "Frames to hold it for a `tap` (default 2)";
    let key_props = json!({
        "key": {
            "type": "string", "minLength": 1,
            "description": "a-z, 0-9, f1-f10, return, space, escape, tab, backspace, delete, insert, home, up, down, left, right, rollup, rolldown, undo, clr, help, break, copy, shift, ctrl, opt1, opt2, xf1-xf5, kana, romaji, code, capslock, hiragana, zenkaku, kp0-kp9, kp_enter, kp_plus, kp_minus, kp_multiply, kp_divide and others"
        },
        "action": {"enum": ["tap", "press", "release"]},
        "frames": hold_frames(3600, tap)
    });
    let type_props = json!({
        "text": {"type": "string", "minLength": 1, "description": "ASCII characters; \n is RETURN and \t is TAB"},
        "frames": hold_frames(60, "Frames to hold each key (default 2)")
    });
    let joystick_props = json!({
        "port": {"type": "integer", "minimum": 0, "maximum": 1, "description": "Default 0"},
        "button": {"enum": ["up", "down", "left", "right", "a", "b"]},
        "action": {"enum": ["tap", "press", "release"]},
        "frames": hold_frames(3600, tap)
    });
    let mouse_props = json!({
        "action": {"enum": ["move", "press", "release"]},
        "dx": {"type": "integer", "minimum": -32768, "maximum": 32767, "description": "For `move`"},
        "dy": {"type": "integer", "minimum": -32768, "maximum": 32767, "description": "For `move`"},
        "button": {"enum": ["left", "right"], "description": "Required for `press` and `release`"}
    });
    let props = |value: Value| value.as_object().cloned().unwrap_or_default();

    let mut state_props = serde_json::Map::new();
    state_props.insert("name".into(), json!({"type": "string", "minLength": 1}));

    vec![
        make(
            "env.vm.list",
            "List virtual X68000 instances",
            ServiceTarget::Env,
            ExecutionMode::Sync,
            false,
            &["env.read"],
            obj_input(json!({}), &[]),
            json!({"type": "object", "properties": {"vms": {"type": "array"}}}),
        ),
        make(
            "env.vm.create",
            "Create a new virtual X68000 instance definition with an isolated workspace folder",
            ServiceTarget::Env,
            ExecutionMode::Sync,
            true,
            &["env.vm.manage"],
            obj_input(
                json!({
                    "vm_id": {"type": "string"},
                    "profile": {"enum": ["x68k-10mhz-base", "x68k-play-12mb", "x68k-ext-lab"]},
                    "memory_mb": {"type": "integer", "minimum": 1, "maximum": 12},
                    "clock_mhz": {"type": "integer", "minimum": 10, "maximum": 100},
                    "writable": {"type": "boolean", "description": "Whether programs may write on its drives (default false, with `software` true)"},
                    "software": {"type": "string", "minLength": 1, "description": "The `id` of `software.list`. The machine gets a copy of its disks; start it with vm.app.run and the `program` of the answer"},
                    "shared_mounts": {"type": "array", "items": {"type": "string"}, "description": "Ids of `shared_drives` of env.yaml. They become D:, C: and B:, in this order"}
                }),
                &["vm_id"],
            ),
            json!({"type": "object"}),
        ),
        make(
            "env.vm.start",
            "Start a virtual X68000 worker process",
            ServiceTarget::Env,
            ExecutionMode::Sync,
            true,
            &["env.vm.manage"],
            obj_input(json!({"vm_id": {"type": "string"}}), &["vm_id"]),
            json!({"type": "object"}),
        ),
        make(
            "env.vm.stop",
            "Stop a running VM. Where it is is saved first (`saved`), and env.vm.resume goes on from there",
            ServiceTarget::Env,
            ExecutionMode::Sync,
            true,
            &["env.vm.manage"],
            obj_input(
                json!({
                    "vm_id": {"type": "string"},
                    "force": {"type": "boolean", "description": "Stop it without saving it, also when it can not be saved now (default false)"}
                }),
                &["vm_id"],
            ),
            json!({"type": "object"}),
        ),
        make(
            "env.vm.resume",
            "Go on from where a VM was saved last (`saved` of env.vm.list): at env.vm.stop, when a person paused, or after it stood still for 30 seconds. It stands still then; go on with vm.run_frames. What programs have written on the disks since then stays written",
            ServiceTarget::Env,
            ExecutionMode::Sync,
            true,
            &["env.vm.manage", "vm.exec"],
            obj_input(json!({"vm_id": {"type": "string"}}), &["vm_id"]),
            json!({"type": "object"}),
        ),
        make(
            "env.vm.destroy",
            "Destroy a stopped virtual X68000 instance and remove its workspace folder",
            ServiceTarget::Env,
            ExecutionMode::Sync,
            true,
            &["env.vm.manage"],
            obj_input(json!({"vm_id": {"type": "string"}}), &["vm_id"]),
            json!({"type": "object"}),
        ),
        make(
            "env.vm.clone",
            "Clone a VM either from stopped disk state or by keep! snapshot branching",
            ServiceTarget::Env,
            ExecutionMode::Sync,
            true,
            &["env.vm.manage"],
            obj_input(
                json!({
                    "source_vm": {"type": "string"},
                    "target_vm": {"type": "string"},
                    "mode": {"enum": ["stopped", "snapshot"]},
                    "program": {"type": "string"}
                }),
                &["source_vm", "target_vm"],
            ),
            json!({"type": "object"}),
        ),
        make(
            "software.list",
            "List the software that a person has put here, to make a VM for with env.vm.create",
            ServiceTarget::Env,
            ExecutionMode::Sync,
            false,
            &["software.use"],
            obj_input(json!({}), &[]),
            json!({"type": "object", "properties": {"software": {"type": "array"}}}),
        ),
        make(
            "recording.list",
            "List what persons did on a VM and kept. vm.replay does it again, on one of its `vms`",
            ServiceTarget::Env,
            ExecutionMode::Sync,
            false,
            &["recording.use"],
            obj_input(json!({}), &[]),
            json!({"type": "object", "properties": {"recordings": {"type": "array"}}}),
        ),
        make(
            "env.policy.describe",
            "Describe read-only environment policy",
            ServiceTarget::Env,
            ExecutionMode::Sync,
            false,
            &["env.read"],
            obj_input(json!({}), &[]),
            json!({"type": "object"}),
        ),
        make(
            "vm.app.run",
            "Run guest program on a virtual X68000",
            ServiceTarget::Vm,
            ExecutionMode::Job,
            true,
            &["vm.exec"],
            vm_input(run_props, &["path"]),
            json!({
                "type": "object",
                "required": ["job_id", "vm_virtual_cycles", "vm_frame"],
                "properties": {
                    "job_id": {"type": "string"},
                    "vm_virtual_cycles": {"type": "integer", "minimum": 0},
                    "vm_frame": {"type": "integer", "minimum": 0}
                }
            }),
        ),
        make(
            "vm.run_frames",
            "Advance a virtual X68000 by N frames",
            ServiceTarget::Vm,
            ExecutionMode::Job,
            true,
            &["vm.exec"],
            vm_input(frames_props, &["frames"]),
            vm_output.clone(),
        ),
        make(
            "vm.act",
            "Do some input on a VM, wait until the program has dealt with it, and look: the picture, the new text, and `stopped_by`, which says what ended the wait. With `vm` alone it only looks",
            ServiceTarget::Vm,
            ExecutionMode::Job,
            true,
            &["vm.exec", "vm.input", "vm.observe"],
            vm_input(props(act_props), &[]),
            vm_output.clone(),
        ),
        make(
            "vm.replay",
            "Do again what a person did, frame by frame, on a VM like theirs. What runs there now ends. It is the same up to `same_until_frame`; when it does not stay the same, it stops (`stop_reason` is `differs`), for example as the disks have something else on them now. The VM stands still then, and you can go on from there",
            ServiceTarget::Vm,
            ExecutionMode::Job,
            true,
            &["vm.exec", "recording.use"],
            vm_input(
                props(json!({
                    "recording": {"type": "string", "minLength": 1, "description": "The `name` of recording.list"},
                    "until_frame": {"type": "integer", "minimum": 1, "description": "Stop after this many frames of it (default: its end)"}
                })),
                &["recording"],
            ),
            vm_output.clone(),
        ),
        make(
            "vm.wait_until",
            "Let a VM go on until a condition holds, with explicit real/virtual timeout",
            ServiceTarget::Vm,
            ExecutionMode::Job,
            true,
            &["vm.observe"],
            vm_input(wait_props, &["condition", "timeout"]),
            vm_output.clone(),
        ),
        make(
            "vm.screen.capture",
            "Capture VM screen as PNG with virtual timestamp",
            ServiceTarget::Vm,
            ExecutionMode::Sync,
            false,
            &["vm.observe"],
            vm_input(props(capture_props), &[]),
            vm_output.clone(),
        ),
        make(
            "vm.console.read",
            "Read VM text console lines with virtual timestamp",
            ServiceTarget::Vm,
            ExecutionMode::Sync,
            false,
            &["vm.observe"],
            vm_input(serde_json::Map::new(), &[]),
            vm_output.clone(),
        ),
        make(
            "vm.input.key",
            "Tap, press or release a key of the running program (tap also advances the VM)",
            ServiceTarget::Vm,
            ExecutionMode::Sync,
            true,
            &["vm.input"],
            vm_input(props(key_props), &["key", "action"]),
            vm_output.clone(),
        ),
        make(
            "vm.input.type",
            "Type text into the running program key by key (advances the VM)",
            ServiceTarget::Vm,
            ExecutionMode::Sync,
            true,
            &["vm.input"],
            vm_input(props(type_props), &["text"]),
            vm_output.clone(),
        ),
        make(
            "vm.input.joystick",
            "Tap, press or release a joystick direction or button (tap also advances the VM)",
            ServiceTarget::Vm,
            ExecutionMode::Sync,
            true,
            &["vm.input"],
            vm_input(props(joystick_props), &["button", "action"]),
            vm_output.clone(),
        ),
        make(
            "vm.input.mouse",
            "Move the mouse or press or release its buttons",
            ServiceTarget::Vm,
            ExecutionMode::Sync,
            true,
            &["vm.input"],
            vm_input(props(mouse_props), &["action"]),
            vm_output.clone(),
        ),
        make(
            "vm.input.clear",
            "Let go of every held key, joystick direction and mouse button",
            ServiceTarget::Vm,
            ExecutionMode::Sync,
            true,
            &["vm.input"],
            vm_input(serde_json::Map::new(), &[]),
            vm_output.clone(),
        ),
        make(
            "vm.state.save",
            "Save keep! snapshot of a VM",
            ServiceTarget::Vm,
            ExecutionMode::Sync,
            true,
            &["vm.state"],
            vm_input(state_props.clone(), &["name"]),
            vm_output.clone(),
        ),
        make(
            "vm.state.load",
            "Load keep! snapshot into a VM",
            ServiceTarget::Vm,
            ExecutionMode::Sync,
            true,
            &["vm.state"],
            vm_input(state_props, &["name"]),
            vm_output.clone(),
        ),
        make(
            "vm.arcl.call",
            "Call a tool of the ARCL v0.6 server behind a VM whose backend is arcl, as that server has it (also the machine-specific ones, such as towns_ym2612 or pc98_gdc). What the tool does to the machine is not seen by the hub's other services until their next call",
            ServiceTarget::Vm,
            ExecutionMode::Sync,
            true,
            &["vm.arcl"],
            vm_input(
                props(json!({
                    "tool": {"type": "string", "minLength": 1, "description": "A name from the server's tools/list, e.g. arcl_status or msx_vdp"},
                    "args": {"type": "object", "description": "The arguments of the tool (default {})"}
                })),
                &["tool"],
            ),
            vm_output.clone(),
        ),
        make(
            "vm.abi.trace",
            "Read HLE DOS/IOCS/FE call trace from xnr-observe",
            ServiceTarget::Vm,
            ExecutionMode::Sync,
            false,
            &["vm.observe"],
            vm_input(props(trace_props), &[]),
            vm_output.clone(),
        ),
        make(
            "vm.file.list",
            "List files inside a VM's isolated drive folder (not when A: is a disk image)",
            ServiceTarget::Vm,
            ExecutionMode::Sync,
            false,
            &["vm.file.read"],
            vm_input(
                serde_json::Map::from_iter([("path".into(), json!({"type": "string"}))]),
                &[],
            ),
            vm_output.clone(),
        ),
        make(
            "vm.file.read",
            "Read a file inside a VM's isolated drive folder as base64 (not when A: is a disk image)",
            ServiceTarget::Vm,
            ExecutionMode::Sync,
            false,
            &["vm.file.read"],
            vm_input(
                serde_json::Map::from_iter([("path".into(), json!({"type": "string"}))]),
                &["path"],
            ),
            vm_output.clone(),
        ),
        make(
            "vm.file.write",
            "Write a base64 file into a writable VM's isolated drive folder (not when A: is a disk image)",
            ServiceTarget::Vm,
            ExecutionMode::Sync,
            true,
            &["vm.file.write"],
            vm_input(
                serde_json::Map::from_iter([
                    ("path".into(), json!({"type": "string"})),
                    ("data_base64".into(), json!({"type": "string"})),
                ]),
                &["path", "data_base64"],
            ),
            vm_output,
        ),
        make(
            "bus.publish",
            "Publish a message to the bounded in-host VM message bus",
            ServiceTarget::Bus,
            ExecutionMode::Sync,
            true,
            &["bus.publish"],
            obj_input(
                json!({
                    "topic": {"type": "string"},
                    "payload": {},
                    "from_vm": {"type": "string"},
                    "vm_virtual_cycles": {"type": "integer", "minimum": 0}
                }),
                &["topic", "payload"],
            ),
            json!({"type": "object"}),
        ),
        make(
            "bus.receive",
            "Receive queued messages from a topic on the in-host VM message bus",
            ServiceTarget::Bus,
            ExecutionMode::Sync,
            true,
            &["bus.receive"],
            obj_input(
                json!({
                    "topic": {"type": "string"},
                    "max_messages": {"type": "integer", "minimum": 1, "maximum": 256}
                }),
                &["topic"],
            ),
            json!({"type": "object"}),
        ),
        make(
            "host.build",
            "Execute a build command inside OS-level sandbox (Job Object + Low Integrity Restricted Token)",
            ServiceTarget::Host,
            ExecutionMode::Job,
            true,
            &["host.build"],
            obj_input(
                json!({
                    "workdir": {"type": "string"},
                    "command": {"type": "string"},
                    "args": {"type": "array", "items": {"type": "string"}},
                    "timeout_seconds": {"type": "integer", "minimum": 1, "maximum": 600}
                }),
                &["workdir", "command"],
            ),
            json!({
                "type": "object",
                "required": ["exit_code", "stdout", "stderr", "untrusted_data", "source"],
                "properties": {
                    "exit_code": {"type": "integer"},
                    "stdout": {"type": "string"},
                    "stderr": {"type": "string"},
                    "untrusted_data": {"const": true},
                    "source": {"type": "string"}
                }
            }),
        ),
        make(
            "job.status",
            "Query status of an asynchronous job",
            ServiceTarget::Job,
            ExecutionMode::Sync,
            false,
            &["job.read"],
            obj_input(json!({"job_id": {"type": "string"}}), &["job_id"]),
            json!({"type": "object"}),
        ),
        make(
            "job.wait",
            "Wait until a job is over, or until the timeout, and return its record as it is then",
            ServiceTarget::Job,
            ExecutionMode::Sync,
            false,
            &["job.read"],
            obj_input(
                json!({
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
                }),
                &["job_id"],
            ),
            json!({"type": "object"}),
        ),
        make(
            "job.cancel",
            "Cancel a job; a program on a VM stays where it is, paused",
            ServiceTarget::Job,
            ExecutionMode::Sync,
            true,
            &["job.cancel"],
            obj_input(json!({"job_id": {"type": "string"}}), &["job_id"]),
            json!({"type": "object"}),
        ),
        make(
            "macro.register",
            "Register a Draft MicroPython composite service",
            ServiceTarget::Macro,
            ExecutionMode::Sync,
            true,
            &["macro.register"],
            obj_input(
                json!({
                    "service_id": {"type": "string"},
                    "version": {"type": "string"},
                    "title": {"type": "string"},
                    "description": {"type": "string"},
                    "entry": {"type": "string"},
                    "source": {"type": "string"},
                    "capabilities": {"type": "array", "items": {"type": "string"}},
                    "input_schema": {"type": "object"},
                    "output_schema": {"type": "object"}
                }),
                &["service_id", "version", "title", "source"],
            ),
            json!({"type": "object"}),
        ),
        make(
            "macro.promote_trial",
            "Promote a tested MicroPython macro from Testing to Trial (Published is CLI/GUI only)",
            ServiceTarget::Macro,
            ExecutionMode::Sync,
            true,
            &["macro.promote_trial"],
            obj_input(
                json!({
                    "service_id": {"type": "string"},
                    "version": {"type": "string"}
                }),
                &["service_id", "version"],
            ),
            json!({"type": "object"}),
        ),
        make(
            "macro.disable",
            "Disable a registered macro version (enables instant rollback to previous Published version)",
            ServiceTarget::Macro,
            ExecutionMode::Sync,
            true,
            &["macro.disable"],
            obj_input(
                json!({
                    "service_id": {"type": "string"},
                    "version": {"type": "string"}
                }),
                &["service_id", "version"],
            ),
            json!({"type": "object"}),
        ),
    ]
}
