//! Unified service router, policy enforcement, job store, VM manager, and
//! MicroPython macro dispatch (`hp1_hub_mcp`).
//!
//! Many threads use one [`Hub`]. Each part of it has a lock of its own, which is
//! never held while a VM, a macro or a build is waited for.

use std::collections::{BTreeMap, BTreeSet};
use std::ffi::OsString;
use std::fs::{self, File, OpenOptions};
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{mpsc, Arc, Mutex, Weak};
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use serde_json::{json, Map, Value};
use xnr_platform::schema::check_arguments;
use xnr_platform::{
    replace_file, AuditActor, AuditActorKind, AuditEntry, AuditEventKind, AuditLog, AuditOutcome,
    CallId, Capability, ClockKind, CorrelationId, DriveAccess, EnvPolicy, ExecutionMode,
    ExpectedSource, Implementation, JobId, JobRecord, JobStatus, LifecycleState, MacroLimits,
    MpyConfig, MpyError, MpySupervisor, RegisteredVersion, SemVer, ServiceId, ServiceRegistry,
    ServiceTarget, TestReportSummary, TimeoutSpec, TransitionActor, VmId, VmProfile, VmSpec,
    VmTimestamp,
};

use crate::bus::MessageBus;
use crate::events::{Events, Topic};
use crate::jobs::{lock, Cancel, Job, JobTable, Places, LIVE};
use crate::recordings::{self, Shelf};
use crate::software::{self, Library};
use crate::stage::Viewer;
use crate::vm_actor::{Begin, Keep, Setup, Vm, Wheel};
use crate::vm_client::Drives;

/// Macros at one time. Each has a process of its own.
const MACROS: usize = 4;
/// The definition of a machine that was made, in its folder in `instances`.
const PROFILE: &str = "profile.json";
/// Things that a person does in the time of one request.
const MAX_ACTS: usize = 256;
/// Seconds that a play lasts at most: it is ended by who plays.
const NO_LIMIT: f64 = 1e9;
/// The disks of a machine for software, beside that.
const DISKS: &str = "disks";
/// Where a machine was last, beside that too.
const AUTO: &str = "auto";
/// Builds at one time.
const BUILDS: usize = 2;
/// Jobs that are not over, those that wait for a place included.
const MAX_JOBS: usize = 64;
/// How long to wait for a cancelled job to end.
const CANCEL_WAIT: Duration = Duration::from_secs(3);
const SHUTDOWN_WAIT: Duration = Duration::from_secs(5);

/// Who calls, and what hangs on the call.
#[derive(Clone)]
pub struct Caller {
    pub actor: AuditActor,
    pub correlation_id: CorrelationId,
    pub parent: Option<CallId>,
    pub cancel: Arc<Cancel>,
    /// The machines that stand still until this call is answered.
    pub waiting: Vec<VmId>,
    /// When the time of what calls is up.
    pub until: Option<Instant>,
}

impl Caller {
    pub fn new(kind: AuditActorKind, id: &str, correlation_id: CorrelationId) -> Self {
        Self {
            actor: AuditActor {
                kind,
                id: id.to_string(),
            },
            correlation_id,
            parent: None,
            cancel: Arc::default(),
            waiting: Vec::new(),
            until: None,
        }
    }

    pub fn name(&self) -> String {
        self.actor.id.clone()
    }

    /// The same with a limit, or with that which it has if that is earlier.
    pub fn within(&self, limit: Duration) -> Self {
        let mut limited = self.clone();
        let until = Instant::now() + limit;
        limited.until = Some(self.until.map_or(until, |now| now.min(until)));
        limited
    }

    /// Why nothing more is done for it, if so. A guest can call a thousand
    /// services in a frame, and its machine stops only between frames.
    fn is_over(&self) -> Option<String> {
        if self.cancel.is_set() {
            return Some(format!("cancelled by {}", self.cancel.by()));
        }
        self.until
            .is_some_and(|until| Instant::now() >= until)
            .then(|| "the time limit is over".into())
    }

    /// Whether a macro or a guest calls, which has something of its own that
    /// others may wait for.
    fn is_nested(&self) -> bool {
        matches!(
            self.actor.kind,
            AuditActorKind::Macro | AuditActorKind::GuestXnrsvc
        )
    }
}

/// What is called.
pub struct Call<'a> {
    pub service_id: &'a ServiceId,
    pub version: Option<SemVer>,
    pub allow_trial: bool,
    /// Not to wait for the end of a job.
    pub detach: bool,
    pub arguments: Value,
}

impl<'a> Call<'a> {
    pub fn new(service_id: &'a ServiceId, arguments: Value) -> Self {
        Self {
            service_id,
            version: None,
            allow_trial: false,
            detach: false,
            arguments,
        }
    }
}

/// What a job does.
enum Task {
    Vm {
        vm: Arc<Vm>,
        /// Given back when the job is over, and before anyone hears of that.
        _wheel: Wheel,
        method: String,
        params: Map<String, Value>,
    },
    Macro {
        name: String,
        source: String,
        entry: String,
        arguments: Value,
    },
    Build(Value),
}

struct VmEntry {
    spec: VmSpec,
    vm: Arc<Vm>,
}

#[derive(Default)]
struct Vms {
    known: BTreeMap<VmId, VmEntry>,
    /// Machines that were saved but can not be used, and why.
    unusable: BTreeMap<String, String>,
    /// Names of machines that are being made.
    coming: BTreeSet<VmId>,
}

pub struct Hub {
    me: Weak<Hub>,
    env_dir: PathBuf,
    policy: EnvPolicy,
    library: Library,
    recordings: Arc<Shelf>,
    registry: Mutex<ServiceRegistry>,
    xnr_exe: PathBuf,
    mpy_cfg: MpyConfig,
    /// Macro workers that have nothing to do.
    mpy: Mutex<Vec<MpySupervisor>>,
    macros: Places,
    builds: Places,
    vms: Mutex<Vms>,
    bus: Mutex<MessageBus>,
    jobs: JobTable,
    audit: Mutex<AuditLog<File>>,
    events: Arc<Events>,
    /// In the ids of calls and jobs, so that they stay unique after a restart.
    start: String,
    seq: AtomicU64,
    /// Nothing is to be saved at the end.
    forced: AtomicBool,
}

pub fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as u64)
}

impl Hub {
    pub fn open(env_dir: &Path, xnr_exe: PathBuf, mpy_cfg: MpyConfig) -> Result<Arc<Self>, String> {
        let env_file = env_dir.join("env.yaml");
        let raw = fs::read_to_string(&env_file)
            .map_err(|e| format!("failed to read {}: {e}", env_file.display()))?;
        let policy = EnvPolicy::parse_str(&raw).map_err(|e| e.to_string())?;
        let workspace = Path::new(&policy.workspace_root);
        let library = Library::new(env_dir, &policy.software_dirs, workspace)?;
        let registry = ServiceRegistry::open(env_dir).map_err(|e| e.to_string())?;

        let logs_dir = env_dir.join("logs");
        fs::create_dir_all(&logs_dir).map_err(|e| format!("create logs dir: {e}"))?;
        let audit_file = OpenOptions::new()
            .create(true)
            .append(true)
            .open(logs_dir.join("audit.jsonl"))
            .map_err(|e| format!("open audit.jsonl: {e}"))?;

        let bus = MessageBus::new(policy.limits.max_bus_messages as usize);
        let events = Arc::new(Events::default());
        let hub = Arc::new_cyclic(|me| Self {
            me: me.clone(),
            env_dir: env_dir.to_path_buf(),
            policy,
            library,
            recordings: Arc::new(Shelf::new(env_dir)),
            registry: Mutex::new(registry),
            xnr_exe,
            mpy_cfg,
            mpy: Mutex::default(),
            macros: Places::new(MACROS),
            builds: Places::new(BUILDS),
            vms: Mutex::default(),
            bus: Mutex::new(bus),
            jobs: JobTable::new(Arc::clone(&events)),
            events,
            audit: Mutex::new(AuditLog::new(audit_file)),
            start: format!("{:x}-{:x}", now_ms(), std::process::id()),
            seq: AtomicU64::new(0),
            forced: AtomicBool::new(false),
        });
        for spec in &hub.policy.vms {
            let vm = hub.new_vm(spec)?;
            let entry = VmEntry {
                spec: spec.clone(),
                vm,
            };
            lock(&hub.vms).known.insert(spec.vm_id.clone(), entry);
        }
        hub.load_vms()?;
        Ok(hub)
    }

    /// The machines that `env.vm.create` and `env.vm.clone` made. What can not be
    /// used is left as it is, and `env.vm.list` says why.
    fn load_vms(&self) -> Result<(), String> {
        let Ok(folders) = fs::read_dir(self.env_dir.join("instances")) else {
            return Ok(());
        };
        let mut names: Vec<String> = folders
            .flatten()
            .filter(|folder| folder.path().join(PROFILE).is_file())
            .filter_map(|folder| folder.file_name().into_string().ok())
            .collect();
        names.sort();
        let mut vms = lock(&self.vms);
        for name in names {
            // What a person has written in env.yaml goes before.
            if vms.known.keys().any(|id| id.as_str() == name) {
                continue;
            }
            let max = self.policy.limits.max_vms;
            let spec = if vms.known.len() >= max as usize {
                Err(format!("vm limit reached (max_vms = {max})"))
            } else {
                self.load_vm(&name)
            };
            match spec {
                Ok(spec) => {
                    let vm = self.new_vm(&spec)?;
                    vms.known.insert(spec.vm_id.clone(), VmEntry { spec, vm });
                }
                Err(why) => {
                    vms.unusable.insert(name, why);
                }
            }
        }
        Ok(())
    }

    fn load_vm(&self, name: &str) -> Result<VmSpec, String> {
        let path = self.env_dir.join("instances").join(name).join(PROFILE);
        let text = fs::read_to_string(path).map_err(|e| format!("{PROFILE}: {e}"))?;
        let spec: VmSpec = serde_json::from_str(&text).map_err(|e| format!("{PROFILE}: {e}"))?;
        // The name leads to its folders.
        if spec.vm_id.as_str() != name {
            return Err(format!("{PROFILE} is that of `{}`", spec.vm_id));
        }
        self.policy.validate_vm(&spec).map_err(|e| e.to_string())?;
        Ok(spec)
    }

    /// Has a machine come back with the next hub.
    fn save_vm(&self, spec: &VmSpec) -> Result<(), String> {
        let dir = self.instance_dir(&spec.vm_id);
        let text = serde_json::to_string_pretty(spec).map_err(|e| e.to_string())?;
        fs::create_dir_all(&dir)
            .and_then(|()| replace_file(&dir.join(PROFILE), text.as_bytes()))
            .map_err(|e| format!("save the definition of vm `{}`: {e}", spec.vm_id))
    }

