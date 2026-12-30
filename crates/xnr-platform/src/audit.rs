//! Structured JSONL audit logger with `correlation_id` and `parent_call_id`
//! propagation (`logs/audit.jsonl`).

use std::io::{self, Write};

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::clock::VmTimestamp;
use crate::id::{CallId, CorrelationId, JobId, SemVer, ServiceId, VmId};
use crate::SCHEMA_VERSION;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AuditActorKind {
    HumanCli,
    HumanGui,
    Mcp,
    /// A local command that has not shown that a person is behind it.
    Client,
    Macro,
    GuestXnrsvc,
    System,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AuditActor {
    pub kind: AuditActorKind,
    pub id: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AuditEventKind {
    ServiceCall,
    ServiceResult,
    LifecycleTransition,
    PolicyDenied,
    JobState,
    WorkerFault,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AuditOutcome {
    Ok,
    Denied,
    Error,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AuditRecord {
    pub schema_version: u32,
    pub seq: u64,
    pub timestamp_ms: u64,
    pub correlation_id: CorrelationId,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub parent_call_id: Option<CallId>,
    pub call_id: CallId,
    pub actor: AuditActor,
    pub event: AuditEventKind,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub service_id: Option<ServiceId>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub version: Option<SemVer>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub vm_id: Option<VmId>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub job_id: Option<JobId>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub vm_virtual_cycles: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub vm_frame: Option<u64>,
    pub outcome: AuditOutcome,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub detail: Option<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub untrusted_data: Option<bool>,
}

/// Input parameters for appending one entry to [`AuditLog`].
#[derive(Debug, Clone)]
pub struct AuditEntry {
    pub timestamp_ms: u64,
    pub correlation_id: CorrelationId,
    pub parent_call_id: Option<CallId>,
    pub call_id: CallId,
    pub actor: AuditActor,
    pub event: AuditEventKind,
    pub service_id: Option<ServiceId>,
    pub version: Option<SemVer>,
    pub vm_id: Option<VmId>,
    pub job_id: Option<JobId>,
    pub vm_time: Option<VmTimestamp>,
    pub outcome: AuditOutcome,
    pub detail: Option<Value>,
    pub untrusted_data: Option<bool>,
}

/// Append-only JSONL writer for `logs/audit.jsonl`.
pub struct AuditLog<W> {
    seq: u64,
    out: W,
}

impl<W: Write> AuditLog<W> {
    pub fn new(out: W) -> Self {
        Self { seq: 0, out }
    }

    pub fn append(&mut self, entry: AuditEntry) -> io::Result<AuditRecord> {
        self.seq += 1;
        let record = AuditRecord {
            schema_version: SCHEMA_VERSION,
            seq: self.seq,
            timestamp_ms: entry.timestamp_ms,
            correlation_id: entry.correlation_id,
            parent_call_id: entry.parent_call_id,
            call_id: entry.call_id,
            actor: entry.actor,
            event: entry.event,
            service_id: entry.service_id,
            version: entry.version,
            vm_id: entry.vm_id,
            job_id: entry.job_id,
            vm_virtual_cycles: entry.vm_time.map(|t| t.vm_virtual_cycles),
            vm_frame: entry.vm_time.map(|t| t.vm_frame),
            outcome: entry.outcome,
            detail: entry.detail,
            untrusted_data: entry.untrusted_data,
        };
        serde_json::to_writer(&mut self.out, &record)?;
        self.out.write_all(b"\n")?;
        self.out.flush()?;
        Ok(record)
    }

    pub fn into_inner(self) -> W {
        self.out
    }
}
