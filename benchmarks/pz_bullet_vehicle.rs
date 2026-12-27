//! Differential proofs for pinned pz-bullet vehicle and constraint bodies.

use pz_bullet::bt::dynamics::typed_constraint::{BodyAccess, BodyArena};
use std::cell::RefCell;
use std::fmt::Write;
use std::path::Path;

use pz_bullet::bt::collision_object::{CollisionObject, DefaultMotionState, RigidBody};
use pz_bullet::bt::dynamics::hinge::HingeConstraint;
use pz_bullet::bt::dynamics::raycast_vehicle::{
    RaycastVehicle, VehicleRaycasterResult, VehicleTuning, VehicleWorld, WheelInfo,
    resolve_single_bilateral,
};
use pz_bullet::bt::linear_math::{Mat3, Transform, Vec3};

#[path = "pz_bullet_vehicle_extracted.rs"]
mod extracted;
use crate::pz_private_state as private_state;

pub(super) fn blood_f64(value: f64) -> String {
    format!("f64.from_bits({}u64)", value.to_bits())
}

pub(super) fn blood_vec3(value: Vec3) -> String {
    format!(
        "Vec3 {{ x: {}, y: {}, z: {}, w: {} }}",
        blood_f64(value.x),
        blood_f64(value.y),
        blood_f64(value.z),
        blood_f64(value.w)
    )
}

pub(super) fn blood_mat3(value: Mat3) -> String {
    format!(
        "Mat3 {{ el: [{}, {}, {}] }}",
        blood_vec3(value.el[0]),
        blood_vec3(value.el[1]),
        blood_vec3(value.el[2])
    )
}

pub(super) fn blood_transform(value: Transform) -> String {
    format!(
        "Transform {{ basis: {}, origin: {} }}",
        blood_mat3(value.basis),
        blood_vec3(value.origin)
    )
}

fn write_f64_assert(out: &mut String, expression: &str, expected: f64) {
    writeln!(
        out,
        "    assert {expression}.to_bits() == {}u64",
        expected.to_bits()
    )
    .unwrap();
}

fn write_vec3_assert(out: &mut String, expression: &str, expected: Vec3) {
    write_f64_assert(out, &format!("{expression}.x"), expected.x);
    write_f64_assert(out, &format!("{expression}.y"), expected.y);
    write_f64_assert(out, &format!("{expression}.z"), expected.z);
    write_f64_assert(out, &format!("{expression}.w"), expected.w);
}

fn write_mat3_assert(out: &mut String, expression: &str, expected: Mat3) {
    for index in 0..3 {
        write_vec3_assert(
            out,
            &format!("{expression}.el[{index}]"),
            expected.el[index],
        );
    }
}

fn write_transform_assert(out: &mut String, expression: &str, expected: Transform) {
    write_mat3_assert(out, &format!("{expression}.basis"), expected.basis);
    write_vec3_assert(out, &format!("{expression}.origin"), expected.origin);
}

fn mat3(rows: [[f64; 3]; 3]) -> Mat3 {
    Mat3::new(
        rows[0][0], rows[0][1], rows[0][2], rows[1][0], rows[1][1], rows[1][2], rows[2][0],
        rows[2][1], rows[2][2],
    )
}

fn transform(rows: [[f64; 3]; 3], origin: Vec3) -> Transform {
    Transform::new(mat3(rows), origin)
}

fn rigid_object(
    world: Transform,
    inv_inertia_local: Vec3,
    inverse_mass: f64,
    linear_velocity: Vec3,
    angular_velocity: Vec3,
) -> CollisionObject {
    let mut object = CollisionObject::new();
    object.world_transform = world;
    let mut body = RigidBody::default();
    body.inv_inertia_local = inv_inertia_local;
    body.inverse_mass = inverse_mass;
    body.linear_velocity = linear_velocity;
    body.angular_velocity = angular_velocity;
    object.body = Some(Box::new(body));
    object
}

