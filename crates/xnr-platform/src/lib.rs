//! Unified service contracts, lifecycle state machine, read-only environment
//! policy (`env.yaml`), and `correlation_id` audit logging for the XNR HLE
//! Service Platform.
//!
//! This crate intentionally depends only on `xnr-types` and `xnr-observe` (never
//! on emulator internals) so the platform contract layer remains clean and
//! reusable across adapters (Phase 7 / T-11).

pub mod audit;
pub mod clock;
pub mod contract;
pub mod env_policy;
pub mod id;
pub mod lifecycle;
pub mod mpy;
pub mod registry;
pub mod schema;

pub const SCHEMA_VERSION: u32 = 1;

pub use audit::{
    AuditActor, AuditActorKind, AuditEntry, AuditEventKind, AuditLog, AuditOutcome, AuditRecord,
};
pub use clock::{ClockKind, JobRecord, JobStatus, TimeoutError, TimeoutSpec, VmTimestamp};
pub use contract::{
    builtin_contracts, ContractError, ExecutionMode, Implementation, MacroRuntime, ServiceContract,
    ServiceTarget, UntrustedData,
};
pub use env_policy::{
    is_plain_name, BackendKind, DriveAccess, EnvLimits, EnvPolicy, PolicyError, SharedDriveSpec,
    SoftwareDrive, SoftwareSpec, VmBackend, VmProfile, VmSpec,
};
pub use id::{CallId, Capability, CorrelationId, EnvId, IdError, JobId, SemVer, ServiceId, VmId};
pub use lifecycle::{
    transition, ApprovalRecord, ExpectedSource, LifecycleState, TestReportSummary, TransitionActor,
    TransitionError,
};
pub use mpy::{MacroLimits, MacroOutput, MpyConfig, MpyError, MpySupervisor};
pub use registry::{replace_file, RegisteredVersion, RegistryError, ServiceRegistry};

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use serde_json::json;

    use super::*;

    #[test]
    fn all_builtin_contracts_validate_and_fit_schema() {
        let contracts = builtin_contracts();
        assert!(contracts.len() >= 10);
        for contract in &contracts {
            contract
                .validate()
                .unwrap_or_else(|e| panic!("builtin {} invalid: {e}", contract.service_id));
            let value = serde_json::to_value(contract).expect("serialize contract");
            assert!(
                schema::fits_contract_schema(&value),
                "builtin {} failed contract.schema.json",
                contract.service_id
            );
        }
    }

    #[test]
    fn vm_targeted_contract_must_require_vm_id() {
        let contract = ServiceContract {
            schema_version: SCHEMA_VERSION,
            service_id: ServiceId::new("vm.custom.op").unwrap(),
            version: SemVer::new(1, 0, 0),
            title: "Missing vm field".into(),
            description: None,
            target: ServiceTarget::Vm,
            execution: ExecutionMode::Sync,
            mutates_state: false,
            capabilities: vec![Capability::new("vm.observe").unwrap()],
            input_schema: json!({"type": "object", "properties": {}}),
            output_schema: json!({"type": "object"}),
            lifecycle: LifecycleState::Draft,
            implementation: Implementation::Builtin,
        };
        assert_eq!(
            contract.validate(),
            Err(ContractError::MissingRequiredVmField)
        );
    }

    #[test]
    fn lifecycle_enforces_t14_human_only_published() {
        let passed = TestReportSummary {
            passed: true,
            total_cases: 3,
            failed_cases: 0,
            expected_source: ExpectedSource::HumanBaseline,
            declared_by: None,
        };
        let failed = TestReportSummary {
            passed: false,
            total_cases: 3,
            failed_cases: 1,
            expected_source: ExpectedSource::LlmAuthored,
            declared_by: None,
        };

        // Draft -> Testing -> Trial allowed for MCP/System when tests pass.
        let s = transition(
            LifecycleState::Draft,
            LifecycleState::Testing,
            TransitionActor::Mcp,
            None,
        )
        .unwrap();
        assert_eq!(s, LifecycleState::Testing);

        assert_eq!(
            transition(
                s,
                LifecycleState::Trial,
                TransitionActor::Mcp,
                Some(&failed)
            ),
            Err(TransitionError::TestsNotPassed)
        );

        let s = transition(
            s,
            LifecycleState::Trial,
            TransitionActor::Mcp,
            Some(&passed),
        )
        .unwrap();
        assert_eq!(s, LifecycleState::Trial);

        // T-14: MCP, Macro, GuestXnrsvc, and System cannot promote to Published.
        for actor in [
            TransitionActor::Mcp,
            TransitionActor::Macro,
            TransitionActor::GuestXnrsvc,
            TransitionActor::System,
        ] {
            assert_eq!(
                transition(s, LifecycleState::Published, actor, Some(&passed)),
                Err(TransitionError::HumanApprovalRequired)
            );
        }

        // Only HumanLocal with passing tests can promote Trial -> Published.
        let s = transition(
            s,
            LifecycleState::Published,
            TransitionActor::HumanLocal,
            Some(&passed),
        )
        .unwrap();
        assert_eq!(s, LifecycleState::Published);
        assert!(s.is_callable_default());

        // Disabling and re-enabling requires going back through Testing.
        let s = transition(
            s,
            LifecycleState::Disabled,
            TransitionActor::HumanLocal,
            None,
        )
        .unwrap();
        assert!(!s.is_callable_trial());
        assert_eq!(
            transition(
                s,
                LifecycleState::Published,
                TransitionActor::HumanLocal,
                Some(&passed)
            ),
            Err(TransitionError::InvalidTransition {
                from: LifecycleState::Disabled,
                to: LifecycleState::Published,
            })
        );
        assert_eq!(
            transition(
                s,
                LifecycleState::Testing,
                TransitionActor::HumanLocal,
                None
            ),
            Ok(LifecycleState::Testing)
        );
    }

    #[test]
    fn timeout_clock_enforces_real_hard_ceiling_even_for_virtual() {
        let real_short = TimeoutSpec::new(ClockKind::Real, 5.0).unwrap();
        assert_eq!(real_short.hard_real_ceiling(30), Duration::from_secs(5));

        let real_over = TimeoutSpec::new(ClockKind::Real, 120.0).unwrap();
        assert_eq!(real_over.hard_real_ceiling(30), Duration::from_secs(30));

        let virt = TimeoutSpec::new(ClockKind::Virtual, 5.0).unwrap();
        assert_eq!(virt.hard_real_ceiling(30), Duration::from_secs(30));

        assert_eq!(
            TimeoutSpec::new(ClockKind::Real, 0.05),
            Err(TimeoutError::TooShort)
        );
    }

    #[test]
    fn job_record_fits_job_schema() {
        let job = JobRecord::new_queued(
            JobId::new("job-0001").unwrap(),
            ServiceId::new("vm.app.run").unwrap(),
            SemVer::new(1, 0, 0),
            Some(VmId::new("vm-a").unwrap()),
            CorrelationId::new("corr-abc-123").unwrap(),
            TimeoutSpec::new(ClockKind::Virtual, 10.0).unwrap(),
        );
        let value = serde_json::to_value(&job).unwrap();
        assert!(schema::fits_job_schema(&value));
    }

    #[test]
    fn env_yaml_parses_validates_and_blocks_path_escape() {
        let yaml = r#"
# Example environment policy
schema_version: 1
env_id: lab-main
workspace_root: E:\xnr_workspaces\lab-main
default_profile: x68k-10mhz-base
limits:
  max_vms: 4
  job_timeout_seconds: 60
  macro_timeout_seconds: 15
  max_artifact_bytes: 16777216
  max_bus_messages: 1024
capabilities_allowed:
  - env.read
  - vm.*
  - macro.register
shared_drives:
  - id: exchange
    relative_path: shared/exchange
    access: rw
vms:
  - vm_id: vm-a
    profile: x68k-10mhz-base
    memory_mb: 2
    clock_mhz: 10
    writable: true
    shared_mounts: [exchange]
"#;
        let policy = EnvPolicy::parse_str(yaml).expect("parse env.yaml");
        let value = serde_json::to_value(&policy).unwrap();
        assert!(schema::fits_env_schema(&value));

        assert!(policy.allows_capability(&Capability::new("vm.exec").unwrap()));
        assert!(policy.allows_capability(&Capability::new("vm.observe").unwrap()));
        assert!(!policy.allows_capability(&Capability::new("host.build").unwrap()));
        // `vm.arcl` is not covered by `vm.*`; an env names it itself.
        assert!(!policy.allows_capability(&Capability::new("vm.arcl").unwrap()));

        assert!(policy.resolve_under_workspace("vms/vm-a/work").is_ok());
        assert!(policy.resolve_under_workspace("../outside").is_err());
        assert!(policy.resolve_under_workspace("C:\\Windows").is_err());
        assert!(policy.resolve_under_workspace("/etc/passwd").is_err());
    }

    #[test]
    fn a_vm_can_be_backed_by_an_arcl_server() {
        let head = r#"
schema_version: 1
env_id: lab-main
workspace_root: E:\xnr_workspaces\lab-main
default_profile: x68k-10mhz-base
limits:
  max_vms: 4
  job_timeout_seconds: 60
  macro_timeout_seconds: 15
  max_artifact_bytes: 16777216
  max_bus_messages: 1024
capabilities_allowed:
  - vm.*
"#;
        let vms = r#"vms:
  - vm_id: msx
    profile: x68k-10mhz-base
    backend:
      kind: arcl
      command:
        - C:/openMSX/openmsx.exe
        - -mcp-layers
        - "l0,l1,l2"
      cwd: C:/openMSX
      env:
        OPENMSX_SYSTEM_DATA: C:/openMSX/share
  - vm_id: towns
    profile: x68k-10mhz-base
    backend:
      kind: arcl
      command: [C:/towns/Tsugaru_CUI.exe, -mcp, "{out}"]
  - vm_id: x68k
    profile: x68k-10mhz-base
"#;
        let policy = EnvPolicy::parse_str(&format!("{head}{vms}")).expect("parse env.yaml");
        assert!(schema::fits_env_schema(
            &serde_json::to_value(&policy).unwrap()
        ));
        let msx = policy.vms[0].arcl().expect("an arcl backend");
        assert_eq!(msx.command[2], "l0,l1,l2");
        assert_eq!(msx.cwd.as_deref(), Some("C:/openMSX"));
        assert_eq!(msx.env["OPENMSX_SYSTEM_DATA"], "C:/openMSX/share");
        assert_eq!(policy.vms[1].arcl().unwrap().command[2], "{out}");
        assert!(policy.vms[2].arcl().is_none());

        // The worker's settings are not for it, and a command is needed.
        let wrong = [
            "vms:\n  - vm_id: a\n    profile: x68k-10mhz-base\n    memory_mb: 2\n    backend:\n      kind: arcl\n      command: [x]\n",
            "vms:\n  - vm_id: a\n    profile: x68k-10mhz-base\n    backend:\n      kind: arcl\n",
            "vms:\n  - vm_id: a\n    profile: x68k-10mhz-base\n    backend:\n      kind: worker\n      command: [x]\n",
            "vms:\n  - vm_id: a\n    profile: x68k-10mhz-base\n    backend:\n      kind: qemu\n      command: [x]\n",
        ];
        for vms in wrong {
            assert!(
                EnvPolicy::parse_str(&format!("{head}{vms}")).is_err(),
                "{vms}"
            );
        }
    }

    #[test]
    fn audit_log_records_correlation_chain_and_fits_schema() {
        let mut buf = Vec::new();
        let mut log = AuditLog::new(&mut buf);
        let corr = CorrelationId::new("corr-999").unwrap();
        let root_call = CallId::new("call-1").unwrap();
        let child_call = CallId::new("call-2").unwrap();

        log.append(AuditEntry {
            timestamp_ms: 1_700_000_000_000,
            correlation_id: corr.clone(),
            parent_call_id: None,
            call_id: root_call.clone(),
            actor: AuditActor {
                kind: AuditActorKind::Mcp,
                id: "client-1".into(),
            },
            event: AuditEventKind::ServiceCall,
            service_id: Some(ServiceId::new("macro.pipeline").unwrap()),
            version: Some(SemVer::new(1, 0, 0)),
            vm_id: None,
            job_id: None,
            vm_time: None,
            outcome: AuditOutcome::Ok,
            detail: None,
            untrusted_data: None,
        })
        .unwrap();

        log.append(AuditEntry {
            timestamp_ms: 1_700_000_000_050,
            correlation_id: corr,
            parent_call_id: Some(root_call),
            call_id: child_call,
            actor: AuditActor {
                kind: AuditActorKind::Macro,
                id: "macro.pipeline@1.0.0".into(),
            },
            event: AuditEventKind::ServiceResult,
            service_id: Some(ServiceId::new("vm.console.read").unwrap()),
            version: Some(SemVer::new(1, 0, 0)),
            vm_id: Some(VmId::new("vm-a").unwrap()),
            job_id: None,
            vm_time: Some(VmTimestamp {
                vm_virtual_cycles: 1_234_567,
                vm_frame: 42,
            }),
            outcome: AuditOutcome::Ok,
            detail: Some(json!({"lines": 2})),
            untrusted_data: Some(true),
        })
        .unwrap();

        let text = String::from_utf8(buf).unwrap();
        let lines: Vec<&str> = text.lines().collect();
        assert_eq!(lines.len(), 2);
        for line in lines {
            let val: serde_json::Value = serde_json::from_str(line).unwrap();
            assert!(schema::fits_audit_schema(&val), "bad audit line: {line}");
        }
    }

    #[test]
    fn identifiers_reject_host_path_characters() {
        assert!(VmId::new("../vm").is_err());
        assert!(VmId::new("VM_UPPER").is_err());
        assert!(CorrelationId::new("a/b").is_err());
        assert!(CorrelationId::new("C:\\secret").is_err());
        assert!(ServiceId::new("single").is_err());
        assert!(SemVer::parse("01.0.0").is_err());
        assert_eq!(
            SemVer::parse("1.2.3").unwrap().registry_dir_name(),
            "v1.2.3"
        );
    }
}
