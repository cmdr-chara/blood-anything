#!/bin/sh
# Extract the pinned private quaternion rotation helper used by the oracle.
set -eu
crates=$1
out=$2
test "$(git -C "$crates/.." rev-parse HEAD)" = 1049195dbbef05fd72a2dead13ce44478d17441f
src="$crates/pz-bullet/src/bt/dynamics/cone_twist.rs"
sed -n '/^fn rotate_by_q_b_negated(q_b: &Quat, ninv: &Vec3, v: &Vec3) -> Vec3 {$/,/^}$/p' "$src" \
  > "$out/bullet_cone_extracted.rs"
grep -q '^fn rotate_by_q_b_negated' "$out/bullet_cone_extracted.rs"
grep -q 'fma(q.z, q_b.y' "$out/bullet_cone_extracted.rs"
grep -q 'q_b.w \* q.z' "$out/bullet_cone_extracted.rs"
