// fixed priorities: the oracle builds the tree by direct insertion order
// then probes contains for present keys at every depth, absent keys
// (below min, above max, intermediate misses) and the empty tree; each
// probe line is key=result and the tree fingerprint afterwards proves
// the read-only descent never mutates state
pub fn contains_oracle() -> String {
    let mut lines = Vec::new();
    let mut tree: AVLTree<u32> = AVLTree::new();
    for v in [20u32, 10, 30, 5, 15, 25, 35, 3, 7, 12, 17] {
        tree.insert(v);
    }
    let fp = |t: &AVLTree<u32>| -> String {
        let mut acc = Vec::new();
        collect(t, &mut acc);
        acc.join(",")
    };
    fn collect(t: &AVLTree<u32>, acc: &mut Vec<String>) {
        // membership fingerprint via iterator
        let mut vals: Vec<u32> = t.iter().copied().collect();
        vals.sort();
        acc.push(format!("{:?}", vals));
    }
    let before = fp(&tree);
    for probe in [20u32, 10, 3, 17, 35, 5, 0, 1, 4, 6, 18, 22, 40, 100] {
        let r = tree.contains(&probe);
        lines.push(format!("p{probe}={} after={}", r as u8, fp(&tree) == before));
    }
    let empty: AVLTree<u32> = AVLTree::new();
    lines.push(format!("empty={}", empty.contains(&7) as u8));
    lines.join(";")
}