fn emit_rigid_body(
    out: &mut String,
    types: &str,
    name: &str,
    body: &RigidBody,
    motion_state: Option<DefaultMotionState>,
) {
    writeln!(
        out,
        "    let {name} = {}",
        private_state::render_value(types, "RigidBody", &[], name)
    )
    .unwrap();
    writeln!(
        out,
        "    {name}.inv_inertia_local = {}",
        blood_vec3(body.inv_inertia_local)
    )
    .unwrap();
    writeln!(
        out,
        "    {name}.inverse_mass = {}",
        blood_f64(body.inverse_mass)
    )
    .unwrap();
    writeln!(
        out,
        "    {name}.linear_velocity = {}",
        blood_vec3(body.linear_velocity)
    )
    .unwrap();
    writeln!(
        out,
        "    {name}.angular_velocity = {}",
        blood_vec3(body.angular_velocity)
    )
    .unwrap();
    if let Some(ms) = motion_state {
        writeln!(
            out,
            "    let {name}_ms = {}",
            private_state::render_value(types, "DefaultMotionState", &[], name)
        )
        .unwrap();
        writeln!(
            out,
            "    {name}_ms.graphics_world_trans = {}",
            blood_transform(ms.graphics_world_trans)
        )
        .unwrap();
        writeln!(
            out,
            "    {name}_ms.center_of_mass_offset = {}",
            blood_transform(ms.center_of_mass_offset)
        )
        .unwrap();
        writeln!(
            out,
            "    {name}_ms.start_world_trans = {}",
            blood_transform(ms.start_world_trans)
        )
        .unwrap();
        writeln!(
            out,
            "    {name}.optional_motion_state = Option<DefaultMotionState>.Some({name}_ms)"
        )
        .unwrap();
    }
}

fn emit_collision_object(out: &mut String, types: &str, name: &str, object: &CollisionObject) {
    writeln!(
        out,
        "    let {name} = {}",
        private_state::render_value(types, "CollisionObject", &[], name)
    )
    .unwrap();
    writeln!(
        out,
        "    {name}.world_transform = {}",
        blood_transform(object.world_transform)
    )
    .unwrap();
    if let Some(body) = &object.body {
        emit_rigid_body(
            out,
            types,
            &format!("{name}_body"),
            body,
            body.optional_motion_state,
        );
        writeln!(out, "    {name}.body = Option<RigidBody>.Some({name}_body)").unwrap();
    }
}

