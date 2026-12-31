//! `--trace` from outside: what the log of calls has, and that it changes
//! nothing.

use std::fs;
use std::io::Write;
use std::path::PathBuf;
use std::process::{Child, Command, Output, Stdio};
use std::time::{Duration, Instant};

use serde_json::{json, Value};

mod guest;
use guest::{exit, Code, PEA};

struct Place(PathBuf);

impl Place {
    fn new(name: &str) -> Self {
        let folder = std::env::temp_dir().join(format!("xnr-trace-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&folder);
        fs::create_dir_all(folder.join("a")).unwrap();
        Self(folder)
    }

    fn program(&self, name: &str, code: &Code) {
        fs::write(self.0.join("a").join(name), code.file()).unwrap();
    }

    fn start(&self, arguments: &[&str]) -> Child {
        let xnr = std::env::var_os("XNR_EXE").unwrap_or_else(|| env!("CARGO_BIN_EXE_xnr").into());
        Command::new(xnr)
            .args(arguments)
            .current_dir(&self.0)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap()
    }

    fn xnr(&self, arguments: &[&str], input: &str) -> Output {
        let mut child = self.start(arguments);
        let _ = child.stdin.take().unwrap().write_all(input.as_bytes());
        child.wait_with_output().unwrap()
    }

    /// Run a program by a script, and give the log.
    fn played(&self, script: &str, log: &str, program: &str) -> Vec<Value> {
        fs::write(self.0.join("script.txt"), script).unwrap();
        fs::create_dir_all(self.0.join("out")).unwrap();
        let line = "scenario --m3 --script script.txt --out out --drive a --trace";
        let words: Vec<_> = line.split(' ').chain([log, program]).collect();
        self.xnr(&words, "");
        self.lines(log)
    }

    /// Run a program of the drive, and give the log.
    fn traced(&self, log: &str, options: &[&str], program: &str) -> (Output, Vec<Value>) {
        let all = [
            &["run", "--mode", "app-only", "--drive", "a", "--trace", log],
            options,
            &[program],
        ];
        let out = self.xnr(&all.concat(), "");
        (out, self.lines(log))
    }

    fn lines(&self, log: &str) -> Vec<Value> {
        let text = fs::read_to_string(self.0.join(log)).unwrap();
        let lines = text.lines().map(|line| serde_json::from_str(line).unwrap());
        lines.collect()
    }
}

impl Drop for Place {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

/// What was called, how and with what answer.
fn short(line: &Value) -> [&str; 3] {
    ["id", "way", "answer"].map(|name| line[name].as_str().unwrap_or(""))
}

fn calls(lines: &[Value]) -> Vec<&Value> {
    lines
        .iter()
        .filter(|line| line["event"] == "call")
        .collect()
}

/// Calls that are answered, passed on by hooks of the guest, and refused.
fn many_calls() -> Code {
    let code = Code::default()
        .to(PEA, "text")
        .at("print")
        .put(&[0xFF09, 0x588F]) // _PRINT
        .put(&[0x7006, 0x7207, 0xFE00]) // _LMUL of 6 and 7
        .put(&[0x42A7, 0xFF20, 0x588F]) // _SUPER
        .to(0x41FA, "iocs")
        .to(0x43FA, "old iocs")
        .put(&[0x22B8, 0x00BC, 0x21C8, 0x00BC])
        .put(&[0x7241, 0x7020])
        .at("putc")
        .put(&[0x4E4F]) // _B_PUTC, by the hook
        .put(&[0x70AA, 0x4E4F]) // no call, by the hook
        .to(PEA, "dos")
        .put(&[0x3F3C, 0xFF09, 0xFF25, 0x5C8F]) // _INTVCS
        .to(0x43FA, "old dos")
        .put(&[0x2280])
        .to(PEA, "text")
        .at("print again")
        .put(&[0xFF09, 0x588F]);
    exit(code, 5)
        .at("iocs")
        .to(0x2F3A, "old iocs")
        .put(&[0x4E75])
        .at("dos")
        .to(0x2F3A, "old dos")
        .put(&[0x4E75])
        .at("old iocs")
        .put(&[0, 0])
        .at("old dos")
        .put(&[0, 0])
        .at("text")
        .text("hello")
}

#[test]
fn each_call_is_there_with_its_way_and_its_answer() {
    let place = Place::new("many");
    let code = many_calls();
    place.program("MANY.X", &code);
    let (out, lines) = place.traced("t.jsonl", &[], "MANY.X");
    assert_eq!(out.status.code(), Some(0));
    assert_eq!(lines[0]["event"], "program");
    assert_eq!(lines[0]["name"], "MANY.X");
    let calls = calls(&lines);
    let found: Vec<_> = calls.iter().map(|line| short(line)).collect();
    assert_eq!(
        found,
        [
            ["FF09", "word", "done"],
            ["FE00", "word", "done"],
            ["FF20", "word", "done"],
            ["20", "word", "guest"],
            ["20", "routine", "done"],
            ["AA", "word", "guest"],
            ["AA", "routine", "unsupported"],
            ["FF25", "word", "done"],
            ["FF09", "word", "guest"],
            ["FF09", "routine", "done"],
            ["FF4C", "word", "ended"],
        ]
    );
    for (index, line) in (1..).zip(&lines) {
        assert_eq!(line["seq"], index);
    }
    // The place of a call, by its word and through a hook.
    assert_eq!(calls[0]["pc"], code.address("print"));
    assert_eq!(calls[0]["name"], "_PRINT");
    assert_eq!(calls[0]["console_bytes"], 5);
    let text = format!("{:0>8}", code.address("text"));
    let words = calls[0]["arguments"].as_array().unwrap();
    assert_eq!(words[..2], [json!(text[..4]), json!(text[4..])]);
    assert_eq!(words.len(), 8);
    // `_SUPER` goes to the supervisor state, and leaves the Z of the `CLR`.
    assert_eq!(calls[2]["changed"]["sr"], "2004");
    for call in &calls {
        let goes_on = call["answer"] == "done" || call["answer"] == "guest";
        assert!(goes_on || call["goes_to"].is_null(), "{call}");
    }
    assert_eq!(calls[1]["d0"], "0000002A");
    assert_eq!(calls[3]["pc"], code.address("putc"));
    assert_eq!(calls[3]["goes_to"], code.address("iocs"));
    assert_eq!(calls[4]["pc"], code.address("putc"));
    assert_eq!(calls[4]["goes_to"], Value::Null);
    assert!(calls[6]["reason"].as_str().unwrap().contains("-1"));
    assert_eq!(calls[8]["goes_to"], code.address("dos"));
    assert_eq!(calls[9]["pc"], code.address("print again"));
    assert_eq!(calls[9]["arguments"], calls[8]["arguments"]);
    assert_eq!(calls[9]["goes_to"], Value::Null);
    assert_eq!(calls[10]["exit_code"], 5);
    let end = lines.last().unwrap();
    assert_eq!(
        (&end["event"], &end["status"]),
        (&json!("end"), &json!("exited"))
    );

    // The same bytes again, and the same run without a log.
    place.traced("t2.jsonl", &[], "MANY.X");
    let bytes = |log: &str| fs::read(place.0.join(log)).unwrap();
    assert_eq!(bytes("t.jsonl"), bytes("t2.jsonl"));
    let plain = place.xnr(&["run", "--mode", "app-only", "--drive", "a", "MANY.X"], "");
    assert_eq!(plain.stdout, out.stdout);
    // Nothing of the host.
    let log = String::from_utf8(bytes("t.jsonl")).unwrap();
    assert!(!log.contains("xnr-trace-") && !log.contains("host_ns"));
}

#[test]
fn a_call_without_an_answer_is_the_last_and_says_why() {
    let place = Place::new("bad");
    place.program("BAD.X", &Code::default().put(&[0xFF91]));
    let whole = ["run", "a/BAD.X", "--trace", "file.jsonl"];
    let out = place.xnr(&whole, "");
    assert!(String::from_utf8(out.stdout).unwrap().contains("DOS $FF91"));
    let (_, on_drive) = place.traced("drive.jsonl", &[], "BAD.X");
    for lines in [place.lines("file.jsonl"), on_drive] {
        let [_, call, end] = &lines[..] else {
            panic!("{lines:?}")
        };
        assert_eq!(short(call), ["FF91", "word", "unsupported"]);
        assert_eq!(call["reason"], "XNR does not do this call");
        assert_eq!(end["status"], "unsupported");
        assert!(end["message"].as_str().unwrap().contains("DOS $FF91"));
    }
    // A name, not where the file is.
    assert_eq!(place.lines("file.jsonl")[0]["name"], "BAD");

    // One that XNR does for other arguments: `_EXEC` with mode 99.
    place.program("HALF.X", &Code::default().put(&[0x3F3C, 99, 0xFF4B]));
    let (_, lines) = place.traced("half.jsonl", &[], "HALF.X");
    let calls = calls(&lines);
    assert_eq!(short(calls[0]), ["FF4B", "word", "unsupported"]);
    assert!(calls[0]["reason"].as_str().unwrap().contains("arguments"));
}

#[test]
fn a_call_that_waits_is_there_before_it_is_over() {
    let place = Place::new("wait");
    // _GETC, and then its key as the exit code.
    place.program("KEY.X", &Code::default().put(&[0xFF08, 0x3F00, 0xFF4C]));
    let (_, lines) = place.traced("none.jsonl", &[], "KEY.X");
    assert_eq!(calls(&lines).len(), 1);
    assert_eq!(short(calls(&lines)[0]), ["FF08", "word", "waits"]);
    assert_eq!(lines.last().unwrap()["status"], "resource_limit");

    let lines = place.played("run 10\npress a 1e\nrun 10\n", "key.jsonl", "KEY.X");
    let calls = calls(&lines);
    let found: Vec<_> = calls.iter().map(|line| short(line)).collect();
    assert_eq!(
        found,
        [
            ["FF08", "word", "waits"],
            ["FF08", "word", "done"],
            ["FF4C", "word", "ended"]
        ]
    );
    assert_eq!(calls[0]["at_cycles"], calls[1]["at_cycles"]);
    assert_eq!(calls[1]["d0"], "00000061");
    // Ten pictures of some 55 in a second, at 10 MHz.
    let waited = calls[1]["cycles"].as_u64().unwrap();
    assert!((1_500_000..2_100_000).contains(&waited), "{waited}");
    assert_eq!(
        lines.last().unwrap()["message"],
        "the program ended with exit code 97"
    );
}

#[test]
fn a_program_that_starts_another_is_left_and_come_back_to() {
    let place = Place::new("exec");
    let parent = Code::default()
        .put(&[0x2F3C, 0, 0x8000, 0x4868, 0x0010, 0xFF4A, 0x508F]) // _SETBLOCK
        .put(&[0x42A7])
        .to(PEA, "empty")
        .to(PEA, "name")
        .put(&[0x4267, 0xFF4B]) // _EXEC
        .at("back")
        .put(&[0x4FEF, 0x000E]);
    let parent = exit(parent, 0)
        .at("empty")
        .put(&[0])
        .at("name")
        .text("CHILD.X");
    place.program("PARENT.X", &parent);
    place.program("CHILD.X", &exit(Code::default(), 3));
    let (_, lines) = place.traced("t.jsonl", &[], "PARENT.X");
    let calls = calls(&lines);
    let found: Vec<_> = calls.iter().map(|line| short(line)).collect();
    assert_eq!(
        found,
        [
            ["FF4A", "word", "done"],
            ["FF4B", "word", "done"],
            ["FF4C", "word", "done"],
            ["FF4C", "word", "ended"],
        ]
    );
    // Into the child, whose first call is there, and back with its code.
    assert_eq!(calls[1]["goes_to"], {
        let pc = u32::from_str_radix(calls[2]["pc"].as_str().unwrap(), 16).unwrap();
        json!(format!("{:06X}", pc - 4))
    });
    assert_eq!(calls[2]["goes_to"], parent.address("back"));
    assert_eq!(calls[2]["d0"], "00000003");
    // The child is no program of the host.
    let programs = lines.iter().filter(|line| line["event"] == "program");
    assert_eq!(programs.count(), 1);
}

#[test]
fn the_shell_goes_on_with_the_log_after_a_program_was_stopped() {
    let place = Place::new("shell");
    place.program("BAD.X", &Code::default().put(&[0xFF91]));
    place.program("GOOD.X", &exit(Code::default(), 0));
    place.xnr(
        &[
            "shell",
            "--trace",
            "t.jsonl",
            "--trace-id",
            "mine",
            "--drive",
            "a",
        ],
        "BAD\nDIR\nNONE\nGOOD\nEXIT\n",
    );
    let lines = place.lines("t.jsonl");
    let found: Vec<_> = lines
        .iter()
        .map(|line| {
            let what = ["name", "status"].iter().find_map(|key| line[key].as_str());
            (line["event"].as_str().unwrap(), what.unwrap_or(""))
        })
        .collect();
    assert_eq!(
        found,
        [
            ("program", "BAD"),
            ("call", ""),
            ("end", "unsupported"),
            ("end", "refused"),
            ("program", "GOOD"),
            ("call", "_EXIT2"),
            ("end", "exited"),
        ]
    );
    assert!(lines.iter().all(|line| line["run_id"] == "mine"));
    // The machine has started afresh.
    assert!(lines[5]["at_cycles"].as_u64().unwrap() < 100);
}

#[test]
fn the_calls_of_a_driver_are_there_from_its_start_on() {
    let place = Place::new("driver");
    place.program("GOOD.X", &exit(Code::default(), 0));
    let driver = include_bytes!("../../../tests/guest/driver/nest.sys");
    fs::write(place.0.join("a/NEST.SYS"), driver).unwrap();
    let (_, lines) = place.traced("t.jsonl", &["--device", "\\NEST.SYS"], "GOOD.X");
    assert_eq!(short(&lines[0]), ["FF09", "word", "done"]);
    assert_eq!(lines[0]["in_driver"], true);
    assert_eq!(lines[1]["event"], "program");
    assert_eq!(calls(&lines).last().unwrap()["in_driver"], Value::Null);
}

#[test]
fn the_time_of_the_host_is_there_when_it_is_wanted() {
    let place = Place::new("time");
    place.program("MANY.X", &many_calls());
    let (_, lines) = place.traced("t.jsonl", &["--trace-time"], "MANY.X");
    assert!(calls(&lines).iter().all(|line| line["host_ns"].is_u64()));
    // And what an answer costs, with the times of the real machine.
    let (_, lines) = place.traced("f.jsonl", &["--time-policy", "fidelity"], "MANY.X");
    let calls = calls(&lines);
    assert!(calls[0]["cost_cycles"].as_u64().unwrap() > 1000);
    // It passes before the next call.
    let at = |index: usize| calls[index]["at_cycles"].as_u64().unwrap();
    assert!(at(1) >= at(0) + calls[0]["cost_cycles"].as_u64().unwrap());
    assert_eq!(calls[3]["cost_cycles"], Value::Null);
}

#[test]
fn a_read_takes_the_time_of_the_bytes_that_it_read() {
    let place = Place::new("read");
    fs::write(place.0.join("a/D.TXT"), [7u8; 16]).unwrap();
    // _OPEN "D.TXT" ; _READ of 64 KiB into the end of the program, which
    // gets the 16 bytes that the file has.
    let code = Code::default()
        .put(&[0x3F3C, 0])
        .to(PEA, "name")
        .put(&[0xFF3D, 0x5C8F])
        .put(&[0x2F3C, 1, 0])
        .to(PEA, "buffer")
        .put(&[0x3F00, 0xFF3F, 0x4FEF, 10]);
    let code = exit(code, 0).at("name").text("D.TXT").at("buffer");
    place.program("READ.X", &code);
    let (_, lines) = place.traced("r.jsonl", &["--time-policy", "fidelity"], "READ.X");
    let read = calls(&lines)
        .into_iter()
        .find(|line| line["id"] == "FF3F")
        .unwrap();
    assert_eq!(read["d0"], "00000010");
    // 5,400 cycles and 21.5 a byte, on M0, which gives 2 % more.
    assert_eq!(read["cost_cycles"], (5_400 + 43 * 16 / 2) * 51 / 50);
}

#[test]
fn a_file_that_is_there_and_wrong_options_are_refused() {
    let place = Place::new("refused");
    place.program("GOOD.X", &exit(Code::default(), 0));
    fs::write(place.0.join("mine.txt"), "mine").unwrap();
    let on_drive = "run --mode app-only --drive a";
    for (options, said) in [
        ("--trace mine.txt", "there already"),
        ("--trace none/t.jsonl", "could not be made"),
        ("--trace t.jsonl --trace-id a/b", "--trace-id"),
        ("--trace t.jsonl --trace-limit x", "--trace-limit"),
        ("--trace-time", "need --trace"),
        ("--trace-id a", "need --trace"),
    ] {
        let one = format!("run a/GOOD.X {options}");
        for line in [one, format!("{on_drive} {options} GOOD.X")] {
            let out = place.xnr(&line.split(' ').collect::<Vec<_>>(), "");
            assert_eq!(out.status.code(), Some(2), "{line}");
            assert!(out.stdout.is_empty(), "{line}");
            let error = String::from_utf8(out.stderr).unwrap();
            assert!(error.contains(said), "{line}: {error}");
            // No file is left of a run that did not begin.
            assert!(!place.0.join("t.jsonl").exists(), "{line}");
        }
    }
    let without = "run --mode app-only --drive a --trace t.jsonl";
    place.xnr(&without.split(' ').collect::<Vec<_>>(), "");
    assert!(!place.0.join("t.jsonl").exists());
    assert_eq!(fs::read(place.0.join("mine.txt")).unwrap(), b"mine");
}

#[test]
fn a_full_log_keeps_its_end() {
    let place = Place::new("full");
    // 300 times _VERNUM.
    let code = Code::default().put(&[0x3E3C, 299, 0xFF30, 0x51CF, 0xFFFC]);
    place.program("LOOP.X", &exit(code, 0));
    let (out, lines) = place.traced("t.jsonl", &["--trace-limit", "0"], "LOOP.X");
    assert!(String::from_utf8(out.stderr)
        .unwrap()
        .contains("the trace was full"));
    assert_eq!(lines[0]["event"], "left_out");
    // program, 300 calls, _EXIT2 and the end, of which 200 are there.
    assert_eq!(lines[0]["lines"], 103);
    assert_eq!(lines.len(), 201);
    assert_eq!(lines.last().unwrap()["seq"], 303);
    assert_eq!(lines.last().unwrap()["status"], "exited");
}

#[test]
fn each_wait_is_told_of_with_all_that_was_done_in_it() {
    let place = Place::new("waits");
    // _GETC twice at the same place.
    let twice = Code::default().put(&[0x7E01, 0xFF08, 0x51CF, 0xFFFC]);
    place.program("TWICE.X", &exit(twice, 0));
    let script = "run 5\ntap a 1e\nrun 20\ntap a 1e\nrun 5\n";
    let lines = place.played(script, "twice.jsonl", "TWICE.X");
    let calls_of = |lines: &[Value]| -> Vec<String> {
        let calls = calls(lines);
        calls
            .iter()
            .map(|line| short(line)[2].to_string())
            .collect()
    };
    assert_eq!(
        calls_of(&lines),
        ["waits", "done", "waits", "done", "ended"]
    );
    assert_ne!(calls(&lines)[1]["at_cycles"], calls(&lines)[3]["at_cycles"]);

    // _GETS shows each key when it comes.
    let gets = Code::default().to(PEA, "line").put(&[0xFF0A]);
    let gets = exit(gets, 0)
        .at("line")
        .put(&[0x1400, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
    place.program("LINE.X", &gets);
    let script = "run 5\ntap a 1e\nrun 9\ntap b 2e\nrun 9\ntap cr 1d\nrun 9\n";
    let lines = place.played(script, "line.jsonl", "LINE.X");
    assert_eq!(calls_of(&lines), ["waits", "done", "ended"]);
    assert!(calls(&lines)[1]["console_bytes"].as_u64().unwrap() >= 3);
}

#[test]
fn an_iocs_routine_that_a_guest_replaced_is_followed_too() {
    let place = Place::new("slot");
    let code = Code::default()
        .put(&[0x42A7, 0xFF20, 0x588F])
        .to(0x41FA, "mine")
        .to(0x43FA, "old")
        .put(&[0x22B8, 0x0480, 0x21C8, 0x0480]) // of _B_PUTC
        .put(&[0x7241, 0x7020])
        .at("putc")
        .put(&[0x4E4F]);
    let code = exit(code, 0)
        .at("mine")
        .to(0x2F3A, "old")
        .put(&[0x4E75])
        .at("old")
        .put(&[0, 0]);
    place.program("SLOT.X", &code);
    let (_, lines) = place.traced("t.jsonl", &[], "SLOT.X");
    let calls = calls(&lines);
    assert_eq!(short(calls[1]), ["20", "word", "guest"]);
    assert_eq!(short(calls[2]), ["20", "routine", "done"]);
    assert_eq!(calls[1]["pc"], code.address("putc"));
    assert_eq!(calls[2]["pc"], code.address("putc"));
}

#[test]
fn what_went_to_files_is_counted() {
    let place = Place::new("files");
    let code = Code::default()
        .put(&[0x3F3C, 0x20])
        .to(PEA, "name")
        .put(&[0xFF3C]) // _CREATE
        .put(&[0x2F3C, 0, 5])
        .to(PEA, "name")
        .put(&[0x3F00, 0xFF40]); // _WRITE
    let code = exit(code, 0).at("name").text("NEW.TXT");
    place.program("WRITE.X", &code);
    let (_, lines) = place.traced("t.jsonl", &["--writable"], "WRITE.X");
    let calls = calls(&lines);
    assert_eq!(calls[0]["files_made"], 1);
    assert_eq!(calls[1]["file_bytes"], 5);
    assert_eq!(calls[1]["files_made"], Value::Null);
    assert_eq!(fs::read(place.0.join("a/NEW.TXT")).unwrap(), b"NEW.T");
}

/// Who looks for the last call of a program that hangs ends it from outside.
#[test]
fn a_game_that_hangs_has_its_last_call_in_the_file() {
    let place = Place::new("hang");
    place.program("HANG.X", &Code::default().put(&[0xFF30, 0x60FE]));
    let play = ["play", "--trace", "t.jsonl", "--drive", "a", "HANG.X"];
    let mut child = place.start(&play);
    let end = Instant::now() + Duration::from_secs(20);
    let log = place.0.join("t.jsonl");
    while !fs::read_to_string(&log).is_ok_and(|text| text.contains("_VERNUM")) {
        assert!(Instant::now() < end, "the call does not come");
        std::thread::sleep(Duration::from_millis(20));
    }
    child.kill().unwrap();
    child.wait().unwrap();

    let play = ["play", "--trace", "quit.jsonl", "--drive", "a", "HANG.X"];
    place.xnr(&play, "quit\n");
    assert_eq!(
        place.lines("quit.jsonl").last().unwrap()["status"],
        "told_to_stop"
    );
}