    pub fn events(&self) -> &Arc<Events> {
        &self.events
    }

    fn next_id(&self, what: &str) -> String {
        let seq = self.seq.fetch_add(1, Ordering::Relaxed) + 1;
        format!("{what}-{}-{seq}", self.start)
    }

    fn next_call_id(&self) -> CallId {
        CallId::new(self.next_id("call")).expect("valid call_id")
    }

    fn vm_work_dir(&self, vm_id: &VmId) -> Result<PathBuf, String> {
        self.policy
            .resolve_under_workspace(&format!("vms/{}", vm_id.as_str()))
            .map_err(|e| e.to_string())
    }

    fn instance_dir(&self, vm_id: &VmId) -> PathBuf {
        self.env_dir.join("instances").join(vm_id.as_str())
    }

    fn vm_out_dir(&self, vm_id: &VmId) -> PathBuf {
        self.instance_dir(vm_id).join("snapshots")
    }

    fn vm_disks(&self, vm_id: &VmId) -> PathBuf {
        self.instance_dir(vm_id).join(DISKS)
    }

    /// What the worker of a machine has as drives.
    fn drives(&self, spec: &VmSpec) -> Result<Drives, String> {
        let mount = |letter: char, path: &Path, access: DriveAccess| {
            let mut mount = OsString::from(format!("{letter}="));
            mount.push(path);
            mount.push(match access {
                DriveAccess::Ro => ":ro",
                DriveAccess::Rw => ":rw",
            });
            mount
        };
        let disks = self.vm_disks(&spec.vm_id);
        let mut drives = Drives {
            a: self.vm_work_dir(&spec.vm_id)?,
            writable: spec.writable.unwrap_or(spec.software.is_some()),
            mounts: Vec::new(),
            font: None,
        };
        if let Some(software) = &spec.software {
            for drive in &software.drives {
                let path = disks.join(&drive.file);
                if drive.letter == 'A' {
                    drives.a = path;
                } else {
                    let access = if drives.writable {
                        drive.access
                    } else {
                        DriveAccess::Ro
                    };
                    drives.mounts.push(mount(drive.letter, &path, access));
                }
            }
            drives.font = software.own_font.then(|| software::font_in(&disks));
        }
        for (letter, id) in spec.shared_letters() {
            let shared = self.policy.shared_drives.iter().find(|one| one.id == *id);
            let shared = shared.ok_or_else(|| format!("unknown shared drive `{id}`"))?;
            let path = self.policy.resolve_under_workspace(&shared.relative_path);
            let path = path.map_err(|e| e.to_string())?;
            // If it can not be made, the worker says that a drive is missing.
            let _ = fs::create_dir_all(&path);
            drives.mounts.push(mount(letter, &path, shared.access));
        }
        Ok(drives)
    }

    /// The thread of a VM. Its worker starts with the first call that needs it.
    fn new_vm(&self, spec: &VmSpec) -> Result<Arc<Vm>, String> {
        let vm_id = &spec.vm_id;
        Ok(Vm::start(Setup {
            hub: self.me.clone(),
            events: Arc::clone(&self.events),
            xnr_exe: self.xnr_exe.clone(),
            spec: spec.clone(),
            drives: self.drives(spec)?,
            out_dir: self.vm_out_dir(vm_id),
            auto_file: self.instance_dir(vm_id).join(AUTO).join("state.xnr"),
            log_file: self
                .env_dir
                .join("logs")
                .join(format!("worker-{vm_id}.log")),
            call_seconds: self.policy.limits.job_timeout_seconds,
            recordings: Arc::clone(&self.recordings),
        }))
    }

    fn vm(&self, vm_id: &VmId) -> Result<Arc<Vm>, String> {
        lock(&self.vms)
            .known
            .get(vm_id)
            .map(|entry| Arc::clone(&entry.vm))
            .ok_or_else(|| format!("unknown vm `{vm_id}` (not declared or created)"))
    }

    fn job_limit(&self) -> Duration {
        Duration::from_secs(self.policy.limits.job_timeout_seconds)
    }

    fn record_audit(&self, entry: AuditEntry) {
        let _ = lock(&self.audit).append(entry);
        self.events.tell(Topic::Audit);
    }

    /// Human-local approval (`Trial -> Published`, T-14). Never exposed via MCP.
    pub fn approve_published(
        &self,
        service_id: &ServiceId,
        version: SemVer,
        approved_by: String,
        note: String,
    ) -> Result<Value, String> {
        let corr = CorrelationId::new(format!("approve-{}", now_ms())).unwrap();
        let call_id = self.next_call_id();
        let res = lock(&self.registry)
            .approve_published(
                service_id,
                version,
                TransitionActor::HumanLocal,
                approved_by.clone(),
                now_ms(),
                note.clone(),
            )
            .map(|entry| (entry.contract.clone(), entry.approval.clone()));
        match res {
            Ok((contract, approval)) => {
                self.events.tell(Topic::Services);
                self.record_audit(AuditEntry {
                    timestamp_ms: now_ms(),
                    correlation_id: corr,
                    parent_call_id: None,
                    call_id,
                    actor: AuditActor {
                        kind: AuditActorKind::HumanCli,
                        id: approved_by,
                    },
                    event: AuditEventKind::LifecycleTransition,
                    service_id: Some(service_id.clone()),
                    version: Some(version),
                    vm_id: None,
                    job_id: None,
                    vm_time: None,
                    outcome: AuditOutcome::Ok,
                    detail: Some(json!({"to": "published", "note": note})),
                    untrusted_data: None,
                });
                Ok(json!({"contract": contract, "approval": approval}))
            }
            Err(e) => {
                self.record_audit(AuditEntry {
                    timestamp_ms: now_ms(),
                    correlation_id: corr,
                    parent_call_id: None,
                    call_id,
                    actor: AuditActor {
                        kind: AuditActorKind::HumanCli,
                        id: approved_by,
                    },
                    event: AuditEventKind::LifecycleTransition,
                    service_id: Some(service_id.clone()),
                    version: Some(version),
                    vm_id: None,
                    job_id: None,
                    vm_time: None,
                    outcome: AuditOutcome::Denied,
                    detail: Some(json!({"error": e.to_string()})),
                    untrusted_data: None,
                });
                Err(e.to_string())
            }
        }
    }

    pub fn search(&self, query: Option<&str>, lifecycle: Option<LifecycleState>) -> Value {
        let items: Vec<Value> = lock(&self.registry)
            .search(query, lifecycle)
            .into_iter()
            .map(|entry| {
                json!({
                    "service_id": entry.contract.service_id,
                    "version": entry.contract.version,
                    "title": entry.contract.title,
                    "target": entry.contract.target,
                    "execution": entry.contract.execution,
                    "lifecycle": entry.contract.lifecycle,
                })
            })
            .collect();
        json!({"services": items})
    }

    pub fn describe(
        &self,
        service_id: &ServiceId,
        version: Option<SemVer>,
    ) -> Result<Value, String> {
        let registry = lock(&self.registry);
        let entry = match version {
            Some(v) => registry
                .get(service_id, v)
                .ok_or_else(|| format!("service {service_id}@{v} not found"))?,
            None => registry
                .resolve_callable(service_id, None, false)
                .map_err(|e| e.to_string())?,
        };
        Ok(json!({
            "contract": entry.contract,
            "test_report": entry.test_report,
            "approval": entry.approval,
        }))
    }

    /// Returns a human-review bundle for `Trial -> Published` approval UI (Q-10):
    /// contract, macro source, line diff against previous Published version (if any),
    /// test report, and expected-value provenance (`expected_source`).
    pub fn review_bundle(&self, service_id: &ServiceId, version: SemVer) -> Result<Value, String> {
        let registry = lock(&self.registry);
        let entry = registry
            .get(service_id, version)
            .ok_or_else(|| format!("service {service_id}@{version} not found"))?;
        let current_src = entry.macro_source.as_deref().unwrap_or("");
        let prev = registry
            .search(Some(service_id.as_str()), Some(LifecycleState::Published))
            .into_iter()
            .filter(|e| e.contract.service_id == *service_id && e.contract.version < version)
            .max_by_key(|e| e.contract.version);
        let prev_ver = prev.map(|p| p.contract.version.to_string());
        let prev_src = prev.and_then(|p| p.macro_source.as_deref()).unwrap_or("");
        let diff = simple_line_diff(prev_src, current_src);

        Ok(json!({
            "contract": entry.contract,
            "source": current_src,
            "previous_published_version": prev_ver,
            "diff": diff,
            "test_report": entry.test_report,
            "approval": entry.approval,
        }))
    }

    /// Reads the last `limit` structured entries from `logs/audit.jsonl`.
    pub fn recent_audit_lines(&self, limit: usize) -> Value {
        let path = self.env_dir.join("logs").join("audit.jsonl");
        let Ok(raw) = fs::read_to_string(path) else {
            return json!({"entries": []});
        };
        let all: Vec<Value> = raw
            .lines()
            .filter_map(|l| serde_json::from_str::<Value>(l).ok())
            .collect();
        let start = all.len().saturating_sub(limit);
        json!({"entries": &all[start..]})
    }