fn jacobian_tests(types: &str) -> String {
    let world2a = mat3([
        [0.75, -0.125, 0.5],
        [0.25, 1.5, -0.375],
        [-0.5, 0.625, 1.25],
    ]);
    let world2b = mat3([
        [1.25, 0.5, -0.25],
        [-0.375, 0.875, 0.625],
        [0.75, -0.5, 1.5],
    ]);
    let rel_pos1 = Vec3::new(0.375, -1.25, 2.5);
    let rel_pos2 = Vec3::new(-0.625, 0.75, 1.125);
    let joint_axis = Vec3::new(0.25, -0.75, 0.625);
    let inertia_a = Vec3::new(0.2, 0.35, 0.45);
    let inertia_b = Vec3::new(0.55, 0.15, 0.3);
    let mass_a = 0.4;
    let mass_b = 0.25;
    let expected = extracted::jacobian_diagonal(
        &world2a,
        &world2b,
        &rel_pos1,
        &rel_pos2,
        &joint_axis,
        &inertia_a,
        mass_a,
        &inertia_b,
        mass_b,
    );

    let mut out = String::from("test \"jacobian diagonal matches rust bits\" {\n");
    writeln!(
        out,
        "    let result = jacobian_diagonal({}, {}, {}, {}, {}, {}, {}, {}, {})",
        blood_mat3(world2a),
        blood_mat3(world2b),
        blood_vec3(rel_pos1),
        blood_vec3(rel_pos2),
        blood_vec3(joint_axis),
        blood_vec3(inertia_a),
        blood_f64(mass_a),
        blood_vec3(inertia_b),
        blood_f64(mass_b)
    )
    .unwrap();
    write_f64_assert(&mut out, "result", expected);
    out.push_str("}\n");

    let normal_too_long = Vec3::new(1.0, 0.3, -0.2);
    let trans_a = transform(
        [[0.8, -0.2, 0.1], [0.15, 1.1, -0.3], [-0.25, 0.4, 0.9]],
        Vec3::new(2.0, -1.0, 0.5),
    );
    let trans_b = transform(
        [[1.1, 0.25, -0.4], [-0.3, 0.95, 0.2], [0.35, -0.15, 1.2]],
        Vec3::new(-0.5, 1.5, 2.25),
    );
    let cases = [
        (
            "normal impulse",
            Vec3::new(3.0, -2.0, 4.0),
            Vec3::new(-1.0, 2.5, 0.75),
            Vec3::new(0.6, -0.5, 0.6247809106544429),
            rigid_object(
                trans_a,
                Vec3::new(0.2, 0.35, 0.45),
                0.4,
                Vec3::new(1.25, -0.5, 0.75),
                Vec3::new(-0.2, 0.6, 0.35),
            ),
            rigid_object(
                trans_b,
                Vec3::new(0.55, 0.15, 0.3),
                0.25,
                Vec3::new(-0.75, 0.2, 1.5),
                Vec3::new(0.45, -0.3, 0.15),
            ),
        ),
        (
            "long normal returns zero",
            Vec3::new(1.0, 1.0, 1.0),
            Vec3::new(0.0, 0.0, 0.0),
            normal_too_long,
            rigid_object(
                trans_a,
                Vec3::new(0.2, 0.35, 0.45),
                0.4,
                Vec3::new(10.0, 20.0, 30.0),
                Vec3::new(2.0, 3.0, 4.0),
            ),
            rigid_object(
                trans_b,
                Vec3::new(0.55, 0.15, 0.3),
                0.25,
                Vec3::new(-1.0, -2.0, -3.0),
                Vec3::new(4.0, 3.0, 2.0),
            ),
        ),
    ];

    for (label, pos1, pos2, normal, body1, body2) in cases {
        let expected = resolve_single_bilateral(&body1, &pos1, &body2, &pos2, &normal);
        writeln!(out, "test \"resolve single bilateral {label}\" {{").unwrap();
        emit_collision_object(&mut out, types, "body1", &body1);
        emit_collision_object(&mut out, types, "body2", &body2);
        writeln!(
            out,
            "    let result = resolve_single_bilateral(body1, {}, body2, {}, {})",
            blood_vec3(pos1),
            blood_vec3(pos2),
            blood_vec3(normal)
        )
        .unwrap();
        write_f64_assert(&mut out, "result", expected);
        out.push_str("}\n");
    }
    out
}

