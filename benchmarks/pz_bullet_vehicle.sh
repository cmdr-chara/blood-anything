#!/bin/sh
# Extract the private pinned pz-bullet Jacobian helper.
set -eu
crates=$1
out=$2

test "$(git -C "$crates/.." rev-parse HEAD)" = 1049195dbbef05fd72a2dead13ce44478d17441f

vehicle=$crates/pz-bullet/src/bt/dynamics/raycast_vehicle.rs
target=$out/pz_bullet_vehicle_extracted.rs
{
    echo 'use pz_bullet::bt::linear_math::{Mat3, Vec3};'
    sed -n '/^fn jacobian_diagonal(/,/^}/p' "$vehicle" | sed 's/^fn /pub(super) fn /'
} > "$target"
grep -q '^pub(super) fn jacobian_diagonal(' "$target"
