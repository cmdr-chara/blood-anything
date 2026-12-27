#!/bin/sh
# Extract the private pinned pz-bullet vehicle and cone-twist helpers.
set -eu
crates=$1
out=$2

test "$(git -C "$crates/.." rev-parse HEAD)" = 1049195dbbef05fd72a2dead13ce44478d17441f

vehicle=$crates/pz-bullet/src/bt/dynamics/raycast_vehicle.rs
cone=$crates/pz-bullet/src/bt/dynamics/cone_twist.rs
{
    cat <<'RS'
use pz_bullet::bt::linear_math::{fma, Mat3, Quat, Vec3};

RS
    sed -n '/^fn jacobian_diagonal(/,/^}/p' "$vehicle"
    echo
    sed -n '/^fn rotate_by_q_b_negated(/,/^}/p' "$cone"
    cat <<'RS'

#[allow(clippy::too_many_arguments)]
pub fn jacobian_diagonal_oracle(
    world2a: &Mat3,
    world2b: &Mat3,
    rel_pos1: &Vec3,
    rel_pos2: &Vec3,
    joint_axis: &Vec3,
    inertia_inv_a: &Vec3,
    mass_inv_a: f64,
    inertia_inv_b: &Vec3,
    mass_inv_b: f64,
) -> f64 {
    jacobian_diagonal(
        world2a,
        world2b,
        rel_pos1,
        rel_pos2,
        joint_axis,
        inertia_inv_a,
        mass_inv_a,
        inertia_inv_b,
        mass_inv_b,
    )
}

pub fn rotate_by_q_b_negated_oracle(q_b: &Quat, ninv: &Vec3, v: &Vec3) -> Vec3 {
    rotate_by_q_b_negated(q_b, ninv, v)
}
RS
} > "$out/pz_bullet_vehicle_extracted.rs"

grep -q '^fn jacobian_diagonal(' "$out/pz_bullet_vehicle_extracted.rs"
grep -q '^fn rotate_by_q_b_negated(' "$out/pz_bullet_vehicle_extracted.rs"
grep -q '^pub fn jacobian_diagonal_oracle' "$out/pz_bullet_vehicle_extracted.rs"
grep -q '^pub fn rotate_by_q_b_negated_oracle' "$out/pz_bullet_vehicle_extracted.rs"
