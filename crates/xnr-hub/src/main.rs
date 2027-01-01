//! `xnr-hub`: Single-host service router, fixed canonical MCP gateway, and
//! local human CLI (including `xnr-hub approve` for T-14).
//!
//! `serve` is the hub that stays. The other commands go to it; those that need
//! one start it if there is none.

mod act;
mod arcl;
mod autosave;
mod bus;
mod daemon;
mod demo;
mod events;
mod hub;
mod jobs;
mod mcp;
mod recordings;
mod software;
mod stage;
mod ui;
mod vm_actor;
mod vm_client;

use std::env;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::Arc;
use std::time::Duration;

use serde_json::{json, Map, Value};
use xnr_platform::{AuditActor, AuditActorKind, CorrelationId, MpyConfig, SemVer, ServiceId};

use crate::daemon::{EnvLock, Options, Role, ServeOptions};
use crate::hub::{Caller, Hub};
use crate::vm_client::default_xnr_exe;

const USAGE: &str = "usage: xnr-hub --env DIR [--standalone] [--xnr PATH] [--mpy PATH] [--runner PATH] COMMAND

  demo-init                       make an environment to try
  serve [--port N] [--idle-exit SECONDS]
                                  be the hub, until `stop`
  status                          the hub that runs, its VMs and jobs
  stop [--force]                  save the VMs and end the hub; with --force also when
                                  one is busy or can not be saved, and nothing is saved
  mcp                             MCP server on stdio
  ui [--port N]                   print the address of the page for a person
  search [--query Q]
  describe SERVICE_ID [--version V]
  call SERVICE_ID [--version V] [--trial] [--detach] [--args JSON]
  software list                   what there is to make a VM for
  software add IMAGE [--program P] [--title T] [--name ID]
                                  copy a disk image (.xdf, .2hd, .hdf, .hds) there
  software remove ID              take it out of the list; VMs keep their copies
  job status|wait|cancel JOB_ID [--seconds N]
  approve SERVICE_ID VERSION [--by NAME] [--note TEXT]
  disable SERVICE_ID VERSION

`mcp`, `ui`, `call` and `job` use one hub for each environment, and start it if none runs, so VMs stay and all of them see the same ones. With --standalone, `mcp`, `ui` and `call` are a hub of their own, and its VMs end with the command.";

enum Failure {
    /// The command line is wrong.
    Usage(String),
    Failed(String),
}

impl From<String> for Failure {
    fn from(why: String) -> Self {
        Self::Failed(why)
    }
}

fn usage(why: impl Into<String>) -> Failure {
    Failure::Usage(why.into())
}

/// The words of a command: values in order, and options by name.
struct Words {
    values: std::vec::IntoIter<String>,
    options: Map<String, Value>,
}

impl Words {
    /// `flags` stand alone, and a value follows each of `named`.
    fn parse(words: Vec<String>, flags: &[&str], named: &[&str]) -> Result<Self, Failure> {
        let (mut values, mut options) = (Vec::new(), Map::new());
        let mut words = words.into_iter();
        while let Some(word) = words.next() {
            let Some(name) = word.strip_prefix("--") else {
                values.push(word);
                continue;
            };
            let value = if flags.contains(&name) {
                true.into()
            } else if named.contains(&name) {
                words
                    .next()
                    .ok_or_else(|| usage(format!("--{name} needs a value")))?
                    .into()
            } else {
                return Err(usage(format!("unknown option --{name}")));
            };
            options.insert(name.into(), value);
        }
        Ok(Self {
            values: values.into_iter(),
            options,
        })
    }

    fn value(&mut self, what: &str) -> Result<String, Failure> {
        self.values
            .next()
            .ok_or_else(|| usage(format!("{what} is missing")))
    }

    fn end(mut self) -> Result<(), Failure> {
        match self.values.next() {
            Some(word) => Err(usage(format!("`{word}` is too much"))),
            None => Ok(()),
        }
    }

    fn has(&self, flag: &str) -> bool {
        self.options.contains_key(flag)
    }

    fn text(&self, name: &str) -> Option<&str> {
        self.options.get(name).and_then(Value::as_str)
    }

    fn number<T: std::str::FromStr>(&self, name: &str) -> Result<Option<T>, Failure> {
        self.text(name)
            .map(|text| {
                text.parse()
                    .map_err(|_| usage(format!("--{name} must be a number")))
            })
            .transpose()
    }
}

