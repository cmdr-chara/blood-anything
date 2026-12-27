//! Rust/Blood probes for the private sequential-impulse constraint setup
//! helpers. Inputs are small solver states built with the real pinned Rust
//! types; private methods are extracted at generation time and every emitted
//! expectation comes from executing that Rust oracle.

use crate::pz_private_state::render_value;
use bullet_impulses_extracted::SequentialImpulseConstraintSolverProbe;
use pz_bullet::bt::collision_object::CollisionObject;
use pz_bullet::bt::dynamics::sequential_impulse::SequentialImpulseConstraintSolver;
use pz_bullet::bt::dynamics::solver_body::{
    ContactSolverInfo, SOLVER_USE_2_FRICTION_DIRECTIONS, SOLVER_USE_WARMSTARTING, SolverBody,
    SolverConstraint,
};
use pz_bullet::bt::linear_math::{Mat3, Vec3};
use pz_bullet::bt::manifold::ManifoldPoint;
use std::fmt::Write;
use std::io;
use std::path::Path;

#[path = "bullet_impulses_extracted.rs"]
mod bullet_impulses_extracted;

const SETUP_FRICTION: &str =
    "bt__dynamics__sequential_impulse__SequentialImpulseConstraintSolver_setup_friction_constraint";
const ADD_FRICTION: &str =
    "bt__dynamics__sequential_impulse__SequentialImpulseConstraintSolver_add_friction_constraint";
const SETUP_ROLLING: &str = "bt__dynamics__sequential_impulse__SequentialImpulseConstraintSolver_setup_rolling_friction_constraint";
const ADD_ROLLING: &str = "bt__dynamics__sequential_impulse__SequentialImpulseConstraintSolver_add_rolling_friction_constraint";
const SETUP_CONTACT: &str =
    "bt__dynamics__sequential_impulse__SequentialImpulseConstraintSolver_setup_contact_constraint";
const SET_IMPULSE: &str = "bt__dynamics__sequential_impulse__SequentialImpulseConstraintSolver_set_friction_constraint_impulse";

fn blood_f64(value: f64) -> String {
    format!("f64.from_bits({}u64)", value.to_bits())
}

fn blood_vec3(value: Vec3) -> String {
    format!(
        "bt__linear_math__Vec3_new4({}, {}, {}, {})",
        blood_f64(value.x),
        blood_f64(value.y),
        blood_f64(value.z),
        blood_f64(value.w)
    )
}

fn blood_mat3(value: Mat3) -> String {
    let mut parts = Vec::new();
    for row in 0..3 {
        for column in 0..3 {
            parts.push(blood_f64(value.el[row][column]));
        }
    }
    format!("bt__linear_math__Mat3_new({})", parts.join(", "))
}

#[derive(Clone)]
struct BodySpec {
    fixed: bool,
    inverse_mass: f64,
    solver_inv_mass: Vec3,
    solver_linear_factor: Vec3,
    solver_angular_factor: Vec3,
    solver_linear_velocity: Vec3,
    solver_angular_velocity: Vec3,
    external_force: Vec3,
    external_torque: Vec3,
    object_inverse_inertia: Mat3,
    object_linear_factor: Vec3,
    object_angular_factor: Vec3,
    object_linear_velocity: Vec3,
    object_angular_velocity: Vec3,
}

fn body_spec(seed: i32, fixed: bool) -> BodySpec {
    let s = f64::from(seed);
    BodySpec {
        fixed,
        inverse_mass: if fixed { 0.0 } else { 1.0 / (s + 2.0) },
        solver_inv_mass: Vec3::new(0.2 + s * 0.01, 0.3 + s * 0.02, 0.4 + s * 0.03),
        solver_linear_factor: Vec3::new(1.0, 0.75 + s * 0.01, 0.5),
        solver_angular_factor: Vec3::new(0.9, 1.0, 0.8 + s * 0.01),
        solver_linear_velocity: Vec3::new(0.3 + s * 0.07, -0.2 + s * 0.03, 0.11),
        solver_angular_velocity: Vec3::new(-0.4, 0.25 + s * 0.02, -0.13 + s * 0.01),
        external_force: Vec3::new(0.02 * s, -0.01, 0.03 + s * 0.005),
        external_torque: Vec3::new(-0.02, 0.01 * s, 0.015),
        object_inverse_inertia: Mat3::new(
            0.4 + s * 0.01,
            0.02,
            -0.01,
            0.02,
            0.5 + s * 0.02,
            0.03,
            -0.01,
            0.03,
            0.6 + s * 0.03,
        ),
        object_linear_factor: Vec3::new(1.0, 0.8, 0.9),
        object_angular_factor: Vec3::new(0.95, 0.85 + s * 0.01, 1.0),
        object_linear_velocity: Vec3::new(-0.15 + s * 0.01, 0.06, 0.21),
        object_angular_velocity: Vec3::new(0.17, -0.05 + s * 0.01, 0.08),
    }
}

