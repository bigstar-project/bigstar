//! A single self-motion model for generation, evaluation and support tails.
//! The caller supplies the complete applied prefix, including pending inputs
//! exactly once. Every call starts from the observed World, never a guessed
//! intermediate Motion. The optional rival forecast supplies the other seat's
//! observed body and an explicit hypothesis for its subsequent inputs.
mod air_wall;
mod edge_landing;
mod ground_skid;
mod hit_recovery;
mod incoming_fire;
mod locked_opponent;

pub(crate) fn recoiling_rival(
    w: &World<'_>,
    until: usize,
) -> Option<Vec<crate::junior::physics::Motion>> {
    locked_opponent::struck_rival(w, until)
}

mod ordinary;
mod returning_block;
pub(crate) mod spawn_pipe;
mod star_jump;
mod star_run;
mod throw_steering;
pub mod wall;

use crate::junior::types::World;
use crate::junior::{
    observation::*,
    physics::{forecast_edge_skid, ForecastOptions, Point},
};
use serde_json::Value;

fn sensor_valid(sensors: &Value, kind: &str, expected: [i64; 3]) -> bool {
    let sensor = &sensors[kind];
    flag(&sensor["found"])
        && sensor["fixedPointShift"].as_i64() == Some(12)
        && ["value1", "value2", "value3"]
            .iter()
            .zip(expected)
            .all(|(key, expected)| sensor[key].as_i64() == Some(expected))
}

pub(crate) fn enabled(world: &World<'_>) -> bool {
    (matches!(world.form, 0..=2)
        || upright_shell(world)
            && matches!(
                world.raw["behaviorFuncRaw"].as_i64(),
                Some(0x02115aac | 0x02114978 | 0x021135b8)
            ))
        && ordinary_sensors_and_state(world)
}

// The Starman markers coexist with the ordinary steering and collision
// sensors. Permit that path only for movement. Do not clear the flags or
// treat a powered player as ordinary for combat and damage timing.
pub(crate) fn starman_motion(w: &World<'_>) -> bool {
    matches!(w.form, 1 | 2)
        && (w.motion.vx.abs() <= 3.
            || w.motion.grounded
                && w.motion.vx.abs() <= 4.5
                && matches!(w.raw["animationIDRaw"].as_u64(), Some(3 | 4 | 12)))
        && flag(&w.me["visual"]["starInvincible"])
        && w.raw["physicsFlagRaw"]
            .as_u64()
            .is_some_and(|v| v & 32 != 0)
        && w.raw["requestedPowerupRaw"] == w.form
        && w.raw["controlStateRaw"] == 0
        && w.raw["transitioningRaw"] == 0
        && matches!(
            w.raw["behaviorFuncRaw"].as_u64(),
            Some(0x02115aac | 0x02114978 | 0x021135b8 | 0x02110dc0)
        )
        && (sensors_and_action(w, 32, 2) || {
            {
                star_jump::rolling_sensors(w)
            }
        })
}

fn upright_shell(w: &World<'_>) -> bool {
    w.form == 5
        && w.me["visual"]["shellState"] == 0
        && w.raw["requestedPowerupRaw"] == 5
        && w.raw["controlStateRaw"] == 0
        && w.raw["transitioningRaw"] == 0
}

fn ordinary_sensors_and_state(world: &World<'_>) -> bool {
    let raw = world.raw;
    let flags = int(&raw["physicsFlagRaw"]);
    let extra = if flags & 0x801 != 0
        && raw["transitioningRaw"] == 0
        && raw["controlStateRaw"] == 0
        && raw["requestedPowerupRaw"] == world.form
    {
        if raw["behaviorFuncRaw"] == 0x021135b8 {
            // The head-contact bit can persist during the ordinary aerial update.
            0x800
        } else if world.motion.grounded
            && flag(&world.me["contact"]["colliderGround"])
            && matches!(
                raw["behaviorFuncRaw"].as_i64(),
                Some(0x02115aac | 0x02114978)
            )
        {
            // A player who has finished rising out of a pipe can move while protected.
            1
        } else {
            0
        }
    } else {
        0
    };
    sensors_and_state(world, extra)
}

pub(crate) fn pressing_wall(w: &World<'_>) -> bool {
    w.me["contact"]["pushWall"] == 1
        && w.raw["behaviorFuncRaw"] == 0x02115aac
        && grounded_after_spin(w)
}

// The action bit from a Starman spin can persist on the ground after
// Starman expires, even with the wall contact gone. Limit this exception
// to a verified approach. A new jump normally clears the bit.

