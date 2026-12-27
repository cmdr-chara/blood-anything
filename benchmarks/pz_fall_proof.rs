//! Rust-backed proofs for fall damage reset state in the workspace translation.
//!
//! `GameCharacterView` is the translated data projection of the much larger Rust
//! character object. The zero value below is structural scaffolding for otherwise
//! irrelevant fields; the reset expectations are computed by running the pinned
//! Rust implementation in this oracle.

use pz_characters::character::fall::{FallDamage, FallSeverity};
use pz_characters::character::{CharacterKind, GameCharacter};
use pz_scripts::ScriptManager;
use std::fmt::Write;

fn bool_text(value: bool) -> &'static str {
    if value { "true" } else { "false" }
}

fn severity_variant(name: &str) -> &'static str {
    match name {
        "None" => ".None",
        "Light" => ".Light",
        "Hard" => ".Hard",
        "Severe" => ".Severe",
        "Lethal" => ".Lethal",
        other => panic!("unknown fall severity {other}"),
    }
}

fn f32_text(value: f32) -> String {
    format!("{value:?}f32")
}

const ZERO_CHARACTER_VIEW: &str = r##"GameCharacterView { timed_action_to_retrigger: .None, wait_to_start_timed_action: false, id: 0, kind: CharacterKind.Player, in_players: false, player_instance: false, stats: Stats { values: [], last_endurance: 0.0f32, num_visible_zombies: 0, last_num_visible_zombies: 0, tripping: false, tripping_rot_angle: 0.0f32, num_chasing_zombies: 0, last_very_close_zombies: 0, last_num_chasing_zombies: 0, music_zombies_visible: 0, music_zombies_targeting_distant_not_moving: 0, music_zombies_targeting_nearby_not_moving: 0, music_zombies_targeting_distant_moving: 0, music_zombies_targeting_nearby_moving: 0 }, moodles: Moodles { moodles_state_changed: false, moodles: [] }, character_traits: CharacterTraits { traits: [], known_traits: [] }, xp: XPView { level: 0, lastlevel: 0, total_xp: 0.0f32 }, descriptor: .None, cheats: PlayerCheats { cheats: [] }, safety: Safety { enabled: false, last: false, cooldown: 0.0f32, toggle: 0.0f32 }, body_damage: BodyDamage { parts: [], last_state: [], damage_mod_count: 0, infection_growth_rate: 0.0f32, is_infected: false, infection_time: 0.0f32, infection_mortality_duration: 0.0f32, is_fake_infected: false, overall_body_health: 0.0f32, standard_health_addition: 0.0f32, reduced_health_addition: 0.0f32, severly_reduced_health_addition: 0.0f32, sleeping_health_addition: 0.0f32, health_from_food: 0.0f32, health_reduction_from_severe_bad_moodles: 0.0f32, standard_health_from_food_time: 0, health_from_food_timer: 0.0f32, boredom_decrease_from_reading: 0.0f32, initial_thump_pain: 0.0f32, initial_scratch_pain: 0.0f32, initial_bite_pain: 0.0f32, initial_wound_pain: 0.0f32, continual_pain_increase: 0.0f32, pain_reduction_from_meds: 0.0f32, standard_pain_reduction_when_well: 0.0f32, old_num_zombies_visible: 0, current_num_zombies_visible: 0, panic_increase_value: 0.0f32, panic_reduction_value: 0.0f32, drunk_increase_value: 0.0f32, drunk_reduction_value: 0.0f32, is_on_fire: false, burnt_to_death: false, catch_a_cold: 0.0f32, has_a_cold: false, cold_strength: 0.0f32, cold_progression_rate: 0.0f32, time_to_sneeze_or_cough: 0.0f32, mild_cold_sneeze_timer_min: 0, mild_cold_sneeze_timer_max: 0, cold_sneeze_timer_min: 0, cold_sneeze_timer_max: 0, nasty_cold_sneeze_timer_min: 0, nasty_cold_sneeze_timer_max: 0, sneeze_cough_active: 0, sneeze_cough_time: 0, sneeze_cough_delay: 0, cold_damage_stage: 0.0f32, remote_pain_level: 0, reduce_fake_infection: false, pain_reduction: 0.0f32, cold_reduction: 0.0f32, thermoregulator: .None, was_dragging_corpse: false, started_dragging_corpse: false }, nutrition: .None, fitness: .None, environment: CharacterEnvironment { has_current_square: false, on_last_square: false, square_in_room: false, room_size: 0, in_vehicle: false, currently_idle: false, swipe_state: false, stress_from_sounds: 0.0f32, total_blood: 0.0f32, building_toxic: false, wind_chill_amount: 0.0f32, fall_on_front: false, square_have_roof: false, vehicle_has_roof: false, vehicle_windshield_destroyed: false, vehicle_speed_kmh: 0.0f32, bed_is_tent: false, speaking: false, call_out: false, busy_with_action: false, corpse_count: 0, air_temperature: 0.0f32, air_and_wind_temperature: 0.0f32, square_z: 0, vehicle_inside_temperature: 0.0f32, heat_sources: [], sprinting: false, allow_sprint: false, sneaking: false, current_speed: 0.0f32, attacking_weapon_type: .None, climbing_state: false, first_action_calories_modifier: .None, near_siren_vehicle: false, square_has_chunk: false, square_can_see: false, square_building: .None, square_room: .None }, fall_damage: FallDamage { impact_iso_speed: 0.0f32, damaging_fall: false, severity: FallSeverity.None }, killed_by_fall: false, items: CharacterItemsView { primary_hand_item: .None, secondary_hand_item: .None, worn_items: .None }, clothing_wetness: .None, health: 0.0f32, dead: false, asleep: false, is_resting: false, sit_on_ground: false, sitting_on_furniture: false, running: false, player_moving: false, moodle_cant_sprint: false, level_up_multiplier: 0.0f32, max_weight: 0, max_weight_base: 0, hours_survived: 0.0, idle_square_time: 0.0f32, bed_type: "", time_of_sleep: 0.0f32, delay_to_actually_sleep: 0.0f32, force_wake_up_time: 0.0f32, force_wake_up: false, asleep_time: 0.0f32, sleeping_event_data: .None, sleeping_tablet_effect: 0.0f32, sleeping_tablet_delta: 0.0f32, beta_effect: 0.0f32, beta_delta: 0.0f32, depress_effect: 0.0f32, depress_delta: 0.0f32, depress_first_take_time: 0.0f32, pain_effect: 0.0f32, pain_delta: 0.0f32, corpse_sickness_rate: 0.0f32, age: 0, zombie_kills: 0, survivor_kills: 0, known_recipes: [], reduce_infection_power: 0.0f32, time_since_last_smoke: 0.0f32, is_reading: false, num_survivors_in_vicinity: 0, is_visible_to_player: [false, false, false, false], clothing_discomfort_modifier: 0.0f32, sleeping_pills_taken: 0, effective_edible_buff_timer: 0.0f32, last_pills_taken: 0, max_weight_delta: 0.0f32, bleeding_level: 0, move_speed: 0.0f32, skeleton: false, state: StateMachineComponentView { machine: StateMachineView { locked: false, active_state_changed: 0, sub_states: 0 }, action_context: ActionContext { group: .None, history: [], previous: ActionStateContainer { current: .None, children: [], transition_used: .None }, container: ActionStateContainer { current: .None, children: [], transition_used: .None }, states_changed: false, events: ActionContextEvents { events: [] } } }, vars: CharacterVars { x: 0.0f32, y: 0.0f32, z: 0.0f32, last_x: 0.0f32, last_y: 0.0f32, last_z: 0.0f32, llz: 0.0f32, on_floor: false, close_killed: false, hit_from_angle: 0.0f32, dir: ba_pz_world.IsoDirections.N, forward_x: 0.0f32, forward_y: 0.0f32, do_render: false, state_event_delay_timer: 0.0f32, hit_reaction: "", collide_type: "", bump_type: "", bump_done: false, bump_fall: false, bump_staggered: false, bump_fall_type: "", on_bed: false, near_wall_crouching: false, can_climb_down_rope: false, hit_from_behind: false, killed_by_fall: false, in_trees_no_bush: false, ranged_weapon_empty: false, move_delta: 0.0f32, turn_delta_normal: 0.0f32, turn_delta_running: 0.0f32, turn_delta_sprinting: 0.0f32, max_twist: 0.0f32, anim_angle: 0.0f32, has_animation_tracks: false, twist: 0.0f32, target_twist: 0.0f32, shoulder_twist: 0.0f32, excess_twist: 0.0f32, num_twist_bones: 0, angle_step_delta: 0.0f32, angle_twist_delta: 0.0f32, turning: false, turning90: false, turning_around: false, moving: false, been_moving_for: 0.0f32, been_sprinting_for: 0.0f32, momentum_scalar: 0.0f32, has_timed_actions: false, critical_hit: false, knocked_down: false, was_knocked_down: false, falling: false, ragdoll_fall: false, fall_time: 0.0f32, last_fall_speed: 0.0f32, is_aiming: false, ignoring_aiming_input: false, aim_at_floor: false, aim_at_floor_target_distance: 0.0f32, current_vertical_aim_angle: 0.0f32, target_vertical_aim_angle: 0.0f32, performing_attack_animation: false, performing_shove_animation: false, performing_stomp_animation: false, performing_grapple_grab_animation: false, shove_stomp_anim: false, animating_backwards: false, grapple_throw_out_window: false, grapple_throw_over_fence: false, grapple_throw_into_container: false, editing_ragdoll: false, vehicle_collision: false, use_physic_hit_reaction: false, head_look_around: false, head_look_horizontal: 0.0f32, head_look_vertical: 0.0f32, hit_force: 0.0f32, hit_dir_x: 0.0f32, hit_dir_y: 0.0f32, hit_dir_enum: "", recoil_var_x: 0.0f32, recoil_var_y: 0.0f32, hide_equipped_hand_l: false, hide_equipped_hand_r: false, has_target: false, precision_aim_key_down: false, shout_type: "", shout_item_model: "", fall_damaging: false, fall_light: false, fall_hard: false, fall_more_than_hard: false, fall_impact_severity: "", stagger_time_mod: 0.0f32, knockback_attack_mod: 0.0f32, avoid_damage: false, no_damage: false, last_hit_count: 0, reanimate_timer: 0.0f32, melee_delay: 0.0f32, recoil_delay: 0.0f32, aiming_delay: 0.0f32, use_hand_weapon: .None, speed_mod: 0.0f32, combat_speed_modifier: 0.0f32, block_turning: false, ignore_movement: false, ignore_stagger_back: false, damaged_by_vehicle: false, do_death_sound: false, climbing: false, climb_rope_time: 0.0f32, climb_data: .None, on_kill_done: false, died_body: false, attacked_by: .None, last_hit_character: .None, do_shove: false, target_on_ground: .None, combat_speed: 0.0f32, player_turn_delta: 0.0f32, block_movement: false, initiate_attack: false, walk_speed: 0.0f32, walk_injury: 0.0f32, run_speed: 0.0f32, idle_speed: 0.0f32, delta_x: 0.0f32, delta_y: 0.0f32, windspeed: 0.0f32, wind_force: 0.0f32, ip_x: 0.0f32, ip_y: 0.0f32, attack_type: "", attack_from_behind: false, under_vehicle: false, attack_started: false, banned_attacking: false, melee_pressed: false, grapple_pressed: false, can_let_go_of_grappled: false, weapon_type: "", remote: false, performing_an_action: false, attack_variation_x: 0.0f32, attack_variation_y: 0.0f32, sneak_limp_speed_scale: 0.0f32, is_player_moving: false, path_strafing: false, over_encumbered: false, charge_time: 0.0f32, use_charge_delta: 0.0f32, melee_button_down: false, manual_floor_attack_button_down: false, click_sound: .None, shootable: false, deferred_movement_enabled: false, player_attack_position: .None, playing_death_sound: false, hide_weapon_model: false, collided_n: false, collided_s: false, collided_e: false, collided_w: false, last_collide_time: 0.0f32, ignore_auto_vault: false, has_obstacle_on_path: false, next_x: 0.0f32, next_y: 0.0f32, req_movement: (0.0f32, 0.0f32), impulse_x: 0.0f32, impulse_y: 0.0f32, alt_collide: false, collided_this_frame: false, collided_with_vehicle: false, collided_with_door: false, collided_object: .None, last_square: .None, ragdoll_simulation_active: false, no_clip: false, destroyed: false, last_collided_w: false, last_collided_n: false, crawling: false, on_fire: false, fire_kill_rate: 0.0f32, fire_spread_probability: 0, fire_anim: .None, sit_against_wall: false, last_hit_part: 0, hit_time: 0, time_since_seen_flesh: 0.0f32, only_jaw_stab: false, target: .None, always_knocked_down: false, become_crawler: false, stagger_back: false, hit_legs_while_on_floor: false, hit_head_while_on_floor: 0 }, game_variables: ba_pz_anim.MapVariableSource { slots: [] }, path: PathMoverStateView { progress: ba_pz_pathfind.PathFindProgress.NotRunning, path2: .None, collidable: false, deferred_movement: (0.0f32, 0.0f32), current_square: .None, moving_square: .None, vehicle: .None, sit_on_furniture_direction: .None, time_since_close_door: 0.0f32, climbing_fail_chance: 0.0f32, npc: false, requests: [] }, attack_vars: AttackVars { weapon: .None, aim_at_floor: false, close_kill: false, do_shove: false, use_charge_delta: 0.0f32, recoil_delay: 0, target_on_ground: .None, target_standing: .None, target_distance: 0.0f32, targets_standing: [], targets_prone: [] }, bare_hands: .None, zombie: ZombieFieldsView { no_teeth: false, force_eating_animation: false, last_target_seen_x: 0, last_target_seen_y: 0, last_target_seen_z: 0, ghost: false, lunge_timer: 0.0f32, lunge_sound_time: 0, target_seen_time: 0.0f32, can_see_target: false, follow_count: 0, zombie_id: 0, persistent_id: 0, persistent_outfit_id: 0, bonus_spot_time: 0.0f32, knife_death: false, jaw_stab_attach: false, fake_dead: false, force_fake_dead: false, was_fake_dead: false, reanimate: false, reanimated_player: false, indoor_zombie: false, thump_flag: 0, thump_sent: false, thump_condition: 0.0f32, useless: false, speed_type: 0, inactive: false, strength: 0, cognition: 0, memory: 0, sight: 0, hearing: 0, voice_choice: 0, sound_react_delay: 0.0f32, delayed_sound: (0, 0, 0), sound_source_repeating: false, sound_source_is_player: false, sound_source_is_player_base: false, sound_source_target: .None, sound_source_target_is_zombie: false, sound_attract: 0.0f32, sound_attract_timeout: 0.0f32, alerted: false, walk_type: .None, footstep_volume: 0.0f32, dress_in_random_outfit: false, persistent_outfit_init: false, do_dirt_blood_etc: false, item_visuals: [], human_outfit: .None, pending_outfit_name: .None, outfit_name: .None, crawler_type: 0, eat_speed: 0.0f32, check_for_corpse_timer: 0.0f32, body_to_eat: .None, eat_body_target: .None, thump_timer: 0, collide_while_hit: false, character_texture_anim_time: 0.0f32, character_texture_anim_duration: 0.0f32, last_player_hit: 0, vision_radius_result: 0.0f32, attack_did_damage: false, attack_outcome: "", spotted_last: .None, spot_sound_delay: 0, movex: 0.0f32, movey: 0.0f32, online_id: 0, sprite_name: "", vector_to_target: (0.0f32, 0.0f32), allow_repath_delay: 0.0f32, keep_it_real: false, is_skeleton: false, scratch: false, laceration: false, bloodsplat_amount: 0, time_since_respond_to_sound: 0.0f32, walk_variant_use: .None, walk_variant: "", lunger: false, running: false, can_crawl_under_vehicle: false, can_walk: false, remote: false, immortal_tutorial_zombie: false, palette: 0, aggro_list: [.None, .None, .None, .None], unbalanced_level: 0.0f32, female: false, thump_target: .None, time_thumping: 0, last_heard_sound: (0, 0, 0), hurt_sound: "", weight: 0.0f32, width: 0.0f32, worn_items_vision_modifier: 0.0f32, worn_items_hearing_modifier: 0.0f32, sound_state: "", anim_frame_increase: 0.0f32, frame_speed_per_frame: 0.0f32, being_stepped_on: false, turn_alerted_value: "", target_view: TargetView { present: false, x: 0.0f32, y: 0.0f32, z: 0.0f32, on_floor: false, in_vehicle: false, reanimated_corpse: false, ghost: false, zombies_dont_attack: false, in_bumped_state: false, climbing_wall: false, width: 0.0f32, vehicle_adjacent: false, small_vehicle: false, something_between: false, something_between_rev: false, unbent: false, side_of_staircase: false, lunge_blocked: false, thump_target_gone: false, get_up_from_crawl: false, turn_direction: "", under_vehicle: false, passenger_exposed: false, pathfind: false, system_zombies_dont_attack: false } }, seen: SeenFields { movement_last_frame: (0.0f32, 0.0f32), player_index: 0, remote_id: 0, torch_strength: 0.0f32, targeted_by_zombie: false, last_targeted: 0.0f32, could_be_seen_this_frame: false, seen_this_frame: false, just_moved: false, slow_timer: 0.0f32, slow_factor: 0.0f32, time_since_zombie_attack: 0, last_targetted_by: .None, reanimated_corpse: .None, near_wall: 0.0f32, eating_zombies: [], building: .None }, human_visual: .None, read_books: [], last_hour_sleeped: 0, beard_grow_timing: 0.0f32, hair_grow_timing: 0.0f32, death_drag_down: false, read_literature: ba_pz_scripts.JHashMap { table: [], entries: [], size: 0, threshold: 0, hasher: fallTestHash }, read_print_media: ba_pz_scripts.JHashMap { table: [], entries: [], size: 0, threshold: 0, hasher: fallTestHash }, last_animal_pet: 0, known_media_lines: ba_pz_scripts.JHashMap { table: [], entries: [], size: 0, threshold: 0, hasher: fallTestHash }, saved_vehicle: .None, player_fields: PlayerFields { speak_colour: [0.0f32, 0.0f32, 0.0f32, 0.0f32], all_chat_muted: false, tag_prefix: "", tag_color: [0.0f32, 0.0f32, 0.0f32], display_name: .None, show_tag: false, faction_pvp: false, auto_drink: false, mechanics_item: [], already_read_book: [], craft_history: ba_pz_scripts.JHashMap { table: [], entries: [], size: 0, threshold: 0, hasher: fallTestHash } }, player: PlayerControlView { sound_movement_speed: 0, sound_baggage_container: 0, check_nearby_rooms: 0.0f32, num_nearby_buildings_rooms: 0.0f32, music_threat_levels: MusicThreatLevelsView { statuses: .None }, music_intensity_events: MusicIntensityEventsView { events: .None }, is_farming: false, see_designation_zone: false, player_index: 0, input: CharacterInput { joypad_bind: 0, joypad_buttons_active: false, ignore_inputs_for_direction: false, joypad_ignore_aim: false, joypad_ignore_aim_until_centered: false, ignore_aiming_input: false, allow_sprint: false, allow_run: false, force_aim: false, force_run: false, force_sprint: false, melee: TimedInputHandler { key_down: false, key_pressed: false, key_released: false, key_clicked: false, key_is_mouse: false, key_was_mouse: false, muted: false, key_down_ms: 0 }, toggle_aim: TimedInputHandler { key_down: false, key_pressed: false, key_released: false, key_clicked: false, key_is_mouse: false, key_was_mouse: false, muted: false, key_down_ms: 0 }, toggle_sprint: TimedInputHandler { key_down: false, key_pressed: false, key_released: false, key_clicked: false, key_is_mouse: false, key_was_mouse: false, muted: false, key_down_ms: 0 }, toggle_run: TimedInputHandler { key_down: false, key_pressed: false, key_released: false, key_clicked: false, key_is_mouse: false, key_was_mouse: false, muted: false, key_down_ms: 0 }, toggle_crouch: TimedInputHandler { key_down: false, key_pressed: false, key_released: false, key_clicked: false, key_is_mouse: false, key_was_mouse: false, muted: false, key_down_ms: 0 }, interact: TimedInputHandler { key_down: false, key_pressed: false, key_released: false, key_clicked: false, key_is_mouse: false, key_was_mouse: false, muted: false, key_down_ms: 0 }, reload_weapon: TimedInputHandler { key_down: false, key_pressed: false, key_released: false, key_clicked: false, key_is_mouse: false, key_was_mouse: false, muted: false, key_down_ms: 0 }, rack_firearm: TimedInputHandler { key_down: false, key_pressed: false, key_released: false, key_clicked: false, key_is_mouse: false, key_was_mouse: false, muted: false, key_down_ms: 0 }, zoom_in: TimedInputHandler { key_down: false, key_pressed: false, key_released: false, key_clicked: false, key_is_mouse: false, key_was_mouse: false, muted: false, key_down_ms: 0 }, zoom_out: TimedInputHandler { key_down: false, key_pressed: false, key_released: false, key_clicked: false, key_is_mouse: false, key_was_mouse: false, muted: false, key_down_ms: 0 }, build: TimedInputHandler { key_down: false, key_pressed: false, key_released: false, key_clicked: false, key_is_mouse: false, key_was_mouse: false, muted: false, key_down_ms: 0 } }, aiming_position: (0.0f32, 0.0f32), player_move_dir: (0.0f32, 0.0f32), movement_last_frame: (0.0f32, 0.0f32), last_angle: (0.0f32, 0.0f32), just_moved: false, is_walking: false, waiting: false, running_time: 0.0f32, slow_timer: 0.0f32, slow_factor: 0.0f32, closest_zombie: 0.0f32, context_panic: 0.0f32, ticks_since_pressed_movement: 0.0f32, ticks_since_seen_zombie: 0, last_seen_zombie_time: 0.0, spotted_list: [], last_spotted: [], clear_spotted_timer: 0, time_since_last_stab: 0.0f32, press_context: false, time_pressed_context: 0.0f32, is_charging: false, is_charging_lt: false, use_charge_time: 0.0f32, pressed_run: false, pressed_run_timer: 0.0f32, last_attack_was_hand_to_hand: false, let_go_after_context_is_released: false, time_since_open_door: 0.0f32, last_targeted: 0.0f32, targeted_by_zombie: false, dirty_recalc_grid_stack_time: 0.0f32, ext_update_count: 0.0f32, auto_walk: false, auto_walk_direction: (0.0f32, 0.0f32), hypothermia_cache: 0, hyperthermia_cache: 0, blur_factor: 0.0f32, blur_factor_target: 0.0f32, wearing_night_vision_goggles: false, attack_anim_throw_timer: 0, now_ms: 0, foot_injury_timer: 0.0f32, weight: 0.0f32, run_speed_modifier: 0.0f32, walk_speed_modifier: 0.0f32, full_speed_mod: 0.0f32, authorize_hand_to_hand_action: false, authorize_hand_to_hand: false, death_finished: false, collidable: false, seen_this_frame: false, could_be_seen_this_frame: false, action_blocks_movement: false, action_overrides_animation: false, has_actions: false, force_override_anim: false, ignore_context_key: false, climate_wind_speed_movement: 0.0f32, climate_wind_force_movement: 0.0f32, lunge_fall_timer: 0.0f32, npc: false, climb_over_wall_success: false, climb_over_wall_struggle: false, online_id: 0, luring_animals: false, lured_animals: [], attached_animals: [], next_rand_xp_check_times: Map.new(), inv_page_dirty: false }, ballistics_controller: .None, ballistics_target: .None, ragdoll: RagdollTracking { has_controller: false, is_ragdolling: false, upright: false, on_back: false, can_ragdoll: false }, hit_info_list: [], outline: OutlineState { highlight: 0, attached: 0, blink: 0, col: [0, 0, 0, 0], ui_times: [UiTimes { render: 0, update: 0 }, UiTimes { render: 0, update: 0 }, UiTimes { render: 0, update: 0 }, UiTimes { render: 0, update: 0 }] }, worn_clothing_can_ragdoll: false, patience: 0, speak_colour: [0.0f32, 0.0f32, 0.0f32, 0.0f32], neightbour_update: 0, chat: CharacterChatView { allow_conversation: false, speaking: false, speak_time: 0.0f32, last_spoken_line: .None, username: .None, has_init_text_objects: false, iso_player: false, sleep_speech_cnt: 0, draw_user_name: false, can_see_current: false, element: .None, requests: [] }, grapple: .None }"##;

