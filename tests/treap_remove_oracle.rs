// Oracle for treap removal: the tree is constructed manually with fixed
// heap-ordered priorities, so every rotation decision is deterministic and
// the rows comparison is bit-exact. Serializes the complete state — value,
// priority and pre-order position of every node — plus the removal result
// after every operation, in exactly the baPackBranch layout.
fn emit_rows(node: &TreapNode<u32>, out: &mut String) {
    fn count(node: &TreapNode<u32>) -> u64 {
        1 + node.left.as_deref().map(count).unwrap_or(0)
            + node.right.as_deref().map(count).unwrap_or(0)
    }
    let ls = node.left.as_deref().map(count).unwrap_or(0);
    out.push_str(&format!("(({}u32,{}u64),{}u64),", node.value, node.priority as u64, ls));
    if let Some(l) = node.left.as_deref() { emit_rows(l, out) }
    if let Some(r) = node.right.as_deref() { emit_rows(r, out) }
}

fn rows_of(root: &Option<Box<TreapNode<u32>>>) -> String {
    let mut out = String::new();
    if let Some(r) = root.as_deref() { emit_rows(r, &mut out) }
    out
}

fn node(value: u32, priority: u64, left: Option<Box<TreapNode<u32>>>, right: Option<Box<TreapNode<u32>>>) -> Box<TreapNode<u32>> {
    Box::new(TreapNode { value, priority: priority as usize, left, right })
}

fn leaf(value: u32, priority: u64) -> Box<TreapNode<u32>> {
    node(value, priority, None, None)
}

// The fixed reference treap, heap-ordered and binary-search ordered:
//            (10, 100)
//           /         \
//       (5, 80)      (20, 90)
//       /    \       /      \
//    (2,50)(7,60) (15,40) (25,30)
fn reference() -> Option<Box<TreapNode<u32>>> {
    Some(node(
        10, 100,
        Some(node(5, 80, Some(leaf(2, 50)), Some(leaf(7, 60)))),
        Some(node(20, 90, Some(leaf(15, 40)), Some(leaf(25, 30)))),
    ))
}

pub fn remove_oracle() -> String {
    let mut out = String::new();
    // initial state before any removal
    let mut t = reference();
    out.push_str(&format!("I0=1:{};", rows_of(&t)));
    // leaf, absent, one-child-after-removal, two-children internal exercising
    // the rotation merge path, root with two children, repeated removal,
    // complete drain to empty
    for v in [2u32, 99, 7, 5, 20, 10, 25, 15, 20, 10, 5, 99] {
        let r = remove(&mut t, &v);
        out.push_str(&format!("R{}={}:{};", v, r as u8, rows_of(&t)));
    }
    // a second tree exercising deep rotations on the merge path: a chain-ish
    // shape where the successor swap cascades
    let mut t2 = Some(node(
        50, 200,
        Some(node(
            30, 150,
            Some(node(20, 100, Some(leaf(10, 90)), None)),
            Some(leaf(40, 80)),
        )),
        Some(leaf(70, 60)),
    ));
    out.push_str(&format!("I1=1:{};", rows_of(&t2)));
    for v in [30u32, 50, 20, 40, 10, 70] {
        let r = remove(&mut t2, &v);
        out.push_str(&format!("S{}={}:{};", v, r as u8, rows_of(&t2)));
    }
    // the wrapper two-level chain: Treap::remove drives the helper
    let mut w = Treap::new();
    for v in [8u32, 4, 12] {
        w.insert(v);
    }
    let mut had = Vec::new();
    for v in [4u32, 8, 12, 4] {
        had.push(w.remove(&v) as u8);
    }
    out.push_str(&format!("W0={};", had.iter().map(|b| b.to_string()).collect::<Vec<_>>().join("")));
    out
}