fn rust_object(spec: &BodySpec) -> CollisionObject {
    let mut object = CollisionObject::new();
    let mut body = pz_bullet::bt::collision_object::RigidBody::default();
    body.inverse_mass = spec.inverse_mass;
    body.inv_inertia_tensor_world = spec.object_inverse_inertia;
    body.linear_factor = spec.object_linear_factor;
    body.angular_factor = spec.object_angular_factor;
    body.linear_velocity = spec.object_linear_velocity;
    body.angular_velocity = spec.object_angular_velocity;
    object.body = Some(Box::new(body));
    object
}

fn rust_solver(specs: [&BodySpec; 2]) -> SequentialImpulseConstraintSolver {
    let mut solver = SequentialImpulseConstraintSolver::default();
    solver.tmp_solver_body_pool = specs
        .into_iter()
        .enumerate()
        .map(|(index, spec)| SolverBody {
            original_body: (!spec.fixed).then_some(index),
            inv_mass: spec.solver_inv_mass,
            linear_factor: spec.solver_linear_factor,
            angular_factor: spec.solver_angular_factor,
            linear_velocity: spec.solver_linear_velocity,
            angular_velocity: spec.solver_angular_velocity,
            external_force_impulse: spec.external_force,
            external_torque_impulse: spec.external_torque,
            ..Default::default()
        })
        .collect();
    solver
}

fn friction_point(friction: f64, rolling: f64) -> ManifoldPoint {
    ManifoldPoint {
        combined_friction: friction,
        combined_rolling_friction: rolling,
        ..Default::default()
    }
}

fn emit_vec_assign(out: &mut String, path: &str, value: Vec3) {
    writeln!(out, "    {path} = {}", blood_vec3(value)).unwrap();
}

fn emit_scalar_assign(out: &mut String, path: &str, value: f64) {
    writeln!(out, "    {path} = {}", blood_f64(value)).unwrap();
}

fn emit_bodies(out: &mut String, types: &str, prefix: &str, specs: [&BodySpec; 2]) {
    for (index, spec) in specs.into_iter().enumerate() {
        let rb = render_value(types, "RigidBody", &[], "rigid-body");
        let object = render_value(types, "CollisionObject", &[], "collision-object");
        writeln!(out, "    let {prefix}_rb{index} = {rb}").unwrap();
        emit_scalar_assign(
            out,
            &format!("{prefix}_rb{index}.inverse_mass"),
            spec.inverse_mass,
        );
        writeln!(
            out,
            "    {prefix}_rb{index}.inv_inertia_tensor_world = {}",
            blood_mat3(spec.object_inverse_inertia)
        )
        .unwrap();
        emit_vec_assign(
            out,
            &format!("{prefix}_rb{index}.linear_factor"),
            spec.object_linear_factor,
        );
        emit_vec_assign(
            out,
            &format!("{prefix}_rb{index}.angular_factor"),
            spec.object_angular_factor,
        );
        emit_vec_assign(
            out,
            &format!("{prefix}_rb{index}.linear_velocity"),
            spec.object_linear_velocity,
        );
        emit_vec_assign(
            out,
            &format!("{prefix}_rb{index}.angular_velocity"),
            spec.object_angular_velocity,
        );
        writeln!(out, "    let {prefix}_object{index} = {object}").unwrap();
        writeln!(
            out,
            "    {prefix}_object{index}.body = Option<RigidBody>.Some({prefix}_rb{index})"
        )
        .unwrap();
    }
    writeln!(
        out,
        "    let {prefix}_objects: Vec<CollisionObject> = [{prefix}_object0, {prefix}_object1]"
    )
    .unwrap();
}