pub(crate) fn grounded_after_spin(w: &World<'_>) -> bool {
    w.motion.grounded
        && w.me["contact"]["tileGround"] == 1
        && matches!(w.form, 0..=2)
        && matches!(
            w.raw["behaviorFuncRaw"].as_i64(),
            Some(0x02115aac | 0x02114978)
        )
        && w.raw["actionFlagRaw"] == 2
        && w.raw["requestedPowerupRaw"] == w.form
        && sensors_and_action(w, 0, 2)
}

fn sensors_and_state(world: &World<'_>, allowed_extra_flags: i64) -> bool {
    sensors_and_action(world, allowed_extra_flags, 0)
}

fn sensors_and_action(
    world: &World<'_>,
    allowed_extra_flags: i64,
    allowed_action_flags: i64,
) -> bool {
    let (height, side) = if world.form == 0 { (16, 11) } else { (27, 19) };
    sensors_with_height(
        world,
        allowed_extra_flags,
        allowed_action_flags,
        height,
        side,
    )
}

fn sensors_with_height(
    world: &World<'_>,
    allowed_extra_flags: i64,
    allowed_action_flags: i64,
    height: i64,
    side: i64,
) -> bool {
    let me = world.me;
    let raw = world.raw;
    flag(&raw["found"])
        && flag(&me["found"])
        && !flag(&me["dead"])
        && raw["currentPowerupRaw"].as_i64() == Some(world.form)
        && raw["damageStateRaw"].as_i64() == Some(0)
        && raw["updateLockedRaw"].as_i64() == Some(0)
        && raw["physicsFlagRaw"]
            .as_i64()
            .is_some_and(|flags| matches!(flags & !allowed_extra_flags, 0 | 2 | 128 | 130))
        && raw["actionFlagRaw"]
            .as_i64()
            .is_some_and(|flags| matches!(flags & !allowed_action_flags, 0 | 0x100000))
        && world.pending_inputs.len() == world.input_delay
        && world.input_delay < world.step
        && ["wallLeft", "wallRight"].iter().all(|k| {
            me["contact"][k].is_boolean() || matches!(me["contact"][k].as_i64(), Some(0 | 1))
        })
        && (me["contact"]["edgeGrab"] == 0
            || (me["contact"]["edgeGrab"] == 1
                && world.motion.grounded
                && (edge_landing::EdgeLanding::observed(world).playing()
                    || observed_flat_foot(world)
                    || hit_recovery::ground_lift(world).is_some())))
        && [
            "water",
            "liquid",
            "quicksand",
            "rope",
            "pole",
            "slipperyGround",
        ]
        .iter()
        .all(|k| me["contact"][k].as_i64() == Some(0))
        && sensor_valid(&me["collisionSensors"], "side", [16384, side * 4096, 32768])
        && sensor_valid(&me["collisionSensors"], "top", [-8192, 4096, height * 4096])
        && sensor_valid(&me["collisionSensors"], "bottom", [-20480, 16384, 0])
}