struct App {
    options: Options,
    standalone: bool,
}

fn main() -> ExitCode {
    match run() {
        Ok(code) => code,
        Err(Failure::Usage(why)) => {
            eprintln!("xnr-hub: {why}\n{USAGE}");
            ExitCode::from(2)
        }
        Err(Failure::Failed(why)) => {
            eprintln!("xnr-hub: {why}");
            ExitCode::FAILURE
        }
    }
}

/// A path that means the same in another folder. A bare name is looked for in
/// `PATH` and stays as it is.
fn settled(path: PathBuf) -> PathBuf {
    if path.parent().is_some_and(|dir| dir != Path::new("")) || path.exists() {
        std::path::absolute(&path).unwrap_or(path)
    } else {
        path
    }
}

fn run() -> Result<ExitCode, Failure> {
    let mut args = env::args().skip(1);
    let cwd = env::current_dir().unwrap_or_else(|_| PathBuf::from("."));
    let mpy = MpyConfig::from_repo_root(&cwd);
    let mut options = Options {
        env_dir: PathBuf::new(),
        xnr: default_xnr_exe(),
        mpy: mpy.executable,
        runner: mpy.runner_script,
    };
    let mut standalone = false;
    let command = loop {
        let arg = args.next().ok_or_else(|| usage("a command is required"))?;
        let path = match arg.as_str() {
            "--standalone" => {
                standalone = true;
                continue;
            }
            "--env" => &mut options.env_dir,
            "--xnr" => &mut options.xnr,
            "--mpy" => &mut options.mpy,
            "--runner" => &mut options.runner,
            option if option.starts_with("--") => {
                return Err(usage(format!("unknown option {option}")))
            }
            _ => break arg,
        };
        *path = args
            .next()
            .ok_or_else(|| usage(format!("{arg} needs a value")))?
            .into();
    };
    if options.env_dir.as_os_str().is_empty() {
        return Err(usage("--env DIR is required"));
    }
    for path in [
        &mut options.env_dir,
        &mut options.xnr,
        &mut options.mpy,
        &mut options.runner,
    ] {
        *path = settled(std::mem::take(path));
    }
    let app = App {
        options,
        standalone,
    };
    app.command(&command, args.collect())
}

impl App {
    fn open(&self) -> Result<Arc<Hub>, String> {
        let options = &self.options;
        let mpy = MpyConfig {
            executable: options.mpy.clone(),
            runner_script: options.runner.clone(),
            default_timeout: Duration::from_secs(15),
        };
        Hub::open(&options.env_dir, options.xnr.clone(), mpy)
    }

    /// A hub in this process, for what is done with it.
    fn here<T>(&self, what: impl FnOnce(&Arc<Hub>) -> Result<T, String>) -> Result<T, String> {
        let _lock = EnvLock::take_soon(&self.options)?;
        let hub = self.open()?;
        let result = what(&hub);
        hub.shutdown();
        result
    }

    /// Calls a tool as a command. `start` says whether that needs a hub that
    /// stays, for what the call leaves there.
    fn tool(&self, start: bool, name: &str, arguments: Value) -> Result<Value, String> {
        let options = &self.options;
        let link = if self.standalone {
            None
        } else if start {
            Some(daemon::find_or_start(options, Role::Client, 0)?)
        } else {
            daemon::find_fitting(options, Role::Client)?
        };
        let corr = CorrelationId::new("cli-call").expect("valid correlation_id");
        let Some(link) = link else {
            return self.here(|hub| {
                let caller = Caller::new(AuditActorKind::HumanCli, "human-cli", corr);
                mcp::Calls::default().run(hub, &caller, "cli", name, arguments)
            });
        };
        let body = json!({
            "as": "cli", "correlation_id": corr, "name": name, "arguments": arguments
        });
        link.post("/api/tool", &body)
            .map(|mut answer| answer["result"].take())
            .map_err(|e| e.to_string())
    }

    /// What only a person may do: at the hub that runs, or else here.
    fn as_person(
        &self,
        path: &str,
        body: &Value,
        here: impl FnOnce(&Arc<Hub>) -> Result<Value, String>,
    ) -> Result<Value, String> {
        if self.standalone {
            return self.here(here);
        }
        match daemon::find_fitting(&self.options, Role::Operator)? {
            Some(link) => link.post(path, body).map_err(|e| e.to_string()),
            None => self.here(here),
        }
    }

