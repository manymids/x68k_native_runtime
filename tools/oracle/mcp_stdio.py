"""Minimal newline-delimited JSON-RPC client for ARCL MCP servers on stdio."""
import json
import subprocess
import threading


class Mcp:
    def __init__(self, cmd, cwd):
        self.proc = subprocess.Popen(cmd, cwd=cwd, stdin=subprocess.PIPE, stdout=subprocess.PIPE,
                                     stderr=subprocess.PIPE, bufsize=0)
        self.stderr = []
        threading.Thread(target=self._drain, daemon=True).start()
        self.next_id = 1

    def _drain(self):
        for line in iter(self.proc.stderr.readline, b""):
            self.stderr.append(line.decode("cp932", "replace").rstrip())

    def _send(self, payload):
        self.proc.stdin.write((json.dumps(payload) + "\n").encode("utf-8"))
        self.proc.stdin.flush()

    def request(self, method, params=None):
        rid = self.next_id
        self.next_id += 1
        self._send({"jsonrpc": "2.0", "id": rid, "method": method, "params": params or {}})
        while True:
            line = self.proc.stdout.readline()
            if not line:
                raise RuntimeError("server closed stdout:\n" + "\n".join(self.stderr[-30:]))
            line = line.strip()
            if not line.startswith(b"{"):
                continue
            resp = json.loads(line)
            if resp.get("id") == rid:
                return resp

    def initialize(self):
        self.request("initialize", {"protocolVersion": "2024-11-05", "capabilities": {},
                                    "clientInfo": {"name": "xnr-oracle", "version": "0"}})
        self._send({"jsonrpc": "2.0", "method": "notifications/initialized"})

    def tool(self, name, args=None):
        """Call a tool; returns (payload, is_error). Text content that parses as JSON is merged."""
        resp = self.request("tools/call", {"name": name, "arguments": args or {}})
        if "error" in resp:
            return {"_rpc_error": resp["error"]}, True
        result = resp.get("result", {})
        out = {}
        for c in result.get("content", []):
            if c.get("type") == "text":
                try:
                    data = json.loads(c["text"])
                    out.update(data if isinstance(data, dict) else {"_value": data})
                except ValueError:
                    out.setdefault("_raw", []).append(c["text"])
        return out, bool(result.get("isError"))

    def close(self):
        try:
            self.proc.stdin.close()
            self.proc.wait(timeout=5)
        except Exception:
            self.proc.kill()