fn hinge_tests() -> String {
    let basis = mat3([[0.8, -0.2, 0.1], [0.15, 1.1, -0.3], [-0.25, 0.4, 0.9]]);
    let world = Transform::new(basis, Vec3::new(10.0, -3.0, 2.0));
    let cases = [
        (
            "general axes",
            Vec3::new(0.25, -0.5, 1.25),
            Vec3::new(-0.75, 0.2, 0.5),
            Vec3::new(0.2, 0.8, 0.565685424949238),
            Vec3::new(-0.4, 0.6, 0.692820323027551),
            true,
        ),
        (
            "positive parallel axis",
            Vec3::new(1.5, 2.5, -0.5),
            Vec3::new(-1.25, 0.75, 2.0),
            Vec3::new(0.8, 0.0, 0.0),
            Vec3::new(0.8, 0.0, 0.0),
            false,
        ),
        (
            "negative parallel axis",
            Vec3::new(-0.25, 0.5, -1.0),
            Vec3::new(0.5, -0.75, 1.5),
            Vec3::new(-0.8, 0.0, 0.0),
            Vec3::new(-0.8, 0.0, 0.0),
            true,
        ),
    ];
    let mut out = String::new();
    for (label, pivot_a, pivot_b, axis_a, axis_b, use_reference) in cases {
        let expected = HingeConstraint::new_typed(
            7,
            19,
            &world,
            pivot_a,
            pivot_b,
            axis_a,
            axis_b,
            use_reference,
        );
        let pz_bullet::bt::dynamics::typed_constraint::ConstraintKind::Hinge(expected_hinge) =
            &expected.kind
        else {
            panic!("hinge variant")
        };
        writeln!(out, "test \"hinge new typed {label}\" {{").unwrap();
        writeln!(
            out,
            "    let constraint = bt__dynamics__hinge__HingeConstraint_new_typed(7u64, 19u64, {}, {}, {}, {}, {}, {})",
            blood_transform(world),
            blood_vec3(pivot_a),
            blood_vec3(pivot_b),
            blood_vec3(axis_a),
            blood_vec3(axis_b),
            use_reference
        )
        .unwrap();
        writeln!(
            out,
            "    let hinge = match constraint.kind {{ .Hinge {{ field0: value }} => value, _ => assert false }}"
        )
        .unwrap();
        write_transform_assert(&mut out, "hinge.rb_a_frame", expected_hinge.rb_a_frame);
        write_transform_assert(&mut out, "hinge.rb_b_frame", expected_hinge.rb_b_frame);
        write_f64_assert(
            &mut out,
            "hinge.reference_sign",
            expected_hinge.reference_sign,
        );
        writeln!(
            out,
            "    assert constraint.object_type == {}i32",
            expected.object_type
        )
        .unwrap();
        writeln!(
            out,
            "    assert constraint.is_enabled == {}",
            expected.is_enabled
        )
        .unwrap();
        out.push_str("}\n");
    }
    out
}

fn wheel_input(index: usize) -> WheelInfo {
    let mut wheel = WheelInfo::default();
    if index == 0 {
        wheel.chassis_connection_point_cs = Vec3::new(0.75, -0.5, 1.25);
        wheel.wheel_direction_cs = Vec3::new(0.1, -0.9, 0.425);
        wheel.wheel_axle_cs = Vec3::new(-0.8, 0.2, 0.565685424949238);
        wheel.suspension_rest_length1 = 0.65;
        wheel.max_suspension_travel_cm = 12.5;
        wheel.wheels_radius = 0.31;
        wheel.raycast_info.suspension_length = 9.25;
        wheel.raycast_info.contact_normal_ws = Vec3::new(4.0, 5.0, 6.0);
        wheel.raycast_info.wheel_direction_ws = Vec3::new(0.3, -0.7, 0.2);
        wheel.suspension_relative_velocity = -2.5;
        wheel.clipped_inv_contact_dot_suspension = 3.75;
    } else {
        wheel.chassis_connection_point_cs = Vec3::new(-1.25, 0.625, -0.75);
        wheel.wheel_direction_cs = Vec3::new(-0.2, -0.75, 0.6324555320336759);
        wheel.wheel_axle_cs = Vec3::new(0.55, -0.35, 0.7562217455835934);
        wheel.suspension_rest_length1 = 0.45;
        wheel.max_suspension_travel_cm = 8.0;
        wheel.wheels_radius = 0.27;
        wheel.raycast_info.suspension_length = -3.5;
        wheel.raycast_info.contact_normal_ws = Vec3::new(-2.0, 7.0, 1.0);
        wheel.raycast_info.wheel_direction_ws = Vec3::new(-0.4, 0.6, -0.2);
        wheel.suspension_relative_velocity = 4.5;
        wheel.clipped_inv_contact_dot_suspension = -1.25;
    }
    wheel
}