fn emit_solver(out: &mut String, types: &str, prefix: &str, specs: [&BodySpec; 2]) {
    writeln!(
        out,
        "    let {prefix}_solver = bt__dynamics__sequential_impulse__SequentialImpulseConstraintSolver_new()"
    )
    .unwrap();
    for (index, spec) in specs.into_iter().enumerate() {
        let body = render_value(types, "SolverBody", &[], "solver-body");
        writeln!(out, "    let {prefix}_body{index} = {body}").unwrap();
        writeln!(
            out,
            "    {prefix}_body{index}.original_body = {}",
            if spec.fixed {
                ".None".into()
            } else {
                format!("Option<u64>.Some({index}u64)")
            }
        )
        .unwrap();
        emit_vec_assign(
            out,
            &format!("{prefix}_body{index}.inv_mass"),
            spec.solver_inv_mass,
        );
        emit_vec_assign(
            out,
            &format!("{prefix}_body{index}.linear_factor"),
            spec.solver_linear_factor,
        );
        emit_vec_assign(
            out,
            &format!("{prefix}_body{index}.angular_factor"),
            spec.solver_angular_factor,
        );
        emit_vec_assign(
            out,
            &format!("{prefix}_body{index}.linear_velocity"),
            spec.solver_linear_velocity,
        );
        emit_vec_assign(
            out,
            &format!("{prefix}_body{index}.angular_velocity"),
            spec.solver_angular_velocity,
        );
        emit_vec_assign(
            out,
            &format!("{prefix}_body{index}.external_force_impulse"),
            spec.external_force,
        );
        emit_vec_assign(
            out,
            &format!("{prefix}_body{index}.external_torque_impulse"),
            spec.external_torque,
        );
    }
    writeln!(
        out,
        "    {prefix}_solver.tmp_solver_body_pool = [{prefix}_body0, {prefix}_body1]"
    )
    .unwrap();
}

fn blood_zero_vec3() -> &'static str {
    "bt__linear_math__Vec3_new4(f64.from_bits(0), f64.from_bits(0), f64.from_bits(0), f64.from_bits(0))"
}

fn blood_zero_solver_constraint() -> String {
    let z = blood_zero_vec3();
    format!(
        "SolverConstraint {{ relpos1_cross_normal: {z}, contact_normal1: {z}, relpos2_cross_normal: {z}, contact_normal2: {z}, angular_component_a: {z}, angular_component_b: {z}, applied_push_impulse: f64.from_bits(0), applied_impulse: f64.from_bits(0), friction: f64.from_bits(0), jac_diag_ab_inv: f64.from_bits(0), rhs: f64.from_bits(0), cfm: f64.from_bits(0), lower_limit: f64.from_bits(0), upper_limit: f64.from_bits(0), rhs_penetration: f64.from_bits(0), original_contact_point: RowOrigin.None, override_num_solver_iterations: 0, friction_index: 0, solver_body_id_a: 0, solver_body_id_b: 0 }}"
    )
}

fn emit_solver_constraint(out: &mut String, _types: &str, name: &str) {
    writeln!(out, "    let {name} = {}", blood_zero_solver_constraint()).unwrap();
}

fn assert_bits(out: &mut String, path: &str, value: f64) {
    writeln!(out, "    assert {path}.to_bits() == {}u64", value.to_bits()).unwrap();
}

fn assert_vec3(out: &mut String, path: &str, value: Vec3) {
    for field in ["x", "y", "z", "w"] {
        let scalar = match field {
            "x" => value.x,
            "y" => value.y,
            "z" => value.z,
            _ => value.w,
        };
        assert_bits(out, &format!("{path}.{field}"), scalar);
    }
}

fn assert_solver_constraint(out: &mut String, path: &str, value: &SolverConstraint) {
    assert_vec3(
        out,
        &format!("{path}.relpos1_cross_normal"),
        value.relpos1_cross_normal,
    );
    assert_vec3(
        out,
        &format!("{path}.contact_normal1"),
        value.contact_normal1,
    );
    assert_vec3(
        out,
        &format!("{path}.relpos2_cross_normal"),
        value.relpos2_cross_normal,
    );
    assert_vec3(
        out,
        &format!("{path}.contact_normal2"),
        value.contact_normal2,
    );
    assert_vec3(
        out,
        &format!("{path}.angular_component_a"),
        value.angular_component_a,
    );
    assert_vec3(
        out,
        &format!("{path}.angular_component_b"),
        value.angular_component_b,
    );
    for (field, scalar) in [
        ("applied_push_impulse", value.applied_push_impulse),
        ("applied_impulse", value.applied_impulse),
        ("friction", value.friction),
        ("jac_diag_ab_inv", value.jac_diag_ab_inv),
        ("rhs", value.rhs),
        ("cfm", value.cfm),
        ("lower_limit", value.lower_limit),
        ("upper_limit", value.upper_limit),
        ("rhs_penetration", value.rhs_penetration),
    ] {
        assert_bits(out, &format!("{path}.{field}"), scalar);
    }
    writeln!(
        out,
        "    assert match {path}.original_contact_point {{ .None => true, _ => false }}"
    )
    .unwrap();
    writeln!(
        out,
        "    assert {path}.override_num_solver_iterations == {}",
        value.override_num_solver_iterations
    )
    .unwrap();
    writeln!(
        out,
        "    assert {path}.friction_index == {}",
        value.friction_index
    )
    .unwrap();
    writeln!(
        out,
        "    assert {path}.solver_body_id_a == {}",
        value.solver_body_id_a
    )
    .unwrap();
    writeln!(
        out,
        "    assert {path}.solver_body_id_b == {}",
        value.solver_body_id_b
    )
    .unwrap();
}

