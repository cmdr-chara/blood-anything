# Blood patterns from Anomaly projects

Choose the section that matches the behavior being ported. Preserve the source contract, including error ordering, ownership and observable side effects. These small independent examples use Blood 0.0.19. Each block belongs in a separate package in a file named patterns_tests.blood. Run `blood test` in that package. The linked upstream snapshots illustrate design choices and may target other toolchains.

## Crypt · keep view state testable

[Feed calculations](https://github.com/anomalyco/crypt/blob/87cb15e29036aca5d4b78054a9c40f095af74fae/client/feed.blood) preserve a scroll anchor independently of drawing. [Keyboard routing](https://github.com/anomalyco/crypt/blob/87cb15e29036aca5d4b78054a9c40f095af74fae/client/keys.blood) respects the current focus. For a virtual list, store a stable item key and offset across refreshes. Resolve them against the new rows before drawing. Keep platform events and GPU operations in the host.

This example models just the visible interval, with an exclusive end. Clip the count before adding to avoid overflow. Check focus changes, removed anchors and actual frame times separately in the host.

```blood
namespace viewport

struct Window { first: u64, end: u64 }

fn visible(first: u64, capacity: u64, total: u64) -> Window {
    let start = if first < total { first } else { total }
    let left = total - start
    let size = if capacity < left { capacity } else { left }
    Window { first: start, end: start + size }
}

test "clip after a resize" {
    assert visible(4, 3, 5).end == 5
    assert visible(9, 3, 5).first == 5
    assert visible(0, 3, 0).end == 0
    assert visible(2, 0, 8).end == 2
}
```

## Casket · validate before performing effects

[Plan resolution](https://github.com/anomalyco/casket/blob/ab444a57ded3265a553c52e5222f91f27db15c7e/lib/plan.blood) separates value checks from filesystem work. [Execution](https://github.com/anomalyco/casket/blob/ab444a57ded3265a553c52e5222f91f27db15c7e/lib/run.blood) declares capabilities and fallible operations. Keep validation deterministic when possible. Pass validated values to a narrow effectful function. Declare the actual capabilities in `needs` and propagate failures with `?` until the boundary that maps them to diagnostics.

Here an invalid batch must fail before any output. Test the error as a distinct outcome. At the CLI boundary also compare stdout, stderr and exit status.

```blood
namespace batches

struct BadSize { requested: u64 }

fn checked_size(n: u64) -> u64 fails { BadSize } {
    if n == 0 || n > 64 { fail BadSize { requested: n } }
    n
}

fn emit(n: u64) needs { std.sys.Stdio } fails { BadSize, std.sys.IoError } {
    let size = checked_size(n)?
    std.sys.Stdio.write_out("${size}\n")?
}

test "reject the first oversized request" {
    assert checked_size(64)? == 64
    let outcome = try {
        let accepted = checked_size(65)?
        0u64
    } catch {
        BadSize { requested } => requested
    }
    assert outcome == 65
}
```

## Bpack · preserve source locations

[Instruction parsing](https://github.com/anomalyco/bpack/blob/a4d2b79290c24c6a9cd91a9be79a07276f36d039/apps/assembly/plan.blood) builds typed steps. [CLI options](https://github.com/anomalyco/bpack/blob/a4d2b79290c24c6a9cd91a9be79a07276f36d039/apps/assembly/main.blood) collect defaults at the edge. Count physical lines before filtering. Keep order and duplicates when they matter. Reject unknown operations before executing the plan if the original does so.

This tiny format accepts one operation per line. It has no continuations or arguments. The error carries the original line even after blank lines and comments.

```blood
namespace queueplan

struct Job { line: u64, op: str }
struct Unknown { line: u64 }

fn parse(text: str) -> Vec<Job> fails { Unknown } {
    let jobs: Vec<Job> = []
    let line = 0u64
    for raw in text.split("\n") {
        line += 1
        let op = raw.trim()
        if op == "" || op.starts_with("#") { continue }
        if op != "load" && op != "save" { fail Unknown { line } }
        jobs.push(Job { line, op: move op })
    }
    jobs
}

test "retain physical lines and duplicates" {
    let jobs = parse("# batch\n\nload\r\nload\nsave")?
    assert jobs.len() == 3
    assert jobs[0].line == 3
    assert jobs[2].op == "save"
    let bad_line = try { parse("load\n\nbad")?.len() } catch {
        Unknown { line } => line
    }
    assert bad_line == 3
}
```
