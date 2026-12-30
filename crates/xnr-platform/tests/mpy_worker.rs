//! Integration tests for `MpySupervisor` + restricted MicroPython `mpy-worker`
//! (`hp1_mpy`, T-10, T-13).

use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use serde_json::json;
use xnr_platform::{MacroLimits, MpyConfig, MpyError, MpySupervisor};

fn load_supervisor() -> Option<MpySupervisor> {
    let repo_root = Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .unwrap()
        .parent()
        .unwrap();
    let cfg = MpyConfig::from_repo_root(repo_root);
    if !cfg.executable.is_file() {
        eprintln!(
            "skipping mpy_worker integration test: {} not built (run `py tools/mpy/build.py`)",
            cfg.executable.display()
        );
        return None;
    }
    Some(MpySupervisor::spawn(cfg).expect("spawn mpy-worker"))
}

#[test]
fn mpy_worker_sandbox_stateless_rpc_and_timeout_recovery() {
    let Some(mut sup) = load_supervisor() else {
        return;
    };

    sup.ping(Duration::from_secs(5)).expect("ping");

    // 1. Safe computation + xnr_service RPC bridge + logging.
    let src_rpc = r#"
import xnr_service

def main(args):
    xnr_service.log("starting macro")
    res = xnr_service.call("vm.console.read", {"vm": args["vm"]})
    return {"echo": res["text"], "sum": args["a"] + args["b"]}
"#;
    let mut called = Vec::new();
    let out = sup
        .execute(
            src_rpc,
            "main",
            json!({"vm": "vm-a", "a": 10, "b": 32}),
            Duration::from_secs(5),
            |service_id, arguments| {
                called.push((service_id.to_string(), arguments));
                Ok(json!({"text": "HELLO FROM VM-A"}))
            },
        )
        .expect("rpc macro");
    assert_eq!(out.result, json!({"echo": "HELLO FROM VM-A", "sum": 42}));
    assert_eq!(out.logs, vec!["starting macro"]);
    assert_eq!(called.len(), 1);
    assert_eq!(called[0].0, "vm.console.read");

    // 2. Stateless namespace: globals from call 1 must not leak to call 2.
    let src_set = "LEAK = 999\ndef main(args):\n    return LEAK\n";
    let r1 = sup
        .execute(
            src_set,
            "main",
            json!({}),
            Duration::from_secs(5),
            |_, _| unreachable!(),
        )
        .expect("first call sets LEAK");
    assert_eq!(r1.result, json!(999));

    let src_read = "def main(args):\n    return LEAK\n";
    let r2 = sup.execute(
        src_read,
        "main",
        json!({}),
        Duration::from_secs(5),
        |_, _| unreachable!(),
    );
    assert!(
        matches!(r2, Err(MpyError::MacroRuntime(ref m)) if m.contains("NameError")),
        "expected NameError across invocations, got: {r2:?}"
    );

    // 3. Dangerous modules & builtins (`os`, `socket`, `machine`, `uctypes`, `open`) are blocked.
    for (label, snippet) in [
        ("os", "import os\ndef main(a): return 1\n"),
        ("socket", "import socket\ndef main(a): return 1\n"),
        ("machine", "import machine\ndef main(a): return 1\n"),
        ("uctypes", "import uctypes\ndef main(a): return 1\n"),
        ("open", "def main(a): return open('Cargo.toml').read()\n"),
    ] {
        let res = sup.execute(
            snippet,
            "main",
            json!({}),
            Duration::from_secs(5),
            |_, _| unreachable!(),
        );
        assert!(
            matches!(res, Err(MpyError::MacroRuntime(_))),
            "dangerous capability `{label}` was not blocked: {res:?}"
        );
    }

    // 4. T-13 / T-10: infinite loop is killed on real-time timeout and automatically restarted.
    let src_hang = "def main(a):\n    while True:\n        pass\n";
    let err = sup.execute(
        src_hang,
        "main",
        json!({}),
        Duration::from_millis(300),
        |_, _| unreachable!(),
    );
    assert!(
        matches!(
            err,
            Err(MpyError::Timeout {
                restarted: true,
                ..
            })
        ),
        "expected Timeout with restart, got: {err:?}"
    );
    assert_eq!(sup.restart_count(), 1);

    // 5. After automatic restart, the fresh worker executes normally.
    let after = sup
        .execute(
            "def main(a): return a['x'] * 2\n",
            "main",
            json!({"x": 21}),
            Duration::from_secs(5),
            |_, _| unreachable!(),
        )
        .expect("fresh worker works after timeout restart");
    assert_eq!(after.result, json!(42));

    sup.shutdown();
}

#[test]
fn a_macro_is_not_charged_for_what_it_waits_for_and_can_be_cancelled() {
    let Some(mut sup) = load_supervisor() else {
        return;
    };
    fn limits(cancelled: &dyn Fn() -> bool) -> MacroLimits<'_> {
        MacroLimits {
            own_time: Duration::from_millis(1500),
            whole_time: Duration::from_secs(30),
            cancelled,
        }
    }
    let waits =
        "import xnr_service\ndef main(args):\n    return xnr_service.call('job.wait', {})\n";
    let slow = |_: &str, _| {
        std::thread::sleep(Duration::from_millis(2000));
        Ok(json!({"done": true}))
    };
    let out = sup
        .execute_within(waits, "main", json!({}), limits(&|| false), slow)
        .expect("the wait is not its own time");
    assert_eq!(out.result["done"], true);

    let spins = "def main(args):\n    while True:\n        pass\n";
    let nothing = |_: &str, _| Ok(json!({}));
    let spun = sup.execute_within(spins, "main", json!({}), limits(&|| false), nothing);
    assert!(matches!(spun, Err(MpyError::Timeout { .. })), "{spun:?}");

    let stop = AtomicBool::new(false);
    std::thread::scope(|scope| {
        scope.spawn(|| {
            std::thread::sleep(Duration::from_millis(200));
            stop.store(true, Ordering::SeqCst);
        });
        let began = Instant::now();
        let look = || stop.load(Ordering::SeqCst);
        let spun = sup.execute_within(spins, "main", json!({}), limits(&look), nothing);
        assert!(matches!(spun, Err(MpyError::Cancelled)), "{spun:?}");
        assert!(began.elapsed() < Duration::from_secs(1));
    });
    let again = sup.execute_within(waits, "main", json!({}), limits(&|| false), nothing);
    assert_eq!(again.unwrap().result, json!({}));
}