    fn command(&self, command: &str, words: Vec<String>) -> Result<ExitCode, Failure> {
        let options = &self.options;
        let only_there = ["serve", "status", "stop", "job"];
        if self.standalone && only_there.contains(&command) {
            return Err(usage(format!("`{command}` does not go with --standalone")));
        }
        let answer = match command {
            "demo-init" => {
                Words::parse(words, &[], &[])?.end()?;
                demo::init_demo_env(&options.env_dir)?;
                let env = options.env_dir.display();
                println!("Initialized demo environment at {env}");
                println!("Next: xnr-hub --env {env} ui");
                return Ok(ExitCode::SUCCESS);
            }
            "serve" => {
                let words = Words::parse(words, &["background"], &["port", "idle-exit"])?;
                let idle = words.number("idle-exit")?.filter(|seconds| *seconds != 0);
                let how = ServeOptions {
                    port: words.number("port")?.unwrap_or(0),
                    idle: idle.map(Duration::from_secs),
                    background: words.has("background"),
                };
                words.end()?;
                let code = daemon::serve(options, &how, || self.open());
                return Ok(ExitCode::from(code));
            }
            "status" => {
                Words::parse(words, &[], &[])?.end()?;
                match daemon::find(options, Role::Client) {
                    Some(found) => {
                        let mut now = found.link.get("/api/hub").map_err(|e| e.to_string())?;
                        now["running"] = true.into();
                        now
                    }
                    None => json!({"running": false}),
                }
            }
            "stop" => {
                let words = Words::parse(words, &["force"], &[])?;
                let force = words.has("force");
                words.end()?;
                json!({"stopped": daemon::stop(options, force)?})
            }
            "mcp" => {
                Words::parse(words, &[], &[])?.end()?;
                if self.standalone {
                    self.here(|hub| {
                        let hub = Arc::clone(hub);
                        mcp::serve_stdio(mcp::Backend::Here(hub, mcp::Calls::default()))
                    })?;
                } else {
                    let remote = daemon::Remote::connect(options)?;
                    mcp::serve_stdio(mcp::Backend::There(remote))?;
                }
                return Ok(ExitCode::SUCCESS);
            }
            "ui" => {
                let words = Words::parse(words, &[], &["port"])?;
                let port: Option<u16> = words.number("port")?;
                words.end()?;
                if self.standalone {
                    self.here(|hub| {
                        let server = ui::Server::bind(hub, port.unwrap_or(0), false)?;
                        tell_page(server.port(), server.operator_token());
                        server.serve(None);
                        Ok(())
                    })?;
                } else {
                    let link = daemon::find_or_start(options, Role::Operator, port.unwrap_or(0))?;
                    if port.is_some_and(|port| port != 0 && port != link.port) {
                        eprintln!("xnr-hub: the hub that runs has port {} already", link.port);
                    }
                    tell_page(link.port, &link.token);
                }
                return Ok(ExitCode::SUCCESS);
            }
            "search" => {
                let words = Words::parse(words, &[], &["query"])?;
                let arguments = pick(&words, &["query"]);
                words.end()?;
                self.tool(false, "service.search", arguments)?
            }
            "describe" => {
                let mut words = Words::parse(words, &[], &["version"])?;
                let mut arguments = pick(&words, &["version"]);
                arguments["service_id"] = words.value("SERVICE_ID")?.into();
                words.end()?;
                self.tool(false, "service.describe", arguments)?
            }
            "call" => {
                let mut words = Words::parse(words, &["trial", "detach"], &["version", "args"])?;
                let mut arguments = pick(&words, &["version", "detach"]);
                arguments["service_id"] = words.value("SERVICE_ID")?.into();
                if words.has("trial") {
                    arguments["allow_trial"] = true.into();
                }
                if let Some(text) = words.text("args") {
                    arguments["arguments"] = serde_json::from_str(text)
                        .map_err(|e| usage(format!("invalid --args JSON: {e}")))?;
                }
                if self.standalone && words.has("detach") {
                    return Err(usage(
                        "--detach needs a hub that stays, so not --standalone",
                    ));
                }
                words.end()?;
                self.tool(true, "service.call", arguments)?
            }
            "job" => {
                let mut words = Words::parse(words, &[], &["seconds"])?;
                let what = words.value("status, wait or cancel")?;
                if !["status", "wait", "cancel"].contains(&what.as_str()) {
                    return Err(usage(format!("unknown job command `{what}`")));
                }
                let mut arguments = json!({"job_id": words.value("JOB_ID")?});
                if let Some(seconds) = words.number::<f64>("seconds")? {
                    arguments["timeout"] = json!({"clock": "real", "seconds": seconds});
                }
                words.end()?;
                // Jobs end with their hub, so a new one would know none.
                if daemon::find_fitting(options, Role::Client)?.is_none() {
                    return Err(Failure::Failed("no hub runs, so there are no jobs".into()));
                }
                self.tool(true, &format!("job.{what}"), arguments)?
            }
            "software" => self.software(words)?,
            "approve" => {
                let mut words = Words::parse(words, &[], &["by", "note"])?;
                let (service_id, version) = which(&mut words)?;
                let by = words.text("by").unwrap_or("operator").to_string();
                let note = words.text("note").unwrap_or_default().to_string();
                words.end()?;
                let body = json!({
                    "service_id": service_id, "version": version, "approved_by": by, "note": note
                });
                self.as_person("/api/approve", &body, |hub| {
                    hub.approve_published(&service_id, version, by, note)
                })?
            }
            "disable" => {
                let mut words = Words::parse(words, &[], &[])?;
                let (service_id, version) = which(&mut words)?;
                words.end()?;
                let body = json!({"service_id": service_id, "version": version});
                self.as_person("/api/disable", &body, |hub| {
                    let actor = AuditActor {
                        kind: AuditActorKind::HumanCli,
                        id: "human-cli".into(),
                    };
                    hub.handle_macro_disable(&actor, body.clone())
                })?
            }
            other => return Err(usage(format!("unknown command `{other}`"))),
        };
        println!("{answer}");
        Ok(ExitCode::SUCCESS)
    }
}

