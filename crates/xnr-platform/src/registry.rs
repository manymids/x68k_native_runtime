//! Directory-backed canonical service registry (`<env_dir>/registry/<service_id>/v<ver>/`).
//!
//! Stores each registered macro version as plain files (`contract.json`,
//! `macro.py`, `test_report.json`, `approval.json`) so assets survive full hub
//! restarts (T-07) and remain human-inspectable and diffable.

use std::collections::BTreeMap;
use std::fmt;
use std::fs;
use std::io::{self, Write as _};
use std::path::{Path, PathBuf};

use serde_json::Value;
use sha2::{Digest, Sha256};

use crate::contract::{
    builtin_contracts, ContractError, ExecutionMode, Implementation, MacroRuntime, ServiceContract,
    ServiceTarget,
};
use crate::id::{Capability, SemVer, ServiceId};
use crate::lifecycle::{
    transition, ApprovalRecord, LifecycleState, TestReportSummary, TransitionActor, TransitionError,
};
use crate::SCHEMA_VERSION;

#[derive(Debug, Clone)]
pub struct RegisteredVersion {
    pub contract: ServiceContract,
    pub macro_source: Option<String>,
    pub test_report: Option<TestReportSummary>,
    pub approval: Option<ApprovalRecord>,
}

#[derive(Debug)]
pub enum RegistryError {
    Io(String),
    Json(String),
    Contract(ContractError),
    Transition(TransitionError),
    AlreadyExists {
        id: ServiceId,
        version: SemVer,
    },
    NotFound {
        id: ServiceId,
        version: Option<SemVer>,
    },
    NotCallable {
        id: ServiceId,
        state: LifecycleState,
    },
}

impl fmt::Display for RegistryError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io(e) => write!(f, "registry I/O error: {e}"),
            Self::Json(e) => write!(f, "registry JSON error: {e}"),
            Self::Contract(e) => write!(f, "invalid contract: {e}"),
            Self::Transition(e) => write!(f, "{e}"),
            Self::AlreadyExists { id, version } => {
                write!(f, "service {id}@{version} already exists")
            }
            Self::NotFound {
                id,
                version: Some(v),
            } => {
                write!(f, "service {id}@{v} not found")
            }
            Self::NotFound { id, version: None } => {
                write!(f, "no callable version found for service {id}")
            }
            Self::NotCallable { id, state } => {
                write!(f, "service {id} is in state {state:?} and not callable")
            }
        }
    }
}

impl std::error::Error for RegistryError {}

/// Writes a file so that it has either its old text or all of the new one, also if
/// the process ends meanwhile.
pub fn replace_file(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let mut part = path.as_os_str().to_os_string();
    part.push(".part");
    let mut file = fs::File::create(&part)?;
    file.write_all(bytes)?;
    file.sync_all()?;
    drop(file);
    fs::rename(&part, path)
}

pub struct ServiceRegistry {
    root: PathBuf,
    entries: BTreeMap<(ServiceId, SemVer), RegisteredVersion>,
}

fn sha256_hex(bytes: &[u8]) -> String {
    let digest = Sha256::digest(bytes);
    let mut s = String::with_capacity(64);
    for b in digest {
        use std::fmt::Write;
        let _ = write!(&mut s, "{b:02x}");
    }
    s
}

impl ServiceRegistry {
    /// Opens `<env_dir>/registry` (creating it if absent), loads all built-in
    /// contracts and all persisted macro versions from disk.
    pub fn open(env_dir: &Path) -> Result<Self, RegistryError> {
        let root = env_dir.join("registry");
        fs::create_dir_all(&root).map_err(|e| RegistryError::Io(e.to_string()))?;
        let mut entries = BTreeMap::new();

        for builtin in builtin_contracts() {
            let key = (builtin.service_id.clone(), builtin.version);
            entries.insert(
                key,
                RegisteredVersion {
                    contract: builtin,
                    macro_source: None,
                    test_report: None,
                    approval: None,
                },
            );
        }

        if let Ok(services) = fs::read_dir(&root) {
            for svc_entry in services.flatten() {
                if !svc_entry.path().is_dir() {
                    continue;
                }
                if let Ok(versions) = fs::read_dir(svc_entry.path()) {
                    for ver_entry in versions.flatten() {
                        let ver_dir = ver_entry.path();
                        let contract_path = ver_dir.join("contract.json");
                        if !contract_path.is_file() {
                            continue;
                        }
                        let raw = fs::read_to_string(&contract_path)
                            .map_err(|e| RegistryError::Io(e.to_string()))?;
                        let contract: ServiceContract = serde_json::from_str(&raw)
                            .map_err(|e| RegistryError::Json(e.to_string()))?;
                        contract.validate().map_err(RegistryError::Contract)?;
                        let macro_source = fs::read_to_string(ver_dir.join("macro.py")).ok();
                        let test_report = fs::read_to_string(ver_dir.join("test_report.json"))
                            .ok()
                            .and_then(|s| serde_json::from_str(&s).ok());
                        let approval = fs::read_to_string(ver_dir.join("approval.json"))
                            .ok()
                            .and_then(|s| serde_json::from_str(&s).ok());
                        let key = (contract.service_id.clone(), contract.version);
                        entries.insert(
                            key,
                            RegisteredVersion {
                                contract,
                                macro_source,
                                test_report,
                                approval,
                            },
                        );
                    }
                }
            }
        }

        Ok(Self { root, entries })
    }

