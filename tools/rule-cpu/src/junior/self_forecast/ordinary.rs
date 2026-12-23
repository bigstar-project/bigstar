//! Ordinary self motion with a measured rising-wall extension.
//! The complete applied prefix is processed in one loop: side/skid/turn/edge
//! history must not be reconstructed by repeatedly starting from a Motion.
use super::air_wall::{AirWall, Step};
use crate::junior::observation::solid;
use crate::junior::physics::{
    calibrated_ground_turn_step, horizontal_run_step, horizontal_walk_step, vertical_step,
    ForecastOptions, Motion, Point,
};

#[derive(Default)]
pub(super) struct Start<'a> {
    pub spin: super::star_jump::Sensors,

    pub dash: super::star_run::Dash,

    pub wall: i64,
    pub upright_shell: bool,
    pub just_landed_backwards: bool,
    pub stopped_by_player: bool,
    pub pipes: &'a [super::spawn_pipe::Pipe],
    pub returning: &'a [super::returning_block::Block],
    pub skid: Option<super::ground_skid::GroundSkid>,
    pub turn_angle: Option<i64>,
    pub idle_body_yaw: Option<i64>,
    pub gravity_free_steps: u8,
    pub wall_kick: Option<i64>,
    pub air_wall: Option<AirWall>,
    pub locked_opponent: Option<super::locked_opponent::LockedOpponent>,

    pub throwing: super::throw_steering::ThrowSteering,
    pub edge_landing: super::edge_landing::EdgeLanding,
    pub free_hands_at_start: bool,
    pub settling_on_tile: bool,
    pub recoil: Option<super::hit_recovery::HitRecovery>,
    pub incoming_fire: Option<super::incoming_fire::IncomingFire>,
    pub goombas: Vec<crate::junior::evaluation::StompSurface>,
}

// PlayerBase::getDirectionalRotation reads a distinct yaw table for an
// upright Blue Shell. At 0x2000 per update a full reversal takes one extra tick.
pub(super) fn standing_yaw(upright_shell: bool) -> i64 {
    if upright_shell {
        0x4000
    } else {
        0x3000
    }
}
const TURN_STEP: i64 = 0x2000;

fn rectangular_side(mask: Option<i64>) -> bool {
    matches!(
        mask,
        Some(0 | 1 | 129 | 0x8005 | 0x8009 | 0x8011 | 0x9005 | 0xd009)
    )
}

fn correct_side(x: f64, probe: f64, vx: f64) -> f64 {
    let edge = ((x + probe) / 16.).floor() * 16.;
    // US sideSensorScan 01FFE4D0..01FFE548 rounds the origin down. An
    // attempted displacement of zero skips the cap on the push out of a wall.
    let cap = if vx == 0. {
        f64::INFINITY
    } else {
        (vx * probe.signum()).max(2.)
    };
    if probe > 0. {
        x.min((edge - 7.).max(x.floor() + 1. - cap) - 1. / 4096.)
    } else {
        x.max((edge + 24.).min(x.floor() + cap))
    }
}

/// The bottom sensor spans -5..+4 pixels. While the lowest side sensor is
/// still above the top, a horizontal step can bring the foot onto a pipe or
/// a brick even if the preceding frame's feet were already below its top.
fn entered_top_edge(
    x: f64,
    next_x: f64,
    depth: f64,
    mask: &impl Fn(f64, f64) -> Option<i64>,
) -> Option<f64> {
    let top = (depth / 16.).floor() * 16.;
    if depth <= top || depth - 4. >= top || next_x == x {
        return None;
    }
    let foot = if next_x > x { 4. } else { -5. };
    let edge = next_x + foot;
    if ((x + foot) / 16.).floor() == (edge / 16.).floor()
        || !flat_foot_surface(mask(edge, top + 0.01))
        || mask(edge, top - 0.01) != Some(0)
        || [-5., 0., 4.]
            .into_iter()
            .any(|dx| mask(x + dx, top + 0.01) != Some(0))
    {
        return None;
    }
    Some(top)
}

/// A rising player's head can enter the underside of a block horizontally
/// after its vertical sensor has already passed the bottom edge. Resolve the
/// head before looking for a side wall at the attempted, uncorrected height.
fn entered_under_edge(
    x: f64,
    next_x: f64,
    head: f64,
    next_head: f64,
    terrain: &impl Fn(f64, f64) -> Option<i64>,
) -> Option<f64> {
    let lead = if next_x < x { -2. } else { 1. };
    if ((x + lead) / 16.).floor() == ((next_x + lead) / 16.).floor()
        || (head / 16.).floor() != (next_head / 16.).floor()
    {
        return None;
    }
    let bottom = ((head / 16.).floor() + 1.) * 16.;
    let tile = terrain(next_x + lead, next_head)?;
    if !matches!(tile, 0x8009 | 0x8011 | 0x9005 | 0xd009)
        || terrain(next_x + lead, bottom) != Some(0)
        || ![-2., 0., 1.]
            .into_iter()
            .all(|dx| terrain(x + dx, head) == Some(0))
    {
        return None;
    }
    Some(if tile == 0x8009 { bottom - 1. } else { bottom })
}