impl App {
    fn software(&self, words: Vec<String>) -> Result<Value, Failure> {
        let mut words = Words::parse(words, &[], &["program", "title", "name"])?;
        let what = words.value("list, add or remove")?;
        let (path, body) = match what.as_str() {
            "list" => {
                words.end()?;
                let body = json!({"service_id": "software.list"});
                return Ok(self.tool(false, "service.call", body)?);
            }
            "add" => {
                let mut body = pick(&words, &["program", "title"]);
                if let Some(id) = words.text("name") {
                    body["id"] = id.into();
                }
                let image = PathBuf::from(words.value("IMAGE")?);
                // The hub that runs has another folder.
                let image = std::path::absolute(&image).unwrap_or(image);
                let image = image.to_str().ok_or_else(|| usage("IMAGE is no text"))?;
                body["path"] = image.into();
                ("/api/software/add", body)
            }
            "remove" => (
                "/api/software/remove",
                json!({"id": words.value("the ID of the software")?}),
            ),
            other => return Err(usage(format!("unknown software command `{other}`"))),
        };
        words.end()?;
        let done = self.as_person(path, &body, |hub| {
            let actor = AuditActor {
                kind: AuditActorKind::HumanCli,
                id: "human-cli".into(),
            };
            if what == "add" {
                hub.add_software(&actor, &body)
            } else {
                hub.remove_software(&actor, &body)
            }
        })?;
        Ok(done)
    }
}

fn tell_page(port: u16, token: &str) {
    use std::io::Write;
    println!("XNR_HUB_UI_URL=http://127.0.0.1:{port}/#token={token}");
    let _ = std::io::stdout().flush();
}

/// The given ones of the options, as arguments of a tool.
fn pick(words: &Words, names: &[&str]) -> Value {
    let given = names.iter().filter_map(|name| {
        let value = words.options.get(*name)?;
        Some((name.to_string(), value.clone()))
    });
    Value::Object(given.collect())
}

fn which(words: &mut Words) -> Result<(ServiceId, SemVer), Failure> {
    let service_id =
        ServiceId::new(words.value("SERVICE_ID")?).map_err(|e| usage(e.to_string()))?;
    let version = SemVer::parse(&words.value("VERSION")?).map_err(|e| usage(e.to_string()))?;
    Ok((service_id, version))
}