fn emit_friction_case(
    out: &mut String,
    types: &str,
    name: &str,
    specs: [&BodySpec; 2],
    normal: Vec3,
    rel_pos1: Vec3,
    rel_pos2: Vec3,
    relaxation: f64,
    desired_velocity: f64,
    cfm_slip: f64,
) {
    let objects = specs.map(rust_object).into_iter().collect::<Vec<_>>();
    let solver = rust_solver(specs);
    let cp = friction_point(0.73, 0.19);
    let mut expected = SolverConstraint::default();
    let probe = SequentialImpulseConstraintSolverProbe(solver);
    probe.setup_friction_constraint_oracle(
        &objects,
        &mut expected,
        &normal,
        0,
        1,
        &cp,
        &rel_pos1,
        &rel_pos2,
        relaxation,
        desired_velocity,
        cfm_slip,
    );

    writeln!(out, "    // {name}").unwrap();
    emit_bodies(out, types, name, specs);
    emit_solver(out, types, name, specs);
    emit_solver_constraint(out, types, &format!("{name}_sc"));
    writeln!(
        out,
        "    let {name}_cp = {}",
        render_value(types, "ManifoldPoint", &[], "manifold-point")
    )
    .unwrap();
    emit_scalar_assign(
        out,
        &format!("{name}_cp.combined_friction"),
        cp.combined_friction,
    );
    writeln!(
        out,
        "    {SETUP_FRICTION}<Vec<CollisionObject>>({name}_solver, {name}_objects, mut {name}_sc, {}, 0, 1, {name}_cp, {}, {}, {}, {}, {})",
        blood_vec3(normal),
        blood_vec3(rel_pos1),
        blood_vec3(rel_pos2),
        blood_f64(relaxation),
        blood_f64(desired_velocity),
        blood_f64(cfm_slip)
    )
    .unwrap();
    assert_solver_constraint(out, &format!("{name}_sc"), &expected);
}

fn friction_tests(types: &str) -> String {
    let mut out =
        String::from("namespace ba_pz_bullet\ntest \"bullet friction constraint setup\" {\n");
    let a = body_spec(1, false);
    let b = body_spec(2, false);
    emit_friction_case(
        &mut out,
        types,
        "both",
        [&a, &b],
        Vec3::new(0.2, -0.5, 0.8),
        Vec3::new(0.4, -0.1, 0.25),
        Vec3::new(-0.2, 0.35, 0.15),
        1.3,
        -0.25,
        0.01,
    );
    let fixed_b = body_spec(3, true);
    emit_friction_case(
        &mut out,
        types,
        "fixedb",
        [&a, &fixed_b],
        Vec3::new(-0.7, 0.1, 0.4),
        Vec3::new(0.1, 0.2, -0.3),
        Vec3::new(0.5, -0.4, 0.2),
        0.8,
        0.4,
        0.02,
    );

    let objects = [&a, &b].map(rust_object).into_iter().collect::<Vec<_>>();
    let solver = rust_solver([&a, &b]);
    let mut probe = SequentialImpulseConstraintSolverProbe(solver);
    let cp = friction_point(0.73, 0.19);
    probe.add_friction_constraint_oracle(
        &objects,
        &Vec3::new(0.2, -0.5, 0.8),
        0,
        1,
        3,
        &cp,
        &Vec3::new(0.4, -0.1, 0.25),
        &Vec3::new(-0.2, 0.35, 0.15),
        1.3,
        -0.25,
        0.01,
    );
    let expected = probe.0.tmp_solver_contact_friction_constraint_pool[0];
    writeln!(out, "    // add friction pushes the initialized row").unwrap();
    emit_bodies(&mut out, types, "add", [&a, &b]);
    emit_solver(&mut out, types, "add", [&a, &b]);
    writeln!(
        out,
        "    let add_cp = {}",
        render_value(types, "ManifoldPoint", &[], "manifold-point")
    )
    .unwrap();
    emit_scalar_assign(&mut out, "add_cp.combined_friction", cp.combined_friction);
    writeln!(
        out,
        "    {ADD_FRICTION}<Vec<CollisionObject>>(mut add_solver, add_objects, {}, 0, 1, 3, add_cp, {}, {}, {}, {}, {})",
        blood_vec3(Vec3::new(0.2, -0.5, 0.8)),
        blood_vec3(Vec3::new(0.4, -0.1, 0.25)),
        blood_vec3(Vec3::new(-0.2, 0.35, 0.15)),
        blood_f64(1.3),
        blood_f64(-0.25),
        blood_f64(0.01)
    )
    .unwrap();
    writeln!(
        out,
        "    assert add_solver.tmp_solver_contact_friction_constraint_pool.len() == {}u64",
        probe.0.tmp_solver_contact_friction_constraint_pool.len()
    )
    .unwrap();
    assert_solver_constraint(
        &mut out,
        "add_solver.tmp_solver_contact_friction_constraint_pool[0u64]",
        &expected,
    );
    out.push_str("}\n");
    out
}