    fn version_dir(&self, id: &ServiceId, version: SemVer) -> PathBuf {
        self.root
            .join(id.as_str())
            .join(version.registry_dir_name())
    }

    fn persist(&self, entry: &RegisteredVersion) -> Result<(), RegistryError> {
        let dir = self.version_dir(&entry.contract.service_id, entry.contract.version);
        fs::create_dir_all(&dir).map_err(|e| RegistryError::Io(e.to_string()))?;
        let write = |name: &str, text: String| {
            replace_file(&dir.join(name), text.as_bytes())
                .map_err(|e| RegistryError::Io(e.to_string()))
        };
        let json = |e: serde_json::Error| RegistryError::Json(e.to_string());
        if let Some(src) = &entry.macro_source {
            write("macro.py", src.clone())?;
        }
        if let Some(report) = &entry.test_report {
            let text = serde_json::to_string_pretty(report).map_err(json)?;
            write("test_report.json", text)?;
        }
        if let Some(approval) = &entry.approval {
            let text = serde_json::to_string_pretty(approval).map_err(json)?;
            write("approval.json", text)?;
        }
        // The last one, for it says what the others must hold.
        let text = serde_json::to_string_pretty(&entry.contract).map_err(json)?;
        write("contract.json", text)
    }

    #[allow(clippy::too_many_arguments)]
    pub fn register_macro(
        &mut self,
        service_id: ServiceId,
        version: SemVer,
        title: String,
        description: Option<String>,
        capabilities: Vec<Capability>,
        input_schema: Value,
        output_schema: Value,
        entry_fn: String,
        source: String,
    ) -> Result<&RegisteredVersion, RegistryError> {
        let key = (service_id.clone(), version);
        if self.entries.contains_key(&key) {
            return Err(RegistryError::AlreadyExists {
                id: service_id,
                version,
            });
        }
        let hash = sha256_hex(source.as_bytes());
        let contract = ServiceContract {
            schema_version: SCHEMA_VERSION,
            service_id: service_id.clone(),
            version,
            title,
            description,
            target: ServiceTarget::Macro,
            execution: ExecutionMode::Sync,
            mutates_state: true,
            capabilities,
            input_schema,
            output_schema,
            lifecycle: LifecycleState::Draft,
            implementation: Implementation::Macro {
                runtime: MacroRuntime::Micropython,
                entry: entry_fn,
                source_sha256: Some(hash),
            },
        };
        contract.validate().map_err(RegistryError::Contract)?;
        let item = RegisteredVersion {
            contract,
            macro_source: Some(source),
            test_report: None,
            approval: None,
        };
        self.persist(&item)?;
        self.entries.insert(key.clone(), item);
        Ok(self.entries.get(&key).expect("just inserted"))
    }

    pub fn record_test(
        &mut self,
        id: &ServiceId,
        version: SemVer,
        actor: TransitionActor,
        report: TestReportSummary,
    ) -> Result<&RegisteredVersion, RegistryError> {
        let key = (id.clone(), version);
        let current = self
            .entries
            .get(&key)
            .ok_or_else(|| RegistryError::NotFound {
                id: id.clone(),
                version: Some(version),
            })?
            .contract
            .lifecycle;
        let next = if current == LifecycleState::Testing {
            LifecycleState::Testing
        } else {
            transition(current, LifecycleState::Testing, actor, None)
                .map_err(RegistryError::Transition)?
        };
        let updated = {
            let item = self.entries.get_mut(&key).unwrap();
            item.contract.lifecycle = next;
            item.test_report = Some(report);
            item.clone()
        };
        self.persist(&updated)?;
        Ok(self.entries.get(&key).unwrap())
    }