pub fn tests() -> Vec<(&'static str, String)> {
    let input = FallDamage {
        impact_iso_speed: 7.25,
        damaging_fall: true,
        severity: FallSeverity::Lethal,
    };

    let mut rust_damage = input;
    rust_damage.reset();
    let first_damage = rust_damage;
    rust_damage.reset();
    let second_damage = rust_damage;

    let scripts = ScriptManager::new();
    let mut rust_character = GameCharacter::<()>::new(&scripts, CharacterKind::Zombie);
    rust_character.fall_damage = input;
    rust_character.vars.fall_damaging = true;
    rust_character.vars.fall_light = true;
    rust_character.vars.fall_hard = true;
    rust_character.vars.fall_more_than_hard = true;
    rust_character.vars.fall_impact_severity = "Lethal";
    rust_character.clear_fall_damage();
    let first_character = (
        rust_character.fall_damage,
        rust_character.vars.fall_damaging,
        rust_character.vars.fall_light,
        rust_character.vars.fall_hard,
        rust_character.vars.fall_more_than_hard,
        rust_character.vars.fall_impact_severity,
    );
    rust_character.clear_fall_damage();
    let second_character = (
        rust_character.fall_damage,
        rust_character.vars.fall_damaging,
        rust_character.vars.fall_light,
        rust_character.vars.fall_hard,
        rust_character.vars.fall_more_than_hard,
        rust_character.vars.fall_impact_severity,
    );

    let mut text = String::from(
        "namespace ba_pz_characters

fn fallTestHash(s: str) -> i32 {
    ba_pz_scripts.string_hash(s)
}

fn fallTestCharacter() -> GameCharacterView {
    ",
    );
    text.push_str(ZERO_CHARACTER_VIEW);
    text.push_str("
}

");

    writeln!(
        text,
        r#"test "FallDamage reset and GameCharacter clear match Rust" {{
    let f = FallDamage {{ impact_iso_speed: {:?}f32, damaging_fall: {}, severity: FallSeverity.Lethal }}
    character__fall__FallDamage_reset(mut f)"#,
        input.impact_iso_speed,
        bool_text(input.damaging_fall),
    )
    .unwrap();
    writeln!(text, "    assert f.impact_iso_speed == {}", f32_text(first_damage.impact_iso_speed)).unwrap();
    writeln!(text, "    assert f.damaging_fall == {}", bool_text(first_damage.damaging_fall)).unwrap();
    writeln!(
        text,
        "    assert match f.severity {{ {} => true, _ => false }}",
        severity_variant(first_damage.severity.name()),
    )
    .unwrap();
    text.push_str("    character__fall__FallDamage_reset(mut f)
");
    writeln!(text, "    assert f.impact_iso_speed == {}", f32_text(second_damage.impact_iso_speed)).unwrap();
    writeln!(text, "    assert f.damaging_fall == {}", bool_text(second_damage.damaging_fall)).unwrap();
    writeln!(
        text,
        "    assert match f.severity {{ {} => true, _ => false }}
",
        severity_variant(second_damage.severity.name()),
    )
    .unwrap();

    writeln!(
        text,
        "    let c = fallTestCharacter()
    c.id = 42
    c.fall_damage = FallDamage {{ impact_iso_speed: {:?}f32, damaging_fall: {}, severity: FallSeverity.Lethal }}
    c.vars.fall_damaging = true
    c.vars.fall_light = true
    c.vars.fall_hard = true
    c.vars.fall_more_than_hard = true
    c.vars.fall_impact_severity = \"Lethal\"
    character__GameCharacter_I__clear_fall_damage<()>(mut c)",
        input.impact_iso_speed,
        bool_text(input.damaging_fall),
    )
    .unwrap();
    for (index, state) in [first_character, second_character].iter().enumerate() {
        if index == 1 {
            text.push_str("    character__GameCharacter_I__clear_fall_damage<()>(mut c)
");
        }
        let (damage, damaging, light, hard, more_than_hard, severity) = state;
        text.push_str("    assert c.id == 42
");
        writeln!(text, "    assert c.fall_damage.impact_iso_speed == {}", f32_text(damage.impact_iso_speed)).unwrap();
        writeln!(text, "    assert c.fall_damage.damaging_fall == {}", bool_text(damage.damaging_fall)).unwrap();
        writeln!(
            text,
            "    assert match c.fall_damage.severity {{ {} => true, _ => false }}",
            severity_variant(damage.severity.name()),
        )
        .unwrap();
        writeln!(text, "    assert c.vars.fall_damaging == {}", bool_text(*damaging)).unwrap();
        writeln!(text, "    assert c.vars.fall_light == {}", bool_text(*light)).unwrap();
        writeln!(text, "    assert c.vars.fall_hard == {}", bool_text(*hard)).unwrap();
        writeln!(text, "    assert c.vars.fall_more_than_hard == {}", bool_text(*more_than_hard)).unwrap();
        writeln!(text, "    assert c.vars.fall_impact_severity == {:?}", severity).unwrap();
    }
    text.push_str("}
");
    vec![("fall_damage_test.blood", text)]
}
