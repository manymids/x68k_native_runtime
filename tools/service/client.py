"""A small client of `xnr describe` and `xnr invoke`, with nothing of XNR in it.

It starts XNR as a child, sends one request, may cancel it, and checks every
document against the schemas in spec/service. Only the parts of JSON Schema
that those use are known here; an unknown one is an error, not passed over.
"""
import base64
import json
import os
import re
import subprocess

ROOT = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
SCHEMAS = os.path.join(ROOT, "spec", "service")
TYPES = {"object": dict, "array": list, "string": str, "integer": int, "null": type(None), "boolean": bool}
WORDS = {"$schema", "$id", "title", "description"}


class Unfit(Exception):
    """A document that is not what its schema says."""


def schema(name):
    with open(os.path.join(SCHEMAS, f"{name}.schema.json"), encoding="utf-8") as handle:
        return json.load(handle)


def is_type(value, name):
    return isinstance(value, TYPES[name]) and (name == "boolean" or not isinstance(value, bool))


def check(value, rule, where="$"):
    for word, wanted in rule.items():
        if word in WORDS or word in ("required", "additionalProperties", "items"):
            continue
        if word == "const":
            fits = value == wanted
        elif word == "enum":
            fits = value in wanted
        elif word == "type":
            fits = any(is_type(value, name) for name in ([wanted] if isinstance(wanted, str) else wanted))
        elif word == "minimum":
            fits = value >= wanted
        elif word == "minLength":
            fits = len(value) >= wanted
        elif word == "pattern":
            fits = re.fullmatch(wanted.strip("^$"), value) is not None
        elif word == "oneOf":
            fits = sum(is_fit(value, one) for one in wanted) == 1
        elif word == "properties":
            fits = isinstance(value, dict)
        else:
            raise NotImplementedError(word)
        if not fits:
            raise Unfit(f"{where}: {word}")
    if isinstance(value, dict):
        known = rule.get("properties", {})
        others = rule.get("additionalProperties", True)
        for key in rule.get("required", []):
            if key not in value:
                raise Unfit(f"{where}: no {key}")
        for key, one in value.items():
            if key in known:
                check(one, known[key], f"{where}.{key}")
            elif others is False:
                raise Unfit(f"{where}: {key} is not known")
            elif isinstance(others, dict):
                check(one, others, f"{where}.{key}")
    if isinstance(value, list) and "items" in rule:
        for index, one in enumerate(value):
            check(one, rule["items"], f"{where}[{index}]")


def is_fit(value, rule):
    try:
        check(value, rule)
        return True
    except Unfit:
        return False


class Client:
    def __init__(self, xnr, config):
        self.xnr, self.config = xnr, config
        self.count = 0
        with open(config, encoding="utf-8") as handle:
            check(json.load(handle), schema("config"))

    def describe(self):
        done = subprocess.run([self.xnr, "describe", "--config", self.config], capture_output=True, check=True)
        found = json.loads(done.stdout)
        check(found, schema("describe"))
        return found

    def request(self, application, args=(), stdin=None, mounts=(), limits=None, env=None):
        self.count += 1
        request = {"schema_version": 1, "request_id": f"client-{self.count}", "application": application,
                   "mode": "app-only", "profile": "xvi-human302", "time_policy": "deterministic-test",
                   "args": list(args), "env": env or {}, "limits": limits or {},
                   "mounts": [{"drive": drive, "ref": ref, "access": access} for drive, ref, access in mounts]}
        if stdin is not None:
            request["stdin_base64"] = base64.b64encode(stdin).decode("ascii")
        check(request, schema("request"))
        return request

    def start(self, request):
        """The child, with its input still open."""
        child = subprocess.Popen([self.xnr, "invoke", "--config", self.config], stdin=subprocess.PIPE,
                                 stdout=subprocess.PIPE, stderr=subprocess.PIPE)
        child.stdin.write(json.dumps(request).encode("utf-8"))
        child.stdin.flush()
        return child

    @staticmethod
    def cancel(child, request):
        child.stdin.write(json.dumps({"cancel": request["request_id"]}).encode("utf-8"))
        child.stdin.flush()

    @staticmethod
    def result(child, request):
        out, _ = child.communicate(timeout=120)
        found = json.loads(out)
        check(found, schema("result"))
        if (found["status"] == "exited") != isinstance(found["guest_exit_code"], int):
            raise Unfit("an exit code goes with exited, and with nothing else")
        if child.returncode or found["request_id"] != request["request_id"]:
            raise Unfit("the result is of another request")
        return found

    def invoke(self, *args, **kwargs):
        request = self.request(*args, **kwargs)
        return self.result(self.start(request), request)


def stdout(result):
    return base64.b64decode(result["stdout_base64"], validate=True)


def artifacts(result):
    return {one["name"]: base64.b64decode(one["body_base64"], validate=True) for one in result["artifacts"]}
