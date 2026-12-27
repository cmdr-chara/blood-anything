#!/bin/sh
# Extract the private pinned sequential-impulse constraint helpers used by
# pz_bullet_impulses.rs. The extracted methods are exact pinned source text,
# with the only mechanical changes needed to compile them as oracle methods
# outside the original crate: crate-qualified imports, oracle names, and a
# small probe wrapper around the public solver type.
set -eu
crates=$1
out=$2

if git -C "$crates/.." rev-parse --is-inside-work-tree >/dev/null 2>&1; then
    test "$(git -C "$crates/.." rev-parse HEAD)" = 1049195dbbef05fd72a2dead13ce44478d17441f
fi

src=$crates/pz-bullet/src/bt/dynamics/sequential_impulse.rs
target=$out/bullet_impulses_extracted.rs

{
    cat <<'EOF'
use pz_bullet::bt::dynamics::sequential_impulse::SequentialImpulseConstraintSolver;
use pz_bullet::bt::dynamics::solver_body::*;
use pz_bullet::bt::dynamics::typed_constraint::*;
use pz_bullet::bt::linear_math::*;
use pz_bullet::bt::manifold::ManifoldPoint;

pub struct SequentialImpulseConstraintSolverProbe(pub SequentialImpulseConstraintSolver);

impl SequentialImpulseConstraintSolverProbe {
EOF
    for name in \
        setup_friction_constraint \
        add_friction_constraint \
        setup_rolling_friction_constraint \
        add_rolling_friction_constraint \
        setup_contact_constraint \
        set_friction_constraint_impulse
    do
        sed -n "/^    fn ${name}</,/^    }$/p" "$src"
        echo
    done
    echo '}'
} | sed \
    -e 's/^    fn /    pub fn /' \
    -e 's/setup_friction_constraint/setup_friction_constraint_oracle/g' \
    -e 's/add_friction_constraint/add_friction_constraint_oracle/g' \
    -e 's/setup_rolling_friction_constraint/setup_rolling_friction_constraint_oracle/g' \
    -e 's/add_rolling_friction_constraint/add_rolling_friction_constraint_oracle/g' \
    -e 's/setup_contact_constraint/setup_contact_constraint_oracle/g' \
    -e 's/set_friction_constraint_impulse/set_friction_constraint_impulse_oracle/g' \
    -e 's/self\./self.0./g' \
    -e 's/self\.0\.setup_friction_constraint_oracle/self.setup_friction_constraint_oracle/g' \
    -e 's/self\.0\.setup_rolling_friction_constraint_oracle/self.setup_rolling_friction_constraint_oracle/g' \
    > "$target"

grep -q '^pub struct SequentialImpulseConstraintSolverProbe' "$target"
grep -q '^    pub fn setup_friction_constraint_oracle' "$target"
grep -q '^    pub fn add_friction_constraint_oracle' "$target"
grep -q '^    pub fn setup_rolling_friction_constraint_oracle' "$target"
grep -q '^    pub fn add_rolling_friction_constraint_oracle' "$target"
grep -q '^    pub fn setup_contact_constraint_oracle' "$target"
grep -q '^    pub fn set_friction_constraint_impulse_oracle' "$target"
grep -q 'self\.0\.tmp_solver_contact_friction_constraint_pool\.push(sc);' "$target"
grep -q 'self\.setup_friction_constraint_oracle(' "$target"
grep -q 'self\.setup_rolling_friction_constraint_oracle(' "$target"
