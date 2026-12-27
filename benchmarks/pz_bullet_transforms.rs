//! Differential proofs for Bullet quaternion and transform operations.

use pz_bullet::bt::linear_math::Quat;
use std::fmt::Write;

#[derive(Clone, Copy)]
struct QuatCase {
    name: &'static str,
    this: Quat,
    qd: Quat,
}

fn quat(x: f64, y: f64, z: f64, w: f64) -> Quat {
    Quat::new(x, y, z, w)
}

fn quat_cases() -> Vec<QuatCase> {
    vec![
        QuatCase {
            name: "identity orthogonal tie",
            this: quat(0.0, 0.0, 0.0, 1.0),
            qd: quat(0.0, 1.0, 0.0, 0.0),
        },
        QuatCase {
            name: "same nonzero",
            this: quat(0.25, -0.5, 0.75, 1.0),
            qd: quat(0.25, -0.5, 0.75, 1.0),
        },
        QuatCase {
            name: "opposite sign",
            this: quat(0.25, -0.5, 0.75, 1.0),
            qd: quat(-0.25, 0.5, -0.75, -1.0),
        },
        QuatCase {
            name: "signed zeros",
            this: quat(-0.0, 0.0, -0.0, 1.0),
            qd: quat(0.0, -0.0, 0.0, -1.0),
        },
        QuatCase {
            name: "non unit decimals",
            this: quat(3.5, -2.25, 0.125, -4.75),
            qd: quat(-1.5, 2.0, 5.5, 0.0625),
        },
        QuatCase {
            name: "large finite overflow",
            this: quat(f64::MAX, 1.0, -1.0, 0.5),
            qd: quat(f64::MAX, -1.0, 1.0, -0.5),
        },
        QuatCase {
            name: "subnormals",
            this: quat(f64::from_bits(1), -f64::from_bits(2), 0.0, 1.0),
            qd: quat(-f64::from_bits(1), f64::from_bits(2), -0.0, -1.0),
        },
        QuatCase {
            name: "nan payload",
            this: quat(f64::from_bits(0x7ff8000000000001), 0.0, 0.0, 1.0),
            qd: quat(0.0, f64::from_bits(0xfff8000000000002), 0.0, -1.0),
        },
    ]
}

fn f64_expr(value: f64) -> String {
    format!("f64.from_bits({}u64)", value.to_bits())
}

fn quat_expr(value: Quat) -> String {
    format!(
        "baQuat({}, {}, {}, {})",
        f64_expr(value.x),
        f64_expr(value.y),
        f64_expr(value.z),
        f64_expr(value.w)
    )
}

fn write_quat_asserts(out: &mut String, variable: &str, expected: Quat) {
    for (field, value) in [
        ("x", expected.x),
        ("y", expected.y),
        ("z", expected.z),
        ("w", expected.w),
    ] {
        writeln!(
            out,
            "    assert {variable}.{field}.to_bits() == {}u64",
            value.to_bits()
        )
        .unwrap();
    }
}

fn emit_quat_case(out: &mut String, case: QuatCase) {
    let inverse = case.this.inverse();
    let nearest = case.this.nearest(&case.qd);
    let farthest = case.this.farthest(&case.qd);
    let this = quat_expr(case.this);
    let qd = quat_expr(case.qd);

    writeln!(out, "test \"bullet quat {}\" {{", case.name).unwrap();
    writeln!(out, "    let inv = bt__linear_math__Quat_inverse({this})").unwrap();
    write_quat_asserts(out, "inv", inverse);
    writeln!(
        out,
        "    let nearest = bt__linear_math__Quat_nearest({this}, {qd})"
    )
    .unwrap();
    write_quat_asserts(out, "nearest", nearest);
    writeln!(
        out,
        "    let farthest = bt__linear_math__Quat_farthest({this}, {qd})"
    )
    .unwrap();
    write_quat_asserts(out, "farthest", farthest);
    out.push_str("}\n\n");
}

pub fn generate(output: &std::path::Path) -> std::io::Result<()> {
    let mut blood = String::from(
        r#"namespace ba_pz_bullet

fn baQuat(x: f64, y: f64, z: f64, w: f64) -> Quat {
    Quat { x: x, y: y, z: z, w: w }
}

"#,
    );
    for case in quat_cases() {
        emit_quat_case(&mut blood, case);
    }
    std::fs::write(output.join("bullet_transforms_test.blood"), blood)
}