fn vehicle_with_wheels(chassis: usize, wheels: Vec<WheelInfo>) -> RaycastVehicle {
    let mut vehicle = RaycastVehicle::new(&VehicleTuning::default(), chassis);
    vehicle.wheel_info = wheels;
    vehicle
}

fn emit_wheel(out: &mut String, types: &str, name: &str, wheel: &WheelInfo) {
    writeln!(
        out,
        "    let {name} = {}",
        private_state::render_value(types, "WheelInfo", &[], name)
    )
    .unwrap();
    writeln!(
        out,
        "    {name}.chassis_connection_point_cs = {}",
        blood_vec3(wheel.chassis_connection_point_cs)
    )
    .unwrap();
    writeln!(
        out,
        "    {name}.wheel_direction_cs = {}",
        blood_vec3(wheel.wheel_direction_cs)
    )
    .unwrap();
    writeln!(
        out,
        "    {name}.wheel_axle_cs = {}",
        blood_vec3(wheel.wheel_axle_cs)
    )
    .unwrap();
    writeln!(
        out,
        "    {name}.suspension_rest_length1 = {}",
        blood_f64(wheel.suspension_rest_length1)
    )
    .unwrap();
    writeln!(
        out,
        "    {name}.max_suspension_travel_cm = {}",
        blood_f64(wheel.max_suspension_travel_cm)
    )
    .unwrap();
    writeln!(
        out,
        "    {name}.wheels_radius = {}",
        blood_f64(wheel.wheels_radius)
    )
    .unwrap();
    writeln!(
        out,
        "    {name}.raycast_info.suspension_length = {}",
        blood_f64(wheel.raycast_info.suspension_length)
    )
    .unwrap();
    writeln!(
        out,
        "    {name}.raycast_info.contact_normal_ws = {}",
        blood_vec3(wheel.raycast_info.contact_normal_ws)
    )
    .unwrap();
    writeln!(
        out,
        "    {name}.raycast_info.wheel_direction_ws = {}",
        blood_vec3(wheel.raycast_info.wheel_direction_ws)
    )
    .unwrap();
    writeln!(
        out,
        "    {name}.suspension_relative_velocity = {}",
        blood_f64(wheel.suspension_relative_velocity)
    )
    .unwrap();
    writeln!(
        out,
        "    {name}.clipped_inv_contact_dot_suspension = {}",
        blood_f64(wheel.clipped_inv_contact_dot_suspension)
    )
    .unwrap();
}

fn emit_vehicle(out: &mut String, types: &str, name: &str, vehicle: &RaycastVehicle) {
    writeln!(
        out,
        "    let {name} = {}",
        private_state::render_value(types, "RaycastVehicle", &[], name)
    )
    .unwrap();
    writeln!(out, "    {name}.chassis = {}u64", vehicle.chassis).unwrap();
    for (index, wheel) in vehicle.wheel_info.iter().enumerate() {
        let wheel_name = format!("{name}_wheel{index}");
        emit_wheel(out, types, &wheel_name, wheel);
        writeln!(out, "    {name}.wheel_info.push({wheel_name})").unwrap();
    }
}

fn write_raycast_state_asserts(out: &mut String, expression: &str, expected: &WheelInfo) {
    write_f64_assert(
        out,
        &format!("{expression}.raycast_info.suspension_length"),
        expected.raycast_info.suspension_length,
    );
    write_f64_assert(
        out,
        &format!("{expression}.suspension_relative_velocity"),
        expected.suspension_relative_velocity,
    );
    write_vec3_assert(
        out,
        &format!("{expression}.raycast_info.contact_normal_ws"),
        expected.raycast_info.contact_normal_ws,
    );
    write_f64_assert(
        out,
        &format!("{expression}.clipped_inv_contact_dot_suspension"),
        expected.clipped_inv_contact_dot_suspension,
    );
}

