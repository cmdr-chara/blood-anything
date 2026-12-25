//! Print Blood tests that compare the function-pointer bodies of
//! TheAlgorithms with the original modules, bit for bit.
#[allow(dead_code)]
mod area_under_curve;
#[allow(dead_code)]
mod heap;
#[allow(dead_code)]
mod newton_raphson;
#[allow(dead_code)]
mod ternary_search_min_max;
#[allow(dead_code)]
mod ternary_search_min_max_recursive;

use std::panic::catch_unwind;

fn cubic(x: f64) -> f64 {
    x * x * x - 2.0 * x - 5.0
}
fn cubic_slope(x: f64) -> f64 {
    3.0 * x * x - 2.0
}
fn hill(x: f32) -> f32 {
    3.0 - (x - 1.25) * (x - 1.25)
}
fn bowl(x: f32) -> f32 {
    (x + 0.75) * (x + 0.75) - 2.0
}
fn below(a: &u32, b: &u32) -> bool {
    a < b
}

fn main() {
    println!("fn probe_cubic(x: f64) -> f64 {{ x * x * x - 2.0f64 * x - 5.0f64 }}");
    println!("fn probe_slope(x: f64) -> f64 {{ 3.0f64 * x * x - 2.0f64 }}");
    println!("fn probe_hill(x: f32) -> f32 {{ 3.0f32 - (x - 1.25f32) * (x - 1.25f32) }}");
    println!("fn probe_bowl(x: f32) -> f32 {{ (x + 0.75f32) * (x + 0.75f32) - 2.0f32 }}");
    println!("fn probe_below(a: u32, b: u32) -> bool {{ a < b }}");
    println!("test \"function pointer math matches rust\" {{");
    for (start, end) in [(-2.5, 3.0), (3.0, -2.5), (0.0, 0.0), (1.0, 1e3), (0.1, 0.3)] {
        for steps in [1usize, 2, 7, 100] {
            let bits = area_under_curve::area_under_curve(start, end, cubic, steps).to_bits();
            println!("    assert area_under_curve({start:?}f64, {end:?}f64, probe_cubic, {steps}).to_bits() == {bits}");
        }
    }
    assert!(catch_unwind(|| area_under_curve::area_under_curve(0.0, 1.0, cubic, 0)).is_err());
    for guess in [2.0f64, -3.5, 0.1, 1e6] {
        let bits = newton_raphson::iteration(cubic, cubic_slope, guess).to_bits();
        println!(
            "    assert iteration(probe_cubic, probe_slope, {guess:?}f64).to_bits() == {bits}"
        );
        for rounds in [-1, 0, 1, 5, 40] {
            let bits = newton_raphson::find_root(cubic, cubic_slope, guess, rounds).to_bits();
            println!("    assert find_root(probe_cubic, probe_slope, {guess:?}f64, {rounds}).to_bits() == {bits}");
        }
    }
    println!("}}");
    println!("test \"function pointer searches match rust\" {{");
    for (start, end) in [
        (-4.0f32, 6.0f32),
        (0.0, 1.0),
        (2.0, 2.0),
        (6.0, -4.0),
        (-0.1, 7.3),
    ] {
        for precision in [0.5f32, 0.01, 0.001] {
            for (name, body, probe, shape) in [
                (
                    "max",
                    ternary_search_min_max::ternary_search_max
                        as fn(fn(f32) -> f32, f32, f32, f32) -> f32,
                    "probe_hill",
                    hill as fn(f32) -> f32,
                ),
                (
                    "min",
                    ternary_search_min_max::ternary_search_min,
                    "probe_bowl",
                    bowl,
                ),
                (
                    "max_rec",
                    ternary_search_min_max_recursive::ternary_search_max_rec,
                    "probe_hill",
                    hill,
                ),
                (
                    "min_rec",
                    ternary_search_min_max_recursive::ternary_search_min_rec,
                    "probe_bowl",
                    bowl,
                ),
            ] {
                let bits = body(shape, start, end, precision).to_bits();
                println!("    assert ternary_search_{name}({probe}, {start:?}f32, {end:?}f32, {precision:?}f32).to_bits() == {bits}");
            }
        }
    }
    println!("}}");
    println!("test \"function pointer heap accessors match rust\" {{");
    for size in 0..9usize {
        let items: Vec<u32> = (0..size as u32).collect();
        let mut heap = heap::Heap::new(below);
        for item in &items {
            heap.add(*item);
        }
        println!("    let heap{size} = Heap<u32> {{ items: {items:?}, comparator: probe_below }}");
        println!(
            "    assert data_structures__heap__Heap_T__len<u32>(heap{size}) == {}",
            heap.len()
        );
        println!(
            "    assert data_structures__heap__Heap_T__is_empty<u32>(heap{size}) == {}",
            heap.is_empty()
        );
        for at in 0..size + 2 {
            let parent = match heap.parent_idx(at) {
                Some(parent) => format!(".unwrap_or(99) == {parent}"),
                None => ".is_none()".into(),
            };
            println!("    assert data_structures__heap__Heap_T__parent_idx<u32>(heap{size}, {at}){parent}");
            println!("    assert data_structures__heap__Heap_T__children_present<u32>(heap{size}, {at}) == {}", heap.children_present(at));
            println!("    assert data_structures__heap__Heap_T__left_child_idx<u32>(heap{size}, {at}) == {}", heap.left_child_idx(at));
            println!("    assert data_structures__heap__Heap_T__right_child_idx<u32>(heap{size}, {at}) == {}", heap.right_child_idx(at));
        }
    }
    println!("}}");
}
