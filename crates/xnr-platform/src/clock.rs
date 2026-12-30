//! Time, timeout clock (`real` vs `virtual`), and job descriptor contracts.

use std::fmt;
use std::time::Duration;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::id::{CorrelationId, JobId, SemVer, ServiceId, VmId};
use crate::SCHEMA_VERSION;

/// Explicit clock domain required on every timeout contract.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ClockKind {
    Real,
    Virtual,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TimeoutSpec {
    pub clock: ClockKind,
    pub seconds: f64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TimeoutError {
    NotFinite,
    TooShort,
}

impl fmt::Display for TimeoutError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NotFinite => write!(f, "timeout seconds must be finite"),
            Self::TooShort => write!(f, "timeout seconds must be >= 0.1"),
        }
    }
}

impl std::error::Error for TimeoutError {}

impl TimeoutSpec {
    pub fn new(clock: ClockKind, seconds: f64) -> Result<Self, TimeoutError> {
        if !seconds.is_finite() {
            return Err(TimeoutError::NotFinite);
        }
        if seconds < 0.1 {
            return Err(TimeoutError::TooShort);
        }
        Ok(Self { clock, seconds })
    }

    /// Computes the hard real-time ceiling enforced by `xnr-hub` (T-13).
    ///
    /// Even when `clock == ClockKind::Virtual`, the hub caps wall-clock waiting
    /// by `policy_max_seconds` so a halted VM can never cause an infinite wait.
    pub fn hard_real_ceiling(&self, policy_max_seconds: u64) -> Duration {
        let max_ms = policy_max_seconds.saturating_mul(1_000);
        match self.clock {
            ClockKind::Real => {
                let req_ms = (self.seconds * 1_000.0).ceil() as u64;
                Duration::from_millis(req_ms.min(max_ms))
            }
            ClockKind::Virtual => Duration::from_millis(max_ms),
        }
    }
}

/// Virtual machine timestamp attached to every VM service response.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct VmTimestamp {
    pub vm_virtual_cycles: u64,
    pub vm_frame: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum JobStatus {
    Queued,
    Running,
    Succeeded,
    Failed,
    Cancelled,
    TimedOut,
}

impl JobStatus {
    pub const fn is_terminal(self) -> bool {
        matches!(
            self,
            Self::Succeeded | Self::Failed | Self::Cancelled | Self::TimedOut
        )
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct JobRecord {
    pub schema_version: u32,
    pub job_id: JobId,
    pub service_id: ServiceId,
    pub version: SemVer,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub vm_id: Option<VmId>,
    pub correlation_id: CorrelationId,
    pub status: JobStatus,
    pub timeout: TimeoutSpec,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub vm_virtual_cycles: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub vm_frame: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub result: Option<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub started_at_ms: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub finished_at_ms: Option<u64>,
}

impl JobRecord {
    pub fn new_queued(
        job_id: JobId,
        service_id: ServiceId,
        version: SemVer,
        vm_id: Option<VmId>,
        correlation_id: CorrelationId,
        timeout: TimeoutSpec,
    ) -> Self {
        Self {
            schema_version: SCHEMA_VERSION,
            job_id,
            service_id,
            version,
            vm_id,
            correlation_id,
            status: JobStatus::Queued,
            timeout,
            vm_virtual_cycles: None,
            vm_frame: None,
            result: None,
            error: None,
            started_at_ms: None,
            finished_at_ms: None,
        }
    }
}
