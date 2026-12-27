//! Differential proofs for cone-twist quaternion and constraint state.

use std::fmt::Write;

use pz_bullet::bt::collision_object::{CollisionObject, RigidBody};
use pz_bullet::bt::dynamics::cone_twist::ConeTwistConstraint;
use pz_bullet::bt::dynamics::typed_constraint::{ConstraintInfo1, ConstraintKind};
use pz_bullet::bt::linear_math::{Mat3, Quat, Transform, Vec3};

use crate::pz_private_state::render_value;

mod extracted_cone {
    use pz_bullet::bt::linear_math::{Quat, Vec3, fma};
    include!("bullet_cone_extracted.rs");

    pub fn rotate_probe(q_b: &Quat, ninv: &Vec3, v: &Vec3) -> Vec3 {
        rotate_by_q_b_negated(q_b, ninv, v)
    }
}

fn f64_expr(value: f64) -> String {
    format!("f64.from_bits({}u64)", value.to_bits())
}

fn vec_expr(value: Vec3) -> String {
    format!(
        "Vec3 {{ x: {}, y: {}, z: {}, w: {} }}",
        f64_expr(value.x),
        f64_expr(value.y),
        f64_expr(value.z),
        f64_expr(value.w)
    )
}

fn quat_expr(value: Quat) -> String {
    format!(
        "Quat {{ x: {}, y: {}, z: {}, w: {} }}",
        f64_expr(value.x),
        f64_expr(value.y),
        f64_expr(value.z),
        f64_expr(value.w)
    )
}

fn mat_expr(value: Mat3) -> String {
    format!(
        "Mat3 {{ el: [{}] }}",
        value
            .el
            .iter()
            .map(|row| vec_expr(*row))
            .collect::<Vec<_>>()
            .join(", ")
    )
}

fn transform_expr(value: Transform) -> String {
    format!(
        "Transform {{ basis: {}, origin: {} }}",
        mat_expr(value.basis),
        vec_expr(value.origin)
    )
}

