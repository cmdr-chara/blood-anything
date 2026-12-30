//! Rust-derived order comparisons for flattening shared option iterators in PZ.

use std::fmt::Write;
use std::path::Path;

use pz_bullet::bt::broadphase::simple_pair_cache::{HashedSimplePairCache, SimplePair};
use pz_bullet::bt::dispatch::{Algorithm, CollisionDispatcher};
use pz_world::{IsoMetaGrid, ZoneId};

use crate::pz_private_state::render_value;

struct ZoneCase {
    initial: Vec<u32>,
    chunks: Vec<(usize, Vec<u32>)>,
}

fn zone_cases() -> Vec<ZoneCase> {
    vec![
        ZoneCase {
            initial: vec![5, 90],
            chunks: vec![
                (0, vec![5, 2, 5]),
                (2, vec![2, 7]),
                (31, vec![9]),
                (32, vec![7, 1]),
                (1023, vec![1, 4]),
            ],
        },
        ZoneCase {
            initial: vec![2, u32::MAX],
            chunks: vec![
                (1, vec![2]),
                (2, vec![]),
                (3, vec![3, 2, 3]),
                (1023, vec![u32::MAX, 4]),
            ],
        },
    ]
}

fn zone_expected(case: &ZoneCase) -> Vec<u32> {
    let mut grid = IsoMetaGrid::blank(0, 0, 0, 0);
    assert!(grid.create_cell(0, 0).is_some());
    for (index, zones) in &case.chunks {
        let chunk = grid
            .meta_chunk_mut(0, 0, *index)
            .expect("zone fixture chunk");
        for zone in zones {
            chunk.add_zone(ZoneId(*zone));
        }
    }
    let cell = grid.get_cell_data(0, 0).expect("zone fixture cell");
    let mut out: Vec<ZoneId> = case.initial.iter().copied().map(ZoneId).collect();
    cell.get_zones_unique(&mut out);
    out.into_iter().map(|id| id.0).collect()
}

fn zone_id_vector(values: &[u32]) -> String {
    let values = values
        .iter()
        .map(|value| format!("zoneContactZoneId({value}u32)"))
        .collect::<Vec<_>>()
        .join(", ");
    format!("[{values}]")
}

fn zone_helpers(types: &str) -> String {
    let chunk_zero = render_value(types, "IsoMetaChunk", &[], "chunk");
    format!(
        "fn zoneContactZoneId(value: u32) -> ZoneId {{ ZoneId {{ field0: value }} }}
fn zoneContactChunk(zones: Vec<ZoneId>) -> IsoMetaChunk {{
    let chunk: IsoMetaChunk = {chunk_zero}
    chunk.zones = zones.clone()
    chunk
}}
fn zoneContactNoChunk() -> Option<IsoMetaChunk> {{ Option<IsoMetaChunk>.None }}
"
    )
}

fn zone_fixture(types: &str, case: &ZoneCase, index: usize) -> String {
    let cell_zero = render_value(types, "IsoMetaCell", &[], "cell");
    let mut text = format!(
        "fn zoneContactCell{index}() -> IsoMetaCell {{
    let cell: IsoMetaCell = {cell_zero}
    while cell.chunk_map.len() < 1024u64 {{ cell.chunk_map.push(zoneContactNoChunk()) }}
"
    );
    for (chunk_index, zones) in &case.chunks {
        writeln!(
            text,
            "    cell.chunk_map[{chunk_index}] = Option<IsoMetaChunk>.Some(zoneContactChunk({}))",
            zone_id_vector(zones)
        )
        .unwrap();
    }
    text.push_str("    cell\n}\n");
    text
}

fn generate_zones(output: &Path) -> std::io::Result<()> {
    let types = std::fs::read_to_string(output.join("pz_world/mod.blood"))?;
    let mut test = String::from("namespace ba_pz_world\n");
    test.push_str(&zone_helpers(&types));
    for (index, case) in zone_cases().iter().enumerate() {
        test.push_str(&zone_fixture(&types, case, index));
        let expected = zone_expected(case);
        writeln!(test, "test \"zones unique initial order {index}\" {{").unwrap();
        writeln!(
            test,
            "    let out: Vec<ZoneId> = {}",
            zone_id_vector(&case.initial)
        )
        .unwrap();
        writeln!(
            test,
            "    meta_grid__IsoMetaCell_get_zones_unique(zoneContactCell{index}(), mut out)"
        )
        .unwrap();
        writeln!(test, "    assert out.len() == {}u64", expected.len()).unwrap();
        for (position, value) in expected.iter().enumerate() {
            writeln!(test, "    assert out[{position}].field0 == {value}u32").unwrap();
        }
        test.push_str("}\n");
    }
    std::fs::write(output.join("zone_unique_test.blood"), test)
}

