//! Differential proofs for Bullet quaternion velocity and axis-angle helpers.

use pz_bullet::bt::linear_math::{Quat, Vec3, transform_util};
use std::fmt::Write;

#[derive(Clone, Copy)]
struct DiffCase {
    name: &'static str,
    orn0: Quat,
    orn1: Quat,
}

#[derive(Clone, Copy)]
struct VelocityCase {
    name: &'static str,
    pos0: Vec3,
    pos1: Vec3,
    orn0: Quat,
    orn1: Quat,
    time_step: f64,
}

fn quat(x: f64, y: f64, z: f64, w: f64) -> Quat {
    Quat::new(x, y, z, w)
}

fn vec3(x: f64, y: f64, z: f64, w: f64) -> Vec3 {
    Vec3 { x, y, z, w }
}

fn diff_cases() -> Vec<DiffCase> {
    let half = std::f64::consts::FRAC_1_SQRT_2;
    let z90 = quat(0.0, 0.0, half, half);
    vec![
        DiffCase {
            name: "identity identical",
            orn0: Quat::IDENTITY,
            orn1: Quat::IDENTITY,
        },
        DiffCase {
            name: "quarter turn z",
            orn0: Quat::IDENTITY,
            orn1: z90,
        },
        DiffCase {
            name: "opposite sign same rotation",
            orn0: Quat::IDENTITY,
            orn1: quat(-0.0, -0.0, -half, -half),
        },
        DiffCase {
            name: "tie orthogonal",
            orn0: quat(1.0, 0.0, 0.0, 0.0),
            orn1: quat(0.0, 1.0, 0.0, 0.0),
        },
        DiffCase {
            name: "near identity subnormal",
            orn0: Quat::IDENTITY,
            orn1: quat(f64::from_bits(1), 0.0, 0.0, 1.0),
        },
        DiffCase {
            name: "non unit decimals",
            orn0: quat(0.25, -0.5, 0.75, 1.0),
            orn1: quat(-1.5, 2.0, 5.5, 0.0625),
        },
        DiffCase {
            name: "signed zeros",
            orn0: quat(-0.0, 0.0, -0.0, 1.0),
            orn1: quat(0.0, -0.0, 0.0, -1.0),
        },
        DiffCase {
            name: "large finite overflow",
            orn0: quat(f64::MAX, 1.0, -1.0, 0.5),
            orn1: quat(f64::MAX, -1.0, 1.0, -0.5),
        },
        DiffCase {
            name: "nan payload",
            orn0: quat(f64::from_bits(0x7ff8000000000001), 0.0, 0.0, 1.0),
            orn1: quat(0.0, f64::from_bits(0xfff8000000000002), 0.0, -1.0),
        },
    ]
}

fn velocity_cases(diff: &[DiffCase]) -> Vec<VelocityCase> {
    vec![
        VelocityCase {
            name: "equal rotation linear",
            pos0: vec3(1.0, -2.0, 0.5, 8.0),
            pos1: vec3(2.5, -1.0, -0.75, -9.0),
            orn0: Quat::IDENTITY,
            orn1: Quat::IDENTITY,
            time_step: 0.5,
        },
        VelocityCase {
            name: "quarter turn movement",
            pos0: vec3(-1.25, 2.5, 0.125, 1.0),
            pos1: vec3(3.75, -4.5, 5.0, -1.0),
            orn0: diff[1].orn0,
            orn1: diff[1].orn1,
            time_step: 0.125,
        },
        VelocityCase {
            name: "opposite sign negative step",
            pos0: vec3(-0.0, f64::from_bits(1), 4.0, 0.0),
            pos1: vec3(0.0, -f64::from_bits(1), -8.0, 0.0),
            orn0: diff[2].orn0,
            orn1: diff[2].orn1,
            time_step: -0.25,
        },
        VelocityCase {
            name: "non unit decimals",
            pos0: vec3(1e100, -1e-100, 0.0, 0.0),
            pos1: vec3(-1e100, 1e-100, 0.0, 0.0),
            orn0: diff[5].orn0,
            orn1: diff[5].orn1,
            time_step: 3.0,
        },
        VelocityCase {
            name: "subnormal step",
            pos0: vec3(1.0, 0.0, 0.0, 0.0),
            pos1: vec3(1.0 + f64::EPSILON, 0.0, 0.0, 0.0),
            orn0: diff[1].orn0,
            orn1: diff[1].orn1,
            time_step: f64::from_bits(1),
        },
        VelocityCase {
            name: "nan payload",
            pos0: vec3(f64::from_bits(0x7ff8000000000001), 0.0, 0.0, 0.0),
            pos1: vec3(0.0, f64::from_bits(0xfff8000000000002), 0.0, 0.0),
            orn0: diff[8].orn0,
            orn1: diff[8].orn1,
            time_step: 1.0,
        },
    ]
}

