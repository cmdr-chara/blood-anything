"""Fresh differential tests for the release gate."""

import random
import secrets
from ba import execute, read, require, verify, write


def fresh(cases, seed):
    rng = random.Random(seed)
    seen = {c["stdin"] for c in cases}
    for i in range(8):
        while True:
            token = str(rng.randrange(1, 1000000000))
            value = rng.choice(cases)["stdin"]
            j = rng.randrange(len(value) + 1)
            token = [
                token,
                "-" + token,
                token + "\n",
                " " + token,
                "é" + token,
                token + " \r\n",
                value[:j] + token + value[j:],
                value + token,
            ][i]
            if token not in seen:
                seen.add(token)
                yield token
                break


def gate_trials(root, state, name, unit, timeout):
    seed = secrets.randbits(64)
    inputs = list(fresh(unit["cases"], seed))
    private = state / (name + ".holdout.json")
    if private.exists():
        extra = read(private)
        require(
            isinstance(extra, list)
            and 1 <= len(extra) <= 1000
            and all(isinstance(s, str) for s in extra),
            "expected holdout array of text inputs",
        )
        inputs.extend(extra)
    require(
        len(set(inputs)) == len(inputs)
        and set(inputs).isdisjoint(c["stdin"] for c in unit["cases"]),
        "holdouts must be distinct and absent from the plan",
    )
    successes = 0
    evidence = []
    for i, value in enumerate(inputs):
        case = {"id": f"{name}/unseen-{i}", "stdin": value}
        try:
            expected = execute(root, unit["original"], case, timeout)[0]
            again = execute(root, unit["original"], case, timeout)[0]
            verify(again, expected, case["id"] + " unstable original")
            got = execute(root, unit["blood"], case, timeout)[0]
            verify(got, expected, case["id"] + " blood")
        except Exception:
            write(
                state / (name + ".failure.json"),
                dict(seed=seed, index=i, stdin=value, source="gate"),
            )
            raise
        successes += expected["exit"] == 0
        evidence.append((case, expected))
    require(successes, f"{name}: no successful unseen input, add valid cases to {private.name}")
    print(f"PASS {name}: {len(inputs)} unseen inputs ({successes} successful)")
    return evidence