fn option_u64(value: Option<usize>) -> String {
    match value {
        Some(value) => format!("Option<u64>.Some({value}u64)"),
        None => "Option<u64>.None".to_string(),
    }
}

fn option_u64_vector(values: &[Option<usize>]) -> String {
    let values = values
        .iter()
        .map(|value| option_u64(*value))
        .collect::<Vec<_>>()
        .join(", ");
    format!("[{values}]")
}

fn i32_vector(values: &[i32]) -> String {
    let values = values
        .iter()
        .map(|value| format!("{value}i32"))
        .collect::<Vec<_>>()
        .join(", ");
    format!("[{values}]")
}

fn blood_pair(pair: &SimplePair) -> String {
    format!(
        "SimplePair {{ index_a: {}i32, index_b: {}i32, user_pointer: {} }}",
        pair.index_a,
        pair.index_b,
        option_u64(pair.user_pointer)
    )
}

fn blood_cache(cache: &HashedSimplePairCache) -> String {
    let pairs = cache
        .overlapping_pair_array
        .iter()
        .map(blood_pair)
        .collect::<Vec<_>>()
        .join(", ");
    format!(
        "HashedSimplePairCache {{ overlapping_pair_array: [{pairs}], capacity: {}u64, hash_table: {}, next: {} }}",
        cache.capacity,
        i32_vector(&cache.hash_table),
        i32_vector(&cache.next)
    )
}

fn blood_algorithm(algorithm: &Algorithm) -> String {
    match algorithm {
        Algorithm::ConvexConvex {
            manifold,
            own_manifold,
            num_perturbation_iterations,
            minimum_points_perturbation_threshold,
        } => format!(
            "Algorithm.ConvexConvex {{ manifold: {}, own_manifold: {own_manifold}, num_perturbation_iterations: {num_perturbation_iterations}i32, minimum_points_perturbation_threshold: {minimum_points_perturbation_threshold}i32 }}",
            option_u64(*manifold)
        ),
        Algorithm::Compound {
            child_algorithms,
            is_swapped,
            shared_manifold,
            compound_shape_revision,
        } => format!(
            "Algorithm.Compound {{ child_algorithms: {}, is_swapped: {is_swapped}, shared_manifold: {}, compound_shape_revision: {compound_shape_revision}i32 }}",
            option_u64_vector(child_algorithms),
            option_u64(*shared_manifold)
        ),
        Algorithm::CompoundCompound {
            cache,
            shared_manifold,
            compound_shape_revision0,
            compound_shape_revision1,
        } => format!(
            "Algorithm.CompoundCompound {{ cache: {}, shared_manifold: {}, compound_shape_revision0: {compound_shape_revision0}i32, compound_shape_revision1: {compound_shape_revision1}i32 }}",
            blood_cache(cache),
            option_u64(*shared_manifold)
        ),
        Algorithm::BoxBox {
            manifold,
            own_manifold,
        } => format!(
            "Algorithm.BoxBox {{ manifold: {}, own_manifold: {own_manifold} }}",
            option_u64(*manifold)
        ),
        Algorithm::SphereSphere {
            manifold,
            own_manifold,
        } => format!(
            "Algorithm.SphereSphere {{ manifold: {}, own_manifold: {own_manifold} }}",
            option_u64(*manifold)
        ),
        Algorithm::Empty => "Algorithm.Empty".to_string(),
    }
}

fn box_algorithm(manifold: Option<usize>, own_manifold: bool) -> Algorithm {
    Algorithm::BoxBox {
        manifold,
        own_manifold,
    }
}

fn sphere_algorithm(manifold: Option<usize>, own_manifold: bool) -> Algorithm {
    Algorithm::SphereSphere {
        manifold,
        own_manifold,
    }
}

fn convex_algorithm(manifold: Option<usize>, own_manifold: bool) -> Algorithm {
    Algorithm::ConvexConvex {
        manifold,
        own_manifold,
        num_perturbation_iterations: 0,
        minimum_points_perturbation_threshold: 3,
    }
}

fn compound(children: Vec<Option<usize>>) -> Algorithm {
    Algorithm::Compound {
        child_algorithms: children,
        is_swapped: false,
        shared_manifold: None,
        compound_shape_revision: 0,
    }
}

fn pair_cache(pairs: &[(i32, i32, Option<usize>)]) -> HashedSimplePairCache {
    let mut cache = HashedSimplePairCache::new();
    for (a, b, user_pointer) in pairs {
        let index = cache.add_overlapping_pair(*a, *b);
        cache.overlapping_pair_array[index].user_pointer = *user_pointer;
    }
    cache
}