    /// Unified service dispatch entrypoint shared by Human CLI, MCP, and
    /// MicroPython macros (T-04).
    pub fn call_service(&self, caller: &Caller, call: Call<'_>) -> Result<Value, String> {
        let Call {
            service_id,
            version,
            allow_trial,
            detach,
            arguments,
        } = call;
        if let Some(why) = caller.is_over() {
            return Err(why);
        }
        let call_id = self.next_call_id();

        let entry = lock(&self.registry)
            .resolve_callable(service_id, version, allow_trial)
            .map_err(|e| e.to_string())?
            .clone();

        let note = |event, outcome| AuditEntry {
            timestamp_ms: now_ms(),
            correlation_id: caller.correlation_id.clone(),
            parent_call_id: caller.parent.clone(),
            call_id: call_id.clone(),
            actor: caller.actor.clone(),
            event,
            service_id: Some(service_id.clone()),
            version: Some(entry.contract.version),
            vm_id: None,
            job_id: None,
            vm_time: None,
            outcome,
            detail: None,
            untrusted_data: None,
        };

        for cap in &entry.contract.capabilities {
            if !self.policy.allows_capability(cap) {
                self.record_audit(AuditEntry {
                    detail: Some(json!({"missing_capability": cap})),
                    ..note(AuditEventKind::PolicyDenied, AuditOutcome::Denied)
                });
                return Err(format!("capability `{cap}` is not permitted by env.yaml"));
            }
        }

        let vm_id = arguments
            .get("vm")
            .and_then(Value::as_str)
            .map(VmId::new)
            .transpose()
            .map_err(|e| format!("invalid `vm`: {e}"))?;
        if entry.contract.target == ServiceTarget::Vm && vm_id.is_none() {
            return Err(format!(
                "service `{service_id}` requires `vm` argument (even in single-VM setups)"
            ));
        }

        self.record_audit(AuditEntry {
            vm_id: vm_id.clone(),
            ..note(AuditEventKind::ServiceCall, AuditOutcome::Ok)
        });

        let inner = Caller {
            parent: Some(call_id.clone()),
            ..caller.clone()
        };
        let is_job = entry.contract.execution == ExecutionMode::Job
            || matches!(entry.contract.implementation, Implementation::Macro { .. });
        let mut job_id = None;
        let result = match check_arguments(&entry.contract.input_schema, &arguments) {
            Err(refusal) => Err(refusal),
            Ok(()) if is_job => self.call_job(
                &inner,
                &entry,
                vm_id.as_ref(),
                arguments,
                detach,
                &mut job_id,
            ),
            Ok(()) if detach => Err(format!(
                "`{service_id}` is no job; call it without `detach`"
            )),
            Ok(()) => self.dispatch_builtin(&inner, service_id.as_str(), vm_id.as_ref(), arguments),
        };

        let moves = entry.contract.target == ServiceTarget::Vm && entry.contract.mutates_state;
        let mut entry = note(AuditEventKind::ServiceResult, AuditOutcome::Ok);
        entry.vm_id = vm_id;
        entry.job_id = job_id;
        match &result {
            Ok(val) => {
                entry.vm_time = vm_time(val);
                entry.untrusted_data = val.get("untrusted_data").and_then(Value::as_bool);
                entry.detail = act_detail(val);
            }
            Err(e) => {
                entry.outcome = AuditOutcome::Error;
                entry.detail = Some(json!({"error": e}));
            }
        }
        self.record_audit(entry);
        if moves {
            self.events.tell(Topic::Screens);
        }
        result
    }

    /// Makes a job of a call, and waits for its end unless it is detached.
    fn call_job(
        &self,
        caller: &Caller,
        service: &RegisteredVersion,
        vm_id: Option<&VmId>,
        arguments: Value,
        detach: bool,
        job_id: &mut Option<JobId>,
    ) -> Result<Value, String> {
        if self.jobs.under_way() >= MAX_JOBS {
            return Err(format!("too many jobs at one time (limit: {MAX_JOBS})"));
        }
        let service_id = &service.contract.service_id;
        // Nobody waits for a detached job, so it does not end with its caller.
        let cancel = if detach {
            Arc::default()
        } else {
            Cancel::within(&caller.cancel)
        };
        let id = JobId::new(self.next_id("job")).expect("valid job_id");
        *job_id = Some(id.clone());
        let limit = TimeoutSpec::new(ClockKind::Real, self.job_limit().as_secs_f64().max(0.1))
            .map_err(|e| e.to_string())?;
        let timeout = arguments
            .get("timeout")
            .and_then(|t| serde_json::from_value::<TimeoutSpec>(t.clone()).ok())
            .unwrap_or(limit);
        let record = JobRecord::new_queued(
            id,
            service_id.clone(),
            service.contract.version,
            vm_id.cloned(),
            caller.correlation_id.clone(),
            timeout,
        );
        let can_cancel = service_id.as_str() != "host.build";
        let job = self.jobs.add(record, Arc::clone(&cancel), can_cancel);
        let caller = Caller {
            cancel,
            ..caller.clone()
        };
        let task = match self.task(&caller, &job, service, vm_id, arguments) {
            Ok(task) => task,
            Err(why) => {
                let failed = JobStatus::Failed;
                self.jobs
                    .finish(&job, failed, None, Some(why.clone()), now_ms());
                return Err(why);
            }
        };
        if !detach {
            return self.run_job(&caller, &job, task);
        }
        let hub = self.me.upgrade().ok_or("the hub is ending")?;
        let answer = json!({"job_id": job.id, "status": JobStatus::Queued});
        thread::spawn(move || {
            let result = hub.run_job(&caller, &job, task);
            hub.note_end(&caller, &job, &result);
        });
        Ok(answer)
    }

    fn task(
        &self,
        caller: &Caller,
        job: &Arc<Job>,
        service: &RegisteredVersion,
        vm_id: Option<&VmId>,
        arguments: Value,
    ) -> Result<Task, String> {
        let service_id = service.contract.service_id.as_str();
        if let Implementation::Macro { entry, .. } = &service.contract.implementation {
            return Ok(Task::Macro {
                name: format!("{service_id}@{}", service.contract.version),
                source: service
                    .macro_source
                    .clone()
                    .ok_or("macro source missing from registry")?,
                entry: entry.clone(),
                arguments,
            });
        }
        if service_id == "host.build" {
            return Ok(Task::Build(arguments));
        }
        let vm_id = vm_id.ok_or("`vm` is required")?;
        let vm = self.vm(vm_id)?;
        let arguments = match service_id {
            "vm.replay" => self.replay_params(vm_id, &arguments)?,
            _ => arguments,
        };
        let wheel = vm.take_wheel(caller, job.id.as_str(), Some(Arc::clone(job)))?;
        Ok(Task::Vm {
            vm,
            _wheel: wheel,
            method: service_id.to_string(),
            params: worker_params(arguments),
        })
    }

    fn run_job(&self, caller: &Caller, job: &Arc<Job>, task: Task) -> Result<Value, String> {
        let (status, result) = match task {
            Task::Vm {
                vm,
                _wheel,
                method,
                params,
            } => {
                let limit = job
                    .record()
                    .timeout
                    .hard_real_ceiling(self.policy.limits.job_timeout_seconds);
                match vm.drive(caller, job, &method, params, limit) {
                    Ok(ended) => (ended.status, Ok(ended.body)),
                    Err(why) => (JobStatus::Failed, Err(why)),
                }
            }
            Task::Macro {
                name,
                source,
                entry,
                arguments,
            } => self.run_macro(caller, Some(job), &name, &source, &entry, arguments),
            Task::Build(arguments) => match self.builds.take(!caller.is_nested(), &caller.cancel) {
                Some(_place) => {
                    job.started(now_ms());
                    match self.handle_host_build(arguments) {
                        Ok(body) => (JobStatus::Succeeded, Ok(body)),
                        Err(why) => (JobStatus::Failed, Err(why)),
                    }
                }
                None => (JobStatus::Failed, Err("too many builds at one time".into())),
            },
        };
        let error = result.as_ref().err().cloned();
        let body = result.as_ref().ok().cloned();
        self.jobs.finish(job, status, body, error, now_ms());
        result.map(|mut body| {
            if let Some(map) = body.as_object_mut() {
                map.insert("job_id".into(), job.id.as_str().into());
            }
            body
        })
    }

    /// The end of a job that was detached. That of others is the result of their call.
    fn note_end(&self, caller: &Caller, job: &Job, result: &Result<Value, String>) {
        let record = job.record();
        let mut detail = json!({"status": record.status});
        if let (true, Ok(body)) = (job.is_live(), result) {
            for told in ["stop_reason", "frames_used", "inputs", "late_frames"] {
                detail[told] = body[told].clone();
            }
            for told in ["saved", "not_saved", "replay"] {
                if !body[told].is_null() {
                    detail[told] = body[told].clone();
                }
            }
        }
        if let Ok(body) = result {
            if let Some(done) = act_detail(body) {
                detail["done"] = done;
            }
        }
        if let Err(why) = result {
            detail["error"] = why.as_str().into();
        }
        self.record_audit(AuditEntry {
            timestamp_ms: now_ms(),
            correlation_id: caller.correlation_id.clone(),
            parent_call_id: caller.parent.clone(),
            call_id: self.next_call_id(),
            actor: caller.actor.clone(),
            event: AuditEventKind::JobState,
            service_id: Some(record.service_id),
            version: Some(record.version),
            vm_id: record.vm_id,
            job_id: Some(record.job_id),
            vm_time: result.as_ref().ok().and_then(vm_time),
            outcome: match result {
                Ok(_) => AuditOutcome::Ok,
                Err(_) => AuditOutcome::Error,
            },
            detail: Some(detail),
            untrusted_data: result
                .as_ref()
                .ok()
                .and_then(|body| body["untrusted_data"].as_bool()),
        });
    }

    fn job(&self, arguments: &Value) -> Result<Arc<Job>, String> {
        let id = arguments
            .get("job_id")
            .and_then(Value::as_str)
            .ok_or("`job_id` is required")?;
        let id = JobId::new(id).map_err(|e| e.to_string())?;
        self.jobs
            .get(&id)
            .ok_or_else(|| format!("job `{id}` not found"))
    }

    fn handle_job_wait(&self, caller: &Caller, arguments: &Value) -> Result<Value, String> {
        let job = self.job(arguments)?;
        if caller.cancel.is_within(&job.cancel) {
            return Err(format!("job `{}` can not wait for itself", job.id));
        }
        let limit = match arguments["timeout"]["seconds"].as_f64() {
            Some(seconds) => Duration::try_from_secs_f64(seconds).map_err(|e| e.to_string())?,
            None => self.job_limit(),
        };
        let record = job.wait(Some(limit), &caller.cancel);
        serde_json::to_value(record).map_err(|e| e.to_string())
    }

    fn handle_job_cancel(&self, caller: &Caller, arguments: &Value) -> Result<Value, String> {
        let job = self.job(arguments)?;
        if !job.record().status.is_terminal() {
            if job.is_live() && !is_person(caller) {
                return Err(format!(
                    "a person plays with job `{}`; only they end it",
                    job.id
                ));
            }
            if !job.can_cancel {
                return Err(format!(
                    "job `{}` can not be cancelled; it ends with its timeout at the latest",
                    job.id
                ));
            }
            job.cancel.set(&caller.name());
        }
        // Who cancels what it is a part of itself must not wait for the end.
        let limit = if caller.cancel.is_within(&job.cancel) {
            Duration::ZERO
        } else {
            CANCEL_WAIT
        };
        let record = job.wait(Some(limit), &caller.cancel);
        serde_json::to_value(record).map_err(|e| e.to_string())
    }