fn emit_rolling_case(
    out: &mut String,
    types: &str,
    name: &str,
    specs: [&BodySpec; 2],
    normal: Vec3,
    desired_velocity: f64,
    cfm_slip: f64,
) {
    let objects = specs.map(rust_object).into_iter().collect::<Vec<_>>();
    let solver = rust_solver(specs);
    let cp = friction_point(0.73, 0.19);
    let mut expected = SolverConstraint::default();
    let probe = SequentialImpulseConstraintSolverProbe(solver);
    probe.setup_rolling_friction_constraint_oracle(
        &objects,
        &mut expected,
        &normal,
        0,
        1,
        &cp,
        desired_velocity,
        cfm_slip,
    );

    writeln!(out, "    // {name}").unwrap();
    emit_bodies(out, types, name, specs);
    emit_solver(out, types, name, specs);
    emit_solver_constraint(out, types, &format!("{name}_sc"));
    writeln!(
        out,
        "    let {name}_cp = {}",
        render_value(types, "ManifoldPoint", &[], "manifold-point")
    )
    .unwrap();
    emit_scalar_assign(
        out,
        &format!("{name}_cp.combined_rolling_friction"),
        cp.combined_rolling_friction,
    );
    writeln!(
        out,
        "    {SETUP_ROLLING}<Vec<CollisionObject>>({name}_solver, {name}_objects, mut {name}_sc, {}, 0, 1, {name}_cp, {}, {})",
        blood_vec3(normal),
        blood_f64(desired_velocity),
        blood_f64(cfm_slip)
    )
    .unwrap();
    assert_solver_constraint(out, &format!("{name}_sc"), &expected);
}

fn rolling_tests(types: &str) -> String {
    let mut out = String::from(
        "namespace ba_pz_bullet\ntest \"bullet rolling friction constraint setup\" {\n",
    );
    let a = body_spec(1, false);
    let b = body_spec(2, false);
    emit_rolling_case(
        &mut out,
        types,
        "rollboth",
        [&a, &b],
        Vec3::new(0.3, -0.2, 0.6),
        -0.35,
        0.015,
    );
    let fixed_a = body_spec(4, true);
    emit_rolling_case(
        &mut out,
        types,
        "rollfixeda",
        [&fixed_a, &b],
        Vec3::new(-0.2, 0.5, 0.1),
        0.2,
        0.025,
    );

    let objects = [&a, &b].map(rust_object).into_iter().collect::<Vec<_>>();
    let solver = rust_solver([&a, &b]);
    let mut probe = SequentialImpulseConstraintSolverProbe(solver);
    let cp = friction_point(0.73, 0.19);
    probe.add_rolling_friction_constraint_oracle(
        &objects,
        &Vec3::new(0.3, -0.2, 0.6),
        0,
        1,
        5,
        &cp,
    );
    let expected = probe.0.tmp_solver_contact_rolling_friction_constraint_pool[0];
    writeln!(
        out,
        "    // add rolling friction pushes the initialized row"
    )
    .unwrap();
    emit_bodies(&mut out, types, "rolladd", [&a, &b]);
    emit_solver(&mut out, types, "rolladd", [&a, &b]);
    writeln!(
        out,
        "    let rolladd_cp = {}",
        render_value(types, "ManifoldPoint", &[], "manifold-point")
    )
    .unwrap();
    emit_scalar_assign(
        &mut out,
        "rolladd_cp.combined_rolling_friction",
        cp.combined_rolling_friction,
    );
    writeln!(
        out,
        "    {ADD_ROLLING}<Vec<CollisionObject>>(mut rolladd_solver, rolladd_objects, {}, 0, 1, 5, rolladd_cp)",
        blood_vec3(Vec3::new(0.3, -0.2, 0.6))
    )
    .unwrap();
    writeln!(
        out,
        "    assert rolladd_solver.tmp_solver_contact_rolling_friction_constraint_pool.len() == {}u64",
        probe.0.tmp_solver_contact_rolling_friction_constraint_pool.len()
    )
    .unwrap();
    assert_solver_constraint(
        &mut out,
        "rolladd_solver.tmp_solver_contact_rolling_friction_constraint_pool[0u64]",
        &expected,
    );
    out.push_str("}\n");
    out
}