pub(super) fn flat_foot_surface(mask: Option<i64>) -> bool {
    matches!(mask, Some(0x81 | 0x8011 | 0x9005 | 0xd009)) || mask == Some(0x8009)
}

/// US bottomSensorScan (01FFF664..01FFF6C4) rounds the attempted depth
/// down to a pixel, then limits the upward correction by vertical travel.
fn resolve_foot_depth(top: f64, attempted: f64, descent: f64) -> f64 {
    top.max(attempted.floor() - (descent + 1.).max(2.))
}

fn advance_ground_turn(
    s: &mut Motion,
    angle: &mut Option<i64>,
    idle_yaw: &mut Option<i64>,
    full_yaw: i64,
    direction: i64,
    run: bool,
) {
    let Some(yaw) = *angle else {
        if direction == 0 && s.turn_remaining == 0 {
            s.vx = coast_on_ground(s.vx, s.facing);
            return;
        }
        if direction != 0 && direction != s.facing {
            // Bump recovery lets the input change facing without rotating the
            // body. A later turn starts at the actual yaw saved by the game.
            *angle = Some(idle_yaw.take().unwrap_or(s.facing * full_yaw));
        }
        (s.vx, s.facing, s.turn_remaining) =
            calibrated_ground_turn_step(s.vx, direction, run, s.facing, s.turn_remaining);
        return;
    };
    let facing = if direction == 0 { s.facing } else { direction };
    let target = facing * full_yaw;
    let next = yaw + (target - yaw).clamp(-TURN_STEP, TURN_STEP);
    *angle = (next != target).then_some(next);
    s.facing = facing;
    s.turn_remaining = ((((target - next).abs() + TURN_STEP - 1) / TURN_STEP) - 1).max(0);
    if next == target && direction != 0 {
        (s.vx, _, _) = calibrated_ground_turn_step(s.vx, direction, run, facing, 0);
    } else {
        s.vx = coast_on_ground(s.vx, facing);
    }
}

pub(crate) fn coast_on_ground(vx: f64, facing: i64) -> f64 {
    // Backwards motion loses 320 Q12 units per update, forwards motion 144.
    let drag = if vx * facing as f64 >= 0. { 144. } else { 320. };
    (vx.abs() - drag / 4096.).max(0.).copysign(vx)
}