    fn dispatch_builtin(
        &self,
        caller: &Caller,
        service_id: &str,
        vm_id: Option<&VmId>,
        arguments: Value,
    ) -> Result<Value, String> {
        match service_id {
            "env.vm.list" => Ok(self.vm_list()),
            "software.list" => Ok(self.software_list()),
            "recording.list" => Ok(self.recording_list()),
            "env.vm.create" => self.handle_vm_create(arguments),
            "env.vm.start" => self.handle_vm_start(caller, arguments),
            "env.vm.stop" => self.handle_vm_stop(caller, arguments),
            "env.vm.resume" => self.handle_vm_resume(caller, arguments),
            "env.vm.destroy" => self.handle_vm_destroy(caller, arguments),
            "env.vm.clone" => self.handle_vm_clone(caller, arguments),
            "bus.publish" => self.handle_bus_publish(arguments),
            "bus.receive" => self.handle_bus_receive(arguments),
            "env.policy.describe" => {
                let mut policy = self.policy.clone();
                // Where the software is on the host is not for clients.
                policy.software_dirs.clear();
                serde_json::to_value(policy).map_err(|e| e.to_string())
            }
            "job.status" => {
                serde_json::to_value(self.job(&arguments)?.record()).map_err(|e| e.to_string())
            }
            "job.wait" => self.handle_job_wait(caller, &arguments),
            "job.cancel" => self.handle_job_cancel(caller, &arguments),
            "macro.register" => self.handle_macro_register(arguments),
            "macro.promote_trial" => self.handle_macro_promote_trial(&caller.actor, arguments),
            "macro.disable" => self.handle_macro_disable(&caller.actor, arguments),
            s if s.starts_with("vm.") => {
                let vm = self.vm(vm_id.ok_or("`vm` is required")?)?;
                let params = worker_params(arguments);
                if s.starts_with("vm.input.") {
                    return vm.input(caller, s, params);
                }
                // These put the machine to another time, or move it a little. A
                // tool of an ARCL server may do either.
                let wheel = match s {
                    "vm.state.load" | "vm.step" | "vm.arcl.call" => {
                        Some(vm.take_wheel(caller, s, None)?)
                    }
                    _ => None,
                };
                let (who, method) = (caller.clone(), s.to_string());
                vm.ask(caller, move |actor| {
                    let _wheel = wheel;
                    actor.call(&who, &method, Value::Object(params))
                })?
            }
            _ => Err(format!("builtin service `{service_id}` is not implemented")),
        }
    }

    fn vm_list(&self) -> Value {
        let vms = lock(&self.vms);
        let list: Vec<Value> = vms
            .known
            .values()
            .map(|entry| {
                let mut item = json!({
                    "vm_id": entry.spec.vm_id,
                    "profile": entry.spec.profile,
                    "running": entry.vm.is_running(),
                });
                if entry.spec.arcl().is_some() {
                    item["backend"] = "arcl".into();
                }
                if let Some(job) = entry.vm.driver() {
                    item["busy_with"] = job.into();
                    if entry.vm.is_live() {
                        item["live"] = true.into();
                    }
                }
                let kept = entry.vm.kept();
                if let Some(about) = kept.about {
                    item["saved"] = json!({
                        "at_ms": about.saved_at_ms,
                        "program": about.program,
                        "vm_frame": about.vm_frame,
                    });
                }
                if let Some(why) = kept.trouble {
                    item["not_saved"] = why.into();
                }
                if let Some(software) = &entry.spec.software {
                    item["software"] = software.id.as_str().into();
                    item["program"] = software.program.as_str().into();
                }
                let shared: Map<String, Value> = entry
                    .spec
                    .shared_letters()
                    .map(|(letter, id)| (letter.to_string(), json!(id)))
                    .collect();
                if !shared.is_empty() {
                    item["shared_drives"] = shared.into();
                }
                item
            })
            .collect();
        let mut body = json!({"vms": list});
        if !vms.unusable.is_empty() {
            body["unusable"] = json!(vms.unusable);
        }
        body
    }

    fn software_list(&self) -> Value {
        json!({"software": self.library.list()})
    }

    /// The same for a page, like [`Self::watch_vms`].
    pub fn watch_software(&self) -> Result<Value, String> {
        self.allows("software.list")?;
        Ok(self.software_list())
    }

    /// Only for a person, as it reads a file anywhere on the host.
    pub fn add_software(&self, actor: &AuditActor, asked: &Value) -> Result<Value, String> {
        let text = |name: &str| asked[name].as_str().filter(|text| !text.trim().is_empty());
        let result = match text("path").map(Path::new) {
            // The hub does not know the folder of who asks.
            Some(path) if path.is_absolute() => {
                self.library
                    .add(path, text("id"), text("title"), text("program"))
            }
            Some(_) => Err("`path` must be the whole path of the disk image".into()),
            None => Err("`path` is required".into()),
        };
        self.note_software(actor, "software.add", &result)
    }

    pub fn remove_software(&self, actor: &AuditActor, asked: &Value) -> Result<Value, String> {
        let id = asked["id"].as_str().ok_or("`id` is required")?;
        let result = self.library.remove(id, now_ms());
        self.note_software(actor, "software.remove", &result)
    }

    /// The log has no path of the host, so not what the refusal says.
    fn note_software(
        &self,
        actor: &AuditActor,
        what: &str,
        result: &Result<Value, String>,
    ) -> Result<Value, String> {
        let detail = |body: &Value| json!({"software": body["id"]});
        self.note_person(actor, what, None, result.as_ref().ok().map(detail));
        self.events.tell(Topic::Software);
        result.clone()
    }

    /// What is no service, as only a person does it. Without `detail` it was refused.
    fn note_person(
        &self,
        actor: &AuditActor,
        what: &str,
        vm_id: Option<&VmId>,
        detail: Option<Value>,
    ) {
        let corr = CorrelationId::new(format!("person-{}", now_ms())).expect("valid id");
        self.record_audit(AuditEntry {
            timestamp_ms: now_ms(),
            correlation_id: corr,
            parent_call_id: None,
            call_id: self.next_call_id(),
            actor: actor.clone(),
            event: AuditEventKind::ServiceCall,
            service_id: Some(ServiceId::new(what).expect("valid service_id")),
            version: None,
            vm_id: vm_id.cloned(),
            job_id: None,
            vm_time: None,
            outcome: match detail {
                Some(_) => AuditOutcome::Ok,
                None => AuditOutcome::Error,
            },
            detail,
            untrusted_data: None,
        });
    }

    /// Whether env.yaml allows what a service does.
    fn allows(&self, service_id: &str) -> Result<(), String> {
        let service_id = ServiceId::new(service_id).map_err(|e| e.to_string())?;
        let registry = lock(&self.registry);
        let service = registry
            .resolve_callable(&service_id, None, false)
            .map_err(|e| e.to_string())?;
        let capabilities = &service.contract.capabilities;
        match capabilities
            .iter()
            .find(|c| !self.policy.allows_capability(c))
        {
            Some(cap) => Err(format!("capability `{cap}` is not permitted by env.yaml")),
            None => Ok(()),
        }
    }

    /// The list of machines for a page that follows them. It is no call of a person,
    /// so it is not in the audit log, which it would fill.
    pub fn watch_vms(&self) -> Result<Value, String> {
        self.allows("env.vm.list")?;
        Ok(self.vm_list())
    }

    /// Likewise the screen and the text of a machine. It does not start one.
    /// Without `picture` it is only the text, which takes no time to make.
    pub fn watch_screen(
        &self,
        caller: &Caller,
        vm_id: &str,
        picture: bool,
    ) -> Result<Value, String> {
        self.allows("vm.screen.capture")?;
        self.allows("vm.console.read")?;
        let vm_id = VmId::new(vm_id).map_err(|e| e.to_string())?;
        let vm = self.vm(&vm_id)?;
        if !vm.is_running() {
            return Ok(json!({"running": false}));
        }
        let who = caller.clone();
        vm.ask(caller, move |actor| {
            if !actor.has_worker() {
                return Ok(json!({"running": false}));
            }
            let mut body = if picture {
                actor.call(&who, "vm.screen.capture", json!({}))?
            } else {
                json!({})
            };
            let console = actor.call(&who, "vm.console.read", json!({}))?;
            body["console"] = console["text"].clone();
            body["running"] = true.into();
            for time in ["vm_virtual_cycles", "vm_frame"] {
                body[time] = console[time].clone();
            }
            Ok(body)
        })?
    }

    /// A person looks on. It starts nothing either.
    pub fn watch_live(&self, vm_id: &str) -> Result<Viewer, String> {
        self.allows("vm.screen.capture")?;
        self.vm(&VmId::new(vm_id).map_err(|e| e.to_string())?)?
            .watch()
    }

    /// A person plays: `path`, or else what is there goes on.
    pub fn start_live(&self, caller: &Caller, vm: &str, asked: &Value) -> Result<Value, String> {
        for service in ["vm.run_frames", "vm.screen.capture", "vm.input.key"] {
            self.allows(service)?;
        }
        let program = asked["path"].as_str().map(str::to_string);
        if program.is_some() {
            self.allows("vm.app.run")?;
        }
        let vm_id = VmId::new(vm).map_err(|e| e.to_string())?;
        let vm = self.vm(&vm_id)?;
        let replays = !asked["recording"].is_null();
        let records = asked["record"] == true;
        let begin = match program.clone() {
            None if replays => {
                self.allows("vm.replay")?;
                match self.replay_params(&vm_id, asked)? {
                    Value::Object(params) => Begin::Replay(params),
                    _ => Begin::Now,
                }
            }
            Some(program) if records => {
                self.allows("recording.list")?;
                // Else nobody would hear of it before it is too late.
                self.recordings.has_room(&vm_id)?;
                Begin::Record(program)
            }
            None if records => return Err("`path` is what to record from its start".into()),
            Some(program) => Begin::Program(program),
            None => Begin::Now,
        };
        if matches!(begin, Begin::Now) && !vm.is_running() {
            return Err(format!("vm `{vm_id}` runs nothing that could go on"));
        }
        if self.jobs.under_way() >= MAX_JOBS {
            return Err(format!("too many jobs at one time (limit: {MAX_JOBS})"));
        }
        let hub = self.me.upgrade().ok_or("the hub is ending")?;
        let cancel = Arc::default();
        let caller = Caller {
            cancel: Arc::clone(&cancel),
            ..caller.clone()
        };
        let record = JobRecord::new_queued(
            JobId::new(self.next_id("job")).expect("valid job_id"),
            ServiceId::new(LIVE).expect("valid service_id"),
            SemVer::new(1, 0, 0),
            Some(vm_id.clone()),
            caller.correlation_id.clone(),
            TimeoutSpec::new(ClockKind::Real, NO_LIMIT).map_err(|e| e.to_string())?,
        );
        let job = self.jobs.add(record, cancel, true);
        let begun = vm
            .take_wheel(&caller, job.id.as_str(), Some(Arc::clone(&job)))
            .and_then(|wheel| {
                let answers = vm.play(&caller, &job, begin, self.job_limit())?;
                Ok((wheel, answers))
            });
        let mut entry = AuditEntry {
            timestamp_ms: now_ms(),
            correlation_id: caller.correlation_id.clone(),
            parent_call_id: None,
            call_id: self.next_call_id(),
            actor: caller.actor.clone(),
            event: AuditEventKind::ServiceCall,
            service_id: Some(ServiceId::new(LIVE).expect("valid service_id")),
            version: None,
            vm_id: Some(vm_id),
            job_id: Some(job.id.clone()),
            vm_time: None,
            outcome: AuditOutcome::Ok,
            detail: match program {
                Some(path) => Some(json!({"path": path, "record": records})),
                None if replays => Some(json!({"recording": asked["recording"]})),
                None => None,
            },
            untrusted_data: None,
        };
        let (wheel, answers) = match begun {
            Ok(begun) => begun,
            Err(why) => {
                let failed = JobStatus::Failed;
                self.jobs
                    .finish(&job, failed, None, Some(why.clone()), now_ms());
                entry.outcome = AuditOutcome::Error;
                entry.detail = Some(json!({"error": why}));
                self.record_audit(entry);
                return Err(why);
            }
        };
        self.record_audit(entry);
        let answer = json!({"job_id": job.id, "live": true});
        thread::spawn(move || {
            let result = answers
                .recv()
                .unwrap_or_else(|_| Err("the vm is gone".into()));
            drop(wheel);
            let (status, result) = match result {
                Ok(ended) => (ended.status, Ok(ended.body)),
                Err(why) => (JobStatus::Failed, Err(why)),
            };
            let (body, error) = (
                result.as_ref().ok().cloned(),
                result.as_ref().err().cloned(),
            );
            hub.jobs.finish(&job, status, body, error, now_ms());
            hub.events.tell(Topic::Screens);
            hub.note_end(&caller, &job, &result);
        });
        Ok(answer)
    }

