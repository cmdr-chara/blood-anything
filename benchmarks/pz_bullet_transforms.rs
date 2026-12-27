//! Differential proofs for Bullet quaternion and transform operations.

use pz_bullet::bt::collision_object::DefaultMotionState;
use pz_bullet::bt::linear_math::{Mat3, Quat, Transform, Vec3};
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


#[derive(Clone, Copy)]
struct TransformCase {
    name: &'static str,
    transform: Transform,
}

#[derive(Clone, Copy)]
struct MotionCase {
    name: &'static str,
    state: DefaultMotionState,
}

fn vec3(x: f64, y: f64, z: f64, w: f64) -> Vec3 {
    Vec3 { x, y, z, w }
}

fn mat3(rows: [Vec3; 3]) -> Mat3 {
    Mat3 { el: rows }
}

fn transform(rows: [Vec3; 3], origin: Vec3) -> Transform {
    Transform {
        basis: mat3(rows),
        origin,
    }
}

fn motion(graphics: Transform, offset: Transform, start: Transform) -> DefaultMotionState {
    DefaultMotionState {
        graphics_world_trans: graphics,
        center_of_mass_offset: offset,
        start_world_trans: start,
    }
}

fn transform_cases() -> Vec<TransformCase> {
    vec![
        TransformCase {
            name: "identity translation",
            transform: transform(
                [
                    vec3(1.0, 0.0, 0.0, 7.0),
                    vec3(0.0, 1.0, 0.0, -8.0),
                    vec3(0.0, 0.0, 1.0, 9.0),
                ],
                vec3(3.0, -2.0, 0.5, -4.0),
            ),
        },
        TransformCase {
            name: "quarter turn",
            transform: transform(
                [
                    vec3(0.0, -1.0, 0.0, 0.0),
                    vec3(1.0, 0.0, 0.0, 0.0),
                    vec3(0.0, 0.0, 1.0, 0.0),
                ],
                vec3(3.0, -2.0, 0.5, 0.0),
            ),
        },
        TransformCase {
            name: "arbitrary basis",
            transform: transform(
                [
                    vec3(1.25, -2.5, 3.75, 10.0),
                    vec3(-4.5, 5.125, -6.25, -11.0),
                    vec3(7.5, -8.75, 9.875, 12.0),
                ],
                vec3(-0.125, 2.5, -4.75, 13.0),
            ),
        },
        TransformCase {
            name: "signed zeros subnormals",
            transform: transform(
                [
                    vec3(-0.0, f64::from_bits(1), 0.0, 1.0),
                    vec3(f64::from_bits(2), -0.0, -f64::from_bits(1), -1.0),
                    vec3(0.0, -f64::from_bits(2), -0.0, 2.0),
                ],
                vec3(-0.0, f64::from_bits(1), -f64::from_bits(2), 3.0),
            ),
        },
        TransformCase {
            name: "large finite overflow",
            transform: transform(
                [
                    vec3(f64::MAX, 1.0, -1.0, 0.0),
                    vec3(1.0, f64::MAX, 1.0, 0.0),
                    vec3(-1.0, 1.0, f64::MAX, 0.0),
                ],
                vec3(f64::MAX, -f64::MAX, 1.0, 0.0),
            ),
        },
        TransformCase {
            name: "nan payload",
            transform: transform(
                [
                    vec3(f64::from_bits(0x7ff8000000000001), 0.0, 0.0, 0.0),
                    vec3(0.0, 1.0, 0.0, 0.0),
                    vec3(0.0, 0.0, 1.0, 0.0),
                ],
                vec3(1.0, f64::from_bits(0xfff8000000000002), -1.0, 0.0),
            ),
        },
    ]
}

fn motion_cases(transforms: &[TransformCase]) -> Vec<MotionCase> {
    let identity = Transform::IDENTITY;
    vec![
        MotionCase {
            name: "identity offset",
            state: motion(transforms[1].transform, identity, transforms[2].transform),
        },
        MotionCase {
            name: "quarter turn offset",
            state: motion(
                transforms[2].transform,
                transforms[1].transform,
                transforms[0].transform,
            ),
        },
        MotionCase {
            name: "arbitrary offset",
            state: motion(
                transforms[1].transform,
                transforms[2].transform,
                transforms[0].transform,
            ),
        },
        MotionCase {
            name: "signed zeros",
            state: motion(
                transforms[3].transform,
                transforms[3].transform,
                transforms[0].transform,
            ),
        },
        MotionCase {
            name: "nan and large finite",
            state: motion(
                transforms[5].transform,
                transforms[4].transform,
                transforms[2].transform,
            ),
        },
    ]
}

