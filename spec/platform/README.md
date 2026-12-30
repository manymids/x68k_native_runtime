# XNR HLE Service Platform Schemas (`spec/platform`)

This directory contains the canonical JSON Schemas (Draft 2020-12) for the XNR HLE Service Platform defined in [docs/hle-service-platform-design.md](../../docs/hle-service-platform-design.md).

## Files

- `contract.schema.json` (`xnr.platform.contract.v1`): Unified `ServiceContract` shared by CLI, GUI, Human68k (`XNRSVC`), MicroPython (`mpy-worker`), and MCP.
  - Every `target: "vm"` service must declare `"vm"` as a required string property in `input_schema`, even in single-VM setups.
  - `xnr-hub` checks the arguments of every call against `input_schema` before it runs. Checked keywords: `type`, `const`, `enum`, `required`, `properties`, `additionalProperties: false`, `items`, `minimum`, `maximum`, `minLength`, `maxLength`; others refuse nothing.
  - Lifecycle states are strictly `draft | testing | trial | published | disabled`.
- `env.schema.json` (`xnr.platform.env.v1`): Read-only environment policy (`env.yaml` / JSON) loaded at `xnr-hub` startup.
  - Shared drive paths are relative to `workspace_root` and cannot be modified from inside the environment.
- `job.schema.json` (`xnr.platform.job.v1`): Asynchronous job descriptor and timeout contract.
  - `timeout.clock` must explicitly specify `"real"` or `"virtual"`. Even when `"virtual"` is requested, the hub enforces `limits.job_timeout_seconds` as a hard real-time ceiling (T-13).
- `audit.schema.json` (`xnr.platform.audit.v1`): Structured JSONL audit log entries carrying `correlation_id`, `parent_call_id`, `actor`, `vm_virtual_cycles`, and `vm_frame`.
