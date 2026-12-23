//! A possible firing opportunity, never a hit forecast or additive reward.
//! The caller may use `value` only after exactly equal primary assessments.
use super::{geometry::swept, known_tile};
use crate::junior::types::World;
use crate::junior::{observation::wrap, physics::Point};
use serde_json::{json, Value};

const RUN: i64 = 2048;
const ORDINARY_BEHAVIORS: [i64; 3] = [0x02115aac, 0x0210dd94, 0x021135b8];

pub(crate) fn own_projectiles(world: &World<'_>) -> Result<usize, &'static str> {
    let entities = world.decision["observation"]["entities"]
        .as_array()
        .ok_or("missing_projectile_inventory")?;
    let mut count = 0;
    for entity in entities
        .iter()
        .filter(|e| e["category"] == "player_fireball")
    {
        if entity["ownerVerified"].as_i64() != Some(1)
            || !matches!(entity["owner"].as_u64(), Some(0 | 1))
        {
            return Err("unknown_projectile_owner");
        }
        count += usize::from(entity["owner"].as_u64() == Some(world.player as u64));
    }
    Ok(count)
}
// Initial policy thresholds, not ROM limits on firing or projectile travel.
const MAX_DISTANCE: f64 = 192.0;
const MAX_DEPTH_DIFFERENCE: f64 = 24.0;
const CORRIDOR_RADIUS: f64 = 4.0;

pub(super) struct Opportunity {
    pub value: u8,
    pub detail: Value,
}

fn result(mut detail: Value, value: u8, reason: &'static str) -> Opportunity {
    detail["value"] = json!(value);
    detail["reason"] = json!(reason);
    Opportunity { value, detail }
}

fn zero(v: &Value) -> bool {
    v.as_i64() == Some(0)
}

fn alive(p: &Value) -> bool {
    p["found"].as_i64() == Some(1) && zero(&p["dead"])
}

fn valid_input(held: i64) -> bool {
    held >= 0 && held & !4095 == 0 && held & 48 != 48 && held & 192 != 192
}

fn current_position(p: &Value) -> Option<(f64, f64)> {
    Some((
        p["pos"]["x"].as_i64()? as f64 / 4096.0,
        -(p["pos"]["y"].as_i64()? as f64) / 4096.0,
    ))
}

pub(super) fn assess(world: &World<'_>, applied: &[i64], points: &[Point]) -> Opportunity {
    let mut detail = json!({
        "model":"possible_run_edge_opportunity_v1",
        "confidence":"possible_only",
        "additive_reward":false,"guaranteed_shot":false,"guaranteed_hit":false,
        "opponent_anchor":"current_observed_feet",
        "geometry_model":"pressure_corridor_not_ball_trajectory",
        "policy_distance_limit":MAX_DISTANCE,"policy_depth_limit":MAX_DEPTH_DIFFERENCE,
        "corridor_foot_offset":-8.0,"corridor_radius":CORRIDOR_RADIUS,
        "common_unobserved":["linked_actor","consecutive_jump_stage","body_animation_frame",
            "saved_fire_direction","model_spawn_point","fire_control_setting"],
        "self_star_is_not_a_firing_rejection":true
    });
    if !alive(world.me)
        || world.raw["currentPowerupRaw"].as_i64() != Some(2)
        || !zero(&world.raw["damageStateRaw"])
        || !zero(&world.raw["updateLockedRaw"])
        || !zero(&world.raw["controlStateRaw"])
        || !zero(&world.raw["transitioningRaw"])
        || !world.raw["behaviorFuncRaw"]
            .as_i64()
            .is_some_and(|b| ORDINARY_BEHAVIORS.contains(&b))
    {
        return result(detail, 0, "unsupported_current_shooter");
    }
    if !alive(world.other)
        || !matches!(world.other_raw["currentPowerupRaw"].as_i64(), Some(0..=2))
        || !zero(&world.other["visual"]["starInvincible"])
        || !zero(&world.other["visual"]["invincible"])
        || !zero(&world.other_raw["damageStateRaw"])
        || !zero(&world.other_raw["damageCooldownRaw"])
        || !zero(&world.other_raw["damageGuardTimerRaw"])
        || !zero(&world.other_raw["damageGuardFlagRaw"])
    {
        return result(detail, 0, "unsupported_or_protected_current_opponent");
    }
    let Some((other_x, other_depth)) = current_position(world.other) else {
        return result(detail, 0, "missing_current_opponent_position");
    };
    if current_position(world.me).is_none()
        || world.raw["facingKnown"].as_bool() != Some(true)
        || !matches!(world.raw["facing"].as_i64(), Some(-1 | 1))
    {
        return result(detail, 0, "missing_current_shooter_motion");
    }
    let label = &world.decision["observation"]["labels"][if world.player == 0 {
        "player0"
    } else {
        "player1"
    }];
    let Some(mut previous) = label["held"].as_i64() else {
        return result(detail, 0, "missing_applied_input");
    };
    if label["valid"].as_i64() != Some(1)
        || label["source"].as_str() != Some("player")
        || !valid_input(previous)
        || world.step != 6
        || world.pending_inputs.len() != world.input_delay
        || world.input_delay >= world.step
        || applied.get(..world.input_delay) != Some(world.pending_inputs.as_slice())
    {
        return result(detail, 0, "unsupported_applied_input_or_delay");
    }
    let own_count = match own_projectiles(world) {
        Ok(count) => count,
        Err(reason) => return result(detail, 0, reason),
    };
    detail["current_own_projectiles"] = json!(own_count);
    if own_count >= 2 {
        // A later disappearance might free a slot; this is no positive current
        // opportunity, not proof that every future shot is impossible.
        return result(detail, 0, "current_projectile_slots_full");
    }
    let limit = world.input_delay + 2 * world.step;
    let mut first_edge = None;
    for (k, &held) in applied.iter().take(limit).enumerate() {
        if !valid_input(held) {
            return result(detail, 0, "unsupported_future_input");
        }
        if previous & RUN == 0 && held & RUN != 0 {
            first_edge = Some(k);
            break;
        }
        previous = held;
    }
    let Some(k) = first_edge else {
        return result(detail, 0, "no_run_edge_in_first_two_submitted_steps");
    };
    detail["edge_input_index"] = json!(k);
    detail["edge_observation_frame"] = json!(k + 1);
    if k < world.input_delay {
        // That edge may already initiate shooting. A later edge would depend
        // on the unobserved animation frame, outside this new-entry contract.
        return result(detail, 0, "first_run_edge_is_already_pending");
    }
    let spawn_frame = k + 5;
    detail["spawn_observation_frame_assumption"] = json!(spawn_frame);
    detail["spawn_delay_after_edge"] = json!(4);
    if points.len() < spawn_frame {
        return result(detail, 0, "insufficient_self_forecast_prefix");
    }
    let before = if k == 0 {
        world.motion
    } else {
        points[k - 1].state
    };
    let spawn = points[spawn_frame - 1].state;
    if ![before.x, before.depth, spawn.x, spawn.depth]
        .iter()
        .all(|v| v.is_finite())
        || !matches!(before.facing, -1 | 1)
    {
        return result(detail, 0, "invalid_forecast_position_or_direction");
    }
    let dx = wrap(other_x, spawn.x);
    let depth_difference = other_depth - spawn.depth;
    detail["direction"] = json!(before.facing);
    detail["direction_source"] = json!("state_before_edge_not_after_edge");
    detail["direction_state_frame"] = json!(k);
    detail["nominal_spawn_owner_feet"] = json!([spawn.x, spawn.depth]);
    detail["current_opponent_feet"] = json!([other_x, other_depth]);
    detail["opponent_dx"] = json!(dx);
    detail["opponent_depth_difference"] = json!(depth_difference);
    if dx * before.facing as f64 <= 0.0 {
        return result(detail, 0, "opponent_not_in_firing_direction");
    }
    if dx.abs() > MAX_DISTANCE || depth_difference.abs() > MAX_DEPTH_DIFFERENCE {
        return result(detail, 0, "outside_policy_pressure_range");
    }
    let start = (spawn.x, spawn.depth - 8.0);
    let end = (spawn.x + dx, other_depth - 8.0);
    let x0 = ((start.0.min(end.0) - CORRIDOR_RADIUS) / 16.0).floor() as i64;
    let x1 = ((start.0.max(end.0) + CORRIDOR_RADIUS) / 16.0).floor() as i64;
    let y0 = ((start.1.min(end.1) - CORRIDOR_RADIUS) / 16.0).floor() as i64;
    let y1 = ((start.1.max(end.1) + CORRIDOR_RADIUS) / 16.0).floor() as i64;
    let mut checked = 0;
    for x in x0..=x1 {
        for y in y0..=y1 {
            let center = (x as f64 * 16.0 + 8.0, y as f64 * 16.0 + 8.0);
            // Segment against each tile expanded by 4px on both axes. This
            // visits every touched tile, including corners, rather than only
            // sampling one point per column and skipping a thin obstruction.
            if !swept([start, end], [center; 2], (12.0, 12.0)) {
                continue;
            }
            checked += 1;
            match known_tile(world, center.0, center.1) {
                Some(false) => {}
                state => {
                    detail["corridor_checked_tiles"] = json!(checked);
                    detail["corridor_rejected_tile"] = json!([x.rem_euclid(64), y]);
                    return result(
                        detail,
                        0,
                        if state.is_none() {
                            "pressure_corridor_unknown"
                        } else {
                            "pressure_corridor_blocked"
                        },
                    );
                }
            }
        }
    }
    detail["corridor_checked_tiles"] = json!(checked);
    result(
        detail,
        1,
        "possible_shooting_opportunity_clear_pressure_corridor",
    )
}
