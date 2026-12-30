//! The hub that stays: one for each environment, found and started by the
//! commands that need it.
//!
//! `<env>/run/hub.lock` is locked as long as a process has the environment, which
//! the operating system ends with the process. `hub.json` says where the hub
//! listens and has the token for clients, `operator.token` that for a person, who
//! alone can approve. Programs of `host.build` can read neither.

use std::ffi::OsStr;
use std::fmt;
use std::fs::{self, File, OpenOptions, TryLockError};
use std::io::{Read, Write};
use std::net::{SocketAddr, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use serde_json::{json, Value};

use crate::hub::Hub;
use crate::jobs::lock;
use crate::ui;

/// Of what clients and the hub say to each other.
const PROTOCOL: u64 = 1;
const VERSION: &str = env!("CARGO_PKG_VERSION");
/// How a hub ends that finds another one in its place.
pub const TAKEN: u8 = 3;
/// How long a hub stays that nobody needs, if it was started for a command.
const IDLE_SECONDS: u64 = 600;
const START_LIMIT: Duration = Duration::from_secs(20);
const STOP_LIMIT: Duration = Duration::from_secs(20);
const CONNECT_LIMIT: Duration = Duration::from_secs(2);
const TICK: Duration = Duration::from_millis(30);

/// What a command was told, and a hub that it starts must know too.
#[derive(Clone)]
pub struct Options {
    pub env_dir: PathBuf,
    pub xnr: PathBuf,
    pub mpy: PathBuf,
    pub runner: PathBuf,
}

impl Options {
    fn run(&self, name: &str) -> PathBuf {
        self.env_dir.join("run").join(name)
    }

    fn log(&self) -> PathBuf {
        self.env_dir.join("logs").join("hub.log")
    }
}

/// The right to an environment, which one process has at a time.
pub struct EnvLock(#[allow(dead_code)] File);

impl EnvLock {
    /// `None` if another process has it.
    pub fn take(options: &Options) -> Result<Option<Self>, String> {
        // Not to leave a folder where there is no environment.
        if !options.env_dir.join("env.yaml").is_file() {
            return Err(format!(
                "no env.yaml in {}; `demo-init` makes an environment to try",
                options.env_dir.display()
            ));
        }
        let path = options.run("hub.lock");
        let failed = |e: std::io::Error| format!("{}: {e}", path.display());
        fs::create_dir_all(options.run("")).map_err(failed)?;
        let file = OpenOptions::new()
            .create(true)
            .truncate(false)
            .write(true)
            .open(&path)
            .map_err(failed)?;
        match file.try_lock() {
            Ok(()) => Ok(Some(Self(file))),
            Err(TryLockError::WouldBlock) => Ok(None),
            Err(TryLockError::Error(e)) => Err(failed(e)),
        }
    }

    /// The same, but waits a little for another short command.
    pub fn take_soon(options: &Options) -> Result<Self, String> {
        let deadline = Instant::now() + CONNECT_LIMIT;
        loop {
            if let Some(taken) = Self::take(options)? {
                return Ok(taken);
            }
            if Instant::now() >= deadline {
                return Err(
                    "a hub already has this environment; leave out --standalone to use it, or end it with `stop`"
                        .into(),
                );
            }
            thread::sleep(TICK);
        }
    }
}

/// Writes a file that is either there with all of its text or not at all.
fn write_private(path: &Path, text: &str) -> Result<(), String> {
    let part = path.with_extension("part");
    let _ = fs::remove_file(&part);
    let mut file = xnr_sandbox::create_private(&part).map_err(|e| e.to_string())?;
    file.write_all(text.as_bytes())
        .and_then(|()| file.sync_all())
        .map_err(|e| format!("{}: {e}", part.display()))?;
    drop(file);
    fs::rename(&part, path).map_err(|e| format!("{}: {e}", path.display()))
}

pub struct ServeOptions {
    pub port: u16,
    /// Ends when nobody needed it for so long.
    pub idle: Option<Duration>,
    /// Started for a command, so there is nobody to read what it prints.
    pub background: bool,
}

/// Is the hub until it is stopped. The code is that for the process.
pub fn serve(
    options: &Options,
    how: &ServeOptions,
    open: impl FnOnce() -> Result<Arc<Hub>, String>,
) -> u8 {
    match serve_until_over(options, how, open) {
        Ok(code) => code,
        Err(why) => {
            if how.background {
                let log = OpenOptions::new()
                    .create(true)
                    .append(true)
                    .open(options.log());
                let _ = log.and_then(|mut log| writeln!(log, "{why}"));
            } else {
                eprintln!("xnr-hub serve: {why}");
            }
            1
        }
    }
}

fn serve_until_over(
    options: &Options,
    how: &ServeOptions,
    open: impl FnOnce() -> Result<Arc<Hub>, String>,
) -> Result<u8, String> {
    let Some(_lock) = EnvLock::take(options)? else {
        if !how.background {
            eprintln!("xnr-hub serve: a hub already has this environment");
        }
        return Ok(TAKEN);
    };
    let (place, operator) = (options.run("hub.json"), options.run("operator.token"));
    // They are of a hub that did not end well.
    let _ = fs::remove_file(&place);
    let _ = fs::remove_file(&operator);

    let hub = open()?;
    let server = ui::Server::bind(&hub, how.port, true)?;
    write_private(&operator, server.operator_token())?;
    let about = json!({
        "version": VERSION,
        "protocol": PROTOCOL,
        "pid": std::process::id(),
        "port": server.port(),
        "client_token": server.client_token(),
    });
    write_private(&place, &about.to_string())?;
    if !how.background {
        println!("XNR_HUB_PORT={}", server.port());
        println!("The hub is running. `xnr-hub ui` shows its page, `xnr-hub stop` ends it.");
        let _ = std::io::stdout().flush();
    }
    server.serve(how.idle);
    // Nobody shall come any more.
    let _ = fs::remove_file(&place);
    let _ = fs::remove_file(&operator);
    hub.shutdown();
    Ok(0)
}

/// For whom a command speaks.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Role {
    Client,
    Operator,
}

#[derive(Debug)]
pub enum LinkError {
    /// The hub is not there (any more), and has not done what was asked.
    Gone(String),
    Failed(String),
}

impl fmt::Display for LinkError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Gone(why) | Self::Failed(why) => f.write_str(why),
        }
    }
}