fn emit_contact_point(
    out: &mut String,
    types: &str,
    name: &str,
    normal: Vec3,
    distance: f64,
    friction: f64,
    restitution: f64,
    applied_impulse: f64,
    lateral1: f64,
    lateral2: f64,
) {
    writeln!(
        out,
        "    let {name} = {}",
        render_value(types, "ManifoldPoint", &[], "manifold-point")
    )
    .unwrap();
    emit_vec_assign(out, &format!("{name}.normal_world_on_b"), normal);
    emit_scalar_assign(out, &format!("{name}.distance1"), distance);
    emit_scalar_assign(out, &format!("{name}.combined_friction"), friction);
    emit_scalar_assign(out, &format!("{name}.combined_restitution"), restitution);
    emit_scalar_assign(out, &format!("{name}.applied_impulse"), applied_impulse);
    emit_scalar_assign(out, &format!("{name}.applied_impulse_lateral1"), lateral1);
    emit_scalar_assign(out, &format!("{name}.applied_impulse_lateral2"), lateral2);
}

fn emit_contact_info(
    out: &mut String,
    name: &str,
    solver_mode: i32,
    split_impulse: i32,
    threshold: f64,
    time_step: f64,
    erp: f64,
    erp2: f64,
    linear_slop: f64,
    warmstarting_factor: f64,
) {
    writeln!(
        out,
        "    let {name} = bt__dynamics__solver_body__ContactSolverInfo_default()"
    )
    .unwrap();
    writeln!(out, "    {name}.solver_mode = {solver_mode}").unwrap();
    writeln!(out, "    {name}.split_impulse = {split_impulse}").unwrap();
    emit_scalar_assign(
        out,
        &format!("{name}.split_impulse_penetration_threshold"),
        threshold,
    );
    emit_scalar_assign(out, &format!("{name}.time_step"), time_step);
    emit_scalar_assign(out, &format!("{name}.erp"), erp);
    emit_scalar_assign(out, &format!("{name}.erp2"), erp2);
    emit_scalar_assign(out, &format!("{name}.linear_slop"), linear_slop);
    emit_scalar_assign(
        out,
        &format!("{name}.warmstarting_factor"),
        warmstarting_factor,
    );
}

fn contact_info(
    solver_mode: i32,
    split_impulse: i32,
    threshold: f64,
    time_step: f64,
    erp: f64,
    erp2: f64,
    linear_slop: f64,
    warmstarting_factor: f64,
) -> ContactSolverInfo {
    ContactSolverInfo {
        solver_mode,
        split_impulse,
        split_impulse_penetration_threshold: threshold,
        time_step,
        erp,
        erp2,
        linear_slop,
        warmstarting_factor,
        ..Default::default()
    }
}

fn contact_point(
    normal: Vec3,
    distance: f64,
    friction: f64,
    restitution: f64,
    applied_impulse: f64,
) -> ManifoldPoint {
    ManifoldPoint {
        normal_world_on_b: normal,
        distance1: distance,
        combined_friction: friction,
        combined_restitution: restitution,
        applied_impulse,
        ..Default::default()
    }
}

fn assert_solver_body_deltas(out: &mut String, path: &str, value: &SolverBody) {
    assert_vec3(
        out,
        &format!("{path}.delta_linear_velocity"),
        value.delta_linear_velocity,
    );
    assert_vec3(
        out,
        &format!("{path}.delta_angular_velocity"),
        value.delta_angular_velocity,
    );
}

#[allow(clippy::too_many_arguments)]
fn emit_contact_case(
    out: &mut String,
    types: &str,
    name: &str,
    specs: [&BodySpec; 2],
    normal: Vec3,
    distance: f64,
    restitution: f64,
    applied_impulse: f64,
    rel_pos1: Vec3,
    rel_pos2: Vec3,
    solver_mode: i32,
    split_impulse: i32,
    threshold: f64,
) {
    let objects = specs.map(rust_object).into_iter().collect::<Vec<_>>();
    let solver = rust_solver(specs);
    let cp = contact_point(normal, distance, 0.73, restitution, applied_impulse);
    let time_step = 1.0 / 60.0;
    let info = contact_info(
        solver_mode,
        split_impulse,
        threshold,
        time_step,
        0.2,
        0.8,
        0.001,
        0.85,
    );
    let mut expected_sc = SolverConstraint::default();
    let mut probe = SequentialImpulseConstraintSolverProbe(solver);
    let expected_relaxation = probe.setup_contact_constraint_oracle(
        &objects,
        &mut expected_sc,
        0,
        1,
        &cp,
        &info,
        &rel_pos1,
        &rel_pos2,
    );
    let expected_solver = probe.0;

    writeln!(out, "    // {name}").unwrap();
    emit_bodies(out, types, name, specs);
    emit_solver(out, types, name, specs);
    emit_solver_constraint(out, types, &format!("{name}_sc"));
    emit_contact_point(
        out,
        types,
        &format!("{name}_cp"),
        normal,
        distance,
        cp.combined_friction,
        restitution,
        applied_impulse,
        cp.applied_impulse_lateral1,
        cp.applied_impulse_lateral2,
    );
    emit_contact_info(
        out,
        &format!("{name}_info"),
        solver_mode,
        split_impulse,
        threshold,
        time_step,
        info.erp,
        info.erp2,
        info.linear_slop,
        info.warmstarting_factor,
    );
    writeln!(
        out,
        "    let {name}_relaxation: f64 = {SETUP_CONTACT}<Vec<CollisionObject>>(mut {name}_solver, {name}_objects, mut {name}_sc, 0, 1, {name}_cp, {name}_info, {}, {})",
        blood_vec3(rel_pos1),
        blood_vec3(rel_pos2)
    )
    .unwrap();
    assert_bits(out, &format!("{name}_relaxation"), expected_relaxation);
    assert_solver_constraint(out, &format!("{name}_sc"), &expected_sc);
    assert_solver_body_deltas(
        out,
        &format!("{name}_solver.tmp_solver_body_pool[0u64]"),
        &expected_solver.tmp_solver_body_pool[0],
    );
    assert_solver_body_deltas(
        out,
        &format!("{name}_solver.tmp_solver_body_pool[1u64]"),
        &expected_solver.tmp_solver_body_pool[1],
    );
}