fn f64_expr(value: f64) -> String {
    format!("f64.from_bits({}u64)", value.to_bits())
}

fn vec_expr(value: Vec3) -> String {
    format!(
        "baVelVec({}, {}, {}, {})",
        f64_expr(value.x),
        f64_expr(value.y),
        f64_expr(value.z),
        f64_expr(value.w)
    )
}

fn quat_expr(value: Quat) -> String {
    format!(
        "baVelQuat({}, {}, {}, {})",
        f64_expr(value.x),
        f64_expr(value.y),
        f64_expr(value.z),
        f64_expr(value.w)
    )
}

fn write_float_assert(out: &mut String, expression: &str, expected: f64) {
    // Rust does not specify which payload an arithmetic NaN carries. Compare
    // exact bits for every defined result and the NaN class for those results.
    if expected.is_nan() {
        writeln!(out, "    assert {expression}.is_nan()").unwrap();
    } else {
        writeln!(
            out,
            "    assert {expression}.to_bits() == {}u64",
            expected.to_bits()
        )
        .unwrap();
    }
}

fn write_vec_asserts(out: &mut String, variable: &str, expected: Vec3) {
    for (field, value) in [
        ("x", expected.x),
        ("y", expected.y),
        ("z", expected.z),
        ("w", expected.w),
    ] {
        write_float_assert(out, &format!("{variable}.{field}"), value);
    }
}

fn emit_diff_case(out: &mut String, case: DiffCase) {
    let (axis, angle) =
        transform_util::calculate_diff_axis_angle_quaternion(&case.orn0, &case.orn1);
    writeln!(out, "test \"bullet diff axis {}\" {{", case.name).unwrap();
    writeln!(out, "    provide {{ BaFfi }} {{").unwrap();
    writeln!(
        out,
        "    let (axis, angle): (Vec3, f64) = calculate_diff_axis_angle_quaternion({}, {})",
        quat_expr(case.orn0),
        quat_expr(case.orn1),
    )
    .unwrap();
    write_vec_asserts(out, "axis", axis);
    write_float_assert(out, "angle", angle);
    out.push_str("    }\n}\n\n");
}

fn emit_velocity_case(out: &mut String, case: VelocityCase) {
    let (linear, angular) = transform_util::calculate_velocity_quaternion(
        &case.pos0,
        &case.pos1,
        &case.orn0,
        &case.orn1,
        case.time_step,
    );
    writeln!(out, "test \"bullet velocity {}\" {{", case.name).unwrap();
    writeln!(out, "    provide {{ BaFfi }} {{").unwrap();
    writeln!(
        out,
        "    let (linear, angular): (Vec3, Vec3) = calculate_velocity_quaternion({}, {}, {}, {}, {})",
        vec_expr(case.pos0),
        vec_expr(case.pos1),
        quat_expr(case.orn0),
        quat_expr(case.orn1),
        f64_expr(case.time_step),
    )
    .unwrap();
    write_vec_asserts(out, "linear", linear);
    write_vec_asserts(out, "angular", angular);
    out.push_str("    }\n}\n\n");
}

pub fn generate(output: &std::path::Path) -> std::io::Result<()> {
    let mut blood = String::from(
        r#"namespace ba_pz_bullet

fn baVelVec(x: f64, y: f64, z: f64, w: f64) -> Vec3 {
    Vec3 { x: x, y: y, z: z, w: w }
}

fn baVelQuat(x: f64, y: f64, z: f64, w: f64) -> Quat {
    Quat { x: x, y: y, z: z, w: w }
}

"#,
    );
    let diff = diff_cases();
    for case in &diff {
        emit_diff_case(&mut blood, *case);
    }
    for case in velocity_cases(&diff) {
        emit_velocity_case(&mut blood, case);
    }
    std::fs::write(output.join("bullet_velocity_test.blood"), blood)
}