    /// What the worker needs for `vm.replay`.
    fn replay_params(&self, vm_id: &VmId, asked: &Value) -> Result<Value, String> {
        let name = asked["recording"]
            .as_str()
            .ok_or("`recording` is required")?;
        let (folder, record) = self.recordings.find(name)?;
        let spec = lock(&self.vms).known.get(vm_id).map(|vm| vm.spec.clone());
        let spec = spec.ok_or_else(|| format!("unknown vm `{vm_id}`"))?;
        record
            .fits(&spec)
            .map_err(|why| format!("recording `{name}` is not for vm `{vm_id}`: {why}"))?;
        let mut params = recordings::for_worker(name, &folder, &record);
        if let Some(until) = asked["until_frame"].as_u64() {
            params.insert("until_frame".into(), until.into());
        }
        Ok(params.into())
    }

    fn recording_list(&self) -> Value {
        let specs: Vec<VmSpec> = {
            let vms = lock(&self.vms);
            vms.known.values().map(|vm| vm.spec.clone()).collect()
        };
        let named = self.recordings.named();
        let list = named
            .iter()
            .map(|(name, record)| recordings::describe(name, record, &specs));
        json!({"recordings": list.collect::<Vec<_>>()})
    }

    /// For the page, with those that have no name yet.
    pub fn watch_recordings(&self) -> Result<Value, String> {
        self.allows("recording.list")?;
        let mut body = self.recording_list();
        body["unnamed"] = self.recordings.describe_unnamed().into();
        Ok(body)
    }

    /// What only a person does with recordings: `start` from where the machine is,
    /// `end`, `keep` with a `name`, `discard`, and `remove` that of a `name`.
    pub fn change_recordings(
        &self,
        caller: &Caller,
        what: &str,
        asked: &Value,
    ) -> Result<Value, String> {
        self.allows("recording.list")?;
        let text = |name: &str| {
            let given = asked[name].as_str();
            given.ok_or_else(|| format!("`{name}` is required"))
        };
        let vm_id = match what {
            "remove" => None,
            _ => Some(VmId::new(text("vm")?).map_err(|e| e.to_string())?),
        };
        let result = match (what, &vm_id) {
            ("remove", _) => {
                let name = text("name")?;
                self.recordings
                    .remove(name)
                    .map(|()| json!({"name": name, "removed": true}))
            }
            ("start", Some(vm_id)) => {
                let who = caller.clone();
                self.vm(vm_id)?
                    .ask(caller, move |actor| actor.record(&who, None))?
                    .map(|_| json!({"vm_id": vm_id, "recording": true}))
            }
            // It is in the log already, as that of one that ended by itself.
            ("end", Some(vm_id)) => {
                return self
                    .vm(vm_id)?
                    .ask(caller, |actor| actor.end_recording("person"))?
            }
            ("keep", Some(vm_id)) => self
                .recordings
                .keep(vm_id, text("name")?)
                .map(|record| json!({"name": text("name").map(str::trim).unwrap_or_default(), "frames": record.frames()})),
            ("discard", Some(vm_id)) => self
                .recordings
                .discard(vm_id)
                .map(|()| json!({"vm_id": vm_id, "discarded": true})),
            _ => return Err("no such thing to do with recordings".into()),
        };
        let service = format!("recording.{what}");
        self.note_recording(&caller.actor, &service, vm_id.as_ref(), &result);
        result
    }

    pub fn note_recording(
        &self,
        actor: &AuditActor,
        what: &str,
        vm_id: Option<&VmId>,
        result: &Result<Value, String>,
    ) {
        self.note_person(actor, what, vm_id, result.as_ref().ok().cloned());
        self.events.tell(Topic::Recordings);
    }

    /// The events of one, for a person to read.
    pub fn read_recording(&self, name: &str) -> Result<String, String> {
        self.allows("recording.list")?;
        self.recordings.events(name)
    }

    pub fn pause_live(&self, caller: &Caller, vm: &str) -> Result<Value, String> {
        let vm = self.vm(&VmId::new(vm).map_err(|e| e.to_string())?)?;
        Ok(json!({"was_live": vm.pause(caller)}))
    }

    /// What a person did since the page asked last. It is counted, but not written
    /// down key by key.
    pub fn act_live(&self, vm: &str, asked: &Value) -> Result<Value, String> {
        let vm = self.vm(&VmId::new(vm).map_err(|e| e.to_string())?)?;
        let viewer = asked["viewer"].as_u64().ok_or("`viewer` is required")?;
        let events = asked["events"].as_array().ok_or("`events` is required")?;
        if events.len() > MAX_ACTS || !events.iter().all(is_act) {
            return Err("`events` has too many, or something that is no event".into());
        }
        vm.act(viewer, events.clone())?;
        Ok(json!({"taken": events.len()}))
    }

    fn handle_macro_register(&self, arguments: Value) -> Result<Value, String> {
        let sid = arguments
            .get("service_id")
            .and_then(Value::as_str)
            .ok_or("`service_id` is required")?;
        let ver = arguments
            .get("version")
            .and_then(Value::as_str)
            .ok_or("`version` is required")?;
        let title = arguments
            .get("title")
            .and_then(Value::as_str)
            .ok_or("`title` is required")?
            .to_string();
        let source = arguments
            .get("source")
            .and_then(Value::as_str)
            .ok_or("`source` is required")?
            .to_string();
        let entry_fn = arguments
            .get("entry")
            .and_then(Value::as_str)
            .unwrap_or("main")
            .to_string();
        let description = arguments
            .get("description")
            .and_then(Value::as_str)
            .map(str::to_string);
        let input_schema = arguments
            .get("input_schema")
            .cloned()
            .unwrap_or_else(|| json!({"type": "object"}));
        let output_schema = arguments
            .get("output_schema")
            .cloned()
            .unwrap_or_else(|| json!({"type": "object"}));
        let caps: Vec<Capability> = match arguments.get("capabilities").and_then(Value::as_array) {
            Some(arr) => arr
                .iter()
                .filter_map(Value::as_str)
                .map(Capability::new)
                .collect::<Result<Vec<_>, _>>()
                .map_err(|e| e.to_string())?,
            None => vec![Capability::new("macro.exec").unwrap()],
        };

        let sid = ServiceId::new(sid).map_err(|e| e.to_string())?;
        let ver = SemVer::parse(ver).map_err(|e| e.to_string())?;
        let mut registry = lock(&self.registry);
        let registered = registry
            .register_macro(
                sid,
                ver,
                title,
                description,
                caps,
                input_schema,
                output_schema,
                entry_fn,
                source,
            )
            .map_err(|e| e.to_string())?;
        self.events.tell(Topic::Services);
        serde_json::to_value(&registered.contract).map_err(|e| e.to_string())
    }

    pub fn handle_macro_test(&self, caller: &Caller, arguments: Value) -> Result<Value, String> {
        let sid = arguments
            .get("service_id")
            .and_then(Value::as_str)
            .ok_or("`service_id` is required")?;
        let ver = arguments
            .get("version")
            .and_then(Value::as_str)
            .ok_or("`version` is required")?;
        let test_args = arguments
            .get("test_args")
            .cloned()
            .unwrap_or_else(|| json!({}));
        let expect_contains = arguments.get("expect_contains").and_then(Value::as_str);
        let expected_source = match arguments
            .get("expected_source")
            .and_then(Value::as_str)
            .unwrap_or("llm_authored")
        {
            "human_baseline" => ExpectedSource::HumanBaseline,
            "existing_oracle" => ExpectedSource::ExistingOracle,
            _ => ExpectedSource::LlmAuthored,
        };

        let sid = ServiceId::new(sid).map_err(|e| e.to_string())?;
        let ver = SemVer::parse(ver).map_err(|e| e.to_string())?;
        let item = lock(&self.registry)
            .get(&sid, ver)
            .ok_or_else(|| format!("service {sid}@{ver} not found"))?
            .clone();
        let source = item
            .macro_source
            .as_deref()
            .ok_or("service is not a macro")?;
        let entry_fn = match &item.contract.implementation {
            Implementation::Macro { entry, .. } => entry.as_str(),
            Implementation::Builtin => return Err("cannot macro.test a builtin service".into()),
        };

        // A test with arguments that every later call would be refused for says nothing.
        check_arguments(&item.contract.input_schema, &test_args)?;

        let inner = Caller {
            parent: Some(self.next_call_id()),
            ..caller.clone()
        };
        let name = format!("{sid}@{ver}");
        let (_, exec_res) = self.run_macro(&inner, None, &name, source, entry_fn, test_args);
        if caller.cancel.is_set() {
            // It says nothing about the macro, so its record stays as it is.
            return Err(format!("cancelled by {}", caller.cancel.by()));
        }

        let (passed, output_val, err_msg) = match exec_res {
            Ok(val) => {
                let text = val.to_string();
                let ok = expect_contains.is_none_or(|needle| text.contains(needle));
                (
                    ok,
                    Some(val),
                    (!ok).then(|| "output did not contain `expect_contains`".to_string()),
                )
            }
            Err(e) => (false, None, Some(e)),
        };

        let report = TestReportSummary {
            passed,
            total_cases: 1,
            failed_cases: u32::from(!passed),
            expected_source,
            declared_by: Some(caller.name()),
        };
        let t_actor = match caller.actor.kind {
            AuditActorKind::HumanCli | AuditActorKind::HumanGui => TransitionActor::HumanLocal,
            AuditActorKind::Mcp | AuditActorKind::Client => TransitionActor::Mcp,
            _ => TransitionActor::System,
        };
        let mut registry = lock(&self.registry);
        let updated = registry
            .record_test(&sid, ver, t_actor, report.clone())
            .map_err(|e| e.to_string())?;
        self.events.tell(Topic::Services);

        Ok(json!({
            "service_id": sid,
            "version": ver,
            "lifecycle": updated.contract.lifecycle,
            "report": report,
            "output": output_val,
            "error": err_msg,
        }))
    }