/// The way to a hub that runs.
#[derive(Clone)]
pub struct Link {
    pub port: u16,
    pub token: String,
}

impl Link {
    fn send(&self, method: &str, path: &str, body: Option<&Value>) -> Result<Value, LinkError> {
        let address = SocketAddr::from(([127, 0, 0, 1], self.port));
        let mut stream = TcpStream::connect_timeout(&address, CONNECT_LIMIT)
            .map_err(|e| LinkError::Gone(format!("the hub is not there: {e}")))?;
        let lost = |e: std::io::Error| LinkError::Failed(format!("the hub ended meanwhile: {e}"));
        let body = body.map(Value::to_string).unwrap_or_default();
        let head = format!(
            "{method} {path} HTTP/1.1\r\nHost: 127.0.0.1:{}\r\nX-XNR-Token: {}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
            self.port,
            self.token,
            body.len()
        );
        // No limit for the answer: how long a call may take is up to the hub.
        stream.write_all(head.as_bytes()).map_err(lost)?;
        stream.write_all(body.as_bytes()).map_err(lost)?;
        let mut answer = Vec::new();
        stream.read_to_end(&mut answer).map_err(lost)?;
        let answer = String::from_utf8_lossy(&answer);
        let parts = answer.split_once("\r\n\r\n");
        let status = answer.split(' ').nth(1).and_then(|code| code.parse().ok());
        let (Some((_, body)), Some(status)) = (parts, status) else {
            return Err(LinkError::Failed("the hub ended meanwhile".into()));
        };
        let body: Value = serde_json::from_str(body)
            .map_err(|_| LinkError::Failed("the hub sent no JSON".into()))?;
        match status {
            200u16 => Ok(body),
            // Another one has the port now.
            403 if body["error"].as_str() == Some(ui::WRONG_TOKEN) => {
                Err(LinkError::Gone(ui::WRONG_TOKEN.into()))
            }
            _ => Err(LinkError::Failed(
                body["error"].as_str().unwrap_or("the hub refused").into(),
            )),
        }
    }

    pub fn get(&self, path: &str) -> Result<Value, LinkError> {
        self.send("GET", path, None)
    }

    pub fn post(&self, path: &str, body: &Value) -> Result<Value, LinkError> {
        self.send("POST", path, Some(body))
    }
}

/// A hub that was found.
pub struct Found {
    pub link: Link,
    /// What `hub.json` says, but for the token.
    pub about: Value,
}

/// The hub of the environment, if one runs.
pub fn find(options: &Options, role: Role) -> Option<Found> {
    let about = fs::read_to_string(options.run("hub.json")).ok()?;
    let mut about: Value = serde_json::from_str(&about).ok()?;
    let token = about.as_object_mut()?.remove("client_token")?;
    let token = match role {
        Role::Client => token.as_str()?.to_string(),
        Role::Operator => fs::read_to_string(options.run("operator.token")).ok()?,
    };
    let link = Link {
        port: u16::try_from(about["port"].as_u64()?).ok()?,
        token,
    };
    let now = link.get("/api/hub").ok()?;
    // The file can be an old one, and the port that of another environment.
    (now["pid"] == about["pid"]).then_some(Found { link, about })
}

fn fits(found: Found) -> Result<Link, String> {
    if found.about["version"] == VERSION && found.about["protocol"] == PROTOCOL {
        return Ok(found.link);
    }
    Err(format!(
        "the hub that runs is version {}, and this is {VERSION}; end it with `xnr-hub stop`",
        found.about["version"].as_str().unwrap_or("?")
    ))
}

/// The hub that runs, but only one of this version.
pub fn find_fitting(options: &Options, role: Role) -> Result<Option<Link>, String> {
    find(options, role).map(fits).transpose()
}

