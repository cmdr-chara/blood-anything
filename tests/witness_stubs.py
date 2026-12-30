"""Keep hand-written witnesses valid when a generated trait gains a method.

A missing method becomes an implementation that fails when called, so a test can
never pass by relying on it.
"""

import re

HEADER = re.compile(r"^(?:pub )?trait (\w+)(?:<(.*)>)? \{$")
IMPL = re.compile(r"^impl (\w+)(?:<(.*)>)? for (.+?) \{(.*)$")


def split_arguments(text):
    parts, depth, start = [], 0, 0
    for index, char in enumerate(text or ""):
        depth += (char in "<([") - (char in ">)]" and text[index - 1] != "-")
        if char == "," and depth == 0:
            parts.append(text[start:index].strip())
            start = index + 1
    return parts + ([text[start:].strip()] if text else [])


def traits(port):
    found, current = {}, None
    for line in port.splitlines():
        if match := HEADER.match(line):
            names = [part.split(":")[0].strip() for part in split_arguments(match[2])]
            current = found[match[1]] = (names, {})
        elif line == "}":
            current = None
        elif current and (match := re.match(r"\s*fn (\w+)\(", line)) and not line.rstrip().endswith("}"):
            current[1][match[1]] = re.sub(r" from \{.*\}$", "", line.strip())
    return found


def complete(port, fixture):
    known, lines, output = traits(port), fixture.split("\n"), []
    for index, line in enumerate(lines):
        output.append(line)
        match = IMPL.match(line)
        if not match or match[1] not in known or match[4].strip():
            continue
        end = next(i for i in range(index, len(lines)) if lines[i].startswith("}"))
        written = set(re.findall(r"\bfn (\w+)", "\n".join(lines[index:end])))
        names, methods = known[match[1]]
        values = dict(zip(names, split_arguments(match[2])), Self=match[3])
        pattern = re.compile(r"\b(" + "|".join(map(re.escape, values)) + r")\b")
        for name, signature in methods.items():
            if name not in written:
                start = signature.index("(")
                typed = pattern.sub(lambda found: values[found[1]], signature[start:])
                output.append(f"    {signature[:start]}{typed} {{ assert false }}")
    return "\n".join(output)