    fn handle_macro_promote_trial(
        &self,
        actor: &AuditActor,
        arguments: Value,
    ) -> Result<Value, String> {
        let sid = arguments
            .get("service_id")
            .and_then(Value::as_str)
            .ok_or("`service_id` is required")?;
        let ver = arguments
            .get("version")
            .and_then(Value::as_str)
            .ok_or("`version` is required")?;
        let sid = ServiceId::new(sid).map_err(|e| e.to_string())?;
        let ver = SemVer::parse(ver).map_err(|e| e.to_string())?;
        let t_actor = match actor.kind {
            AuditActorKind::HumanCli | AuditActorKind::HumanGui => TransitionActor::HumanLocal,
            AuditActorKind::Mcp | AuditActorKind::Client => TransitionActor::Mcp,
            _ => TransitionActor::System,
        };
        let mut registry = lock(&self.registry);
        let updated = registry
            .promote_trial(&sid, ver, t_actor)
            .map_err(|e| e.to_string())?;
        self.events.tell(Topic::Services);
        serde_json::to_value(&updated.contract).map_err(|e| e.to_string())
    }

    pub fn handle_macro_disable(
        &self,
        actor: &AuditActor,
        arguments: Value,
    ) -> Result<Value, String> {
        let sid = arguments
            .get("service_id")
            .and_then(Value::as_str)
            .ok_or("`service_id` is required")?;
        let ver = arguments
            .get("version")
            .and_then(Value::as_str)
            .ok_or("`version` is required")?;
        let sid = ServiceId::new(sid).map_err(|e| e.to_string())?;
        let ver = SemVer::parse(ver).map_err(|e| e.to_string())?;
        let t_actor = match actor.kind {
            AuditActorKind::HumanCli | AuditActorKind::HumanGui => TransitionActor::HumanLocal,
            AuditActorKind::Mcp | AuditActorKind::Client => TransitionActor::Mcp,
            _ => TransitionActor::System,
        };
        let mut registry = lock(&self.registry);
        let updated = registry
            .disable(&sid, ver, t_actor)
            .map_err(|e| e.to_string())?;
        self.events.tell(Topic::Services);
        serde_json::to_value(&updated.contract).map_err(|e| e.to_string())
    }

    /// Returns projected dynamic MCP tool descriptors for Trial and Published
    /// MicroPython macros (latest Published per service_id, else latest Trial).
    pub fn dynamic_macro_tools(&self) -> Vec<(String, SemVer, LifecycleState, Value)> {
        let mut best: BTreeMap<ServiceId, (SemVer, LifecycleState, String, Value)> =
            BTreeMap::new();
        for entry in lock(&self.registry).search(None, None) {
            if !matches!(entry.contract.implementation, Implementation::Macro { .. }) {
                continue;
            }
            let lc = entry.contract.lifecycle;
            if !matches!(lc, LifecycleState::Published | LifecycleState::Trial) {
                continue;
            }
            let sid = entry.contract.service_id.clone();
            let ver = entry.contract.version;
            let replace = match best.get(&sid) {
                None => true,
                Some((cur_ver, cur_lc, _, _)) => {
                    (lc == LifecycleState::Published && *cur_lc != LifecycleState::Published)
                        || (lc == *cur_lc && ver > *cur_ver)
                }
            };
            if replace {
                best.insert(
                    sid,
                    (
                        ver,
                        lc,
                        entry.contract.title.clone(),
                        entry.contract.input_schema.clone(),
                    ),
                );
            }
        }
        best.into_iter()
            .map(|(sid, (ver, lc, title, schema))| {
                let tag = if lc == LifecycleState::Published {
                    "Published"
                } else {
                    "Trial"
                };
                let tool = json!({
                    "name": sid.as_str(),
                    "description": format!("[{tag} v{ver}] {title}"),
                    "inputSchema": schema,
                });
                (sid.as_str().to_string(), ver, lc, tool)
            })
            .collect()
    }

    /// Runs a macro in a worker that no other one has meanwhile.
    fn run_macro(
        &self,
        caller: &Caller,
        job: Option<&Job>,
        name: &str,
        source: &str,
        entry: &str,
        arguments: Value,
    ) -> (JobStatus, Result<Value, String>) {
        let cancelled = || {
            let why = format!("cancelled by {}", caller.cancel.by());
            (JobStatus::Cancelled, Err(why))
        };
        // Macros that call macros could each wait for the place of another.
        let Some(_place) = self.macros.take(!caller.is_nested(), &caller.cancel) else {
            if caller.cancel.is_set() {
                return cancelled();
            }
            let why = format!("too many macros at one time (limit: {MACROS})");
            return (JobStatus::Failed, Err(why));
        };
        if let Some(job) = job {
            job.started(now_ms());
        }
        let idle = lock(&self.mpy).pop();
        let mut worker = match idle.map_or_else(|| MpySupervisor::spawn(self.mpy_cfg.clone()), Ok) {
            Ok(worker) => worker,
            Err(e) => return (JobStatus::Failed, Err(e.to_string())),
        };
        let own_time = Duration::from_secs(self.policy.limits.macro_timeout_seconds);
        let whole_time = own_time.max(self.job_limit());
        let limits = MacroLimits {
            own_time,
            whole_time,
            cancelled: &|| caller.cancel.is_set(),
        };
        let inner = Caller {
            actor: AuditActor {
                kind: AuditActorKind::Macro,
                id: name.to_string(),
            },
            ..caller.within(whole_time)
        };
        let result =
            worker.execute_within(source, entry, arguments, limits, |service_id, arguments| {
                let service_id = ServiceId::new(service_id).map_err(|e| e.to_string())?;
                self.call_service(&inner, Call::new(&service_id, arguments))
            });
        lock(&self.mpy).push(worker);
        match result {
            Ok(out) => {
                let body = json!({"result": out.result, "logs": out.logs});
                (JobStatus::Succeeded, Ok(body))
            }
            Err(_) if caller.cancel.is_set() => cancelled(),
            Err(e @ MpyError::Timeout { .. }) => (JobStatus::TimedOut, Err(e.to_string())),
            Err(e) => (JobStatus::Failed, Err(e.to_string())),
        }
    }

