// Run the pinned Rust implementations and emit independent Blood checks.
// The test module exposes read-only access to the trained parameters.
mod classifier;

use classifier::{Kernel, SVC};
use ndarray::{Array1, s};
use std::fmt::Write;

fn vector(a: &Array1<f64>) -> String {
    let values = a
        .iter()
        .map(|x| format!("{x:?}f64"))
        .collect::<Vec<_>>()
        .join(", ");
    format!(
        "BaArray1F64 {{ data: [{values}], stride: {}i64 }}",
        a.strides()[0]
    )
}

fn input(n: usize, stride: isize) -> Array1<f64> {
    // At n = 8 the contiguous and strided dot products lose different terms.
    let values = [1e16, 1.0, -1e16, 1.0, 2.0, 0.25, 4.0, 1.0, -0.5];
    let a = Array1::zeros(n * stride.unsigned_abs());
    let mut view = a.slice_move(s![..;stride]);
    for (i, v) in view.iter_mut().enumerate() {
        *v = values[i % values.len()];
    }
    view
}

fn assert_vector(out: &mut String, name: &str, a: &Array1<f64>) {
    writeln!(out, "    assert {name}.data.len() == {}", a.len()).unwrap();
    writeln!(out, "    assert {name}.stride == {}i64", a.strides()[0]).unwrap();
    for (i, x) in a.iter().enumerate() {
        writeln!(
            out,
            "    assert {name}.data[{i}].to_bits() == {}u64",
            x.to_bits()
        )
        .unwrap();
    }
}

fn arrays() {
    for n in [0, 1, 2, 7, 8, 9, 15, 16, 17, 33] {
        for stride in [1, 2, -1, -3] {
            let a = input(n, stride);
            let b = Array1::ones(n);
            let mut out = format!(
                "test \"dot {n} stride {stride}\" {{\n    let a = {}\n    let b = {}\n",
                vector(&a),
                vector(&b)
            );
            writeln!(
                out,
                "    assert inner(a, b).to_bits() == {}u64",
                a.dot(&b).to_bits()
            )
            .unwrap();
            writeln!(
                out,
                "    assert inner(b, a).to_bits() == {}u64",
                b.dot(&a).to_bits()
            )
            .unwrap();
            out.push_str("    let update = step(b, a, 0.25f64)\n");
            let update = &b - 0.25 * &a;
            assert_vector(&mut out, "update", &update);
            writeln!(
                out,
                "    assert inner(update, b).to_bits() == {}u64",
                update.dot(&b).to_bits()
            )
            .unwrap();
            println!("{out}}}");
        }
    }
    for (i, (m, n)) in [(0, 1), (1, 0), (1, 5), (5, 1), (5, 5)]
        .into_iter()
        .enumerate()
    {
        let a = input(m, -1);
        let b = input(n, 2);
        let mut out = format!(
            "test \"broadcast {i}\" {{\n    let result = difference({}, {})\n",
            vector(&a),
            vector(&b)
        );
        assert_vector(&mut out, "result", &(&a - &b));
        println!("{out}}}");
    }
    for i in 0..2 {
        for j in 0..3 {
            let t = ndarray_probe::table(2, 3, i, j);
            println!("test \"matrix {i} {j}\" {{\n    let t = table(2, 3, {i}, {j})");
            for ((x, y), v) in t.indexed_iter() {
                println!(
                    "    assert read(t, {x}, {y}).to_bits() == {}u64",
                    v.to_bits()
                );
            }
            println!("}}");
        }
    }
}

fn training() {
    for (n, points) in [
        vec![vec![1.0, 0.0], vec![0.0, 1.0]],
        vec![
            vec![0.0, 1.0],
            vec![0.0, 2.0],
            vec![1.0, 1.0],
            vec![1.0, 2.0],
        ],
        vec![vec![3.0], vec![3.0]],
        vec![
            vec![0.1, 1.5, 0.25],
            vec![1.5, -0.2, 2.0],
            vec![0.3, 1.0, 0.75],
        ],
    ]
    .into_iter()
    .enumerate()
    {
        let x: Vec<_> = points.into_iter().map(Array1::from_vec).collect();
        let data = x.iter().map(vector).collect::<Vec<_>>().join(", ");
        let y = Array1::from_shape_fn(x.len(), |i| if 2 * i < x.len() { 1.0 } else { -1.0 });
        for (k, kernel, tag) in [
            (0, Kernel::Linear, ".Linear"),
            (1, Kernel::Rbf { gamma: 0.5 }, ".Rbf { gamma: 0.5 }"),
        ] {
            for c in [0.125, 3.0] {
                let mut model = SVC::new(kernel.clone(), c).unwrap();
                model.fit(&x, &y).unwrap();
                let mut out = format!(
                    r#"test "model {n} {k} {c}" {{
    provide {{ BaFfi }} {{
    let x: Vec<BaArray1F64> = [{data}]
    let y = {}
    let model = match (try SVC_new({tag}, {c:?}f64)) {{ .Ok(m) => m, .Err(_) => {{ assert false }} }}
    assert match (try SVC_fit(mut model, x, y)) {{ .Ok(_) => true, .Err(_) => false }}
    assert SVC_n_support_vectors(model) == {}
    assert model.offset.to_bits() == {}u64
"#,
                    vector(&y),
                    model.n_support_vectors(),
                    model.parameters().1.to_bits()
                );
                assert_vector(&mut out, "model.optimum", model.parameters().0);
                for (i, v) in x.iter().enumerate() {
                    writeln!(
                        out,
                        "    assert SVC_predict(model, x[{i}]).to_bits() == {}u64",
                        model.predict(v).to_bits()
                    )
                    .unwrap();
                }
                // Mutating the caller's arrays must leave the fitted model intact.
                out.push_str("    x[0].data[0] = 123.0\n    y.data[0] = -9.0\n");
                assert_vector(&mut out, "model.observations[0]", &x[0]);
                assert_vector(&mut out, "model.classes", &y);
                println!("{out}    }}\n}}");
            }
        }
    }
}

fn errors() {
    for (gamma, c) in [(-1.0, -1.0), (0.0, 1.0), (0.5, 0.0)] {
        let err = SVC::new(Kernel::Rbf { gamma }, c).unwrap_err();
        println!(
            r#"test "new {gamma} {c}" {{
    assert match (try SVC_new(.Rbf {{ gamma: {gamma:?} }}, {c:?})) {{
        .Err(e) => match e.value {{ .{err:?} => true, _ => false }},
        _ => false
    }}
}}"#
        );
    }
    for (m, n) in [(0, 1), (1, 0), (2, 1)] {
        let mut svc = SVC::new(Kernel::Linear, 1.0).unwrap();
        let x = vec![Array1::ones(1); m];
        let y = Array1::ones(n);
        let err = svc.fit(&x, &y).unwrap_err();
        let rows = x.iter().map(vector).collect::<Vec<_>>().join(", ");
        println!(
            r#"test "fit {m} {n}" {{
    provide {{ BaFfi }} {{
        let x: Vec<BaArray1F64> = [{rows}]
        let model = match (try SVC_new(.Linear, 1.0)) {{ .Ok(m) => m, .Err(_) => {{ assert false }} }}
        assert match (try SVC_fit(mut model, x, {})) {{
            .Err(e) => match e.value {{ .{err:?} => true, _ => false }},
            _ => false
        }}
        assert model.observations.len() == 0 && model.classes.data.len() == 0
    }}
}}"#,
            vector(&y)
        );
    }
}

fn main() {
    arrays();
    println!("// classifier");
    training();
    errors();
}
