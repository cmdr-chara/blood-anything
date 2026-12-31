// Compiled next to the pinned Rust modules by test_record_sort.py.
mod graph;
mod jobs;
mod mst;

use jobs::{Job, schedule_jobs};
use mst::{Edge, kruskal};
use std::cmp::Reverse;

// The service replays only the permutation of the exact Rust record type.
// Check the translated key on every row before applying that permutation.
fn service(ty: &str, keys: &[u64], order: &[usize], reverse: bool) {
    let n = keys.len();
    println!(
        r#"layer Sort{ty}{n}: BaUnstableKey_{ty}_u64 {{
    fn apply(mut values: [{ty}], key: ({ty}) -> u64, reverse: bool) {{
        assert reverse == {reverse} && values.len() == {n}
        let keys: Vec<u64> = {keys:?}
        for i in 0u64..values.len() {{ assert key(values[i]) == keys[i] }}
        let order: Vec<u64> = {order:?}
        baApplyOrder<{ty}>(mut values, mut order)
    }}
}}"#
    );
}

fn trees(n: usize) -> bool {
    let vertices = if n == 0 { 1 } else { n / 2 + 2 };
    let data: Vec<_> = (0..n)
        .map(|i| {
            (
                i % vertices,
                (i + 1 + i / vertices) % vertices,
                (7 * i + i / 3) % 5,
            )
        })
        .collect();
    let make_edges = || {
        data.iter()
            .map(|&(a, b, c)| Edge::new(a, b, c))
            .collect::<Vec<_>>()
    };
    let mut sorted = make_edges();
    sorted.sort_unstable_by_key(|e| e.parts().2);
    let order: Vec<_> = sorted
        .iter()
        .map(|e| data.iter().position(|&x| x == e.parts()).unwrap())
        .collect();
    let keys: Vec<_> = data.iter().map(|x| x.2 as u64).collect();
    service("Edge_3", &keys, &order, false);
    for v in [vertices, vertices + 1] {
        println!("test \"tree {n} vertices {v}\" {{\n    provide {{ SortEdge_3{n} }} {{");
        println!("        let edges: Vec<Edge_3> = []");
        for (a, b, c) in &data {
            println!("        edges.push(Edge_3 {{ source: {a}, destination: {b}, cost: {c} }})");
        }
        println!("        let result = kruskal(move edges, {v})");
        match kruskal(make_edges(), v) {
            None => println!("        assert result is .None"),
            Some((cost, tree)) => {
                println!(
                    "        let pair = match move result {{ .Some(p) => p, .None => {{ assert false }} }}"
                );
                println!(
                    "        assert pair.0 == {cost} && pair.1.len() == {}",
                    tree.len()
                );
                for (i, edge) in tree.iter().enumerate() {
                    let (a, b, c) = edge.parts();
                    println!(
                        "        assert pair.1[{i}].source == {a} && pair.1[{i}].destination == {b} && pair.1[{i}].cost == {c}"
                    );
                }
            }
        }
        println!("    }}\n}}");
    }
    reordered(&order, &keys)
}

fn schedule(n: usize) -> bool {
    let work: Vec<_> = (0..n)
        .map(|i| Job::new(format!("j{i}"), 1 + i % 7, (i * 3 % 5) as u64))
        .collect();
    let mut sorted = work.clone();
    sorted.sort_unstable_by_key(|j| Reverse(j.profit));
    let order: Vec<_> = sorted
        .iter()
        .map(|j| j.name[1..].parse().unwrap())
        .collect();
    let keys: Vec<_> = work.iter().map(|j| j.profit).collect();
    service("Job", &keys, &order, true);
    println!("test \"schedule {n}\" {{\n    provide {{ SortJob{n} }} {{");
    println!("        let jobs: Vec<Job> = []");
    for j in &work {
        println!(
            "        jobs.push(Job {{ name: {:?}, deadline: {}, profit: {} }})",
            j.name, j.deadline, j.profit
        );
    }
    let expected = schedule_jobs(work);
    println!("        let result = schedule_jobs(move jobs)");
    println!(
        "        assert result.total_profit == {} && result.job_sequence.len() == {}",
        expected.total_profit,
        expected.job_sequence.len()
    );
    for (i, name) in expected.job_sequence.iter().enumerate() {
        println!("        assert result.job_sequence[{i}] == {name:?}");
    }
    println!("    }}\n}}");
    reordered(&order, &keys)
}

fn reordered(order: &[usize], keys: &[u64]) -> bool {
    order
        .windows(2)
        .any(|p| p[0] > p[1] && keys[p[0]] == keys[p[1]])
}

fn main() {
    println!("namespace baport");
    let (mut reversed_edges, mut reversed_jobs) = (false, false);
    for n in [0, 1, 2, 4, 8, 16, 19, 20, 21, 24, 32, 63] {
        reversed_edges |= trees(n);
        reversed_jobs |= schedule(n);
    }
    assert!(reversed_edges && reversed_jobs);
}