    /// Keeps a name for a machine that is to come.
    fn reserve(&self, vm_id: &VmId, what: &str) -> Result<Reserved<'_>, String> {
        let mut vms = lock(&self.vms);
        if vms.known.contains_key(vm_id) || vms.coming.contains(vm_id) {
            return Err(format!("{what} `{vm_id}` already exists"));
        }
        if let Some(why) = vms.unusable.get(vm_id.as_str()) {
            return Err(format!(
                "{what} `{vm_id}` was made before and can not be used ({why}); repair or remove `instances/{vm_id}` and start the hub anew"
            ));
        }
        let limit = self.policy.limits.max_vms;
        if vms.known.len() + vms.coming.len() >= limit as usize {
            return Err(format!("vm limit reached (max_vms = {limit})"));
        }
        vms.coming.insert(vm_id.clone());
        Ok(Reserved {
            hub: self,
            vm_id: vm_id.clone(),
        })
    }

    fn handle_vm_create(&self, arguments: Value) -> Result<Value, String> {
        let vm_id = arguments
            .get("vm_id")
            .and_then(Value::as_str)
            .ok_or("`vm_id` is required")?;
        let vm_id = VmId::new(vm_id).map_err(|e| e.to_string())?;
        let reserved = self.reserve(&vm_id, "vm")?;
        self.clear_auto(&vm_id)?;
        let chosen = match arguments.get("software").and_then(Value::as_str) {
            Some(id) => {
                self.allows("software.list")?;
                Some(self.library.choose(id)?)
            }
            None => None,
        };
        let profile = match arguments.get("profile") {
            Some(v) => serde_json::from_value::<VmProfile>(v.clone())
                .map_err(|_| "invalid `profile`".to_string())?,
            // The memory that the apps give it.
            None if chosen.is_some() => VmProfile::X68kPlay12Mb,
            None => self.policy.default_profile,
        };
        let memory_mb = arguments
            .get("memory_mb")
            .and_then(Value::as_u64)
            .map(|n| n as u32);
        if let Some(m) = memory_mb {
            if !(1..=12).contains(&m) {
                return Err("`memory_mb` must be in 1..=12".into());
            }
        }
        let clock_mhz = arguments
            .get("clock_mhz")
            .and_then(Value::as_u64)
            .map(|n| n as u32);
        if let Some(c) = clock_mhz {
            if !(10..=100).contains(&c) {
                return Err("`clock_mhz` must be in 10..=100".into());
            }
        }
        let writable = arguments.get("writable").and_then(Value::as_bool);

        let shared_mounts = match arguments.get("shared_mounts") {
            Some(ids) => serde_json::from_value(ids.clone())
                .map_err(|_| "invalid `shared_mounts`".to_string())?,
            None => Vec::new(),
        };

        let mut spec = VmSpec {
            vm_id: vm_id.clone(),
            profile,
            memory_mb: memory_mb.or(chosen.as_ref().and_then(|one| one.memory_mb)),
            clock_mhz: clock_mhz.or(chosen.as_ref().and_then(|one| one.clock_mhz)),
            writable,
            shared_mounts,
            software: None,
            backend: None,
        };
        // Before anything is copied, and again with the drives of the software.
        self.policy.validate_vm(&spec).map_err(|e| e.to_string())?;
        if let Some(chosen) = chosen {
            let disks = self.new_disks(&vm_id)?;
            spec.software = Some(chosen.copy(&disks)?);
            if let Err(why) = self.policy.validate_vm(&spec) {
                let _ = fs::remove_dir_all(&disks);
                return Err(why.to_string());
            }
        }
        let work_dir = self.vm_work_dir(&vm_id)?;
        fs::create_dir_all(&work_dir).map_err(|e| format!("create work_dir: {e}"))?;
        fs::create_dir_all(self.vm_out_dir(&vm_id)).map_err(|e| format!("create out_dir: {e}"))?;
        let vm = self.new_vm(&spec)?;
        let mut body = json!({"vm_id": vm_id, "profile": profile, "running": false});
        if let Some(software) = &spec.software {
            body["software"] = software.id.as_str().into();
            body["program"] = software.program.as_str().into();
        }
        reserved.keep(VmEntry { spec, vm })?;
        Ok(body)
    }

    /// Where the disks of a machine to come go. What is there is of one that was
    /// not finished, or not wholly destroyed: the name is free.
    fn new_disks(&self, vm_id: &VmId) -> Result<PathBuf, String> {
        let disks = self.vm_disks(vm_id);
        if disks.exists() {
            fs::remove_dir_all(&disks).map_err(|e| format!("clear the old disks: {e}"))?;
        }
        Ok(disks)
    }

    /// Likewise what was kept of such a one, which a new machine must not go on from.
    fn clear_auto(&self, vm_id: &VmId) -> Result<(), String> {
        match fs::remove_dir_all(self.instance_dir(vm_id).join(AUTO)) {
            Err(e) if e.kind() != ErrorKind::NotFound => {
                Err(format!("clear the old saved state: {e}"))
            }
            _ => Ok(()),
        }
    }

    fn handle_vm_start(&self, caller: &Caller, arguments: Value) -> Result<Value, String> {
        let vm_id = arguments
            .get("vm_id")
            .and_then(Value::as_str)
            .ok_or("`vm_id` is required")?;
        let vm_id = VmId::new(vm_id).map_err(|e| e.to_string())?;
        let status = self.vm(&vm_id)?.call(caller, "worker.status", json!({}))?;
        Ok(json!({"vm_id": vm_id, "running": true, "status": status}))
    }

    fn handle_vm_stop(&self, caller: &Caller, arguments: Value) -> Result<Value, String> {
        let vm_id = arguments
            .get("vm_id")
            .and_then(Value::as_str)
            .ok_or("`vm_id` is required")?;
        let vm_id = VmId::new(vm_id).map_err(|e| e.to_string())?;
        let keep = if arguments["force"] == true {
            Keep::No
        } else {
            Keep::Must
        };
        // To stop what does not exist was never an error.
        let (was_running, saved) = match self.vm(&vm_id) {
            // They would lose where they are in the game.
            Ok(vm) if vm.is_live() && !is_person(caller) => {
                return Err(format!(
                    "a person plays on vm `{vm_id}`; it can be stopped when they pause"
                ))
            }
            Ok(vm) => {
                let stopped = vm.stop(caller, keep)?;
                (stopped.was_running, stopped.saved)
            }
            Err(_) => (false, false),
        };
        Ok(json!({
            "vm_id": vm_id,
            "stopped": true,
            "was_running": was_running,
            "saved": saved,
        }))
    }

    fn handle_vm_resume(&self, caller: &Caller, arguments: Value) -> Result<Value, String> {
        let vm_id = arguments
            .get("vm_id")
            .and_then(Value::as_str)
            .ok_or("`vm_id` is required")?;
        let vm = self.vm(&VmId::new(vm_id).map_err(|e| e.to_string())?)?;
        let _wheel = vm.take_wheel(caller, "env.vm.resume", None)?;
        let result = vm.resume(caller);
        self.events.tell(Topic::Screens);
        result
    }

    fn handle_vm_destroy(&self, caller: &Caller, arguments: Value) -> Result<Value, String> {
        let vm_id = arguments
            .get("vm_id")
            .and_then(Value::as_str)
            .ok_or("`vm_id` is required")?;
        let vm_id = VmId::new(vm_id).map_err(|e| e.to_string())?;
        let vm = self
            .vm(&vm_id)
            .map_err(|_| format!("unknown vm `{vm_id}`"))?;
        if !vm.close(caller)? {
            return Err(format!("vm `{vm_id}` is running; call env.vm.stop first"));
        }
        // First, or it would come back with the next hub.
        let profile = self.instance_dir(&vm_id).join(PROFILE);
        if profile.exists() {
            fs::remove_file(&profile).map_err(|e| format!("remove {}: {e}", profile.display()))?;
        }
        // Until its files are gone nobody can make a new one with this name.
        let mut vms = lock(&self.vms);
        vms.known.remove(&vm_id);
        let work_dir = self.vm_work_dir(&vm_id)?;
        if work_dir.exists() {
            let _ = fs::remove_dir_all(&work_dir);
        }
        let inst_dir = self.instance_dir(&vm_id);
        if inst_dir.exists() {
            let _ = fs::remove_dir_all(&inst_dir);
        }
        drop(vms);
        self.events.tell(Topic::Vms);
        Ok(json!({"vm_id": vm_id, "destroyed": true}))
    }

    fn handle_vm_clone(&self, caller: &Caller, arguments: Value) -> Result<Value, String> {
        let src_raw = arguments
            .get("source_vm")
            .and_then(Value::as_str)
            .ok_or("`source_vm` is required")?
            .to_string();
        let dst_raw = arguments
            .get("target_vm")
            .and_then(Value::as_str)
            .ok_or("`target_vm` is required")?;
        let mode = arguments
            .get("mode")
            .and_then(Value::as_str)
            .unwrap_or("stopped");
        let src_id = VmId::new(src_raw.as_str()).map_err(|e| e.to_string())?;
        let dst_id = VmId::new(dst_raw).map_err(|e| e.to_string())?;

        let src = self
            .vm(&src_id)
            .map_err(|_| format!("unknown source_vm `{src_id}`"))?;
        let src_spec = lock(&self.vms)
            .known
            .get(&src_id)
            .map(|entry| entry.spec.clone())
            .ok_or_else(|| format!("unknown source_vm `{src_id}`"))?;
        let reserved = self.reserve(&dst_id, "target vm")?;
        self.clear_auto(&dst_id)?;

        let src_work = self.vm_work_dir(&src_id)?;
        let dst_work = self.vm_work_dir(&dst_id)?;
        let src_out = self.vm_out_dir(&src_id);
        let dst_out = self.vm_out_dir(&dst_id);

        // The whole machine, so with the disks of its software.
        let disks = match &src_spec.software {
            Some(_) => Some((self.vm_disks(&src_id), self.new_disks(&dst_id)?)),
            None => None,
        };
        let copy_disks = move || match disks {
            Some((from, to)) => {
                software::copy_tree(&from, &to).map_err(|e| format!("copy the disks: {e}"))
            }
            None => Ok(()),
        };

        let mut dst_spec = src_spec;
        dst_spec.vm_id = dst_id.clone();

        match mode {
            "stopped" => {
                // As one thing, so that nobody starts the machine meanwhile.
                let (from, to) = (src_work, dst_work);
                let copied = src.ask(caller, move |actor| {
                    (!actor.has_worker())
                        .then(|| copy_dir_no_symlinks(&from, &to).and_then(|()| copy_disks()))
                })?;
                copied.ok_or_else(|| {
                    format!("source_vm `{src_id}` is running; stop it or use mode: `snapshot`")
                })??;
                fs::create_dir_all(&dst_out).map_err(|e| format!("create dst out_dir: {e}"))?;
                let vm = self.new_vm(&dst_spec)?;
                reserved.keep(VmEntry { spec: dst_spec, vm })?;
                Ok(json!({
                    "source_vm": src_id,
                    "target_vm": dst_id,
                    "mode": "stopped",
                    "running": false,
                }))
            }
            "snapshot" if self.has_locked_image(&dst_spec, &src_id) => Err(format!(
                "source_vm `{src_id}` writes on a disk image, which nobody else can read while it runs; stop it and use mode: `stopped`"
            )),
            "snapshot" => {
                let snap_name = format!("clone_{}.xnr", dst_id.as_str());
                let given = arguments
                    .get("program")
                    .and_then(Value::as_str)
                    .map(str::to_string);
                let (who, name) = (caller.clone(), snap_name.clone());
                // As one thing: the files must be those of the moment of the state.
                let (saved, program) = src.ask(caller, move |actor| {
                    if !actor.has_worker() {
                        return Err(format!(
                            "source_vm `{src_raw}` is not running; start it or use mode: `stopped`"
                        ));
                    }
                    let status = actor.call(&who, "worker.status", json!({}))?;
                    let program = given
                        .or_else(|| status["program"].as_str().map(str::to_string))
                        .ok_or("snapshot clone requires a running program on source_vm")?;
                    let saved = actor.call(&who, "vm.state.save", json!({"name": name}))?;
                    copy_dir_no_symlinks(&src_work, &dst_work)?;
                    copy_disks()?;
                    Ok((saved, program))
                })??;
                fs::create_dir_all(&dst_out).map_err(|e| format!("create dst out_dir: {e}"))?;
                fs::copy(src_out.join(&snap_name), dst_out.join(&snap_name))
                    .map_err(|e| format!("copy snapshot file: {e}"))?;

                let vm = self.new_vm(&dst_spec)?;
                // Launch the same guest program so origin() matches, then load the snapshot.
                vm.call(
                    caller,
                    "vm.app.run",
                    json!({"path": program, "max_frames": 1}),
                )?;
                let loaded = vm.call(caller, "vm.state.load", json!({"name": snap_name}))?;
                reserved.keep(VmEntry { spec: dst_spec, vm })?;
                Ok(json!({
                    "source_vm": src_id,
                    "target_vm": dst_id,
                    "mode": "snapshot",
                    "running": true,
                    "snapshot_bytes": saved["bytes"],
                    "vm_frame": loaded["vm_frame"],
                    "vm_virtual_cycles": loaded["vm_virtual_cycles"],
                }))
            }
            _ => Err("`mode` must be `stopped` or `snapshot`".into()),
        }
    }

    /// Whether the worker of a machine has a disk image for itself alone.
    fn has_locked_image(&self, spec: &VmSpec, vm_id: &VmId) -> bool {
        let disks = self.vm_disks(vm_id);
        let writable = spec.writable.unwrap_or(true);
        spec.software.iter().any(|software| {
            software.drives.iter().any(|drive| {
                writable && drive.access == DriveAccess::Rw && disks.join(&drive.file).is_file()
            })
        })
    }

    fn handle_bus_publish(&self, arguments: Value) -> Result<Value, String> {
        let topic = arguments
            .get("topic")
            .and_then(Value::as_str)
            .ok_or("`topic` is required")?
            .to_string();
        let payload = arguments
            .get("payload")
            .cloned()
            .ok_or("`payload` is required")?;
        let from_vm = arguments
            .get("from_vm")
            .and_then(Value::as_str)
            .map(str::to_string);
        let vm_virtual_cycles = arguments.get("vm_virtual_cycles").and_then(Value::as_u64);
        let msg = lock(&self.bus).publish(topic, from_vm, vm_virtual_cycles, payload)?;
        serde_json::to_value(msg).map_err(|e| e.to_string())
    }

    fn handle_bus_receive(&self, arguments: Value) -> Result<Value, String> {
        let topic = arguments
            .get("topic")
            .and_then(Value::as_str)
            .ok_or("`topic` is required")?;
        let max_messages = arguments
            .get("max_messages")
            .and_then(Value::as_u64)
            .unwrap_or(16) as usize;
        let msgs = lock(&self.bus).receive(topic, max_messages);
        Ok(json!({"topic": topic, "messages": msgs}))
    }

    fn handle_host_build(&self, arguments: Value) -> Result<Value, String> {
        let workdir_rel = arguments
            .get("workdir")
            .and_then(Value::as_str)
            .ok_or("`workdir` is required")?;
        let command = arguments
            .get("command")
            .and_then(Value::as_str)
            .ok_or("`command` is required")?;
        let workdir = self
            .policy
            .resolve_under_workspace(workdir_rel)
            .map_err(|e| e.to_string())?;
        fs::create_dir_all(&workdir).map_err(|e| format!("create build workdir: {e}"))?;

        let args_owned: Vec<String> = arguments
            .get("args")
            .and_then(Value::as_array)
            .map(|arr| {
                arr.iter()
                    .filter_map(Value::as_str)
                    .map(str::to_string)
                    .collect()
            })
            .unwrap_or_default();
        let args_ref: Vec<&str> = args_owned.iter().map(String::as_str).collect();
        let req_timeout = arguments
            .get("timeout_seconds")
            .and_then(Value::as_u64)
            .unwrap_or(self.policy.limits.job_timeout_seconds)
            .min(self.policy.limits.job_timeout_seconds);

        let limits = xnr_sandbox::SandboxLimits {
            max_memory_bytes: 512 * 1024 * 1024,
            max_active_processes: 1,
            timeout: Duration::from_secs(req_timeout),
        };
        let out = xnr_sandbox::run_restricted(Path::new(command), &args_ref, &workdir, limits)
            .map_err(|e| e.to_string())?;
        let exit_code = out.status.code().unwrap_or(-1);
        Ok(json!({
            "exit_code": exit_code,
            "stdout": String::from_utf8_lossy(&out.stdout),
            "stderr": String::from_utf8_lossy(&out.stderr),
            "untrusted_data": true,
            "source": "host.build",
        }))
    }

    /// The machines that run, and how many jobs are not over.
    pub fn running(&self) -> (Vec<VmId>, usize) {
        let vms = lock(&self.vms);
        let running = vms.known.values().filter(|entry| entry.vm.is_running());
        let running = running.map(|entry| entry.spec.vm_id.clone()).collect();
        (running, self.jobs.under_way())
    }

    /// Whether nothing would be lost if the hub ended now.
    pub fn is_idle(&self) -> bool {
        let (running, jobs) = self.running();
        running.is_empty() && jobs == 0 && lock(&self.bus).is_empty()
    }

    /// Before the hub is ended by a person: saves where the machines are, or says
    /// which one would be lost. With `force` nothing is saved.
    pub fn may_end(&self, force: bool) -> Result<(), String> {
        if force {
            self.forced.store(true, Ordering::SeqCst);
            return Ok(());
        }
        let vms: Vec<(VmId, Arc<Vm>)> = lock(&self.vms)
            .known
            .iter()
            .filter(|(_, entry)| entry.vm.is_running())
            .map(|(id, entry)| (id.clone(), Arc::clone(&entry.vm)))
            .collect();
        let busy: Vec<String> = vms
            .iter()
            .filter(|(_, vm)| !vm.is_live())
            .filter_map(|(id, vm)| Some(format!("{id} ({})", vm.driver()?)))
            .collect();
        if !busy.is_empty() {
            return Err(format!(
                "these VMs are busy with jobs: {}. Wait for them or cancel them, or use `stop --force`, and where the VMs are will be lost",
                busy.join(", ")
            ));
        }
        let id = CorrelationId::new("shutdown").expect("valid correlation_id");
        let caller = Caller::new(AuditActorKind::System, "xnr-hub", id);
        let lost: Vec<String> = vms
            .iter()
            .filter_map(|(id, vm)| Some(format!("{id} ({})", vm.save(&caller).err()?)))
            .collect();
        if lost.is_empty() {
            return Ok(());
        }
        Err(format!(
            "these VMs can not be saved now: {}. Let them go on for some frames first, or use `stop --force`, and where they are will be lost",
            lost.join(", ")
        ))
    }

    /// Ends everything. What does not end in some seconds goes with the process.
    pub fn shutdown(&self) {
        self.jobs.cancel_all("the end of the hub");
        let deadline = Instant::now() + SHUTDOWN_WAIT;
        while self.jobs.under_way() > 0 && Instant::now() < deadline {
            thread::sleep(Duration::from_millis(10));
        }
        let vms: Vec<Arc<Vm>> = lock(&self.vms)
            .known
            .values()
            .map(|entry| Arc::clone(&entry.vm))
            .collect();
        let keep = if self.forced.load(Ordering::SeqCst) {
            Keep::No
        } else {
            Keep::IfItCan
        };
        let (ended, ends) = mpsc::channel();
        for vm in vms {
            let ended = ended.clone();
            thread::spawn(move || {
                let id = CorrelationId::new("shutdown").expect("valid correlation_id");
                let _ = vm.stop(&Caller::new(AuditActorKind::System, "xnr-hub", id), keep);
                drop(ended);
            });
        }
        drop(ended);
        // Nothing is ever sent: it is over when all of the senders are gone.
        let _: Result<(), _> =
            ends.recv_timeout(deadline.saturating_duration_since(Instant::now()));
        for worker in lock(&self.mpy).drain(..) {
            worker.shutdown();
        }
    }
}