fn write_f64_assert(out: &mut String, expression: &str, expected: f64) {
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

fn write_vec_assert(out: &mut String, expression: &str, expected: Vec3) {
    for (field, value) in [
        ("x", expected.x),
        ("y", expected.y),
        ("z", expected.z),
        ("w", expected.w),
    ] {
        write_f64_assert(out, &format!("{expression}.{field}"), value);
    }
}

fn cone_expr(value: &ConeTwistConstraint) -> String {
    format!(
        "ConeTwistConstraint {{ rb_a_frame: {}, rb_b_frame: {}, limit_softness: {}, bias_factor: {}, relaxation_factor: {}, damping: {}, swing_span1: {}, swing_span2: {}, twist_span: {}, fix_thresh: {}, swing_axis: {}, twist_axis: {}, k_swing: {}, k_twist: {}, twist_limit_sign: {}, swing_correction: {}, twist_correction: {}, twist_angle: {}, acc_swing_limit_impulse: {}, acc_twist_limit_impulse: {}, angular_only: {}, solve_twist_limit: {}, solve_swing_limit: {}, use_solve_constraint_obsolete: {}, swing_limit_ratio: {}, twist_limit_ratio: {}, twist_axis_a: {}, max_motor_impulse: {}, flags: {}i32, lin_cfm: {}, lin_erp: {}, ang_cfm: {} }}",
        transform_expr(value.rb_a_frame),
        transform_expr(value.rb_b_frame),
        f64_expr(value.limit_softness),
        f64_expr(value.bias_factor),
        f64_expr(value.relaxation_factor),
        f64_expr(value.damping),
        f64_expr(value.swing_span1),
        f64_expr(value.swing_span2),
        f64_expr(value.twist_span),
        f64_expr(value.fix_thresh),
        vec_expr(value.swing_axis),
        vec_expr(value.twist_axis),
        f64_expr(value.k_swing),
        f64_expr(value.k_twist),
        f64_expr(value.twist_limit_sign),
        f64_expr(value.swing_correction),
        f64_expr(value.twist_correction),
        f64_expr(value.twist_angle),
        f64_expr(value.acc_swing_limit_impulse),
        f64_expr(value.acc_twist_limit_impulse),
        value.angular_only,
        value.solve_twist_limit,
        value.solve_swing_limit,
        value.use_solve_constraint_obsolete,
        f64_expr(value.swing_limit_ratio),
        f64_expr(value.twist_limit_ratio),
        vec_expr(value.twist_axis_a),
        f64_expr(value.max_motor_impulse),
        value.flags,
        f64_expr(value.lin_cfm),
        f64_expr(value.lin_erp),
        f64_expr(value.ang_cfm)
    )
}

fn new_cone(
    frame_a: Transform,
    frame_b: Transform,
    swing1: f64,
    swing2: f64,
    twist: f64,
    softness: f64,
) -> ConeTwistConstraint {
    let typed = ConeTwistConstraint::new_typed(1, 2, frame_a, frame_b);
    let mut cone = match typed.kind {
        ConstraintKind::ConeTwist(cone) => *cone,
        _ => panic!("cone constructor kind"),
    };
    cone.set_limit(swing1, swing2, twist, softness, 0.3, 1.0);
    cone
}

fn rotated_transform(axis: Vec3, angle: f64, origin: Vec3) -> Transform {
    Transform::from_quat(&Quat::from_axis_angle(&axis, angle), origin)
}

fn inertia(x: f64, y: f64, z: f64, xy: f64) -> Mat3 {
    Mat3::new(x, xy, 0.0, xy, y, 0.0, 0.0, 0.0, z)
}

fn write_calc_asserts(out: &mut String, expected: &ConeTwistConstraint) {
    writeln!(
        out,
        "    assert cone.solve_swing_limit == {}",
        expected.solve_swing_limit
    )
    .unwrap();
    writeln!(
        out,
        "    assert cone.solve_twist_limit == {}",
        expected.solve_twist_limit
    )
    .unwrap();
    for (field, value) in [
        ("swing_correction", expected.swing_correction),
        ("swing_limit_ratio", expected.swing_limit_ratio),
        ("k_swing", expected.k_swing),
        ("twist_angle", expected.twist_angle),
        ("twist_correction", expected.twist_correction),
        ("twist_limit_ratio", expected.twist_limit_ratio),
        ("twist_limit_sign", expected.twist_limit_sign),
        ("k_twist", expected.k_twist),
    ] {
        write_f64_assert(out, &format!("cone.{field}"), value);
    }
    write_vec_assert(out, "cone.swing_axis", expected.swing_axis);
    write_vec_assert(out, "cone.twist_axis", expected.twist_axis);
    write_vec_assert(out, "cone.twist_axis_a", expected.twist_axis_a);
}

fn emit_rotate_case(out: &mut String, name: &str, q: Quat, ninv: Vec3, v: Vec3) {
    let expected = extracted_cone::rotate_probe(&q, &ninv, &v);
    writeln!(out, "test \"bullet cone rotate {name}\" {{").unwrap();
    out.push_str("    provide { BaFfi } {\n");
    writeln!(
        out,
        "    let got = rotate_by_q_b_negated({}, {}, {})",
        quat_expr(q),
        vec_expr(ninv),
        vec_expr(v)
    )
    .unwrap();
    write_vec_assert(out, "got", expected);
    out.push_str("    }\n}\n\n");
}

fn emit_twist_case(out: &mut String, name: &str, q: Quat) {
    let (angle, axis) = ConeTwistConstraint::compute_twist_limit_info(&q);
    writeln!(out, "test \"bullet cone twist info {name}\" {{").unwrap();
    out.push_str("    provide { BaFfi } {\n");
    writeln!(
        out,
        "    let (angle, axis): (f64, Vec3) = bt__dynamics__cone_twist__ConeTwistConstraint_compute_twist_limit_info({})",
        quat_expr(q)
    )
    .unwrap();
    write_f64_assert(out, "angle", angle);
    write_vec_assert(out, "axis", axis);
    out.push_str("    }\n}\n\n");
}

struct CalcCase {
    name: &'static str,
    angle_a: f64,
    axis_a: Vec3,
    angle_b: f64,
    axis_b: Vec3,
    frame_b_angle: f64,
    swing1: f64,
    swing2: f64,
    twist: f64,
    softness: f64,
}

fn calc_parts(case: &CalcCase) -> (ConeTwistConstraint, Transform, Transform, Mat3, Mat3) {
    let trans_a = rotated_transform(case.axis_a, case.angle_a, Vec3::new(0.25, -1.0, 2.0));
    let trans_b = rotated_transform(case.axis_b, case.angle_b, Vec3::new(-3.0, 0.5, 0.75));
    let frame_a = Transform::IDENTITY;
    let frame_b = rotated_transform(
        Vec3::new(0.0, 1.0, 0.0),
        case.frame_b_angle,
        Vec3::new(0.1, 0.2, 0.3),
    );
    let cone = new_cone(
        frame_a,
        frame_b,
        case.swing1,
        case.swing2,
        case.twist,
        case.softness,
    );
    (
        cone,
        trans_a,
        trans_b,
        inertia(0.5, 2.0, 3.0, 0.125),
        inertia(1.5, 0.25, 4.0, -0.0625),
    )
}

fn emit_calc_case(out: &mut String, case: &CalcCase) {
    let (mut cone, trans_a, trans_b, inv_a, inv_b) = calc_parts(case);
    cone.calc_angle_info2(&trans_a, &trans_b, &inv_a, &inv_b);
    writeln!(out, "test \"bullet cone calc {}\" {{", case.name).unwrap();
    out.push_str("    provide { BaFfi } {\n");
    writeln!(out, "    let cone: ConeTwistConstraint = {}", cone_expr(&cone_before(case))).unwrap();
    writeln!(
        out,
        "    bt__dynamics__cone_twist__ConeTwistConstraint_calc_angle_info2(mut cone, {}, {}, {}, {})",
        transform_expr(trans_a),
        transform_expr(trans_b),
        mat_expr(inv_a),
        mat_expr(inv_b)
    )
    .unwrap();
    write_calc_asserts(out, &cone);
    out.push_str("    }\n}\n\n");
}

fn cone_before(case: &CalcCase) -> ConeTwistConstraint {
    calc_parts(case).0
}

fn write_object_setup(out: &mut String, types: &str, name: &str, object: &CollisionObject) {
    assert!(object.broadphase_handle.is_none());
    assert!(object.collision_shape.is_none());
    assert!(object.root_collision_shape.is_none());
    let object_zero = render_value(types, "CollisionObject", &[], name);
    let body_zero = render_value(types, "RigidBody", &[], &format!("{name}.body"));
    writeln!(out, "    let {name}: CollisionObject = {object_zero}").unwrap();
    writeln!(out, "    let {name}Body: RigidBody = {body_zero}").unwrap();
    writeln!(
        out,
        "    {name}Body.inv_inertia_tensor_world = {}",
        mat_expr(object.body.as_ref().expect("rigid body").inv_inertia_tensor_world)
    )
    .unwrap();
    writeln!(out, "    {name}.body = Option<RigidBody>.Some(move {name}Body)").unwrap();
    writeln!(out, "    {name}.world_transform = {}", transform_expr(object.world_transform)).unwrap();
    writeln!(out, "    {name}.interpolation_world_transform = {}", transform_expr(object.interpolation_world_transform)).unwrap();
    writeln!(out, "    {name}.interpolation_linear_velocity = {}", vec_expr(object.interpolation_linear_velocity)).unwrap();
    writeln!(out, "    {name}.interpolation_angular_velocity = {}", vec_expr(object.interpolation_angular_velocity)).unwrap();
    writeln!(out, "    {name}.anisotropic_friction = {}", vec_expr(object.anisotropic_friction)).unwrap();
    writeln!(out, "    {name}.has_anisotropic_friction = {}i32", object.has_anisotropic_friction).unwrap();
    writeln!(out, "    {name}.contact_processing_threshold = {}", f64_expr(object.contact_processing_threshold)).unwrap();
    writeln!(out, "    {name}.collision_flags = {}i32", object.collision_flags).unwrap();
    writeln!(out, "    {name}.island_tag1 = {}i32", object.island_tag1).unwrap();
    writeln!(out, "    {name}.companion_id = {}i32", object.companion_id).unwrap();
    writeln!(out, "    {name}.activation_state1 = {}i32", object.activation_state1).unwrap();
    writeln!(out, "    {name}.deactivation_time = {}", f64_expr(object.deactivation_time)).unwrap();
    writeln!(out, "    {name}.friction = {}", f64_expr(object.friction)).unwrap();
    writeln!(out, "    {name}.restitution = {}", f64_expr(object.restitution)).unwrap();
    writeln!(out, "    {name}.rolling_friction = {}", f64_expr(object.rolling_friction)).unwrap();
    writeln!(out, "    {name}.internal_type = {}i32", object.internal_type).unwrap();
    writeln!(out, "    {name}.user_index = {}i64", object.user_index).unwrap();
    writeln!(out, "    {name}.hit_fraction = {}", f64_expr(object.hit_fraction)).unwrap();
    writeln!(out, "    {name}.ccd_swept_sphere_radius = {}", f64_expr(object.ccd_swept_sphere_radius)).unwrap();
    writeln!(out, "    {name}.ccd_motion_threshold = {}", f64_expr(object.ccd_motion_threshold)).unwrap();
    writeln!(out, "    {name}.check_collide_with = {}", object.check_collide_with).unwrap();
    writeln!(out, "    {name}.update_revision = {}i32", object.update_revision).unwrap();
}

fn emit_info_case(out: &mut String, types: &str, case: &CalcCase) {
    let (mut cone, trans_a, trans_b, inv_a, inv_b) = calc_parts(case);
    let mut object_a = CollisionObject::new();
    let mut object_b = CollisionObject::new();
    object_a.world_transform = trans_a;
    object_b.world_transform = trans_b;
    let mut body_a = RigidBody::default();
    let mut body_b = RigidBody::default();
    body_a.inv_inertia_tensor_world = inv_a;
    body_b.inv_inertia_tensor_world = inv_b;
    object_a.body = Some(Box::new(body_a));
    object_b.body = Some(Box::new(body_b));
    let initial_info = ConstraintInfo1 {
        num_constraint_rows: -17,
        nub: 91,
    };
    let mut info = initial_info;
    cone.get_info1(&mut info, &object_a, &object_b);

    writeln!(out, "test \"bullet cone info {}\" {{", case.name).unwrap();
    out.push_str("    provide { BaFfi } {\n");
    writeln!(out, "    let cone: ConeTwistConstraint = {}", cone_expr(&cone_before(case))).unwrap();
    write_object_setup(out, types, "objA", &object_a);
    write_object_setup(out, types, "objB", &object_b);
    writeln!(
        out,
        "    let info: ConstraintInfo1 = ConstraintInfo1 {{ num_constraint_rows: {}i32, nub: {}i32 }}",
        initial_info.num_constraint_rows, initial_info.nub
    )
    .unwrap();
    writeln!(
        out,
        "    bt__dynamics__cone_twist__ConeTwistConstraint_get_info1(mut cone, mut info, objA, objB)"
    )
    .unwrap();
    writeln!(
        out,
        "    assert info.num_constraint_rows == {}",
        info.num_constraint_rows
    )
    .unwrap();
    writeln!(out, "    assert info.nub == {}", info.nub).unwrap();
    write_calc_asserts(out, &cone);
    out.push_str("    }\n}\n\n");
}


fn emit_obsolete_info_case(out: &mut String, types: &str, case: &CalcCase) {
    let (mut cone, trans_a, trans_b, inv_a, inv_b) = calc_parts(case);
    cone.use_solve_constraint_obsolete = true;
    let mut object_a = CollisionObject::new();
    let mut object_b = CollisionObject::new();
    object_a.world_transform = trans_a;
    object_b.world_transform = trans_b;
    let mut body_a = RigidBody::default();
    let mut body_b = RigidBody::default();
    body_a.inv_inertia_tensor_world = inv_a;
    body_b.inv_inertia_tensor_world = inv_b;
    object_a.body = Some(Box::new(body_a));
    object_b.body = Some(Box::new(body_b));
    let mut info = ConstraintInfo1 {
        num_constraint_rows: -17,
        nub: 91,
    };
    cone.get_info1(&mut info, &object_a, &object_b);

    writeln!(out, "test \"bullet cone info obsolete solver\" {{").unwrap();
    out.push_str("    provide { BaFfi } {
");
    writeln!(out, "    let cone: ConeTwistConstraint = {}", cone_expr(&cone)).unwrap();
    write_object_setup(out, types, "objA", &object_a);
    write_object_setup(out, types, "objB", &object_b);
    writeln!(
        out,
        "    let info: ConstraintInfo1 = ConstraintInfo1 {{ num_constraint_rows: -17i32, nub: 91i32 }}"
    )
    .unwrap();
    writeln!(
        out,
        "    bt__dynamics__cone_twist__ConeTwistConstraint_get_info1(mut cone, mut info, objA, objB)"
    )
    .unwrap();
    writeln!(out, "    assert info.num_constraint_rows == 0").unwrap();
    writeln!(out, "    assert info.nub == 0").unwrap();
    write_calc_asserts(out, &cone);
    out.push_str("    }\n}\n\n");
}

fn rotate_cases() -> Vec<(&'static str, Quat, Vec3, Vec3)> {
    vec![
        (
            "quarter turn",
            Quat::from_axis_angle(&Vec3::new(0.0, 0.0, 1.0), 1.25),
            Vec3::new(0.125, -0.5, 2.0),
            Vec3::new(1.0, -2.0, 0.25),
        ),
        (
            "signed zeros",
            Quat::new(0.0, -0.0, 0.0, 1.0),
            Vec3::new(-0.0, 0.0, -1.0),
            Vec3::new(0.0, -0.0, 1.0),
        ),
        (
            "non unit arbitrary",
            Quat::new(0.3, -0.7, 0.2, 1.1),
            Vec3::new(-0.4, 0.6, -0.8),
            Vec3::new(2.5, -3.5, 4.5),
        ),
        (
            "subnormals",
            Quat::new(f64::from_bits(1), 0.0, 0.0, 1.0),
            Vec3::new(0.0, f64::from_bits(1), -0.0),
            Vec3::new(-0.0, 1.0, f64::from_bits(1)),
        ),
    ]
}

fn twist_cases() -> Vec<(&'static str, Quat)> {
    vec![
        ("identity", Quat::IDENTITY),
        (
            "quarter z",
            Quat::from_axis_angle(&Vec3::new(0.0, 0.0, 1.0), 1.25),
        ),
        (
            "over pi",
            Quat::from_axis_angle(&Vec3::new(0.0, 0.0, 1.0), 4.5),
        ),
        (
            "tiny angle",
            Quat::new(f64::from_bits(1), 0.0, 0.0, 1.0),
        ),
        (
            "non unit",
            Quat::new(0.3, -0.7, 0.2, 1.1),
        ),
        (
            "signed zeros",
            Quat::new(-0.0, 0.0, -0.0, 1.0),
        ),
        ("nan", Quat::new(f64::NAN, 0.0, 0.0, 1.0)),
    ]
}

fn calc_cases() -> Vec<CalcCase> {
    vec![
        CalcCase {
            name: "identity no limits",
            angle_a: 0.0,
            axis_a: Vec3::new(0.0, 0.0, 1.0),
            angle_b: 0.0,
            axis_b: Vec3::new(0.0, 0.0, 1.0),
            frame_b_angle: 0.0,
            swing1: 0.8,
            swing2: 0.6,
            twist: 0.9,
            softness: 1.0,
        },
        CalcCase {
            name: "elliptic swing",
            angle_a: 0.0,
            axis_a: Vec3::new(0.0, 0.0, 1.0),
            angle_b: 0.9,
            axis_b: Vec3::new(0.0, 0.0, 1.0),
            frame_b_angle: 0.2,
            swing1: 0.8,
            swing2: 0.6,
            twist: 0.9,
            softness: 0.8,
        },
        CalcCase {
            name: "twist only",
            angle_a: 1.4,
            axis_a: Vec3::new(1.0, 0.0, 0.0),
            angle_b: 0.0,
            axis_b: Vec3::new(1.0, 0.0, 0.0),
            frame_b_angle: 0.0,
            swing1: 1.2,
            swing2: 1.1,
            twist: 0.5,
            softness: 0.9,
        },
        CalcCase {
            name: "fixed swing",
            angle_a: 0.0,
            axis_a: Vec3::new(0.0, 0.0, 1.0),
            angle_b: 0.5,
            axis_b: Vec3::new(0.0, 1.0, 0.0),
            frame_b_angle: -0.2,
            swing1: 0.01,
            swing2: 0.02,
            twist: 2.0,
            softness: 1.0,
        },
        CalcCase {
            name: "mixed span clamp",
            angle_a: -0.7,
            axis_a: Vec3::new(0.0, 1.0, 0.0),
            angle_b: 0.3,
            axis_b: Vec3::new(0.0, 0.0, 1.0),
            frame_b_angle: 0.1,
            swing1: 0.02,
            swing2: 0.4,
            twist: 0.7,
            softness: 0.75,
        },
        CalcCase {
            name: "negative twist span",
            angle_a: 0.9,
            axis_a: Vec3::new(1.0, 0.0, 0.0),
            angle_b: -0.2,
            axis_b: Vec3::new(0.0, 1.0, 0.0),
            frame_b_angle: 0.0,
            swing1: 0.8,
            swing2: 0.8,
            twist: -1.0,
            softness: 1.0,
        },
    ]
}

fn require_branch_coverage(cases: &[CalcCase]) {
    let mut saw_swing = false;
    let mut saw_twist = false;
    let mut saw_fixed = false;
    let mut saw_negative_twist = false;
    for case in cases {
        let (mut cone, trans_a, trans_b, inv_a, inv_b) = calc_parts(case);
        cone.calc_angle_info2(&trans_a, &trans_b, &inv_a, &inv_b);
        saw_swing |= cone.solve_swing_limit;
        saw_twist |= cone.solve_twist_limit;
        saw_fixed |= cone.swing_span1 < cone.fix_thresh && cone.swing_span2 < cone.fix_thresh && cone.solve_swing_limit;
        saw_negative_twist |= cone.twist_span < 0.0 && cone.twist_angle == 0.0;
    }
    assert!(saw_swing, "no calc case solves the swing limit");
    assert!(saw_twist, "no calc case solves the twist limit");
    assert!(saw_fixed, "no calc case covers fixed swing axes");
    assert!(saw_negative_twist, "no calc case covers a negative twist span");
}

pub fn generate(output: &std::path::Path) -> std::io::Result<()> {
    let types = std::fs::read_to_string(output.join("pz_bullet/mod.blood"))?;
    let cases = calc_cases();
    require_branch_coverage(&cases);

    let mut blood = String::from("namespace ba_pz_bullet\n\n");
    for (name, q, ninv, v) in rotate_cases() {
        emit_rotate_case(&mut blood, name, q, ninv, v);
    }
    for (name, q) in twist_cases() {
        emit_twist_case(&mut blood, name, q);
    }
    for case in &cases {
        emit_calc_case(&mut blood, case);
    }
    for case in cases.iter().filter(|case| {
        matches!(case.name, "identity no limits" | "elliptic swing" | "fixed swing")
    }) {
        emit_info_case(&mut blood, &types, case);
    }
    emit_obsolete_info_case(&mut blood, &types, &cases[0]);
    std::fs::write(output.join("bullet_cone_test.blood"), blood)
}
