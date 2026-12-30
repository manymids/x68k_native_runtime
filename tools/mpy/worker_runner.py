# Restricted MicroPython worker loop (`mpy-worker`) for the XNR HLE Service Platform.
#
# Runs inside `target/mpy/mpy-worker.exe` (built without os/socket/uctypes/machine/ffi).
# Adds defense-in-depth at startup by removing `open` and restricting imports to a
# small allow-list of pure-computation modules plus the `xnr_service` JSON-RPC bridge.
#
# Protocol (JSON-RPC 2.0 over stdio, 1 JSON object per line):
#   Host -> Worker:
#     {"jsonrpc":"2.0","id":1,"method":"worker.ping","params":{}}
#     {"jsonrpc":"2.0","id":2,"method":"macro.exec","params":{"source":"...","entry":"main","args":{}}}
#     {"jsonrpc":"2.0","id":3,"method":"worker.shutdown","params":{}}
#   Worker -> Host (nested RPC during macro execution):
#     {"jsonrpc":"2.0","id":"cb-1","method":"service.call","params":{"service_id":"...","arguments":{}}}
#   Host -> Worker (reply to nested RPC):
#     {"jsonrpc":"2.0","id":"cb-1","result":{...}}
#     {"jsonrpc":"2.0","id":"cb-1","error":{"code":-32000,"message":"..."}}

import builtins
import json
import sys

_STDIN = sys.stdin
_STDOUT = sys.stdout
_ORIG_IMPORT = builtins.__import__

_ALLOWED_MODULES = {
    "json": True,
    "math": True,
    "re": True,
    "struct": True,
    "collections": True,
    "binascii": True,
    "hashlib": True,
    "heapq": True,
    "random": True,
    "time": True,
    "array": True,
    "xnr_service": True,
}

_CB_SEQ = 0
_LOGS = []


def _send(obj):
    _STDOUT.write(json.dumps(obj) + "\n")
    if hasattr(_STDOUT, "flush"):
        _STDOUT.flush()


def _recv():
    line = _STDIN.readline()
    if not line:
        return None
    line = line.strip()
    if not line:
        return {}
    return json.loads(line)


class _XnrServiceModule:
    def call(self, service_id, arguments=None):
        global _CB_SEQ
        _CB_SEQ += 1
        cb_id = "cb-" + str(_CB_SEQ)
        if arguments is None:
            arguments = {}
        _send(
            {
                "jsonrpc": "2.0",
                "id": cb_id,
                "method": "service.call",
                "params": {
                    "service_id": service_id,
                    "arguments": arguments,
                },
            }
        )
        while True:
            msg = _recv()
            if msg is None:
                raise RuntimeError("host closed connection during service.call")
            if msg == {}:
                continue
            if msg.get("id") == cb_id:
                if "error" in msg and msg["error"] is not None:
                    err = msg["error"]
                    raise RuntimeError(err.get("message", "service.call failed"))
                return msg.get("result")

    def job_wait(self, job_id, timeout_seconds=30):
        return self.call(
            "job.wait",
            {
                "job_id": job_id,
                "timeout": {"clock": "real", "seconds": timeout_seconds},
            },
        )

    def job_cancel(self, job_id):
        return self.call("job.cancel", {"job_id": job_id})

    def log(self, message):
        _LOGS.append(str(message))


_XNR_SERVICE = _XnrServiceModule()


def _safe_import(name, globals=None, locals=None, fromlist=(), level=0):
    if level != 0:
        raise ImportError("relative imports are not permitted in mpy-worker")
    root = name.split(".")[0]
    if root == "xnr_service":
        return _XNR_SERVICE
    if root not in _ALLOWED_MODULES:
        raise ImportError("module not permitted in mpy-worker: " + name)
    return _ORIG_IMPORT(name, globals, locals, fromlist, level)


def _make_safe_builtins():
    safe = {}
    blocked = {
        "open": True,
        "input": True,
        "execfile": True,
        "__import__": True,
    }
    for k in dir(builtins):
        if k in blocked:
            continue
        safe[k] = getattr(builtins, k)
    safe["__import__"] = _safe_import
    return safe


def _blocked_builtin(*args, **kwargs):
    raise OSError("direct host file/console I/O is disabled in mpy-worker")


_SAFE_BUILTINS = _make_safe_builtins()

# Harden global builtins via MICROPY_CAN_OVERRIDE_BUILTINS (MicroPython looks up
# overridden builtins in mp_module_builtins rather than ns["__builtins__"]).
builtins.__import__ = _safe_import
builtins.open = _blocked_builtin
builtins.input = _blocked_builtin


def _exec_macro(params):
    global _LOGS
    _LOGS = []
    source = params.get("source")
    entry = params.get("entry", "main")
    args = params.get("args", {})
    if not isinstance(source, str):
        raise ValueError("`source` must be a string")
    if not isinstance(entry, str) or not entry:
        raise ValueError("`entry` must be a non-empty string")

    # Fresh global namespace per invocation (stateless macro execution).
    ns = {
        "__builtins__": _SAFE_BUILTINS,
        "__name__": "__xnr_macro__",
        "xnr_service": _XNR_SERVICE,
    }
    exec(source, ns, ns)
    fn = ns.get(entry)
    if fn is None or not callable(fn):
        raise ValueError("macro entry function not found: " + entry)
    ret = fn(args)
    return {"result": ret, "logs": list(_LOGS)}


def _main():
    while True:
        msg = _recv()
        if msg is None:
            return
        if msg == {}:
            continue
        req_id = msg.get("id")
        method = msg.get("method")
        params = msg.get("params") or {}
        if method == "worker.ping":
            _send({"jsonrpc": "2.0", "id": req_id, "result": {"ok": True}})
        elif method == "worker.shutdown":
            _send({"jsonrpc": "2.0", "id": req_id, "result": {"shutdown": True}})
            return
        elif method == "macro.exec":
            try:
                out = _exec_macro(params)
                _send({"jsonrpc": "2.0", "id": req_id, "result": out})
            except Exception as exc:
                _send(
                    {
                        "jsonrpc": "2.0",
                        "id": req_id,
                        "error": {
                            "code": -32000,
                            "message": type(exc).__name__ + ": " + str(exc),
                        },
                    }
                )
        else:
            _send(
                {
                    "jsonrpc": "2.0",
                    "id": req_id,
                    "error": {"code": -32601, "message": "unknown method"},
                }
            )


_main()