fn compound_compound(cache: HashedSimplePairCache) -> Algorithm {
    Algorithm::CompoundCompound {
        cache,
        shared_manifold: None,
        compound_shape_revision0: 0,
        compound_shape_revision1: 0,
    }
}

fn contact_cases() -> Vec<(Vec<Option<Algorithm>>, usize, Vec<usize>)> {
    let nested = vec![
        Some(Algorithm::Empty),
        Some(box_algorithm(Some(11), true)),
        Some(box_algorithm(Some(12), false)),
        Some(sphere_algorithm(None, true)),
        Some(convex_algorithm(Some(13), true)),
        Some(sphere_algorithm(Some(14), true)),
        Some(compound(vec![Some(4), None, Some(5)])),
        Some(compound(vec![Some(1), Some(2), Some(6), Some(0)])),
    ];
    let cache = pair_cache(&[
        (0, 1, Some(1)),
        (0, 2, None),
        (1, 2, Some(4)),
        (2, 3, Some(2)),
    ]);
    let compound_compound = vec![
        Some(Algorithm::Empty),
        Some(box_algorithm(Some(21), true)),
        Some(convex_algorithm(Some(22), false)),
        Some(sphere_algorithm(Some(23), true)),
        Some(compound(vec![Some(3), None])),
        Some(compound_compound(cache)),
    ];
    vec![(nested, 7, vec![70, 71]), (compound_compound, 5, vec![90])]
}

fn contact_expected(
    algorithms: &[Option<Algorithm>],
    root: usize,
    initial: &[usize],
) -> Vec<usize> {
    let mut dispatcher = CollisionDispatcher::new();
    dispatcher.algorithms = algorithms.to_vec();
    let mut out = initial.to_vec();
    dispatcher.get_all_contact_manifolds(root, &mut out);
    out
}

fn blood_algorithms(algorithms: &[Option<Algorithm>], index: usize) -> String {
    let mut text = format!(
        "fn contactAlgorithms{index}() -> Vec<Option<Algorithm>> {{
    let algorithms: Vec<Option<Algorithm>> = []
"
    );
    for algorithm in algorithms {
        let value = match algorithm {
            Some(algorithm) => format!("Option<Algorithm>.Some({})", blood_algorithm(algorithm)),
            None => "contactNoAlgorithm()".to_string(),
        };
        writeln!(text, "    algorithms.push({value})").unwrap();
    }
    text.push_str("    algorithms\n}\n");
    text
}

fn contact_initial(values: &[usize]) -> String {
    let values = values
        .iter()
        .map(|value| format!("{value}u64"))
        .collect::<Vec<_>>()
        .join(", ");
    format!("[{values}]")
}

fn generate_contacts(output: &Path) -> std::io::Result<()> {
    let types = std::fs::read_to_string(output.join("pz_bullet/mod.blood"))?;
    let dispatcher_zero = render_value(&types, "CollisionDispatcher", &[], "dispatcher");
    let mut test = String::from("namespace ba_pz_bullet\n");
    test.push_str("fn contactNoAlgorithm() -> Option<Algorithm> { Option<Algorithm>.None }\n");
    for (index, (algorithms, root, initial)) in contact_cases().iter().enumerate() {
        test.push_str(&blood_algorithms(algorithms, index));
        writeln!(
            test,
            "fn contactDispatcher{index}() -> CollisionDispatcher {{
    let dispatcher: CollisionDispatcher = {dispatcher_zero}
    dispatcher.algorithms = contactAlgorithms{index}()
    dispatcher
}}"
        )
        .unwrap();
        let expected = contact_expected(algorithms, *root, initial);
        writeln!(test, "test \"contact manifold initial order {index}\" {{").unwrap();
        writeln!(test, "    let out: Vec<u64> = {}", contact_initial(initial)).unwrap();
        writeln!(
            test,
            "    bt__dispatch__CollisionDispatcher_get_all_contact_manifolds(contactDispatcher{index}(), {root}u64, mut out)"
        )
        .unwrap();
        writeln!(test, "    assert out.len() == {}u64", expected.len()).unwrap();
        for (position, value) in expected.iter().enumerate() {
            writeln!(test, "    assert out[{position}] == {value}u64").unwrap();
        }
        test.push_str("}\n");
    }
    std::fs::write(output.join("contact_manifolds_test.blood"), test)
}

pub fn generate(output: &Path) -> std::io::Result<()> {
    generate_zones(output)?;
    generate_contacts(output)
}
