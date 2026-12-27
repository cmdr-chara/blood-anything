#!/bin/sh
# Extract the pinned hearing methods used by the differential oracle.
set -eu
crates=$1
out=$2
test "$(git -C "$crates/.." rev-parse HEAD)" = 1049195dbbef05fd72a2dead13ce44478d17441f
audio="$crates/pz-lua-api/src/bind_audio/environment.rs"
sim="$crates/pz-engine/src/sim.rs"

awk '$0 ~ /^pub struct HearingPlayers\(/ && capture == 0 { print previous; capture = 1 } capture { print; exit } { previous = $0 }' "$audio" \
  | sed 's/crate::bind_players::MAX_PLAYERS/pz_lua_api::bind_players::MAX_PLAYERS/' > "$out/hearing_players_struct_extracted.rs"
grep -q '^#\[derive(Default)\]$' "$out/hearing_players_struct_extracted.rs"
grep -q '^pub struct HearingPlayers(' "$out/hearing_players_struct_extracted.rs"

{
  echo 'impl HearingPlayers {'
  sed -n '/^    pub fn in_range(&self, x: f32, y: f32, range: f32) -> bool {$/,/^    }$/p' "$audio"
  echo '}'
} > "$out/hearing_players_impl_extracted.rs"
grep -q 'pub fn in_range' "$out/hearing_players_impl_extracted.rs"
grep -q 'iter().flatten().any' "$out/hearing_players_impl_extracted.rs"

awk '/fn is_listener_in_range/ && ++count == 1 { print; exit }' "$sim" > "$out/player_listener_method_extracted.rs"
awk '/fn is_listener_in_range/ && ++count == 2 { print; exit }' "$sim" > "$out/frame_listener_method_extracted.rs"
grep -q 'self\.0\.is_listener_in_range' "$out/player_listener_method_extracted.rs"
grep -q 'self\.hearing_players\.in_range' "$out/frame_listener_method_extracted.rs"
{
  echo 'impl FrameSimProbe {'
  cat "$out/frame_listener_method_extracted.rs"
  echo '}'
} > "$out/frame_listener_impl_extracted.rs"
{
  echo "impl<'a> PlayerSimProbe<'a> {"
  cat "$out/player_listener_method_extracted.rs"
  echo '}'
} > "$out/player_listener_impl_extracted.rs"