/// The hub that runs, or a new one.
pub fn find_or_start(options: &Options, role: Role, port: u16) -> Result<Link, String> {
    let deadline = Instant::now() + START_LIMIT;
    let mut started: Option<xnr_sandbox::Detached> = None;
    loop {
        if let Some(link) = find_fitting(options, role)? {
            if started.is_some_and(|hub| hub.tied() && hub.exit_code().is_none()) {
                eprintln!(
                    "xnr-hub: the program that started this command does not let the hub leave it, so the hub ends with that; to keep it, run `xnr-hub --env {} serve` in a terminal",
                    options.env_dir.display()
                );
            }
            return Ok(link);
        }
        if Instant::now() >= deadline {
            return Err(format!(
                "the hub does not answer; see {}",
                options.log().display()
            ));
        }
        match started.as_ref().map(xnr_sandbox::Detached::exit_code) {
            None => {
                // Errors that a hub would have too are told here, at once.
                drop(EnvLock::take(options)?);
                started = Some(start(options, port)?);
            }
            Some(None) => {}
            // Another one was quicker, or is about to end.
            Some(Some(code)) if code == u32::from(TAKEN) => {
                thread::sleep(TICK * 10);
                if find(options, role).is_none() {
                    started = None;
                }
            }
            Some(Some(_)) => {
                let log = fs::read_to_string(options.log()).unwrap_or_default();
                let why = log.lines().last().unwrap_or("no reason is known");
                return Err(format!("the hub did not start: {why}"));
            }
        }
        thread::sleep(TICK);
    }
}

fn start(options: &Options, port: u16) -> Result<xnr_sandbox::Detached, String> {
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let _ = fs::create_dir_all(options.env_dir.join("logs"));
    let (port, idle) = (port.to_string(), IDLE_SECONDS.to_string());
    let args: Vec<&OsStr> = vec![
        "--env".as_ref(),
        options.env_dir.as_ref(),
        "--xnr".as_ref(),
        options.xnr.as_ref(),
        "--mpy".as_ref(),
        options.mpy.as_ref(),
        "--runner".as_ref(),
        options.runner.as_ref(),
        "serve".as_ref(),
        "--background".as_ref(),
        "--port".as_ref(),
        port.as_ref(),
        "--idle-exit".as_ref(),
        idle.as_ref(),
    ];
    xnr_sandbox::spawn_detached(&exe, &args, &options.env_dir).map_err(|e| e.to_string())
}

/// Ends the hub that runs, which first saves its VMs. Says whether there was one.
pub fn stop(options: &Options, force: bool) -> Result<bool, String> {
    let Some(found) = find(options, Role::Operator) else {
        return match EnvLock::take(options)? {
            Some(_) => Ok(false),
            None => Err("a process has this environment, but it is no hub that answers: a `--standalone` one, or one that starts or ends just now".into()),
        };
    };
    found
        .link
        .post("/api/shutdown", &json!({"force": force}))
        .map_err(|e| e.to_string())?;
    let deadline = Instant::now() + STOP_LIMIT;
    while EnvLock::take(options)?.is_none() {
        if Instant::now() >= deadline {
            return Err(format!(
                "the hub does not end (process {})",
                found.about["pid"]
            ));
        }
        thread::sleep(TICK);
    }
    Ok(true)
}

/// A hub for a client that stays longer than one call: when the hub has ended
/// meanwhile, the next call starts a new one.
pub struct Remote {
    options: Options,
    link: Mutex<Link>,
}

impl Remote {
    pub fn connect(options: &Options) -> Result<Self, String> {
        let link = find_or_start(options, Role::Client, 0)?;
        Ok(Self {
            options: options.clone(),
            link: Mutex::new(link),
        })
    }

    pub fn request(&self, path: &str, body: Option<&Value>) -> Result<Value, String> {
        let ask = |link: &Link| match body {
            Some(body) => link.post(path, body),
            None => link.get(path),
        };
        let link = lock(&self.link).clone();
        match ask(&link) {
            Err(LinkError::Gone(_)) => {}
            other => return other.map_err(|e| e.to_string()),
        }
        let link = {
            let mut now = lock(&self.link);
            // Unless another call has found the new one already.
            if now.token == link.token {
                *now = find_or_start(&self.options, Role::Client, 0)?;
            }
            now.clone()
        };
        ask(&link).map_err(|e| e.to_string())
    }
    /// Asks the hub that runs, and never starts one: to wait for news is no reason
    /// for a hub to be there. `None` if it gives no answer.
    pub fn listen(&self, path: &str) -> Option<Value> {
        let link = lock(&self.link).clone();
        match link.get(path) {
            Ok(body) => Some(body),
            Err(LinkError::Failed(_)) => None,
            Err(LinkError::Gone(_)) => {
                let new = find_fitting(&self.options, Role::Client).ok()??;
                let mut now = lock(&self.link);
                if now.token == link.token {
                    *now = new;
                }
                None
            }
        }
    }
}
