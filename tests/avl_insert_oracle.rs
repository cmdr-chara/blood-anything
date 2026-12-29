
// Oracle: serializes the complete tree state as packed rows after every
// operation, in exactly the baPackBranch pre-order layout.
fn emit_rows(node: &AVLNode<u32>, out: &mut String) {
    fn count(node: &AVLNode<u32>) -> u64 {
        1 + node.left.as_deref().map(count).unwrap_or(0)
            + node.right.as_deref().map(count).unwrap_or(0)
    }
    let ls = node.left.as_deref().map(count).unwrap_or(0);
    out.push_str(&format!("(({}u32,{}u64),{}u64),", node.value, node.height, ls));
    if let Some(l) = node.left.as_deref() { emit_rows(l, out) }
    if let Some(r) = node.right.as_deref() { emit_rows(r, out) }
}

fn rows_of(root: &Option<Box<AVLNode<u32>>>) -> String {
    let mut out = String::new();
    if let Some(r) = root.as_deref() { emit_rows(r, &mut out) }
    out
}

pub fn insert_oracle() -> String {
    let mut out = String::new();
    let mut t = AVLTree::new();
    for v in [1u32, 2, 3, 4, 5, 6, 7] {
        let r = t.insert(v);
        out.push_str(&format!("A{}={}:{};", v, r as u8, rows_of(&t.root)));
    }
    let mut t2 = AVLTree::new();
    for v in [9u32, 8, 7, 6, 5, 4, 3] {
        let r = t2.insert(v);
        out.push_str(&format!("D{}={}:{};", v, r as u8, rows_of(&t2.root)));
    }
    let mut t3 = AVLTree::new();
    for v in [10u32, 4, 8, 2, 6, 12, 14, 1, 3, 5, 7, 6, 10, 1, 15, 13] {
        let r = t3.insert(v);
        out.push_str(&format!("M{}={}:{};", v, r as u8, rows_of(&t3.root)));
    }
    let mut t4 = AVLTree::new();
    let r = t4.insert(42u32);
    out.push_str(&format!("E42={}:{};", r as u8, rows_of(&t4.root)));
    let mut root: Option<Box<AVLNode<u32>>> = None;
    for v in [5u32, 3, 8, 2, 4, 7, 9] {
        let r = insert(&mut root, v);
        out.push_str(&format!("H{}={}:{};", v, r as u8, rows_of(&root)));
    }
    // take_min drains the tree in ascending order; each step records the
    // removed value, whether anything was removed, and the rows after.
    let mut tmin: Option<Box<AVLNode<u32>>> = None;
    for v in [5u32, 3, 8, 2, 4, 7, 9] {
        insert(&mut tmin, v);
    }
    for step in 0..8u32 {
        let taken = take_min(&mut tmin);
        let mark = taken.as_ref().map(|n| n.value).unwrap_or(0);
        out.push_str(&format!("T{}={}:{};", step, mark, rows_of(&tmin)));
    }
    // remove: present values in mixed order, absent values, repeated removal;
    // result and complete rows after every operation
    let mut tr = AVLTree::new();
    for v in [8u32, 4, 12, 2, 6, 10, 14, 1, 3, 5, 7, 9, 11, 13, 15] {
        tr.insert(v);
    }
    for v in [1u32, 15, 8, 4, 4, 99, 12, 2, 14, 6, 10, 5, 7, 9, 11, 13, 3] {
        let r = tr.remove(&v);
        out.push_str(&format!("R{}={}:{};", v, r as u8, rows_of(&tr.root)));
    }
    // remove invoked directly on the rows place through the generic helper:
    // mixed present/absent values at varying depth after rotations
    let mut rx: Option<Box<AVLNode<u32>>> = None;
    for v in [20u32, 10, 30, 5, 15, 25, 35, 3, 7] {
        insert(&mut rx, v);
    }
    for v in [3u32, 20, 99, 10, 30, 5, 15, 25, 35, 7] {
        let r = remove(&mut rx, &v);
        out.push_str(&format!("X{}={}:{};", v, r as u8, rows_of(&rx)));
    }
    // merge invoked directly on whole subtree roots: balanced, skewed and
    // single-element combinations record the merged rows
    let merge_case = |lv: &[u32], rv: &[u32], tag: u32, out: &mut String| {
        let mut ml: Option<Box<AVLNode<u32>>> = None;
        for v in lv { insert(&mut ml, *v); }
        let mut mr: Option<Box<AVLNode<u32>>> = None;
        for v in rv { insert(&mut mr, *v); }
        let merged = merge(ml.take().unwrap(), mr.take().unwrap());
        let wrapper = Some(merged);
        out.push_str(&format!("G{}=1:{};", tag, rows_of(&wrapper)));
    };
    merge_case(&[3u32, 1, 2], &[8u32, 7, 9], 0, &mut out);
    merge_case(&[5u32], &[10u32, 8, 12, 11], 1, &mut out);
    merge_case(&[1u32, 2, 3, 4, 5], &[6u32], 2, &mut out);
    // clear_returning is the proven reassignment+return shape: the tree is
    // emptied and the writeback must stay dead
    let mut tc: Option<Box<AVLNode<u32>>> = None;
    for v in [5u32, 3, 8] {
        insert(&mut tc, v);
    }
    clear_returning(&mut tc);
    out.push_str(&format!("C0=1:{};", rows_of(&tc)));
    let mut te: Option<Box<AVLNode<u32>>> = None;
    clear_returning(&mut te);
    out.push_str(&format!("C1=1:{};", rows_of(&te)));
    out
}
