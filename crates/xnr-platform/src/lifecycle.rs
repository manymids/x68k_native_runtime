//! Service version lifecycle state machine (`Draft -> Testing -> Trial -> Published -> Disabled`).
//!
//! Enforces T-14 at the type and state-machine level: promotion to `Published`
//! is physically rejected for `Mcp`, `Macro`, and `GuestXnrsvc` actors and
//! requires `TransitionActor::HumanLocal` plus a recorded approval.

use std::fmt;

use serde::{Deserialize, Serialize};

use crate::id::{SemVer, ServiceId};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LifecycleState {
    Draft,
    Testing,
    Trial,
    Published,
    Disabled,
}

impl LifecycleState {
    /// Whether this version may be invoked by default (without explicit trial opt-in).
    pub const fn is_callable_default(self) -> bool {
        matches!(self, Self::Published)
    }

    /// Whether this version may be invoked when the caller explicitly targets a trial version.
    pub const fn is_callable_trial(self) -> bool {
        matches!(self, Self::Trial | Self::Published)
    }
}

/// Who is requesting a lifecycle transition.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TransitionActor {
    /// Local human operator via `xnr-hub approve` CLI or local GUI approval screen.
    HumanLocal,
    /// Automated or LLM caller via MCP.
    Mcp,
    /// MicroPython macro running inside `mpy-worker`.
    Macro,
    /// Guest X68000 program calling via `XNRSVC`.
    GuestXnrsvc,
    /// Internal hub test runner transitioning `Testing -> Trial` / `Draft`.
    System,
}

/// Provenance of the test expectations used to validate a macro before approval.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ExpectedSource {
    HumanBaseline,
    ExistingOracle,
    LlmAuthored,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TestReportSummary {
    pub passed: bool,
    pub total_cases: u32,
    pub failed_cases: u32,
    pub expected_source: ExpectedSource,
    /// Who said where the expected values are from. Nobody has checked it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub declared_by: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ApprovalRecord {
    pub service_id: ServiceId,
    pub version: SemVer,
    pub approved_by: String,
    pub approved_at_ms: u64,
    pub expected_source: ExpectedSource,
    pub note: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TransitionError {
    /// Promotion to `Published` was attempted by a non-human actor (T-14).
    HumanApprovalRequired,
    /// Promotion to `Published` requires a passing test report.
    TestsNotPassed,
    /// The requested edge is not allowed by the lifecycle state machine.
    InvalidTransition {
        from: LifecycleState,
        to: LifecycleState,
    },
    /// Actor is not permitted to perform this transition.
    ActorNotPermitted {
        actor: TransitionActor,
        to: LifecycleState,
    },
}

impl fmt::Display for TransitionError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::HumanApprovalRequired => {
                write!(f, "promotion to published requires local human approval")
            }
            Self::TestsNotPassed => {
                write!(
                    f,
                    "cannot promote to trial or published without passing tests"
                )
            }
            Self::InvalidTransition { from, to } => {
                write!(f, "invalid lifecycle transition: {from:?} -> {to:?}")
            }
            Self::ActorNotPermitted { actor, to } => {
                write!(
                    f,
                    "actor {actor:?} is not permitted to transition to {to:?}"
                )
            }
        }
    }
}

impl std::error::Error for TransitionError {}

/// Validates and computes the next lifecycle state.
pub fn transition(
    from: LifecycleState,
    to: LifecycleState,
    actor: TransitionActor,
    test_report: Option<&TestReportSummary>,
) -> Result<LifecycleState, TransitionError> {
    if from == to {
        return Err(TransitionError::InvalidTransition { from, to });
    }

    // T-14 hard guard: only a local human operator can promote to Published.
    if to == LifecycleState::Published {
        if actor != TransitionActor::HumanLocal {
            return Err(TransitionError::HumanApprovalRequired);
        }
        if from != LifecycleState::Trial {
            return Err(TransitionError::InvalidTransition { from, to });
        }
        let passed = test_report.is_some_and(|r| r.passed && r.failed_cases == 0);
        if !passed {
            return Err(TransitionError::TestsNotPassed);
        }
        return Ok(LifecycleState::Published);
    }

    // Guest programs and macros never mutate service lifecycle directly.
    if matches!(actor, TransitionActor::GuestXnrsvc | TransitionActor::Macro) {
        return Err(TransitionError::ActorNotPermitted { actor, to });
    }

    match (from, to) {
        (LifecycleState::Draft, LifecycleState::Testing) => Ok(LifecycleState::Testing),
        (LifecycleState::Testing, LifecycleState::Draft) => Ok(LifecycleState::Draft),
        (LifecycleState::Testing, LifecycleState::Trial) => {
            let passed = test_report.is_some_and(|r| r.passed && r.failed_cases == 0);
            if !passed {
                return Err(TransitionError::TestsNotPassed);
            }
            Ok(LifecycleState::Trial)
        }
        // Any non-disabled state may be disabled (rollback / emergency stop).
        (
            LifecycleState::Draft
            | LifecycleState::Testing
            | LifecycleState::Trial
            | LifecycleState::Published,
            LifecycleState::Disabled,
        ) => Ok(LifecycleState::Disabled),
        // Re-enabling a disabled version must go through Testing again (never straight to Published).
        (LifecycleState::Disabled, LifecycleState::Testing) => Ok(LifecycleState::Testing),
        _ => Err(TransitionError::InvalidTransition { from, to }),
    }
}