fn contact_tests(types: &str) -> String {
    let mut out =
        String::from("namespace ba_pz_bullet\ntest \"bullet contact constraint setup\" {\n");
    let a = body_spec(1, false);
    let b = body_spec(2, false);
    emit_contact_case(
        &mut out,
        types,
        "splitwarm",
        [&a, &b],
        Vec3::new(0.25, 0.8, -0.35),
        -0.1,
        0.45,
        0.35,
        Vec3::new(0.4, -0.1, 0.25),
        Vec3::new(-0.2, 0.35, 0.15),
        SOLVER_USE_WARMSTARTING,
        1,
        -0.04,
    );
    emit_contact_case(
        &mut out,
        types,
        "shallowwarm",
        [&a, &b],
        Vec3::new(-0.4, 0.7, 0.2),
        -0.02,
        0.3,
        0.22,
        Vec3::new(0.15, 0.3, -0.2),
        Vec3::new(-0.35, 0.1, 0.4),
        SOLVER_USE_WARMSTARTING,
        1,
        -0.04,
    );
    let fixed_b = body_spec(3, true);
    emit_contact_case(
        &mut out,
        types,
        "positivenowarm",
        [&a, &fixed_b],
        Vec3::new(0.6, -0.2, 0.5),
        0.03,
        0.5,
        0.7,
        Vec3::new(-0.25, 0.2, 0.35),
        Vec3::new(0.3, -0.15, -0.1),
        0,
        1,
        -0.04,
    );
    out.push_str("}\n");
    out
}

fn friction_seed(index: i32) -> SolverConstraint {
    SolverConstraint {
        contact_normal1: Vec3::new(0.2 + index as f64 * 0.03, -0.4, 0.7),
        contact_normal2: Vec3::new(-0.2, 0.4 + index as f64 * 0.02, -0.7),
        angular_component_a: Vec3::new(0.11, -0.07, 0.05 + index as f64 * 0.01),
        angular_component_b: Vec3::new(-0.04, 0.09, -0.06),
        applied_impulse: 9.0 + index as f64,
        friction: 0.5,
        friction_index: index,
        solver_body_id_a: 0,
        solver_body_id_b: 1,
        ..Default::default()
    }
}

fn emit_friction_seed(out: &mut String, name: &str, seed: &SolverConstraint) {
    writeln!(out, "    let {name} = {}", blood_zero_solver_constraint()).unwrap();
    emit_vec_assign(
        out,
        &format!("{name}.contact_normal1"),
        seed.contact_normal1,
    );
    emit_vec_assign(
        out,
        &format!("{name}.contact_normal2"),
        seed.contact_normal2,
    );
    emit_vec_assign(
        out,
        &format!("{name}.angular_component_a"),
        seed.angular_component_a,
    );
    emit_vec_assign(
        out,
        &format!("{name}.angular_component_b"),
        seed.angular_component_b,
    );
    emit_scalar_assign(
        out,
        &format!("{name}.applied_impulse"),
        seed.applied_impulse,
    );
    emit_scalar_assign(out, &format!("{name}.friction"), seed.friction);
    writeln!(out, "    {name}.friction_index = {}", seed.friction_index).unwrap();
    writeln!(
        out,
        "    {name}.solver_body_id_a = {}",
        seed.solver_body_id_a
    )
    .unwrap();
    writeln!(
        out,
        "    {name}.solver_body_id_b = {}",
        seed.solver_body_id_b
    )
    .unwrap();
}