/// Identifies the available extension, not a proof that a side contact occurs
/// or that later interaction with an actor cannot invalidate ordinary motion.
pub fn model(world: &World<'_>) -> &'static str {
    if hit_recovery::HitRecovery::observed(world).is_some() {
        if world.motion.grounded {
            "ground_bump_and_release"
        } else {
            "air_bump_and_release"
        }
    } else if observed_slide_phase(world) {
        "observed_wall_slide_clock"
    } else if observed_wall_kick(world) {
        "observed_wall_kick_ascent"
    } else if starman_motion(world) {
        "starman_steering"
    } else if enabled(world) {
        if air_wall::AirWall::observed(world).is_some() {
            "ordinary_with_wall_contact_timers"
        } else {
            "ordinary_rising_side_v1"
        }
    } else {
        "legacy_edge_skid"
    }
}

// A jump beginning in the fifth or sixth frame of the last decision
// has not reached the game yet. Use the button state immediately *before*
// the pending prefix to detect the edge, not the last submitted command.
fn previous_applied(world: &World<'_>) -> i64 {
    if world.input_delay == 2 {
        if let Some(keys) =
            crate::junior::input_step::tail(world.decision, world.player, world.previous)
        {
            return keys[0];
        }
    }
    world.previous
}

// Scope airborne Mini motion to a visible pipe star after clearing the side
// sensor. Enabling the generic Mini forecast changes jumps far from any pipe.

pub fn forecast(world: &World<'_>, complete_applied_inputs: &[i64]) -> (Vec<Point>, &'static str) {
    forecast_observed_tiles(world, complete_applied_inputs, false)
}

pub(crate) fn stair_forecast(world: &World<'_>, applied: &[i64]) -> (Vec<Point>, &'static str) {
    if grounded_after_bump(world) {
        return forecast_ordinary(
            world,
            applied,
            ForecastOptions {
                height: 27.,
                counter_landing_turn: true,
            },
            |_, tile| stair_side(tile, true),
        );
    }
    forecast_observed_tiles(world, applied, true)
}

// A broken block can leave the head-contact flag set even while standing
// between two intact blocks. Only the step search uses this extra state.

pub(crate) fn grounded_after_bump(w: &World<'_>) -> bool {
    let c = &w.me["contact"];
    w.motion.grounded
        && matches!(w.form, 1 | 2)
        && w.raw["behaviorFuncRaw"] == 0x02115aac
        && w.raw["controlStateRaw"] == 0
        && w.raw["transitioningRaw"] == 0
        && w.raw["requestedPowerupRaw"] == w.form
        && int(&w.raw["physicsFlagRaw"]) & 0x800 != 0
        && c["ceiling"] == 0
        && c["tileGround"] == 1
        && c["pushWall"] == 1
        && c["wallLeft"] == 1
        && c["wallRight"] == 1
        && sensors_and_state(w, 0x800)
}

fn forecast_observed_tiles(
    world: &World<'_>,
    complete_applied_inputs: &[i64],
    stair_sides: bool,
) -> (Vec<Point>, &'static str) {
    let native_slide = observed_slide_phase(world);
    let occupied = |x, y| world.navigator.occupied(x, y);
    let options = ForecastOptions {
        height: if world.form == 0 { 16.0 } else { 27.0 },
        counter_landing_turn: true,
    };
    if !native_slide
        && !starman_motion(world)
        && !enabled(world)
        && !observed_wall_kick(world)
        && hit_recovery::HitRecovery::observed(world).is_none()
    {
        return forecast_edge_skid(
            motion_after_registered_side_contact(world),
            previous_applied(world),
            complete_applied_inputs,
            &occupied,
            options,
        );
    }
    forecast_ordinary(world, complete_applied_inputs, options, |_, tile| {
        stair_side(tile, stair_sides)
    })
}

fn stair_side(tile: Option<i64>, enabled: bool) -> Option<i64> {
    if enabled && tile == Some(0xd009) {
        Some(1)
    } else {
        tile
    }
}

fn forecast_ordinary(
    world: &World<'_>,
    inputs: &[i64],
    options: ForecastOptions,
    side_mask: impl Fn((i64, i64), Option<i64>) -> Option<i64>,
) -> (Vec<Point>, &'static str) {
    forecast_ordinary_on_surfaces(
        world,
        inputs,
        options,
        &spawn_pipe::for_movement(world),
        &returning_block::observed(world),
        ContactStart::observed(world),
        side_mask,
    )
}

fn observed_flat_foot(w: &World<'_>) -> bool {
    let c = &w.me["contact"];
    if !w.motion.grounded || c["edgeGrab"] != 1 || c["tileGround"] != 1 || c["colliderGround"] != 0
    {
        return false;
    }
    let raw = w.raw;
    let known = match raw["behaviorFuncRaw"].as_i64() {
        Some(0x02115aac | 0x02114978) => true,
        Some(0x021135b8) => raw["landingClock"]["behaviorWork0"] == 0,
        Some(0x02110dc0) => raw["fireThrowClock"]["speed"] == 4096,
        _ => false,
    };
    let row = (w.motion.depth / 16.).floor() as i64;
    known
        && [-5., 0., 4.].iter().any(|dx| {
            let col = (((w.motion.x + dx) / 16.).floor() as i64).rem_euclid(64);
            ordinary::flat_foot_surface(w.navigator.mask((col, row)))
                && w.navigator.mask((col, row - 1)) == Some(0)
        })
}

struct ContactStart {
    recoil: Option<hit_recovery::HitRecovery>,
    air_wall: Option<air_wall::AirWall>,
}

impl ContactStart {
    fn observed(w: &World<'_>) -> Self {
        Self {
            recoil: hit_recovery::HitRecovery::observed(w),
            air_wall: air_wall::AirWall::observed(w),
        }
    }
}

fn forecast_ordinary_on_surfaces(
    world: &World<'_>,
    inputs: &[i64],
    options: ForecastOptions,
    pipes: &[spawn_pipe::Pipe],
    returning: &[returning_block::Block],
    ContactStart { recoil, air_wall }: ContactStart,
    side_mask: impl Fn((i64, i64), Option<i64>) -> Option<i64>,
) -> (Vec<Point>, &'static str) {
    let wall = i64::from(flag(&world.me["contact"]["wallRight"]))
        - i64::from(flag(&world.me["contact"]["wallLeft"]));
    let tile = |x: f64, depth: f64| {
        (
            ((x / 16.).floor() as i64).rem_euclid(64),
            (depth / 16.).floor() as i64,
        )
    };
    ordinary::forecast_with_pipes(
        observed_motion(world),
        previous_applied(world),
        inputs,
        &|x, y| world.navigator.mask(tile(x, y)),
        options,
        ordinary::Start {
            wall,

            spin: star_jump::Sensors::observed(world),

            dash: star_run::Dash::observed(world),
            upright_shell: upright_shell(world),

            incoming_fire: if recoil.is_none() {
                incoming_fire::IncomingFire::observed(world, inputs.len())
            } else {
                None
            },
            just_landed_backwards: observed_backward_landing(world),
            stopped_by_player: locked_opponent::observed_side_stop(world),

            pipes,
            returning,
            turn_angle: observed_turn_angle(world),
            idle_body_yaw: if recoil.is_some()
                || world.motion.grounded && world.raw["behaviorFuncRaw"] == 0x02115aac
            {
                observed_body_yaw(world).filter(|&a| {
                    a != world.motion.facing * ordinary::standing_yaw(upright_shell(world))
                        || recoil.is_some()
                })
            } else {
                None
            },
            gravity_free_steps: bounce_rise_steps(world),
            wall_kick: observed_wall_kick(world).then_some(world.form),
            air_wall,
            locked_opponent: if recoil.is_none() {
                locked_opponent::LockedOpponent::observed(world, inputs.len())
            } else {
                None
            },
            throwing: throw_steering::ThrowSteering::observed(world, inputs, recoil.is_some()),
            edge_landing: edge_landing::EdgeLanding::observed(world),
            // Bump entry explicitly releases the held actor. A recorded
            // aerial clock also samples the exact +688 attachment pointer.
            free_hands_at_start: recoil.is_some()
                || world.raw["movementAttachmentPresent"].as_bool() == Some(false)
                || world.raw["landingClock"]["attachmentPresent"].as_bool() == Some(false),
            settling_on_tile: world.motion.grounded
                && world.me["contact"]["edgeGrab"] == 1
                && world.me["contact"]["tileGround"] == 1
                && world.me["contact"]["colliderGround"] == 0,
            // The guarded exit outlasts both supported actor-rebound horizons.
            goombas: if recoil.is_none() {
                crate::junior::evaluation::StompSurface::observed(world, inputs.len())
            } else {
                Vec::new()
            },
            recoil,
            skid: ground_skid::GroundSkid::observed(world),
        },
        &|x: f64, depth: f64| {
            let key = tile(x, depth);
            side_mask(key, world.navigator.mask(key))
        },
    )
}

fn observed_slide_phase(w: &World<'_>) -> bool {
    matches!(
        w.raw["behaviorFuncRaw"].as_i64(),
        Some(0x021133cc | 0x02113150)
    ) && (matches!(w.form, 0..=2) || upright_shell(w))
        && w.raw["behaviorStepRaw"] == 1
        && !w.motion.grounded
        && sensors_and_action(w, 0, 4)
        && air_wall::AirWall::observed(w).is_some()
}

/// Measured on native ground during fire recoil. Velocities are in pixels per update.
pub(crate) fn ground_recoil_velocity(vx: f64) -> f64 {
    (vx.abs() - 384. / 4096.).max(0.).copysign(vx)
}

pub(crate) fn observed_wall_kick(w: &World<'_>) -> bool {
    if w.raw["actionFlagRaw"] != 0x100020
        || w.raw["behaviorFuncRaw"] != 0x021135b8
        || w.raw["behaviorStepRaw"] != 1
        || w.motion.grounded
        || !(matches!(w.form, 0..=2) || upright_shell(w))
    {
        return false;
    }
    let c = &w.raw["contactState"];
    let free = w.motion.vx == w.motion.facing as f64 * 2.25;
    // The next horizontal update remains locked after passing the rim. The
    // side contact may already have cleared while +B4 is still exactly zero.
    let blocked = w.motion.vx == 0.;
    c["revision"] == 1
        && flag(&c["found"])
        && c["fixedPointShift"] == 12
        && c["targetHorizontalVelocityRaw"].as_i64() == Some((w.motion.vx * 4096.) as i64)
        && (free || blocked)
        && sensors_and_action(w, 0, 0x20)
}

/// FrameCtrl clamps at length - 1. Only the two measured one-shot hit clips
/// with half-frame playback have a verified stationary horizon here.
pub(crate) fn hit_animation_updates_left(clock: &serde_json::Value) -> Option<usize> {
    let settings = u32::try_from(clock["settings"].as_u64()?).ok()?;
    let length = i64::from(settings & 0x3fff_ffff);
    let position = clock["position"].as_i64()?;
    let speed = clock["speed"].as_i64()?;
    if settings >> 30 != 1
        || !matches!(length >> 12, 24 | 30)
        || length & 0xfff != 0
        || !(0..length).contains(&position)
        || speed != 0x800
    {
        return None;
    }
    let distance = (length - 1 - position) as usize;
    Some(distance.div_ceil(speed as usize))
}

pub(crate) fn clears_recoiling_player(w: &World<'_>, path: &[Point]) -> bool {
    w.other_raw["behaviorStepRaw"] == 3
        && locked_opponent::LockedOpponent::observed(w, path.len())
            .is_some_and(|r| r.clears_on_ascent(path))
}

/// The native counter is eight at impact and decrements before gravity.
fn bounce_rise_steps(w: &World<'_>) -> u8 {
    if w.motion.grounded
        || w.motion.vy != 3.5
        || !(w.raw["behaviorFuncRaw"] == 0x021135b8
            || (w.raw["behaviorFuncRaw"] == 0x02110dc0 && w.raw["animationIDRaw"] == 18))
        || w.raw["behaviorStepRaw"] != 1
    {
        return 0;
    }
    let contact = &w.raw["contactState"];
    if contact["revision"] != 1 || !flag(&contact["found"]) || contact["fixedPointShift"] != 12 {
        return 0;
    }
    match contact["jumpDurationRaw"].as_u64() {
        Some(timer @ 1..=8) => timer as u8 - 1,
        _ => 0,
    }
}

/// The observation reports the old facing on entry, and a new button can
/// reverse an unfinished turn. The native angle disambiguates both cases.
fn observed_turn_angle(w: &World<'_>) -> Option<i64> {
    if !w.motion.grounded || w.raw["behaviorFuncRaw"] != 0x02114978 || w.raw["behaviorStepRaw"] != 1
    {
        return None;
    }
    observed_body_yaw(w)
}

fn observed_body_yaw(w: &World<'_>) -> Option<i64> {
    let angle = i64::from(u16::try_from(w.raw["turnAngleRaw"].as_u64()?).ok()? as i16);
    let bound = ordinary::standing_yaw(upright_shell(w));
    (-bound..=bound).contains(&angle).then_some(angle)
}

fn motion_after_registered_side_contact(w: &World<'_>) -> crate::junior::physics::Motion {
    let s = w.motion;

    if !s.grounded
        && matches!(w.form, 0..=2)
        && matches!(
            w.raw["behaviorFuncRaw"].as_u64(),
            Some(0x021135b8 | 0x02110dc0)
        )
        && w.raw["subActionFlagRaw"]
            .as_u64()
            .is_some_and(|v| v & 0x8000 != 0)
        && w.raw["contactState"]["found"] == true
    {
        // US 02104858..02104870 replaces +B4 after both players moved.
        // Air steering starts with that speed on the following update.
        if let Some(next @ (-10240 | 10240)) =
            w.raw["contactState"]["targetHorizontalVelocityRaw"].as_i64()
        {
            return crate::junior::physics::Motion {
                vx: next as f64 / 4096.,
                ..s
            };
        }
    }
    s
}

fn observed_motion(w: &World<'_>) -> crate::junior::physics::Motion {
    let mut s = motion_after_registered_side_contact(w);
    if !s.grounded
        && w.raw["actionFlagRaw"] == 0x100000
        && (matches!(
            w.raw["behaviorFuncRaw"].as_i64(),
            Some(0x02115aac | 0x02114978 | 0x02110dc0 | 0x021106d8)
        ) || (w.raw["behaviorFuncRaw"] == 0x021135b8
            && w.raw["behaviorStepRaw"] == 3
            && w.raw["animationIDRaw"] == 10
            && w.raw["landingClock"]["behaviorWork1"] == 1))
        && w.raw["controlStateRaw"] == 0
        && w.raw["damageStateRaw"] == 0
    {
        let clock = &w.raw["contactState"];
        if clock["revision"] == 1 && flag(&clock["found"]) {
            // Player+0x9B8 is decremented after position integration. The
            // ground behavior still clears vy on its last update at zero.
            s.edge_remaining = match clock["groundLossTimerRaw"].as_i64() {
                Some(timer @ 1..=3) if s.vy == 0. => timer + 1,
                Some(0)
                    if s.vy == if w.form == 4 { -0.09375 } else { -0.34375 }
                        && !matches!(
                            w.raw["behaviorFuncRaw"].as_i64(),
                            Some(0x02110dc0 | 0x021106d8)
                        ) =>
                {
                    1
                }
                _ => s.edge_remaining,
            };
        }
    }
    s
}

fn backwards_on_landing(vx: f64, held: i64, facing: i64) -> bool {
    // US 02113F80..02114014 also dispatches the turn when facing opposes
    // travel with no new direction. The forward and reverse handlers differ.
    let heading = match held & 48 {
        16 => 1,
        32 => -1,
        0 => facing,
        _ => 0,
    };
    vx * (heading as f64) < 0.
}

fn observed_backward_landing(w: &World<'_>) -> bool {
    if !w.motion.grounded
        || w.motion.vy != -2.
        || w.raw["behaviorFuncRaw"] != 0x021135b8
        || w.raw["behaviorStepRaw"] != 2
    {
        return false;
    }
    let key = if w.player == 0 { "player0" } else { "player1" };
    let label = &w.decision["observation"]["labels"][key];
    if label["source"] == "player" && flag(&label["valid"]) {
        return backwards_on_landing(w.motion.vx, int(&label["held"]), w.motion.facing);
    }
    false
}

pub(crate) fn walking_shell_climb(w: &World<'_>) -> bool {
    upright_shell(w)
        && matches!(
            w.raw["behaviorFuncRaw"].as_i64(),
            Some(0x02115aac | 0x02114978 | 0x021135b8)
        )
        && sensors_and_state(w, 0)
}

pub(crate) fn waypoint_forecast(
    w: &World<'_>,
    keys: &[i64],
    target: (f64, f64),
) -> (Vec<Point>, &'static str) {
    match waypoint_forecaster(w, target) {
        Some(path) => path(keys),
        None => forecast(w, keys),
    }
}

pub(crate) fn waypoint_forecaster<'a>(
    w: &'a World<'_>,
    target: (f64, f64),
) -> Option<impl Fn(&[i64]) -> (Vec<Point>, &'static str) + 'a> {
    if !(matches!(w.form, 0..=2) && enabled(w) || walking_shell_climb(w)) {
        return None;
    }
    let ax = (w.motion.x / 16.).floor() as i64;
    let ay = (w.motion.depth / 16.).floor() as i64;
    let target_row = (target.1 / 16.).floor() as i64;
    let mut columns = 0u64;
    for cell in array(&w.me["terrain"]["cells"]) {
        if !flag(&cell["found"])
            || cell["status"] != 0
            || !matches!(
                (cell["tileId"].as_i64(), cell["mask"].as_i64()),
                (Some(24), Some(0x8009)) | (Some(80), Some(0x8011))
            )
            || ay + int(&cell["ry"]) != target_row
        {
            continue;
        }
        let col = (ax + int(&cell["rx"])).rem_euclid(64);
        if wrap(col as f64 * 16. + 8., target.0).abs() <= 64. {
            columns |= 1u64 << col;
        }
    }
    let opts = ForecastOptions {
        height: if w.form == 0 { 16. } else { 27. },
        counter_landing_turn: true,
    };
    let pipes = spawn_pipe::for_movement(w);
    let returning = returning_block::observed(w);
    Some(move |keys: &[i64]| {
        let (mut points, reason) = forecast_ordinary_on_surfaces(
            w,
            keys,
            opts,
            &pipes,
            &returning,
            ContactStart::observed(w),
            |(col, row), mask| {
                if row == target_row
                    && columns & (1u64 << col) != 0
                    && matches!(mask, Some(0x8009 | 0x8011))
                {
                    Some(1)
                } else {
                    mask
                }
            },
        );
        if let Some(at) = points.iter().position(|p| p.contact == Some("ceiling")) {
            points.truncate(at + 1);
            return (points, "waypoint_ceiling_contact");
        }
        (points, reason)
    })
}
