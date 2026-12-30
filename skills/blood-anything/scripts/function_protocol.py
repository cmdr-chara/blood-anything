"""Run a named function with typed JSON arguments and capture both output streams."""

import argparse
import base64
import json
import math
from pathlib import Path
import re
import shutil
import sys
import tempfile

if __name__ == "__main__":
    sys.path.insert(0, str(Path(__file__).resolve().parent))
from ba import digest, execute, read, require
from conversion import EXECUTABLE

ADAPTERS = Path(__file__).with_name("adapters")
RUNTIMES = {
    ".js": ("node", "call.mjs"),
    ".mjs": ("node", "call.mjs"),
    ".cjs": ("node", "call.mjs"),
    ".ts": ("node", "call.mjs"),
    ".mts": ("node", "call.mjs"),
    ".rb": ("ruby", "call.rb"),
    ".php": ("php", "call.php"),
    ".pl": ("perl", "call.pl"),
    ".lua": ("lua", "call.lua"),
    ".bash": ("bash", "call.sh"),
    ".sh": ("bash", "call.sh"),
}
SAFE = 2**53 - 1
FLOATS = {"-0": -0.0, "NaN": math.nan, "Infinity": math.inf, "-Infinity": -math.inf}


class Map(dict):
    """Preserve an explicit map even when every key is text."""


def encode(value):
    if isinstance(value, float):
        if math.isnan(value):
            return {"$": "float", "v": "NaN"}
        if math.isinf(value):
            return {"$": "float", "v": "Infinity" if value > 0 else "-Infinity"}
        if value == 0 and math.copysign(1, value) < 0:
            return {"$": "float", "v": "-0"}
    if type(value) is int and abs(value) > SAFE:
        return {"$": "int", "v": str(value)}
    if isinstance(value, (bytes, bytearray)):
        return {"$": "bytes", "v": base64.b64encode(value).decode()}
    if isinstance(value, (list, tuple)):
        return [encode(v) for v in value]
    if isinstance(value, dict):
        if isinstance(value, Map) or "$" in value or not all(isinstance(k, str) for k in value):
            return {"$": "map", "v": [[encode(k), encode(v)] for k, v in value.items()]}
        return {k: encode(v) for k, v in value.items()}
    return value


def unbase64(value):
    require(isinstance(value, str), "invalid base64")
    data = base64.b64decode(value, validate=True)
    require(base64.b64encode(data).decode() == value, "non-canonical base64")
    return data


def decode(value):
    if type(value) is int:
        require(abs(value) <= SAFE, "tag large integers")
    if isinstance(value, float):
        require(
            math.isfinite(value) and not (value == 0 and math.copysign(1, value) < 0),
            "tag nonfinite numbers and negative zero",
        )
    if isinstance(value, list):
        return [decode(v) for v in value]
    if not isinstance(value, dict):
        return value
    if "$" not in value:
        return {k: decode(v) for k, v in value.items()}
    require(set(value) == {"$", "v"}, "invalid tagged value")
    kind, raw = value["$"], value["v"]
    if kind == "int":
        require(isinstance(raw, str) and re.fullmatch(r"0|-?[1-9][0-9]*", raw), "invalid integer")
        return int(raw)
    if kind == "float":
        require(isinstance(raw, str) and raw in FLOATS, "invalid special float")
        return FLOATS[raw]
    if kind == "bytes":
        return unbase64(raw)
    if kind == "map":
        require(isinstance(raw, list), "expected key/value pairs")
        result = Map()
        for pair in raw:
            require(isinstance(pair, list) and len(pair) == 2, "invalid map entry")
            key = decode(pair[0])
            require(
                type(key) in (int, str, bool) and key not in result, "invalid or duplicate map key"
            )
            result[key] = decode(pair[1])
        return result
    raise ValueError(f"unknown tag {kind}")


def serialized(data):
    return json.dumps(data, sort_keys=True, allow_nan=False, separators=(",", ":"))


def parse(data):
    def unique(pairs):
        require(len(dict(pairs)) == len(pairs), "duplicate JSON key")
        return dict(pairs)

    def integer(raw):
        require(raw != "-0", "tag negative zero")
        return int(raw)

    return json.loads(data, object_pairs_hook=unique, parse_int=integer)


def checked_worker(directory):
    report = read(directory / "report.json")
    binary = directory / EXECUTABLE
    require(report["status"] == "PASS" and report["matched"] > 0, "expected verified worker")
    require(digest(binary.read_bytes()) == report["binary"], "worker changed since verification")
    return report, binary


def worker(directory, row):
    from function_source import valid, encode as argument

    report, binary = checked_worker(directory)
    types = report.get("inputs", ["i64"] * report["arity"])
    values = decode(row)
    require(
        len(values) == len(types) and all(valid(v, t) for v, t in zip(values, types)),
        "worker input type mismatch",
    )
    args = list(map(argument, values))
    serve = report.get("transport", "serve") == "serve"
    command = [binary, "--serve"] if serve else [binary, *args]
    data = " ".join(args) + "\n" if serve else ""
    run, _ = execute(directory, command, {"id": "worker", "stdin": data}, 10)
    require(run["exit"] == 0, "worker failed")
    raw = unbase64(run["stdout"]).decode()
    if serve:
        require(raw.endswith("\n"), "unterminated worker output")
        raw = raw[:-1]
    value = raw if report["return"] == "str" else parse(raw)
    require(valid(value, report["return"]), "invalid worker result")
    return {"value": encode(value), "stdout": "", "stderr": run["stderr"]}


