//! `--trace FILE`: the calls of the guest, written down as the run goes on
//! (OBS-002). The lines are those of `spec/observe/calls.schema.json`.

use std::cell::RefCell;
use std::fs::File;
use std::io::{self, BufWriter, Write};
use std::process::ExitCode;
use std::rc::Rc;
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;

use xnr_kernel::{Reply, RunError, ScriptEnd, Watcher};
use xnr_observe::CallLog;

use crate::describe;
use crate::shell::{reason, why};

/// Megabytes of a log when nobody says how many.
const LIMIT: u64 = 64;
const MOST: u64 = 1 << 20;

/// A line is in the file after this long at most. Who looks for the call a
/// program hangs in ends the command from outside.
const FLUSH: Duration = Duration::from_millis(100);

/// The file, and a thread that does not let anything stay behind. The thread
/// ends when this is gone.
struct Out(Arc<Mutex<BufWriter<File>>>);

impl Out {
    fn new(file: File) -> Self {
        let out = Arc::new(Mutex::new(BufWriter::with_capacity(1 << 16, file)));
        let same = Arc::downgrade(&out);
        thread::spawn(move || loop {
            thread::sleep(FLUSH);
            let Some(out) = same.upgrade() else { return };
            // What failed stays in the buffer, and fails again for the log.
            let _ = out.lock().unwrap().flush();
        });
        Self(out)
    }
}

impl Write for Out {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        self.0.lock().unwrap().write(bytes)
    }

    fn write_all(&mut self, bytes: &[u8]) -> io::Result<()> {
        self.0.lock().unwrap().write_all(bytes)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.0.lock().unwrap().flush()
    }
}

/// What the options say.
#[derive(Default)]
pub struct Wanted {
    file: Option<String>,
    run_id: Option<String>,
    limit: Option<u64>,
    timed: bool,
}

impl Wanted {
    /// Whether this is an option of the log that has no value.
    pub fn takes(&mut self, flag: &str) -> bool {
        let is_it = flag == "--trace-time";
        self.timed |= is_it;
        is_it
    }

    /// Whether this is an option of the log that has one.
    pub fn takes_with(&mut self, flag: &str, value: &str) -> Result<bool, String> {
        match flag {
            "--trace" => self.file = Some(value.to_string()),
            "--trace-id" => self.run_id = Some(value.to_string()),
            "--trace-limit" => {
                let limit = value.parse().ok().filter(|limit| *limit <= MOST);
                self.limit = Some(
                    limit.ok_or("--trace-limit takes a number of megabytes, 1048576 at most")?,
                );
            }
            _ => return Ok(false),
        }
        Ok(true)
    }

    pub fn is_wanted(&self) -> bool {
        self.file.is_some() || self.run_id.is_some() || self.limit.is_some() || self.timed
    }

    /// Makes the file, which must not be there.
    pub fn open(self) -> Result<Trace, String> {
        let Some(path) = &self.file else {
            if self.is_wanted() {
                return Err("--trace-id, --trace-limit and --trace-time need --trace".to_string());
            }
            return Ok(Trace::default());
        };
        // Before the file is there.
        let run_id = self.run_id.as_deref().unwrap_or("run");
        let bytes = self.limit.unwrap_or(LIMIT) << 20;
        CallLog::new(run_id, bytes, io::sink())
            .map_err(|_| "--trace-id takes a name without \\ / and :")?;
        let file = File::create_new(path).map_err(|error| match error.kind() {
            io::ErrorKind::AlreadyExists => "the file for --trace is there already",
            _ => "the file for --trace could not be made",
        })?;
        let log = CallLog::new(run_id, bytes, Out::new(file)).ok();
        Ok(Trace {
            log: Rc::new(RefCell::new(log)),
            timed: self.timed,
        })
    }
}

/// The log of a command, or none.
#[derive(Default, Clone)]
pub struct Trace {
    log: Rc<RefCell<Option<CallLog<Out>>>>,
    timed: bool,
}

impl Trace {
    /// For the machine.
    pub fn watcher(&self) -> Option<(Watcher, bool)> {
        self.log.borrow().as_ref()?;
        let log = Rc::clone(&self.log);
        let tell: Watcher = Box::new(move |what| {
            if let Some(log) = log.borrow_mut().as_mut() {
                log.happened(what);
            }
        });
        Some((tell, self.timed))
    }

    /// The host has started a program that is not on a drive.
    pub fn program(&self, name: &str) {
        if let Some(log) = self.log.borrow_mut().as_mut() {
            log.happened(&xnr_kernel::Happening::Program(name));
        }
    }

    pub fn end(&self, status: &str, message: &str) {
        if let Some(log) = self.log.borrow_mut().as_mut() {
            log.end(status, message);
        }
    }

    pub fn exited(&self, code: i32) {
        self.end("exited", &why(&ScriptEnd::Exited(code)));
    }

    pub fn stopped(&self, error: &RunError) {
        let (status, _, message) = describe(error);
        self.end(status, &message);
    }

    /// What became of a line of the shell. Its own commands are no programs.
    pub fn reply(&self, reply: &Reply) {
        match reply {
            Reply::Ran { exit_code, .. } => self.exited(*exit_code),
            Reply::Refused(code) => self.end("refused", reason(*code)),
            Reply::Stopped(error) => self.stopped(error),
            Reply::Text(_) | Reply::Leave(_) => {}
        }
    }

    /// How a script or a game ended; `None` when it did not end by itself.
    pub fn script_end(&self, end: Option<&ScriptEnd>, otherwise: (&str, &str)) {
        match end {
            Some(ScriptEnd::Exited(code)) => self.exited(*code),
            Some(ScriptEnd::Refused(code)) => self.end("refused", reason(*code)),
            Some(ScriptEnd::Stopped(error)) => self.stopped(error),
            None => self.end(otherwise.0, otherwise.1),
        }
    }

    /// The end of the command: `code`, unless the log could not be written.
    pub fn finish(&self, code: ExitCode) -> ExitCode {
        let Some(log) = self.log.borrow_mut().take() else {
            return code;
        };
        match log.finish() {
            Ok(0) => code,
            Ok(missing) => {
                note!("xnr: the trace was full: {missing} lines are missing before the last ones");
                code
            }
            Err(_) => {
                note!("xnr: the trace could not be written to its end");
                ExitCode::from(1)
            }
        }
    }
}
