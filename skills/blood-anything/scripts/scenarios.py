"""Offline request fixtures and bounded state sequence exploration."""

import itertools
import json
from collections import Counter
from ba import execute, require


def traces(path):
    require(path and path.is_file(), "supply --trace PATH")
    rows = []
    for line in path.read_text(encoding="utf-8").splitlines():
        if not line.strip():
            continue
        row = json.loads(line)
        require(
            isinstance(row, dict) and set(row) == {"request", "response"},
            "expected request and response",
        )
        req, res = row["request"], row["response"]
        require(
            isinstance(req, dict)
            and set(req) == {"method", "path"}
            and req["method"] in ("GET", "HEAD")
            and isinstance(req["path"], str)
            and req["path"].startswith("/")
            and not req["path"].startswith("//")
            and "?" not in req["path"]
            and "#" not in req["path"],
            "expected a sanitized GET or HEAD path",
        )
        require(
            isinstance(res, dict)
            and set(res) == {"status", "body"}
            and type(res["status"]) is int
            and 100 <= res["status"] <= 599
            and isinstance(res["body"], str),
            "expected HTTP status and text body",
        )
        rows.append(row)
    require(rows, "empty trace")
    return rows


def inspect(path):
    rows = traces(path)
    print(
        json.dumps(
            dict(
                count=len(rows),
                methods=Counter(r["request"]["method"] for r in rows),
                statuses=Counter(r["response"]["status"] for r in rows),
            )
        )
    )


def check(a, root, name, u):
    import base64

    rows = traces(a.trace)
    for i, row in enumerate(rows):
        case = dict(id=str(i), stdin=json.dumps(row["request"]) + "\n")
        for side in ("original", "blood"):
            result, _ = execute(root, u[side], case, a.timeout)
            require(
                result["exit"] == 0 and not result["stderr"], f"{name}/{side}/{i} adapter error"
            )
            response = json.loads(base64.b64decode(result["stdout"]))
            require(
                response == row["response"] and type(response["status"]) is int,
                f"{name}/{side}/{i} response mismatch",
            )
    print(f"PASS {name} {len(rows)} recorded responses")


def sequences(a, u):
    require(1 <= a.depth <= 8, "depth must be 1..8")
    alphabet = [c["stdin"] for c in u["cases"]]
    require(
        sum(len(alphabet) ** d for d in range(1, a.depth + 1)) <= 10000,
        "over 10000 sequences, reduce depth",
    )
    return (
        json.dumps(seq) + "\n"
        for depth in range(1, a.depth + 1)
        for seq in itertools.product(alphabet, repeat=depth)
    )