fn assert_same_transform(name: &str, a: Transform, b: Transform) {
    for row in 0..3 {
        for (field, x, y) in [
            ("x", a.basis.el[row].x, b.basis.el[row].x),
            ("y", a.basis.el[row].y, b.basis.el[row].y),
            ("z", a.basis.el[row].z, b.basis.el[row].z),
            ("w", a.basis.el[row].w, b.basis.el[row].w),
        ] {
            assert_eq!(x.to_bits(), y.to_bits(), "{name} basis {row} {field}");
        }
    }
    for (field, x, y) in [
        ("x", a.origin.x, b.origin.x),
        ("y", a.origin.y, b.origin.y),
        ("z", a.origin.z, b.origin.z),
        ("w", a.origin.w, b.origin.w),
    ] {
        assert_eq!(x.to_bits(), y.to_bits(), "{name} origin {field}");
    }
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


fn vec_expr(value: Vec3) -> String {
    format!(
        "baVec({}, {}, {}, {})",
        f64_expr(value.x),
        f64_expr(value.y),
        f64_expr(value.z),
        f64_expr(value.w)
    )
}

fn mat_expr(value: Mat3) -> String {
    format!(
        "baMat({}, {}, {})",
        vec_expr(value.el[0]),
        vec_expr(value.el[1]),
        vec_expr(value.el[2])
    )
}

fn transform_expr(value: Transform) -> String {
    format!(
        "baTransform({}, {})",
        mat_expr(value.basis),
        vec_expr(value.origin)
    )
}

fn write_vec_asserts(out: &mut String, variable: &str, expected: Vec3) {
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

fn write_transform_asserts(out: &mut String, variable: &str, expected: Transform) {
    for row in 0..3 {
        write_vec_asserts(
            out,
            &format!("{variable}.basis.el[{row}]"),
            expected.basis.el[row],
        );
    }
    write_vec_asserts(out, &format!("{variable}.origin"), expected.origin);
}

fn emit_transform_case(out: &mut String, case: TransformCase) {
    let inverse = case.transform.inverse();
    let input = transform_expr(case.transform);
    writeln!(out, "test \"bullet transform inverse {}\" {{", case.name).unwrap();
    writeln!(
        out,
        "    let got = bt__linear_math__Transform_inverse({input})"
    )
    .unwrap();
    write_transform_asserts(out, "got", inverse);
    out.push_str("}\n\n");
}

fn emit_motion_case(out: &mut String, case: MotionCase) {
    let before = case.state;
    let graphics_before = case.state.graphics_world_trans;
    let offset_before = case.state.center_of_mass_offset;
    let start_before = case.state.start_world_trans;
    let got = case.state.get_world_transform();
    assert_same_transform(
        case.name,
        case.state.graphics_world_trans,
        graphics_before,
    );
    assert_same_transform(case.name, case.state.center_of_mass_offset, offset_before);
    assert_same_transform(case.name, case.state.start_world_trans, start_before);
    assert_same_transform(case.name, before.graphics_world_trans, graphics_before);

    writeln!(out, "test \"bullet motion state {}\" {{", case.name).unwrap();
    writeln!(
        out,
        "    let got = bt__collision_object__DefaultMotionState_get_world_transform(baMotion({}, {}, {}))",
        transform_expr(case.state.graphics_world_trans),
        transform_expr(case.state.center_of_mass_offset),
        transform_expr(case.state.start_world_trans),
    )
    .unwrap();
    write_transform_asserts(out, "got", got);
    out.push_str("}\n\n");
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

fn baVec(x: f64, y: f64, z: f64, w: f64) -> Vec3 {
    Vec3 { x: x, y: y, z: z, w: w }
}

fn baMat(row0: Vec3, row1: Vec3, row2: Vec3) -> Mat3 {
    Mat3 { el: [row0, row1, row2] }
}

fn baTransform(basis: Mat3, origin: Vec3) -> Transform {
    Transform { basis: basis, origin: origin }
}

fn baMotion(graphics: Transform, offset: Transform, start: Transform) -> DefaultMotionState {
    DefaultMotionState { graphics_world_trans: graphics, center_of_mass_offset: offset, start_world_trans: start }
}

"#,
    );
    for case in quat_cases() {
        emit_quat_case(&mut blood, case);
    }
    let transforms = transform_cases();
    for case in &transforms {
        emit_transform_case(&mut blood, *case);
    }
    for case in motion_cases(&transforms) {
        emit_motion_case(&mut blood, case);
    }
    std::fs::write(output.join("bullet_transforms_test.blood"), blood)
}