/// A name that is kept for a machine, until that is there or was not made.
struct Reserved<'a> {
    hub: &'a Hub,
    vm_id: VmId,
}

impl Reserved<'_> {
    fn keep(self, entry: VmEntry) -> Result<(), String> {
        self.hub.save_vm(&entry.spec)?;
        let mut vms = lock(&self.hub.vms);
        vms.known.insert(self.vm_id.clone(), entry);
        drop(vms);
        self.hub.events.tell(Topic::Vms);
        Ok(())
    }
}

impl Drop for Reserved<'_> {
    fn drop(&mut self) {
        lock(&self.hub.vms).coming.remove(&self.vm_id);
    }
}

/// What the worker of a VM gets, which does not know its name.
fn worker_params(arguments: Value) -> Map<String, Value> {
    match arguments {
        Value::Object(mut params) => {
            params.remove("vm");
            params
        }
        _ => Map::new(),
    }
}

/// Whether a page may send this: `["k", NUMBER, down]`, `["p", PORT, held]`,
/// `["m", dx, dy]` or `["b", held]`, as the worker takes them.
fn is_act(event: &Value) -> bool {
    let Some(event) = event.as_array() else {
        return false;
    };
    let to = |value: &Value, most: u64| value.as_u64().is_some_and(|n| n <= most);
    let way = |value: &Value| value.as_i64().is_some_and(|n| i16::try_from(n).is_ok());
    match (event[..].first().and_then(Value::as_str), &event[..]) {
        (Some("k"), [_, number, down]) => to(number, 0x7F) && *number != 0 && down.is_boolean(),
        (Some("p"), [_, port, held]) => to(port, 1) && to(held, 0xFF),
        (Some("m"), [_, dx, dy]) => way(dx) && way(dy),
        (Some("b"), [_, held]) => to(held, 3),
        _ => false,
    }
}

/// Whether only a person can be behind it.
fn is_person(caller: &Caller) -> bool {
    matches!(
        caller.actor.kind,
        AuditActorKind::HumanGui | AuditActorKind::HumanCli | AuditActorKind::System
    )
}

/// What the log has of `vm.act` and `vm.replay`. What was typed is not in it.
fn act_detail(body: &Value) -> Option<Value> {
    if !body["same_until_frame"].is_null() {
        let told = [
            "recording",
            "stop_reason",
            "same_until_frame",
            "frames_used",
        ];
        return Some(
            told.map(|name| (name, body[name].clone()))
                .into_iter()
                .collect(),
        );
    }
    body.get("stopped_by")?;
    Some(json!({
        "stopped_by": body["stopped_by"],
        "steps": body["steps"],
        "steps_done": body["steps_done"],
        "frames_used": body["frames_used"],
    }))
}

fn vm_time(body: &Value) -> Option<VmTimestamp> {
    Some(VmTimestamp {
        vm_virtual_cycles: body["vm_virtual_cycles"].as_u64()?,
        vm_frame: body["vm_frame"].as_u64()?,
    })
}

fn simple_line_diff(before: &str, after: &str) -> String {
    let mut out = String::new();
    let old_lines: Vec<&str> = before.lines().collect();
    let new_lines: Vec<&str> = after.lines().collect();
    let max_len = old_lines.len().max(new_lines.len());
    for i in 0..max_len {
        match (old_lines.get(i), new_lines.get(i)) {
            (Some(o), Some(n)) if o == n => {
                out.push_str("  ");
                out.push_str(n);
                out.push('\n');
            }
            (Some(o), Some(n)) => {
                out.push_str("- ");
                out.push_str(o);
                out.push('\n');
                out.push_str("+ ");
                out.push_str(n);
                out.push('\n');
            }
            (Some(o), None) => {
                out.push_str("- ");
                out.push_str(o);
                out.push('\n');
            }
            (None, Some(n)) => {
                out.push_str("+ ");
                out.push_str(n);
                out.push('\n');
            }
            (None, None) => {}
        }
    }
    out
}

fn copy_dir_no_symlinks(src: &Path, dst: &Path) -> Result<(), String> {
    fs::create_dir_all(dst).map_err(|e| format!("create dir {}: {e}", dst.display()))?;
    if !src.exists() {
        return Ok(());
    }
    for entry in fs::read_dir(src).map_err(|e| format!("read dir {}: {e}", src.display()))? {
        let entry = entry.map_err(|e| format!("dir entry error: {e}"))?;
        let path = entry.path();
        let meta =
            fs::symlink_metadata(&path).map_err(|e| format!("stat {}: {e}", path.display()))?;
        if meta.file_type().is_symlink() {
            continue;
        }
        let target = dst.join(entry.file_name());
        if meta.is_dir() {
            copy_dir_no_symlinks(&path, &target)?;
        } else if meta.is_file() {
            fs::copy(&path, &target).map_err(|e| format!("copy {}: {e}", path.display()))?;
        }
    }
    Ok(())
}