fn suspension_tests(types: &str) -> String {
    let world_transform = transform(
        [[0.75, -0.2, 0.15], [0.25, 1.2, -0.35], [-0.4, 0.5, 1.1]],
        Vec3::new(2.5, -1.25, 3.75),
    );
    let mut chassis = rigid_object(
        world_transform,
        Vec3::new(0.2, 0.3, 0.4),
        0.5,
        Vec3::ZERO,
        Vec3::ZERO,
    );
    chassis.body.as_mut().unwrap().optional_motion_state = Some(DefaultMotionState {
        graphics_world_trans: transform(
            [[1.0, 0.05, -0.1], [-0.05, 0.9, 0.2], [0.1, -0.2, 1.05]],
            Vec3::new(4.0, 5.0, -2.0),
        ),
        center_of_mass_offset: transform(
            [[0.95, -0.03, 0.04], [0.02, 1.1, -0.06], [-0.04, 0.05, 1.02]],
            Vec3::new(0.2, -0.3, 0.4),
        ),
        start_world_trans: Transform::IDENTITY,
    });
    let objects = vec![chassis];
    let vehicle = vehicle_with_wheels(0, vec![wheel_input(0), wheel_input(1)]);

    let mut updated = vehicle.clone();
    updated.update_wheel_transforms_ws(&objects, 0, false);
    let expected_wheel0 = updated.wheel_info[0];
    let mut interpolated = vehicle.clone();
    interpolated.update_wheel_transforms_ws(&objects, 1, true);
    let expected_wheel1 = interpolated.wheel_info[1];
    let mut reset = vehicle.clone();
    reset.reset_suspension();
    let reset0 = reset.wheel_info[0];
    let reset1 = reset.wheel_info[1];

    let mut out = String::new();
    for (label, wheel_index, interpolated_transform, expected) in [
        ("world transform", 0usize, false, expected_wheel0),
        ("interpolated motion state", 1usize, true, expected_wheel1),
    ] {
        writeln!(out, "test \"update wheel transforms {label}\" {{").unwrap();
        emit_collision_object(&mut out, types, "chassis", &objects[0]);
        writeln!(out, "    let objects: Vec<CollisionObject> = []").unwrap();
        writeln!(out, "    objects.push(chassis)").unwrap();
        emit_vehicle(&mut out, types, "vehicle", &vehicle);
        writeln!(
            out,
            "    bt__dynamics__raycast_vehicle__RaycastVehicle_update_wheel_transforms_ws<Vec<CollisionObject>>(mut vehicle, objects, {wheel_index}u64, {interpolated_transform})"
        )
        .unwrap();
        let path = format!("vehicle.wheel_info[{wheel_index}]");
        writeln!(
            out,
            "    assert {path}.raycast_info.is_in_contact == {}",
            expected.raycast_info.is_in_contact
        )
        .unwrap();
        write_vec3_assert(
            &mut out,
            &format!("{path}.raycast_info.hard_point_ws"),
            expected.raycast_info.hard_point_ws,
        );
        write_vec3_assert(
            &mut out,
            &format!("{path}.raycast_info.wheel_direction_ws"),
            expected.raycast_info.wheel_direction_ws,
        );
        write_vec3_assert(
            &mut out,
            &format!("{path}.raycast_info.wheel_axle_ws"),
            expected.raycast_info.wheel_axle_ws,
        );
        out.push_str("}\n");
    }

    out.push_str("test \"reset suspension rewrites all wheels\" {\n");
    emit_vehicle(&mut out, types, "vehicle", &vehicle);
    out.push_str(
        "    bt__dynamics__raycast_vehicle__RaycastVehicle_reset_suspension(mut vehicle)\n",
    );
    write_raycast_state_asserts(&mut out, "vehicle.wheel_info[0]", &reset0);
    write_raycast_state_asserts(&mut out, "vehicle.wheel_info[1]", &reset1);
    out.push_str("}\n");
    out
}