pub(super) fn forecast_with_pipes(
    mut s: Motion,
    mut previous: i64,
    inputs: &[i64],
    terrain: &impl Fn(f64, f64) -> Option<i64>,
    options: ForecastOptions,
    initial: Start<'_>,
    mask: &impl Fn(f64, f64) -> Option<i64>,
) -> (Vec<Point>, &'static str) {
    let occupied = |x, y| solid(terrain(x, y));
    let Start {
        mut spin,

        dash,

        wall: initial_wall,
        upright_shell,
        mut just_landed_backwards,
        mut stopped_by_player,
        pipes,
        returning,
        mut skid,
        mut turn_angle,
        mut idle_body_yaw,
        mut gravity_free_steps,
        mut wall_kick,
        mut air_wall,
        mut locked_opponent,

        mut throwing,
        mut edge_landing,
        free_hands_at_start,
        settling_on_tile,
        mut recoil,
        mut incoming_fire,
        mut goombas,
    } = initial;
    let full_yaw = standing_yaw(upright_shell);
    let initial_probe = if initial_wall < 0 { -9.0 } else { 8.0 };
    let side_heights = [4.0, if options.height == 16.0 { 11.0 } else { 19.0 }];

    let side_heights = spin.side(side_heights);
    let initial_geometry_known = initial_wall != 0
        && side_heights
            .iter()
            .all(|h| rectangular_side(mask(s.x + initial_probe, s.depth - h)))
        && side_heights
            .iter()
            .any(|h| occupied(s.x + initial_probe, s.depth - h));

    let initial_geometry_known = initial_geometry_known
        || pipes.iter().any(|p| {
            p.side_limit(s.x, s.x, s.depth, initial_wall, side_heights, 0)
                .is_some()
        });
    let mut last_wall = if initial_geometry_known {
        initial_wall
    } else {
        0
    };
    let mut points = Vec::with_capacity(inputs.len());
    let mut settling_top = settling_on_tile.then(|| (s.depth / 16.).floor() * 16.);
    let mut ground_dispatch_in_air = false;
    let mut just_recovered_on_ground = false;

    let mut pending_air_rebound = None;
    for (index, &held) in inputs.iter().enumerate() {
        let frame = index + 1;
        let restored = |x, y| super::returning_block::restored(returning, frame, x, y);

        let terrain = |x, y| restored(x, y).or_else(|| terrain(x, y));
        let mask = |x, y| restored(x, y).or_else(|| mask(x, y));
        let occupied = |x, y| solid(terrain(x, y));
        let direction = i64::from(held & 16 != 0) - i64::from(held & 32 != 0);
        // The standing sensors no longer describe the tucked or rolling body.
        // US 02115D08 tests ground movement's target horizontal speed.
        if upright_shell && (held & 128 != 0 || s.grounded && s.vx.abs() >= 2.75) {
            return (points, "shell_posture_change");
        }
        if std::mem::take(&mut stopped_by_player) {
            s.vx = 0.;
        }

        if let Some(vx) = pending_air_rebound.take() {
            s.vx = vx;
        }
        let fire_hit = incoming_fire
            .as_ref()
            .filter(|_| recoil.is_none())
            .and_then(|fire| fire.impact(index, s));

        let scheduled_hit = None;
        if let Some(side) = fire_hit.or(scheduled_hit) {
            recoil = Some(super::hit_recovery::HitRecovery::from_fire(
                s.grounded,
                side != s.facing,
            ));
            idle_body_yaw = Some(s.facing * full_yaw);
            s.vx = side as f64 * 1.375;
            s.vy = 0.;
            s.turn_remaining = 0;
            s.edge_remaining = 0;
            gravity_free_steps = 0;
            turn_angle = None;
            skid = None;
            wall_kick = None;
            just_landed_backwards = false;
            ground_dispatch_in_air = false;
            last_wall = 0;
            locked_opponent = None;
            edge_landing = super::edge_landing::EdgeLanding::Other;
            incoming_fire = None;
        }
        let landing_turn = std::mem::take(&mut just_landed_backwards);
        let incoming_facing = s.facing;
        if landing_turn {
            s.facing = s.vx.signum() as i64;
        }
        let jump = held & 3 != 0;
        let accepts_actions = recoil.is_none();
        let fresh_jump = accepts_actions && jump && previous & 3 == 0;
        if s.vy < 0.75 {
            wall_kick = None;
        }
        if wall_kick == Some(2) && held & 2048 != 0 && previous & 2048 == 0 {
            return (points, "possible_fire_cancels_lock");
        }
        let was_grounded = s.grounded;
        let first_ground_update = std::mem::take(&mut just_recovered_on_ground);
        let before = s;
        let mut reported_facing = None;
        let sliding_before_input = air_wall.is_some_and(|wall| wall.sliding());
        let wall_step = air_wall.as_mut().map_or(Step::Ordinary, |wall| {
            wall.advance(
                s,
                direction,
                fresh_jump,
                wall_kick.is_some() || !accepts_actions,
            )
        });
        if ground_dispatch_in_air && !s.grounded && matches!(wall_step, Step::Ordinary) {
            // Landing or bump recovery can dispatch ground locomotion in
            // mid-flight. The next ordinary update clears vy, but a wall slide
            // takes priority and starts braking from the existing fall speed.
            s.vy = 0.;
        }
        ground_dispatch_in_air = false;
        // The throw handler checks +B4 before acceleration (02110F5C).
        // A wall can clear it even when the reported velocity is nonzero.
        if last_wall != 0 && s.vx * last_wall as f64 > 0.0 {
            s.vx = 0.0;
        }
        last_wall = 0;
        let (in_throw, released_side) = throwing.step(
            accepts_actions && held & 2048 != 0 && previous & 2048 == 0,
            s,
            accepts_actions
                && skid.is_none()
                && turn_angle.is_none()
                && matches!(wall_step, Step::Ordinary)
                && wall_kick.is_none(),
        );
        if let (Some(side), [walker]) = (released_side, goombas.as_mut_slice()) {
            walker.check_own_release(frame, before, side, &|key| {
                terrain(key.0 as f64 * 16. + 8., key.1 as f64 * 16. + 8.)
            });
        }
        // The throw handler keeps updating vertical velocity when the native
        // ground-loss timer expires. Ordinary ground locomotion clears vy for
        // one more update before it switches to its aerial handler.
        if (in_throw || edge_landing.playing() || !accepts_actions) && s.edge_remaining == 1 {
            s.edge_remaining = 0;
        }
        if matches!(wall_step, Step::Prepare(_) | Step::Slide(_))
            // The active US slide handler (021134A4..021135A4) dispatches
            // contact loss or a fresh jump. Run does not enter a throw here.
            && !sliding_before_input
            && air_wall.is_some_and(|wall| wall.form == 2)
            && held & 2048 != 0
            && previous & 2048 == 0
        {
            return (points, "possible_fire_cancels_lock");
        }
        let launch = s.grounded && fresh_jump;
        if in_throw || !matches!(wall_step, Step::Ordinary) {
            idle_body_yaw = None;
            edge_landing = super::edge_landing::EdgeLanding::Other;
        } else if launch {
            edge_landing = super::edge_landing::EdgeLanding::from_jump(free_hands_at_start);
        }
        if launch {
            idle_body_yaw = None;
            settling_top = None;
            skid = None;
            turn_angle = None;
            s.vy = if s.vx.abs() < 1.0 {
                3.65625
            } else if s.vx.abs() < 1.5 {
                3.78125
            } else if s.vx.abs() < 3.0 {
                3.90625
            } else {
                3.9375
            };
            s.grounded = false;
        }
        if let Some(hit) = &mut recoil {
            if direction != 0 {
                s.facing = direction;
            }
            if hit.releases(s.grounded, s.vx) {
                ground_dispatch_in_air = !s.grounded;
                just_recovered_on_ground = s.grounded;
                // Exit dispatches ground locomotion with this direction. A
                // fresh jump on this same frame is consumed by the hit handler.
                // The native handler first clears horizontal velocity at 02110984.
                s.vx = crate::junior::physics::ground_velocity(0., direction, held & 2048 != 0);
                recoil = None;
            } else if let Some(impulse) = hit.initial_lift_vx.take() {
                s.vx = super::ground_recoil_velocity(impulse);
                s.grounded = false;
                s.edge_remaining = 0;
                settling_top = None;
            } else if s.grounded {
                s.vx = super::ground_recoil_velocity(s.vx);
            }
            s.turn_remaining = 0;
        } else if let Step::Kick(side) = wall_step {
            if !jump {
                return (points, "preparation_jump_release_unverified");
            }
            s.vx = -(side as f64) * 2.25;
            s.vy = 3.5;
            s.facing = -side;
            wall_kick = air_wall.map(|w| w.form);
        } else if edge_landing.advance_horizontal(&mut s, direction) {
            // A toe can slip off the tile during the landing clip. The clock
            // still governs horizontal motion while the feet start to fall.
            turn_angle = None;
            skid = None;
            ground_dispatch_in_air = !s.grounded && !edge_landing.playing();
        } else if landing_turn && s.grounded && !in_throw && s.vx.abs() < 2.5 && s.vx != 0. {
            // At ordinary touchdown 02113F14 sets yaw from travel. Entry at
            // 02114B04 flips the current heading, including a new horizontal
            // input that landed between the foot contact and this update.
            turn_angle = Some(s.vx.signum() as i64 * full_yaw);
            s.facing = -if direction == 0 {
                incoming_facing
            } else {
                direction
            };
            s.vx = coast_on_ground(s.vx, s.facing);
            s.turn_remaining = 0;
        } else if s.grounded {
            let entering_speed = s.vx;
            let enter_skid = direction != 0
                && direction != s.facing
                && s.vx * (direction as f64) < 0.0
                && s.vx.abs() >= 2.5;
            if in_throw {
                if direction != 0 {
                    s.facing = direction;
                    (s.vx, _, _) = calibrated_ground_turn_step(
                        s.vx,
                        direction,
                        held & 2048 != 0,
                        direction,
                        0,
                    );
                } else {
                    s.vx = coast_on_ground(s.vx, s.facing);
                }
                s.turn_remaining = 0;
            } else if let Some(turn) = &mut skid {
                if held & 48 == 48 {
                    return (points, "both_directions_during_skid");
                }
                if let Some(yaw) = turn.advance(&mut s, direction, held & 2048 != 0) {
                    skid = None;
                    idle_body_yaw = Some(yaw);
                }
            } else if enter_skid && turn_angle.is_none() {
                idle_body_yaw = None;
                s.vx = (s.vx.abs() - 0.09375).copysign(s.vx);
                skid = Some(super::ground_skid::GroundSkid::entering(direction));
                s.turn_remaining = 0;
                // Native high-speed entry retains its old facing for one frame.
            } else {
                if direction != 0
                    && direction != s.facing
                    && turn_angle.is_none()
                    && s.turn_remaining == 0
                {
                    // At turn entry RAM still reports the old facing for this
                    // update. The following steps already use the new direction.
                    reported_facing = Some(s.facing);
                }
                if (direction == 0 || direction == s.facing) && !(first_ground_update && s.vx != 0.)
                {
                    if let Some(yaw) = &mut idle_body_yaw {
                        let target = s.facing * full_yaw;
                        *yaw += (target - *yaw).clamp(-TURN_STEP, TURN_STEP);
                        if *yaw == target {
                            idle_body_yaw = None;
                        }
                    }
                }
                advance_ground_turn(
                    &mut s,
                    &mut turn_angle,
                    &mut idle_body_yaw,
                    full_yaw,
                    direction,
                    held & 2048 != 0,
                );
            }

            if !in_throw && entering_speed.abs() >= 3. - 0.0234375 {
                s.vx = dash.speed(frame, entering_speed, s.vx, direction, held & 2048 != 0);
            }
        } else if wall_kick.is_none() {
            idle_body_yaw = None;
            if let Step::Prepare(side) = wall_step {
                s.vx = 0.;
                s.facing = -side;
            }
            s.vx = if direction != 0 && held & 2048 != 0 {
                horizontal_run_step(s.vx, direction)
            } else {
                horizontal_walk_step(s.vx, direction)
            };
            if let Step::Slide(side) | Step::Leave(side) = wall_step {
                s.facing = side;
            } else if direction != 0 && !matches!(wall_step, Step::Prepare(_)) {
                s.facing = direction;
                s.turn_remaining = 0;
            }
        }
        if in_throw {
            // Throwing latches the shooter's body angle. The locomotion
            // update that finishes the clip can already face the other way,
            // while a turn on the following update still reads that angle.
            idle_body_yaw = throwing.body_yaw();
        }
        let mut nx = s.x + s.vx;
        let mut side = if s.vx > 0.0 { 1.0 } else { -1.0 };
        let mut contact = None;
        let hs = [4.0, if options.height == 16.0 { 11.0 } else { 19.0 }];

        let (options, hs) = {
            spin.advance(launch, before.grounded, in_throw);
            (
                ForecastOptions {
                    height: spin.head(options.height),
                    ..options
                },
                spin.side(hs),
            )
        };
        let timer_active = gravity_free_steps > 0;
        gravity_free_steps = gravity_free_steps.saturating_sub(1);
        let preview_vy = if matches!(wall_step, Step::Prepare(_)) {
            0.
        } else if matches!(wall_step, Step::Slide(_)) {
            s.vy + (-2.5 - s.vy).clamp(-0.34375, 0.34375)
        } else if timer_active {
            s.vy
        } else {
            vertical_step(s.vy, jump && accepts_actions)
        };
        let preview_depth = if s.edge_remaining > 0 {
            s.depth + 0.34375
        } else {
            s.depth - preview_vy
        };
        let may_enter_slide = air_wall.is_none()
            && !in_throw
            && !s.grounded
            && preview_vy <= 0.
            && direction == side as i64;
        let pixel_geometry = s.grounded || (s.edge_remaining == 0 && !may_enter_slide);
        let mut probe = if pixel_geometry && side < 0.0 {
            -9.0
        } else {
            side * 8.0
        };
        let use_new_depth =
            !s.grounded && (s.edge_remaining == 0 || edge_landing.playing()) && !may_enter_slide;
        let lip = (!s.grounded
            && (preview_vy < 0.
                || (preview_vy > 0. && preview_depth >= (s.depth / 16.).floor() * 16.)))
            .then(|| entered_top_edge(s.x, nx, s.depth, &terrain))
            .flatten();
        let head_corner = (!s.grounded && preview_vy > 0. && s.edge_remaining == 0)
            .then(|| {
                entered_under_edge(
                    s.x,
                    nx,
                    s.depth - options.height,
                    preview_depth - options.height,
                    &terrain,
                )
            })
            .flatten()
            .map(|head| head + options.height);
        let uncorrected_x = nx;
        let mut query_depth = if use_new_depth {
            head_corner.unwrap_or(preview_depth)
        } else {
            s.depth
        };
        if use_new_depth && preview_vy <= 0. {
            let top = lip.unwrap_or_else(|| (s.depth / 16.).ceil() * 16.);
            if query_depth - side_heights[0] >= top
                && [-5., 0., 4.].iter().any(|dx| occupied(nx + dx, top + 0.01))
            {
                // Landing resolves the feet at the tile top. A lower side
                // sensor at the uncorrected depth would see the floor as a wall.
                query_depth = top;
            }
        }

        let corner = (!s.grounded)
            .then(|| {
                pipes
                    .iter()
                    .find_map(|pipe| pipe.descending_corner(s.x, s.depth, nx, preview_depth, frame))
            })
            .flatten();

        let (pipe_lip, corner_side) = match corner {
            Some(super::spawn_pipe::CornerContact::Toe(top)) => (Some(top), None),
            Some(super::spawn_pipe::CornerContact::Side(dir, x)) => (None, Some((dir, x))),
            None => (None, None),
        };

        // Continuous actor sides must not disappear into the empty tile grid.
        // An unresolved contact ends the forecast before passing the collider.

        let pipe_side = pipes
            .iter()
            .find_map(|p| p.side_limit(s.x, nx, query_depth, side as i64, hs, frame));

        let pipe_wall_direction = corner_side.map_or(side as i64, |(dir, _)| dir);
        let pipe_side = corner_side.map(|(_, x)| x).or(pipe_side);
        if pipe_side.is_none()
            && pipe_lip.is_none()
            && pipes.iter().any(|p| {
                hs.iter()
                    .any(|h| p.body_overlap(nx + probe, query_depth - h, frame))
            })
        {
            return (points, "spawn_pipe_side_unverified");
        }
        let stationary_overlap = s.vx == 0.
            && use_new_depth
            && correct_side(nx, probe, s.vx) != nx
            && hs
                .iter()
                .all(|h| rectangular_side(mask(nx + probe, query_depth - h)));
        let mut new_wall = (s.vx != 0.0 || stationary_overlap)
            && hs.iter().any(|h| occupied(nx + probe, query_depth - h));
        if !new_wall && use_new_depth {
            // Both side sensors run in flight, even while moving away
            // from the block. Only switch sides for measured rectangular tiles.
            let other = if side > 0. { -9. } else { 8. };
            if correct_side(nx, other, s.vx) != nx {
                let tiles = hs.map(|h| mask(nx + other, query_depth - h));
                if tiles.iter().copied().all(rectangular_side) && tiles.iter().copied().any(solid) {
                    side = -side;
                    probe = other;
                    new_wall = true;
                }
            }
        }
        // Occupancy is tile-based. When both sensor samples remain in the same
        // rows, the old/new-depth queries are identical; avoid duplicate map
        // lookups without changing the contact or uncertainty contract.
        let same_rows = s.depth == query_depth
            || hs
                .iter()
                .all(|h| ((s.depth - h) / 16.0).floor() == ((query_depth - h) / 16.0).floor());
        let old_wall = if same_rows {
            new_wall
        } else {
            s.vx != 0.0 && hs.iter().any(|h| occupied(nx + probe, s.depth - h))
        };
        let geometry_known = (old_wall || new_wall)
            && [s.depth, query_depth]
                .iter()
                .all(|d| hs.iter().all(|h| rectangular_side(mask(nx + probe, d - h))));
        if s.grounded && (old_wall || new_wall) && !geometry_known {
            probe = side * 8.0;
            new_wall = s.vx != 0.0 && hs.iter().any(|h| occupied(nx + probe, s.depth - h));
        }
        if !s.grounded && (old_wall || new_wall) {
            // Extension applies only to completely known ordinary rectangular tiles.
            // Unknown, special solids and simultaneous overhead contact stay unresolved.
            if !geometry_known {
                return (points, "wall_geometry_unverified");
            }
            if (s.edge_remaining != 0 && !edge_landing.playing()) || may_enter_slide {
                return (points, "wall");
            }
            if preview_vy <= 0. && new_wall {
                // Simultaneous foot and side entry needs the native floor
                // correction order. Do not call it a safe landing here.
                if air_wall.is_none()
                    && [-5., 0., 4.]
                        .iter()
                        .any(|dx| occupied(nx + dx, preview_depth))
                {
                    return (points, "falling_wall_floor_unverified");
                }
            }
            for x in [s.x - 2.0, s.x + 1.0, nx - 2.0, nx + 1.0] {
                for d in [s.depth - options.height, preview_depth - options.height] {
                    if mask(x, d).is_none() {
                        return (points, "wall_geometry_unverified");
                    }
                    if occupied(x, d) {
                        return (points, "wall_ceiling_unverified");
                    }
                }
            }
        }
        if new_wall {
            let boundary = ((nx + probe) / 16.0).floor() * 16.0;
            nx = if geometry_known {
                correct_side(nx, probe, s.vx)
            } else if side > 0.0 {
                boundary - 8.0
            } else {
                boundary + 24.0
            };
            if geometry_known {
                // Observed output velocity is the attempted velocity. The next
                // step consumes its blocked displacement before accelerating again.
                last_wall = side as i64;
            } else {
                s.vx = 0.0;
            }
            contact = Some(if s.grounded {
                "ground_wall"
            } else if preview_vy <= 0. {
                "falling_wall"
            } else {
                "rising_wall"
            });
        }
        if let Some(edge) = pipe_side.filter(|_| !new_wall) {
            nx = edge;
            last_wall = pipe_wall_direction;
            contact = Some("spawn_pipe_side");
        }
        s.x = nx;
        if s.grounded {
            if [-5.0, 0.0, 4.0]
                .iter()
                .any(|f| occupied(s.x + f, s.depth + 1.0))
                || pipes.iter().any(|p| p.supports(s.x, s.depth, frame))
            {
                if let Some(top) = settling_top {
                    if [-5., 0., 4.]
                        .into_iter()
                        .any(|f| flat_foot_surface(terrain(s.x + f, top + 0.01)))
                    {
                        let descent = -vertical_step(s.vy, false);
                        s.depth = resolve_foot_depth(top, s.depth + descent, descent);
                    }
                    if s.depth == top {
                        settling_top = None;
                    }
                }
                s.vy = -2.0;
            } else {
                settling_top = None;
                s.grounded = false;
                skid = None;
                turn_angle = None;
                // At a known stationary wall the grounded actor has no ledge
                // grace when the supporting pipe is deleted. Away from the
                // wall, the same pipe seeds the normal four-frame countdown.
                let loses_pipe_at_wall = new_wall
                    && geometry_known
                    && pipes.iter().any(|pipe| {
                        frame == pipe.remaining && pipe.supports(s.x, s.depth, frame - 1)
                    });
                // A side hit on the very update that leaves the lip first
                // clears vertical velocity. It falls 0.34375 rather than
                // advancing from the ordinary grounded velocity of -2.
                s.depth += 2.34375;
                (s.vy, s.edge_remaining) = if loses_pipe_at_wall {
                    (-2.34375, 0)
                } else {
                    (0., 4)
                };
                contact = Some("edge");
            }
        } else {
            let mut nd;
            if s.edge_remaining != 0 {
                nd = s.depth + 0.34375;
                s.vy = if s.edge_remaining >= 3 { 0.0 } else { -0.34375 };
                s.edge_remaining -= 1;
            } else {
                s.vy = preview_vy;
                nd = s.depth - s.vy;
            }
            if s.vy > 0.0 {
                if pipes.iter().any(|p| {
                    p.active(frame)
                        && p.overlap(s.x - 2.0, s.x + 1.0)
                        && s.depth - options.height >= p.bottom
                        && nd - options.height <= p.bottom
                }) {
                    return (points, "spawn_pipe_ceiling_unverified");
                }
                if let Some(depth) = head_corner.filter(|_| nx == uncorrected_x) {
                    nd = depth;
                    s.vy = 0.;
                    contact = Some("ceiling");
                }
                let mut y = ((s.depth - options.height) / 16.0).floor() * 16.0;
                let end = ((nd - options.height) / 16.0).ceil() * 16.0;
                while contact != Some("ceiling") && y >= end {
                    let head = [-2.0, 0.0, 1.0].map(|f| terrain(s.x + f, y - 0.01));
                    if head.iter().copied().any(solid) {
                        let plane = y + options.height;
                        // Tile 24 stops ascent on entry but only pushes the head
                        // back to the last pixel of its row. An adjacent brick
                        // under the same sensor still pushes to the full plane.
                        nd = if head.contains(&Some(0x8009))
                            && head.iter().all(|m| matches!(m, Some(0 | 0x8009)))
                        {
                            nd.max(plane - 1.)
                        } else {
                            plane
                        };
                        s.vy = 0.0;
                        contact = Some("ceiling");
                        break;
                    }
                    y -= 16.0;
                }
                // The head sensor cancels the remaining rebound lift on this
                // update. A later player contact can start a fresh timer.
                if contact == Some("ceiling") {
                    gravity_free_steps = 0;
                } else if let Some(top) = lip.filter(|_| nx == uncorrected_x && !new_wall) {
                    // The leading foot can enter the top of a tile during ascent.
                    // The bottom sensor adjusts position without ending the jump.
                    nd = resolve_foot_depth(top, nd, -s.vy);
                }
            } else {
                let pipe_top = pipes
                    .iter()
                    .filter(|p| {
                        p.active(frame)
                            && p.overlap(s.x - 5.0, s.x + 4.0)
                            && (s.depth <= p.top || pipe_lip == Some(p.top))
                            && nd >= p.top
                    })
                    .map(|p| p.top)
                    .min_by(f64::total_cmp);
                let mut y = lip
                    .filter(|_| s.x == uncorrected_x)
                    .unwrap_or_else(|| (s.depth / 16.0).ceil() * 16.0);
                let end = (nd / 16.0).floor() * 16.0;
                let mut landed_on_lip = false;
                while y <= end {
                    if [-5.0, 0.0, 4.0].iter().any(|f| occupied(s.x + f, y + 0.01)) {
                        landed_on_lip = lip == Some(y) && s.x == uncorrected_x;
                        nd = if landed_on_lip {
                            resolve_foot_depth(y, nd, nd - s.depth)
                        } else {
                            y
                        };
                        settling_top = (nd > y).then_some(y);
                        s.vy = -2.0;
                        s.grounded = true;
                        contact = Some("floor");
                        break;
                    }
                    y += 16.0;
                }
                if let Some(top) = pipe_top.filter(|top| *top <= nd) {
                    settling_top = None;
                    landed_on_lip = pipe_lip == Some(top);
                    nd = top;
                    s.vy = -2.0;
                    s.grounded = true;
                    contact = Some("spawn_pipe_floor");
                }
                if s.grounded {
                    s.edge_remaining = 0;
                    edge_landing.touchdown(landed_on_lip);
                }
                if s.grounded
                    && !in_throw
                    && accepts_actions
                    && options.counter_landing_turn
                    && super::backwards_on_landing(s.vx, held, s.facing)
                {
                    just_landed_backwards = true;
                }
            }
            s.depth = nd;
        }
        if let Some(lift) = locked_opponent
            .as_ref()
            .and_then(|target| target.penetration(frame, before, s))
        {
            s.depth -= lift;
            s.vy = 3.5;
            gravity_free_steps = 7;
            edge_landing = super::edge_landing::EdgeLanding::Other;
            contact = Some("locked_player_stomp");
            if !locked_opponent
                .as_ref()
                .is_some_and(|p| p.can_rebound_again())
            {
                locked_opponent = None;
            }
            wall_kick = None;
            if let Some(wall) = &mut air_wall {
                wall.after_rebound();
            }
        } else if goombas.iter().any(|e| e.crossed(frame, before, s)) {
            // The game moves through the contact frame, then changes vertical
            // velocity. The next frame uses ordinary held/released jump gravity.
            s.vy = 3.9375;
            gravity_free_steps = 0;
            edge_landing = super::edge_landing::EdgeLanding::Other;
            contact = Some("walking_goomba_stomp");
            goombas.clear();
        }
        if recoil.is_none() && !new_wall && contact.is_none() {
            if let Some(speed) = locked_opponent
                .as_ref()
                .and_then(|p| p.ascending_side_rebound(frame, s))
            {
                // Keep this frame's reported velocity. The new target is
                // used before processing the following directional input.
                pending_air_rebound = Some(speed);
                contact = Some("air_player_side_rebound");
            }
            if let Some(hit) = locked_opponent.as_mut().and_then(|p| {
                p.side_contact(frame, s, |x, depth| {
                    [-9., 8.].into_iter().all(|dx| {
                        mask(x + dx, depth - 4.) == Some(0) && mask(x + dx, depth - 19.) == Some(0)
                    }) && [-5., 0., 4.].into_iter().any(|dx| {
                        let tile = mask(x + dx, depth + 0.01);
                        tile == Some(1) || flat_foot_surface(tile)
                    })
                })
            }) {
                s.x += hit.push;
                stopped_by_player = hit.stop_next_update;
                if let Some(impulse) = hit.lift {
                    recoil = Some(super::hit_recovery::HitRecovery::from_ground_side(impulse));
                    s.vy = 3.;
                    idle_body_yaw = Some(reported_facing.unwrap_or(s.facing) * full_yaw);
                    turn_angle = None;
                    skid = None;
                    just_landed_backwards = false;
                    edge_landing = super::edge_landing::EdgeLanding::Other;
                    contact = Some("ground_player_bump");
                    locked_opponent = None;
                }
            }
        }

        if let Some(wall) = &mut air_wall {
            let tile_face =
                new_wall && geometry_known && hs.iter().all(|h| occupied(nx + probe, s.depth - h));

            let pipe_face = pipe_side.is_some()
                && pipes
                    .iter()
                    .any(|p| p.slide_face(s.x, s.depth, side as i64, hs, frame));

            let eligibility = if recoil.is_none()
                && (tile_face || pipe_face)
                && (direction == side as i64 || s.vx * side > 0.)
            {
                side as i64
            } else {
                0
            };
            let near_floor = (eligibility != 0 || matches!(wall_step, Step::Slide(_)))
                && [-5., 0., 4.].iter().any(|dx| {
                    [1., 8., 16.]
                        .iter()
                        .any(|dy| occupied(nx + dx, s.depth + dy))
                });
            wall.collide(
                eligibility,
                direction,
                s,
                near_floor,
                contact == Some("ceiling"),
            );
        }

        points.push(Point {
            state: Motion {
                facing: reported_facing.unwrap_or(s.facing),
                ..s
            },
            contact: if fire_hit.is_some() {
                Some("incoming_fire_hit")
            } else if scheduled_hit.is_some() {
                Some("clocked_fire_hit_possible")
            } else {
                contact
            },
            launch: launch || matches!(wall_step, Step::Kick(_)),
            was_grounded,
        });
        previous = held;
        if s.depth > 352.0 {
            return (points, "deep");
        }
    }
    (points, "horizon")
}