def adapter(path, name, args, output):
    if path.suffix == ".py":
        return [sys.executable, "-I", Path(__file__).resolve(), path, name, output]
    if path.suffix == ".json":
        spec = read(path)
        argv = spec["argv"]
        require(
            set(spec) == {"argv"}
            and isinstance(argv, list)
            and argv
            and all(isinstance(x, str) for x in argv),
            "expected wrapper argv",
        )
        return argv
    require(path.suffix in RUNTIMES, "unsupported runtime, supply a JSON argv wrapper")
    runtime, script = RUNTIMES[path.suffix]
    command = [runtime, ADAPTERS / script, path, name, output]
    if runtime == "bash":
        # MSYS Bash accepts drive-letter paths with forward slashes. Do not
        # hand it Python's native backslash-separated path spellings.
        bash = shutil.which(runtime)
        require(bash is not None, "Bash runtime not found")
        command = [bash, (ADAPTERS / script).as_posix(), path.as_posix(),
                   name, output.as_posix()]
        for value in decode(args):
            require(
                type(value) in (str, int, bool) and "\0" not in str(value),
                "Bash accepts text, integers and Booleans",
            )
            command.append(str(value).lower() if type(value) is bool else str(value))
    return command


def call(source, name, args):
    require(re.fullmatch(r"[a-zA-Z_]\w*", name, re.ASCII), "invalid function name")
    require(isinstance(args, list), "expected positional argument list")
    decode(args)
    path = source.resolve(strict=True)
    if path.is_dir():
        require(name == "port", "expected worker function port")
        return worker(path, args)
    with tempfile.TemporaryDirectory() as temp:
        output = Path(temp) / "result.json"
        command = adapter(path, name, args, output)
        request = {"function": name, "args": args}
        streams, _ = execute(path.parent, command, {"id": name, "stdin": serialized(request)}, 30)
        require(
            streams.pop("exit") == 0,
            "adapter failed: " + unbase64(streams["stderr"]).decode(errors="replace")[-1000:],
        )
        if path.suffix == ".json":
            reply = parse(unbase64(streams["stdout"]))
            require(isinstance(reply, dict), "invalid wrapper reply")
            streams["stdout"] = reply.pop("stdout", "")
            unbase64(streams["stdout"])
            if "stderr" in reply:
                require(not streams["stderr"], "ambiguous wrapper stderr")
                streams["stderr"] = reply.pop("stderr")
                unbase64(streams["stderr"])
        else:
            require(output.is_file(), "adapter exited without a result")
            if path.suffix in (".sh", ".bash"):
                status, _, value = output.read_bytes().partition(b"\n")
                if status == b"0":
                    try:
                        reply = {"value": value.decode()}
                    except UnicodeDecodeError:
                        reply = {"value": encode(value)}
                else:
                    reply = {"error": {"type": "ExitStatus", "message": status.decode()}}
            else:
                reply = parse(output.read_bytes())
    require(isinstance(reply, dict) and set(reply) in ({"error"}, {"value"}), "invalid reply")
    if "value" in reply:
        decode(reply["value"])
    else:
        error = reply["error"]
        require(
            isinstance(error, dict)
            and set(error) == {"type", "message"}
            and all(isinstance(v, str) for v in error.values()),
            "invalid error",
        )
    return {**reply, **streams}


def compare(source, name, against, other, rows, *, pure=False):
    require(isinstance(rows, list) and rows, "expected nonempty argument rows")
    for i, args in enumerate(rows):
        expected = call(source, name, args)
        actual = call(against, other, args)
        if pure:
            require(
                "value" in expected and not expected["stdout"] and not expected["stderr"],
                f"case {i}: need a pure value",
            )
        fields = [
            k
            for k in expected
            if k not in actual or serialized(actual[k]) != serialized(expected[k])
        ]
        require(not fields, f"case {i}: different {', '.join(fields)}")
    return {"status": "PASS", "matched": len(rows)}


def main(argv):
    p = argparse.ArgumentParser(description=__doc__, prog="ba.py function")
    p.add_argument("source", type=Path, help="module, wrapper JSON or verified worker")
    p.add_argument("name")
    p.add_argument("--cases", type=Path, help="JSON argument rows, defaults to one stdin request")
    p.add_argument("--against", type=Path)
    p.add_argument("--target-function")
    args = p.parse_args(argv)
    if args.cases:
        rows = parse(args.cases.read_bytes())
        require(isinstance(rows, list) and rows, "expected nonempty argument rows")
    else:
        request = parse(sys.stdin.buffer.read())
        require(isinstance(request, dict) and set(request) == {"args"}, "expected {args: [...]}")
        rows = [request["args"]]
    if args.against:
        other = args.target_function or ("port" if args.against.is_dir() else args.name)
        result = compare(args.source, args.name, args.against, other, rows)
    else:
        require(not args.target_function, "--target-function requires --against")
        result = [call(args.source, args.name, row) for row in rows]
        if not args.cases:
            result = result[0]
    print(serialized(result))


def python_call():
    import runpy

    source, name, output = sys.argv[1:]
    request = parse(sys.stdin.buffer.read())
    arguments = decode(request["args"])
    sys.path.insert(0, str(Path(source).parent))
    function = runpy.run_path(source)[name]
    require(callable(function), "not callable")
    try:
        result = function(*arguments)
    except Exception as exc:
        reply = {"error": {"type": type(exc).__name__, "message": str(exc)}}
    else:
        reply = {"value": encode(result)}
    Path(output).write_text(serialized(reply), encoding="utf-8")


if __name__ == "__main__":
    python_call()