struct RayOracleWorld {
    objects: Vec<CollisionObject>,
    hit: Option<VehicleRaycasterResult>,
    calls: RefCell<Vec<(Vec3, Vec3)>>,
}

impl BodyAccess for RayOracleWorld {
    fn obj(&self, id: usize) -> &CollisionObject {
        &self.objects[id]
    }
}

impl BodyArena for RayOracleWorld {
    fn obj_mut(&mut self, id: usize) -> &mut CollisionObject {
        &mut self.objects[id]
    }
}

impl VehicleWorld for RayOracleWorld {
    fn cast_ray(&self, from: &Vec3, to: &Vec3) -> Option<VehicleRaycasterResult> {
        self.calls.borrow_mut().push((*from, *to));
        self.hit
    }
}

fn ray_world_blood_prelude() -> &'static str {
    r#"struct RayWorld {
    objects: Vec<CollisionObject>,
    expected_from: Vec3,
    expected_to: Vec3,
    has_hit: bool,
    hit_point: Vec3,
    hit_normal: Vec3,
    fraction: f64,
}

impl BaTrait_bt_dynamics_typed_constraint_BodyAccess for RayWorld {
    fn obj(this: RayWorld, move id: u64) -> CollisionObject { (this.objects[id]).clone() }
}

impl BaTrait_bt_dynamics_raycast_vehicle_VehicleWorld for RayWorld {
    fn cast_ray(this: RayWorld, from: Vec3, to: Vec3) -> Option<VehicleRaycasterResult> {
        assert from.x.to_bits() == this.expected_from.x.to_bits()
        assert from.y.to_bits() == this.expected_from.y.to_bits()
        assert from.z.to_bits() == this.expected_from.z.to_bits()
        assert from.w.to_bits() == this.expected_from.w.to_bits()
        assert to.x.to_bits() == this.expected_to.x.to_bits()
        assert to.y.to_bits() == this.expected_to.y.to_bits()
        assert to.z.to_bits() == this.expected_to.z.to_bits()
        assert to.w.to_bits() == this.expected_to.w.to_bits()
        if this.has_hit {
            Option<VehicleRaycasterResult>.Some(VehicleRaycasterResult { hit_point_in_world: this.hit_point, hit_normal_in_world: this.hit_normal, dist_fraction: this.fraction, hit_object: 0u64 })
        } else {
            Option<VehicleRaycasterResult>.None
        }
    }
}

"#
}

fn write_raycast_result_asserts(
    out: &mut String,
    wheel_expression: &str,
    expected_depth: f64,
    expected: &WheelInfo,
) {
    write_f64_assert(out, "depth", expected_depth);
    write_raycast_state_asserts(out, wheel_expression, expected);
    write_vec3_assert(
        out,
        &format!("{wheel_expression}.raycast_info.contact_point_ws"),
        expected.raycast_info.contact_point_ws,
    );
    writeln!(
        out,
        "    assert {wheel_expression}.raycast_info.is_in_contact == {}",
        expected.raycast_info.is_in_contact
    )
    .unwrap();
    writeln!(
        out,
        "    assert {wheel_expression}.raycast_info.ground_object == {}",
        expected.raycast_info.ground_object
    )
    .unwrap();
}