    pub fn promote_trial(
        &mut self,
        id: &ServiceId,
        version: SemVer,
        actor: TransitionActor,
    ) -> Result<&RegisteredVersion, RegistryError> {
        let key = (id.clone(), version);
        let item = self
            .entries
            .get(&key)
            .ok_or_else(|| RegistryError::NotFound {
                id: id.clone(),
                version: Some(version),
            })?;
        let next = transition(
            item.contract.lifecycle,
            LifecycleState::Trial,
            actor,
            item.test_report.as_ref(),
        )
        .map_err(RegistryError::Transition)?;
        let updated = {
            let entry = self.entries.get_mut(&key).unwrap();
            entry.contract.lifecycle = next;
            entry.clone()
        };
        self.persist(&updated)?;
        Ok(self.entries.get(&key).unwrap())
    }

    /// Promotes `Trial -> Published`. Enforces T-14 by requiring
    /// `TransitionActor::HumanLocal` and persisting `approval.json`.
    pub fn approve_published(
        &mut self,
        id: &ServiceId,
        version: SemVer,
        actor: TransitionActor,
        approved_by: String,
        approved_at_ms: u64,
        note: String,
    ) -> Result<&RegisteredVersion, RegistryError> {
        let key = (id.clone(), version);
        let item = self
            .entries
            .get(&key)
            .ok_or_else(|| RegistryError::NotFound {
                id: id.clone(),
                version: Some(version),
            })?;
        let next = transition(
            item.contract.lifecycle,
            LifecycleState::Published,
            actor,
            item.test_report.as_ref(),
        )
        .map_err(RegistryError::Transition)?;
        let expected_source = item
            .test_report
            .as_ref()
            .expect("verified by transition")
            .expected_source;
        let approval = ApprovalRecord {
            service_id: id.clone(),
            version,
            approved_by,
            approved_at_ms,
            expected_source,
            note,
        };
        let updated = {
            let entry = self.entries.get_mut(&key).unwrap();
            entry.contract.lifecycle = next;
            entry.approval = Some(approval);
            entry.clone()
        };
        self.persist(&updated)?;
        Ok(self.entries.get(&key).unwrap())
    }

    pub fn disable(
        &mut self,
        id: &ServiceId,
        version: SemVer,
        actor: TransitionActor,
    ) -> Result<&RegisteredVersion, RegistryError> {
        let key = (id.clone(), version);
        let current = self
            .entries
            .get(&key)
            .ok_or_else(|| RegistryError::NotFound {
                id: id.clone(),
                version: Some(version),
            })?
            .contract
            .lifecycle;
        let next = transition(current, LifecycleState::Disabled, actor, None)
            .map_err(RegistryError::Transition)?;
        let updated = {
            let entry = self.entries.get_mut(&key).unwrap();
            entry.contract.lifecycle = next;
            entry.clone()
        };
        self.persist(&updated)?;
        Ok(self.entries.get(&key).unwrap())
    }

    pub fn get(&self, id: &ServiceId, version: SemVer) -> Option<&RegisteredVersion> {
        self.entries.get(&(id.clone(), version))
    }

    /// Resolves a callable version of `id`.
    /// - When `version` is omitted, selects the highest `Published` version.
    /// - When `version` is specified, allows `Trial` only when `allow_trial == true`.
    pub fn resolve_callable(
        &self,
        id: &ServiceId,
        version: Option<SemVer>,
        allow_trial: bool,
    ) -> Result<&RegisteredVersion, RegistryError> {
        if let Some(ver) = version {
            let entry =
                self.entries
                    .get(&(id.clone(), ver))
                    .ok_or_else(|| RegistryError::NotFound {
                        id: id.clone(),
                        version: Some(ver),
                    })?;
            let ok = if allow_trial {
                entry.contract.lifecycle.is_callable_trial()
            } else {
                entry.contract.lifecycle.is_callable_default()
            };
            if !ok {
                return Err(RegistryError::NotCallable {
                    id: id.clone(),
                    state: entry.contract.lifecycle,
                });
            }
            return Ok(entry);
        }

        self.entries
            .iter()
            .filter(|((sid, _), entry)| sid == id && entry.contract.lifecycle.is_callable_default())
            .max_by_key(|((_, ver), _)| *ver)
            .map(|(_, entry)| entry)
            .ok_or_else(|| RegistryError::NotFound {
                id: id.clone(),
                version: None,
            })
    }

    pub fn search(
        &self,
        query: Option<&str>,
        lifecycle: Option<LifecycleState>,
    ) -> Vec<&RegisteredVersion> {
        let q = query.map(str::to_ascii_lowercase);
        self.entries
            .values()
            .filter(|entry| {
                if let Some(lc) = lifecycle {
                    if entry.contract.lifecycle != lc {
                        return false;
                    }
                }
                if let Some(ref needle) = q {
                    let id_match = entry
                        .contract
                        .service_id
                        .as_str()
                        .to_ascii_lowercase()
                        .contains(needle);
                    let title_match = entry.contract.title.to_ascii_lowercase().contains(needle);
                    return id_match || title_match;
                }
                true
            })
            .collect()
    }
}