fn emit_impulse_case(
    out: &mut String,
    types: &str,
    name: &str,
    specs: [&BodySpec; 2],
    solver_mode: i32,
) {
    let objects = specs.map(rust_object).into_iter().collect::<Vec<_>>();
    let mut solver = rust_solver(specs);
    solver.tmp_solver_contact_friction_constraint_pool = vec![friction_seed(0), friction_seed(1)];
    let sc = SolverConstraint {
        friction_index: 0,
        ..Default::default()
    };
    let mut cp = contact_point(Vec3::new(0.25, 0.8, -0.35), -0.02, 0.73, 0.4, 0.2);
    cp.applied_impulse_lateral1 = 0.37;
    cp.applied_impulse_lateral2 = -0.41;
    let info = contact_info(solver_mode, 1, -0.04, 1.0 / 60.0, 0.2, 0.8, 0.001, 0.85);
    let mut probe = SequentialImpulseConstraintSolverProbe(solver);
    probe.set_friction_constraint_impulse_oracle(&objects, &sc, 0, 1, &cp, &info);
    let expected_solver = probe.0;

    writeln!(out, "    // {name}").unwrap();
    emit_bodies(out, types, name, specs);
    emit_solver(out, types, name, specs);
    for index in 0..2 {
        emit_friction_seed(out, &format!("{name}_fc{index}"), &friction_seed(index));
    }
    writeln!(
        out,
        "    {name}_solver.tmp_solver_contact_friction_constraint_pool = [{name}_fc0, {name}_fc1]"
    )
    .unwrap();
    emit_solver_constraint(out, types, &format!("{name}_sc"));
    writeln!(out, "    {name}_sc.friction_index = 0").unwrap();
    emit_contact_point(
        out,
        types,
        &format!("{name}_cp"),
        cp.normal_world_on_b,
        cp.distance1,
        cp.combined_friction,
        cp.combined_restitution,
        cp.applied_impulse,
        cp.applied_impulse_lateral1,
        cp.applied_impulse_lateral2,
    );
    emit_contact_info(
        out,
        &format!("{name}_info"),
        solver_mode,
        info.split_impulse,
        info.split_impulse_penetration_threshold,
        info.time_step,
        info.erp,
        info.erp2,
        info.linear_slop,
        info.warmstarting_factor,
    );
    writeln!(
        out,
        "    {SET_IMPULSE}<Vec<CollisionObject>>(mut {name}_solver, {name}_objects, {name}_sc, 0, 1, {name}_cp, {name}_info)"
    )
    .unwrap();
    for index in 0..2 {
        assert_solver_constraint(
            out,
            &format!("{name}_solver.tmp_solver_contact_friction_constraint_pool[{index}u64]"),
            &expected_solver.tmp_solver_contact_friction_constraint_pool[index],
        );
    }
    for index in 0..2 {
        assert_solver_body_deltas(
            out,
            &format!("{name}_solver.tmp_solver_body_pool[{index}u64]"),
            &expected_solver.tmp_solver_body_pool[index],
        );
    }
}

fn impulse_tests(types: &str) -> String {
    let mut out = String::from(
        "namespace ba_pz_bullet\ntest \"bullet friction constraint impulse warmstarting\" {\n",
    );
    let a = body_spec(1, false);
    let b = body_spec(2, false);
    emit_impulse_case(
        &mut out,
        types,
        "warmtwo",
        [&a, &b],
        SOLVER_USE_WARMSTARTING | SOLVER_USE_2_FRICTION_DIRECTIONS,
    );
    let fixed_b = body_spec(3, true);
    emit_impulse_case(
        &mut out,
        types,
        "warmonefixed",
        [&a, &fixed_b],
        SOLVER_USE_WARMSTARTING,
    );
    emit_impulse_case(
        &mut out,
        types,
        "coldtwo",
        [&a, &b],
        SOLVER_USE_2_FRICTION_DIRECTIONS,
    );
    out.push_str("}\n");
    out
}

pub fn generate(output: &Path) -> io::Result<()> {
    let types = std::fs::read_to_string(output.join("pz_bullet/mod.blood"))?;
    std::fs::write(
        output.join("bullet_friction_impulses_test.blood"),
        friction_tests(&types),
    )?;
    std::fs::write(
        output.join("bullet_rolling_impulses_test.blood"),
        rolling_tests(&types),
    )?;
    std::fs::write(
        output.join("bullet_contact_impulses_test.blood"),
        contact_tests(&types),
    )?;
    std::fs::write(
        output.join("bullet_friction_impulse_test.blood"),
        impulse_tests(&types),
    )
}
