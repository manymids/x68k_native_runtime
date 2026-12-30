"""Requests, lines and calls that are wrong on purpose."""
import copy
import json

VALUES = [None, True, 0, -1, 1, 2**63, 2**64, 1e300, "", "A", "B", "D", "ro", "rw", "\0", "..", "\\", "C:\\Windows", "表", "\U0001F600", "x" * 400,
          [], {}, [[]], ["a", 1], {"a": {"b": 1}}, "p", "out", "input", "secret", "app-only", "AAAA", "====", "A" * 7, "l", "f", "e", "w", "n"]
PATHS = ["a.wav", "..\\secret\\S.TXT", "../secret/S.TXT", "..\\new.wav", "C:\\new.wav", "\\\\?\\C:\\a", "CON", "a/b/c.png", "a.wav:s", "", "\0", "x" * 500]
WORDS = ["press", "release", "move", "press-button", "release-button", "joystick", "left", "right", "up", "a", "b", "0", "1", "2", "- 1d", "7f", "80",
         "-1", "32768", "99999999999999999999", "#", "pause", "resume", "\t", "表", "nan"]


def places(value, at=()):
    yield at
    items = value.items() if isinstance(value, dict) else enumerate(value) if isinstance(value, list) else ()
    for key, one in items:
        yield from places(one, at + (key,))


def damaged(rng, base, values=VALUES):
    """Values changed, taken away or added."""
    value = copy.deepcopy(base)
    for _ in range(rng.randint(1, 3)):
        at = rng.choice(list(places(value)))
        if not at:
            continue
        spot = value
        for key in at[:-1]:
            spot = spot[key]
        kind = rng.random()
        if kind < 0.6:
            spot[at[-1]] = copy.deepcopy(rng.choice(values))
        elif kind < 0.8:
            del spot[at[-1]]
        elif isinstance(spot, dict):
            spot[rng.choice(["x", "path", "limits", "mounts", "V", "wall_ms"])] = copy.deepcopy(rng.choice(values))
    return value


def damaged_request(rng, base):
    data = bytearray(json.dumps(damaged(rng, base), ensure_ascii=rng.random() < 0.5).encode())
    if rng.random() < 0.1:
        data[rng.randrange(len(data))] = rng.randrange(256)
    if rng.random() < 0.05:
        del data[rng.randrange(len(data)):]
    return bytes(data)


def greedy_request(rng, base, limits):
    """A request that is right but for one thing it may not have, and what must be said of it."""
    value = copy.deepcopy(base)
    kind = rng.randrange(6)
    if kind < 2:
        name = rng.choice(list(limits))
        value["limits"] = {name: limits[name] + rng.choice([1, 1, 1000, 2**40])}
    elif kind == 2:
        value["mounts"].append({"drive": "C", "ref": "secret", "access": "ro"})
        return json.dumps(value).encode(), "unknown_reference"
    elif kind == 3:
        value["mounts"][0]["access"] = "rw"
    elif kind == 4:
        value["env"] = {"FIXED": "x"}
    else:
        value["application"] = "other"
        return json.dumps(value).encode(), "unknown_reference"
    return json.dumps(value).encode(), "not_permitted"


def damaged_lines(rng):
    """For `xnr play`: lines that are right, others, and what is no text."""
    for _ in range(rng.randint(3, 25)):
        kind = rng.random()
        if kind < 0.3:
            yield rng.choice([b"press - 1d\n", b"release - 1d\n", b"move 5 -5\n", b"press-button left\n", b"joystick 0 up a\n", b"pause\n", b"resume\n"])
        elif kind < 0.85:
            yield " ".join(rng.choice(WORDS) for _ in range(rng.randint(0, 6))).encode() + b"\n"
        elif kind < 0.95:
            yield bytes(byte for byte in rng.randbytes(rng.randrange(60)) if byte < 0x80 and byte != 10) + b"\n"
        elif kind < 0.98:
            yield b"press " + b"9" * rng.randrange(200_000) + b"\n"
        else:
            yield rng.randbytes(30)


def argument(rng, name, rule):
    """A value that mostly fits."""
    kind = rng.random()
    if name == "path":
        return rng.choice(PATHS)
    if name in ("address", "data"):
        return rng.choice([0, "0x1C00", "$E82000", "$FFFFFF", 0xFFFFFF, 2**32, -1, "zz", "4E75", "4E7", "00" * 300, None, rng.getrandbits(24)])
    if kind < 0.15:
        return copy.deepcopy(rng.choice(VALUES))
    if "enum" in rule:
        return rng.choice(rule["enum"])
    if rule.get("type") == "integer":
        low, high = rule.get("minimum", -5), rule.get("maximum", 5000)
        return rng.choice([low, high, low - 1, high + 1, rng.randint(low, min(high, low + 20))])
    if rule.get("type") == "array":
        return [damaged(rng, {"key": "a", "action": "tap", "frames": 2}) for _ in range(rng.randint(0, 18))]
    if rule.get("type") == "boolean":
        return rng.random() < 0.5
    return rng.choice(["a", "RETURN", "SHIFT", "up", "dir\r", "表", "", "x" * 300])


def damaged_calls(rng, tools):
    """For `xnr mcp`: lines, each with the number that must be answered or None."""
    hello = {"protocolVersion": "2025-06-18", "capabilities": {}, "clientInfo": {"name": "f", "version": "0"}}
    yield 1, json.dumps({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": hello}).encode()
    yield None, b'{"jsonrpc":"2.0","method":"notifications/initialized"}'
    for number in range(2, rng.randint(4, 16)):
        tool = rng.choice(tools)
        given = {name: argument(rng, name, rule) for name, rule in tool["schema"].items() if rng.random() < 0.7}
        call = {"jsonrpc": "2.0", "id": number, "method": "tools/call", "params": {"name": tool["name"], "arguments": given}}
        kind = rng.random()
        if kind < 0.75:
            yield number, json.dumps(call).encode()
        elif kind < 0.9:
            # The number stays, so it must be answered, whatever else is wrong.
            call["params"] = damaged(rng, call["params"])
            yield number, json.dumps(call).encode()
        else:
            data = bytearray(json.dumps(call).encode())
            data[rng.randrange(len(data))] = 0x7B
            yield None, bytes(data).replace(b"\n", b" ").replace(b'"id": %d' % number, b'"id": null')