fn ray_cast_tests(types: &str) -> String {
    let world_transform = Transform::IDENTITY;
    let mut chassis = rigid_object(
        world_transform,
        Vec3::new(0.2, 0.3, 0.4),
        0.5,
        Vec3::new(1.25, -0.5, 0.75),
        Vec3::new(-0.2, 0.6, 0.35),
    );
    chassis.world_transform = transform(
        [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]],
        Vec3::new(2.0, 3.0, -1.0),
    );
    let base_wheel = {
        let mut wheel = wheel_input(0);
        wheel.chassis_connection_point_cs = Vec3::new(0.75, -0.5, 1.25);
        wheel.wheel_direction_cs = Vec3::new(0.0, -1.0, 0.0);
        wheel.wheel_axle_cs = Vec3::new(1.0, 0.0, 0.0);
        wheel.suspension_rest_length1 = 0.65;
        wheel.max_suspension_travel_cm = 12.5;
        wheel.wheels_radius = 0.31;
        wheel
    };

    let mut out = String::from("namespace ba_pz_bullet\n");
    out.push_str(ray_world_blood_prelude());
    for (label, normal_mode, fraction, hit) in [
        ("negative denominator", -1.0f64, 0.625f64, true),
        ("nonnegative denominator", 1.0f64, 0.4f64, true),
        ("minimum clamp", -1.0f64, 0.01f64, true),
        ("miss resets suspension", -1.0f64, 0.0f64, false),
    ] {
        let initial = vehicle_with_wheels(0, vec![base_wheel]);
        let mut vehicle = initial.clone();
        let objects = vec![chassis.clone()];
        let mut probe = vehicle.clone();
        probe.update_wheel_transforms_ws(&objects, 0, false);
        let wheel_after_update = probe.wheel_info[0];
        let raylen =
            wheel_after_update.get_suspension_rest_length() + wheel_after_update.wheels_radius;
        let source = wheel_after_update.raycast_info.hard_point_ws;
        let target = source + wheel_after_update.raycast_info.wheel_direction_ws * raylen;
        let hit_result = if hit {
            let normal = wheel_after_update.raycast_info.wheel_direction_ws * normal_mode;
            Some(VehicleRaycasterResult {
                hit_point_in_world: source + (target - source) * fraction,
                hit_normal_in_world: normal,
                dist_fraction: fraction,
                hit_object: 0,
            })
        } else {
            None
        };
        let world = RayOracleWorld {
            objects,
            hit: hit_result,
            calls: RefCell::new(Vec::new()),
        };
        let depth = vehicle.ray_cast_in(&world, 0);
        let expected = vehicle.wheel_info[0];
        let [(from, to)] = world
            .calls
            .into_inner()
            .try_into()
            .expect("one ray per wheel");
        let (has_hit, hit_point, hit_normal, fraction) = match hit_result {
            Some(result) => (
                true,
                result.hit_point_in_world,
                result.hit_normal_in_world,
                result.dist_fraction,
            ),
            None => (false, Vec3::ZERO, Vec3::ZERO, 0.0),
        };
        writeln!(out, "test \"ray cast in {label}\" {{").unwrap();
        emit_collision_object(&mut out, types, "chassis", &chassis);
        emit_vehicle(&mut out, types, "vehicle", &initial);
        writeln!(out, "    let world = RayWorld {{ objects: [], expected_from: {}, expected_to: {}, has_hit: {}, hit_point: {}, hit_normal: {}, fraction: {} }}", blood_vec3(from), blood_vec3(to), has_hit, blood_vec3(hit_point), blood_vec3(hit_normal), blood_f64(fraction)).unwrap();
        writeln!(out, "    world.objects.push(chassis)").unwrap();
        writeln!(
            out,
            "    let depth = bt__dynamics__raycast_vehicle__RaycastVehicle_ray_cast_in<RayWorld>(mut vehicle, world, 0u64)"
        )
        .unwrap();
        write_raycast_result_asserts(&mut out, "vehicle.wheel_info[0]", depth, &expected);
        out.push_str("}\n");
    }
    out
}

pub fn generate(output: &Path) -> std::io::Result<()> {
    let types = std::fs::read_to_string(output.join("pz_bullet/mod.blood"))?;
    let mut blood = String::from("namespace ba_pz_bullet\n");
    blood.push_str(&jacobian_tests(&types));
    blood.push_str(&hinge_tests());
    blood.push_str(&suspension_tests(&types));
    std::fs::write(output.join("bullet_ray_test.blood"), ray_cast_tests(&types))?;
    std::fs::write(output.join("bullet_vehicle_test.blood"), blood)
}
