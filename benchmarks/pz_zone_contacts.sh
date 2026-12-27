#!/bin/sh
# Validate the pinned sources used by pz_zone_contacts.rs. Both compared
# methods are public, so the oracle calls the real crate without copies.
set -eu
crates=$1

test "$(git -C "$crates/.." rev-parse HEAD)" = 1049195dbbef05fd72a2dead13ce44478d17441f
grep -q '^    pub fn get_zones_unique' "$crates/pz-world/src/meta_zones.rs"
grep -q '^    pub fn get_all_contact_manifolds' "$crates/pz-bullet/src/bt/dispatch.rs"
