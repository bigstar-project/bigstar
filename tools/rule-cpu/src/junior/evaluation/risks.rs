use super::{
    geometry::{opponent_body, swept, Body},
    initial_point, known_tile,
};
use crate::junior::types::World;
use crate::junior::{actors, observation::*, physics::Point};
use serde_json::{json, Value};

mod fast_shell;

mod grounded_rival;

mod overhead_goomba;

mod step_turn;

mod walking_koopa;

#[derive(Clone)]
pub(super) struct Risk {
    pub penalty: f64,
    pub immediate: bool,
    pub detail: Value,
}

fn center(e: &Value, body: Body) -> (f64, f64) {
    (
        num(&e["pos"]["x"]) / 4096.0 + body.cx,
        -num(&e["pos"]["y"]) / 4096.0 - body.cy,
    )
}

type Tracks = Vec<Vec<(f64, f64)>>;

fn landing_koopa_track(
    world: &World<'_>,
    e: &Value,
    points: &[Point],
    contact_width: f64,
    horizon: usize,
) -> Option<(Tracks, &'static str, usize)> {
    if world.form != 0
        || world.motion.grounded
        || world.raw["damageCooldownRaw"] != 0
        || e["koopaBehaviorFunctionRaw"] != 0x020d_fc58
        || e["koopaShellModeRaw"] != 0
    {
        return None;
    }
    let landing = points.iter().position(|p| p.state.grounded)?;
    let limit = (landing + 1 + world.step).min(points.len()).min(48);
    let floor = -num(&e["pos"]["y"]) / 4096.;
    if limit <= horizon || (points[landing].state.depth - floor).abs() > 1. {
        return None;
    }
    let x = num(&e["pos"]["x"]) / 4096.;
    let speed = num(&e["vel"]["x"]).abs() / 4096.;
    // The player keeps moving after touchdown. Either body can close the gap
    // before the next decision, even if their separation at landing is safe.
    let can_reach = points[horizon..limit]
        .iter()
        .enumerate()
        .any(|(i, p)| wrap(p.state.x, x).abs() <= contact_width + speed * (horizon + i + 1) as f64);
    if !can_reach {
        return None;
    }
    let (track, reason) = exact_track(world, e, limit);
    (reason == "horizon" && track.iter().all(|branch| branch.len() == limit)).then_some((
        track,
        "walking_koopa_at_landing",
        limit,
    ))
}

fn exact_track(world: &World<'_>, e: &Value, frames: usize) -> (Tracks, &'static str) {
    if e["npcCollidedGroupsRaw"].as_i64() == Some(64)
        && e["category"].as_str() == Some("enemy_goomba")
    {
        if let Some(branches) = super::goomba::item_contact_branches(world, e, frames) {
            return (branches, "grounded_goomba_item_contact_only");
        }
        // A failed support/state check must not reach short_goomba, whose
        // broader falling model would bypass the exception's validated scope.
        return (vec![vec![]], "contact_transition");
    }
    if e["npcCollidedGroupsRaw"].as_i64().is_some_and(|v| v != 0)
        || e["npcStompTriggerRaw"].as_i64().is_some_and(|v| v != 0)
    {
        return (vec![vec![]], "contact_transition");
    }
    let occupied = |x, y| world.navigator.occupied(x, y);
    match text(&e["category"]) {
        "enemy_goomba" => {
            if let Some(branches) = super::goomba::branches(world, e, frames) {
                return (branches, "grounded_reflection_pause_branches");
            }
            let (p, reason) = actors::short_goomba(e, &occupied, frames);

            (vec![p.iter().map(|p| (p.x, p.depth)).collect()], reason)
        }
        "enemy_koopa" => {
            if let Some(p) = fast_shell::thrown(world, e, frames) {
                let reason = if p.reflected {
                    "thrown_shell_after_wall_turn"
                } else {
                    "thrown_shell_before_unverified_contact"
                };
                return (vec![p.positions], reason);
            }

            if let Some(p) = fast_shell::forecast(world, e, frames) {
                return (vec![p], "fast_shell_on_observed_flat_floor");
            }
            let (p, reason) = actors::ground_koopa(e, &occupied, frames);
            let path = p.into_iter().map(|p| (p.x, p.depth)).collect();

            let (path, reason) = walking_koopa::extend_fall(world, e, path, reason, frames);
            (vec![path], reason)
        }
        _ => (vec![vec![]], "projectile_bounce_unmodelled"),
    }
}

// The fireball is sampled after its update and before the player's update.
// Accept cover only when every forecast branch for this enemy intersects it.
// An unknown or interrupted path cannot establish that the shot is gone.

pub(crate) fn projected_shot_interception(
    world: &World<'_>,
    enemy: &Value,
    flight: &[(f64, f64)],
    updates_before_track: usize,
) -> Option<usize> {
    let body = Body::npc(enemy);
    if !body.known || flight.is_empty() {
        return None;
    }
    let (tracks, _) = exact_track(world, enemy, updates_before_track + flight.len());
    let (initial_x, initial_y) = center(enemy, body);
    let mut latest = None;
    for path in tracks {
        let mut path = path.into_iter();
        let mut previous = (initial_x, initial_y);
        if updates_before_track > 0 {
            let (x, y) = path.nth(updates_before_track - 1)?;
            previous = (x + body.cx, y - body.cy);
        }
        let frame = flight.iter().zip(path).position(|(&(sx, sy), (x, y))| {
            let current = (x + body.cx, y - body.cy);
            // Require overlap on both sides of the enemy update. A tangent
            // or an unverified actor update order does not remove the shot.
            let overlap = [previous, current].into_iter().all(|(cx, cy)| {
                wrap(cx, sx).abs() < body.hw + 3. && (cy - sy).abs() < body.hh + 3.
            });
            previous = current;
            overlap
        })?;
        latest = Some(latest.map_or(frame, |last: usize| last.max(frame)));
    }
    latest
}

pub(super) fn assess(
    world: &World<'_>,
    points: &[Point],
    body: Body,
    ordinary: bool,
    commit: usize,
) -> Risk {
    let stomp = super::goomba::StompSurface::detected(world, points);
    assess_with_stomp(world, points, body, ordinary, commit, stomp)
}

pub(super) fn assess_with_stomp(
    world: &World<'_>,
    points: &[Point],
    body: Body,
    ordinary: bool,
    commit: usize,
    stomp: Option<(i64, usize)>,
) -> Risk {
    let horizon = points.len().min(24);
    let mut details = vec![];
    let mut penalty = 0.0;
    let mut immediate = false;
    let first = initial_point(world.motion);
    let mut pit_penalty: f64 = 0.0;
    for (i, p) in points.iter().enumerate() {
        let t = i + 1;
        if p.state.depth > 352.0 {
            pit_penalty = pit_penalty.max(if t <= commit { 600.0 } else { 220.0 });
            immediate |= ordinary && t > world.input_delay && t <= commit;
        } else if !p.state.grounded && p.state.vy < 0.0 && p.state.depth > 288.0 {
            let supported_below = (0..=4).any(|k| {
                known_tile(world, p.state.x, p.state.depth + k as f64 * 16.0) == Some(true)
            });
            if !supported_below {
                pit_penalty = pit_penalty.max(40.0 + (p.state.depth - 288.0).min(64.0) * 1.2);
            }
        }
    }
    penalty += pit_penalty;

    for e in array(&world.decision["observation"]["entities"]) {
        let category = text(&e["category"]);

        // Goomba::damagePlayer returns before its damage path while this
        // behaviour is installed. The actor and its collider can still exist.

        if !matches!(category, "enemy_goomba" | "enemy_koopa" | "player_fireball")
            || (e["entityUpdateStateFound"].as_i64() == Some(1)
                && e["entityUpdateStateRaw"].as_i64() == Some(2))
            || (category == "player_fireball"
                && flag(&e["ownerVerified"])
                && e["owner"].as_u64() == Some(world.player as u64))
        {
            continue;
        }
        let enemy = Body::npc(e);
        let origin = center(e, enemy);
        if wrap(origin.0, world.motion.x).abs() > 220.0
            || (origin.1 - world.motion.depth).abs() > 180.0
        {
            continue;
        }

        // A drop from pipe height can take more than 24 frames. Only extend a
        // flat-ground Goomba track whose support stays known for the whole drop.

        let (tracks, reason, actor_horizon) = {
            let (tracks, reason) = exact_track(world, e, horizon);
            (tracks, reason, horizon)
        };

        let (tracks, reason, actor_horizon) = if category == "enemy_koopa"
            && ordinary
            && body.known
            && enemy.known
            && reason == "horizon"
        {
            landing_koopa_track(world, e, points, body.hw + enemy.hw + 1., horizon).unwrap_or((
                tracks,
                reason,
                actor_horizon,
            ))
        } else {
            (tracks, reason, actor_horizon)
        };

        let (tracks, reason, actor_horizon) = if category == "enemy_goomba"
            && ordinary
            && body.known
            && enemy.known
            && reason == "horizon"
        {
            overhead_goomba::through_fall(world, e, points.len(), actor_horizon).unwrap_or((
                tracks,
                reason,
                actor_horizon,
            ))
        } else {
            (tracks, reason, actor_horizon)
        };
        // A walker can reach us just AFTER the normal 24f horizon.
        // Waiting one more decision can make both braking and stomping
        // impossible. Require actual support for every additional step.

        let (tracks, reason, actor_horizon) = if category == "enemy_goomba"
            && ordinary
            && body.known
            && enemy.known
            && matches!(reason, "side_contact" | "unsupported_state" | "horizon")
            && wrap(origin.0, world.motion.x).abs() <= 104.
            && (origin.1 - world.motion.depth).abs() <= 96.
        {
            let n = points.len().min(42);
            step_turn::paths(world, e, n)
                .map(|p| (p, "visible_stair_reflection", n))
                .unwrap_or((tracks, reason, actor_horizon))
        } else {
            (tracks, reason, actor_horizon)
        };
        let vx = num(&e["vel"]["x"]) / 4096.0;
        let vy = -num(&e["vel"]["y"]) / 4096.0;
        let mut worst: f64 = 0.0;
        let mut first_contact: Option<usize> = None;
        let mut first_reach: Option<usize> = None;
        let mut possible_stomp: Option<usize> = None;
        let actor_horizon = if let Some((_, at)) =
            stomp.filter(|(id, _)| e["actorGuid"] == *id && category == "enemy_goomba")
        {
            possible_stomp = Some(at);
            worst = 3.;
            actor_horizon.min(at - 1)
        } else {
            actor_horizon
        };

        for track in &tracks {
            let mut before_player = &first;
            let mut before_enemy = origin;
            for (i, p) in points.iter().take(actor_horizon).enumerate() {
                let t = i + 1;

                let pc = [body.center(before_player.state), body.center(p.state)];
                if let Some(&(x, depth)) = track.get(i) {
                    let now = (x + enemy.cx, depth - enemy.cy);
                    // The 1px margin can label a descent as a side hit on
                    // the frame immediately before a forecast rebound.
                    // Keep the lateral margin. Only remove vertical padding
                    // above this same walking actor when the exact bodies
                    // remain separate for this whole approach segment.

                    let before_stomp = false;
                    if !before_stomp
                        && swept(
                            pc,
                            [before_enemy, now],
                            (body.hw + enemy.hw + 1.0, body.hh + enemy.hh + 1.0),
                        )
                    {
                        let descending_top = !p.state.grounded
                            && p.state.depth > before_player.state.depth
                            && pc[0].1 + body.hh <= before_enemy.1 - enemy.hh + 1.0
                            && pc[1].1 + body.hh >= now.1 - enemy.hh;
                        if descending_top {
                            possible_stomp = Some(possible_stomp.map_or(t, |old| old.min(t)));
                            worst = worst.max(18.0);
                            // The undisturbed trajectories overlap after a stomp.
                            // That later overlap cannot hit the player from the side.
                        } else {
                            first_contact = Some(first_contact.map_or(t, |old| old.min(t)));
                            let trusted = ordinary && body.known && enemy.known;
                            worst = worst.max(if t <= commit && trusted {
                                360.0
                            } else {
                                105.0 - t as f64 * 1.5
                            });
                            immediate |= trusted && t > world.input_delay && t <= commit;
                        }
                    }
                    before_enemy = now;
                } else {
                    // This is reachability uncertainty, not an invented exact
                    // trajectory after a wall, bounce, hit or actor-state change.
                    let time = t as f64;
                    let (ec, expansion_x, expansion_y) = if category == "player_fireball" {
                        (
                            (origin.0 + vx * time, origin.1 + vy * time),
                            1.0 + time * 0.3,
                            1.0 + time * time * 0.18,
                        )
                    } else {
                        (origin, vx.abs().max(3.0) * time, 4.0 * time)
                    };
                    if swept(
                        pc,
                        [ec; 2],
                        (
                            body.hw + enemy.hw + expansion_x,
                            body.hh + enemy.hh + expansion_y,
                        ),
                    ) {
                        first_reach = Some(first_reach.map_or(t, |old| old.min(t)));
                        worst = worst.max(if t <= commit {
                            if category == "player_fireball" {
                                90.0
                            } else {
                                45.0
                            }
                        } else {
                            22.0
                        });
                    }
                    // Restore the exact v9 fallback when phase evaluation is
                    // disabled, including its one-frame known contact priority.
                    if category == "player_fireball"
                        && t == 1
                        && ordinary
                        && body.known
                        && enemy.known
                        && swept(
                            pc,
                            [origin, (origin.0 + vx, origin.1 + vy)],
                            (body.hw + enemy.hw, body.hh + enemy.hh),
                        )
                    {
                        worst = worst.max(300.0);
                        immediate |= t > world.input_delay;
                    }
                }
                before_player = p;
            }
        }

        let pair_contact = if ordinary && reason == "contact_transition" {
            super::goomba::walking_pair::side_contact(world, e, points, body, enemy)
        } else {
            None
        };

        if let Some(t) = pair_contact {
            worst = worst.max(105.0 - t as f64 * 1.5);
        }
        if worst > 0.0 {
            penalty += worst;
            let detail = json!({"guid":e["actorGuid"],"category":category,"model":reason,
                "exact_frames":tracks.iter().map(Vec::len).min().unwrap_or(0),
                "trajectory_branches":tracks.len(),"npc_position_margin":1.0,
                "collider_observed":enemy.known,"contact_frame":first_contact,
                "reachability_frame":first_reach,"possible_stomp_frame":possible_stomp,"penalty":worst});

            let detail = if let Some(at) = pair_contact {
                let mut detail = detail;
                detail["walking_pair_conditional_side_frame"] = json!(at);
                detail
            } else {
                detail
            };
            details.push(detail);
        }
    }
    let opponent = opponent_risk(world, points, body, commit);
    penalty += opponent.0;
    let detail = json!({"pit_penalty":pit_penalty,"entities":details,
        "opponent":opponent.1,"short_risk_horizon":horizon,
        "delayed_prefix_cannot_be_changed":world.input_delay,"long_opponent_actions_predicted":false});

    Risk {
        penalty,
        immediate,
        detail,
    }
}

fn opponent_risk(world: &World<'_>, points: &[Point], body: Body, commit: usize) -> (f64, Value) {
    if !flag(&world.other["found"]) || flag(&world.other["dead"]) {
        return (0.0, json!({"alive":false}));
    }

    let (enemy, shape) = opponent_body(world.other, world.other_raw);
    let origin = center(world.other, enemy);
    let vx = num(&world.other["vel"]["x"]) / 4096.0;
    let vy = -num(&world.other["vel"]["y"]) / 4096.0;
    let grounded = flag(&world.other["contact"]["tileGround"]);
    let nominal = super::opponent::forecast(world, points.len().min(24));
    let contact = super::contact::assess(world, points, body, enemy, &nominal);
    let factor = if flag(&world.other["visual"]["starInvincible"]) {
        1.5
    } else {
        1.0
    };
    let first = initial_point(world.motion);
    let mut previous = &first;
    let mut worst: f64 = 0.0;
    let mut nominal_contact = None;
    let mut reachable = None;
    let stationary_until = { None };

    let mut recovery = grounded_rival::Window::observed(world);
    // This event comes from the player's physical forecast. It requires an
    // observed recovery clock and a descending, overlapping body before the
    // rival regains control. A preceding side impact invalidates that case.
    let locked_stomp = {
        // A projected bounce against a stationary victim can occur just past
        // the ordinary danger horizon. Their observed lock still bounds it,
        // and any intervening side impact invalidates that approach.
        points
            .iter()
            .take(stationary_until.unwrap_or(24).max(24))
            .take_while(|p| {
                !matches!(
                    p.contact,
                    Some("ground_player_bump" | "air_player_side_rebound" | "incoming_fire_hit")
                )
            })
            .position(|p| p.contact == Some("locked_player_stomp"))
            .map(|i| i + 1)
    };
    for (i, p) in points.iter().take(24).enumerate() {
        let t = i + 1;
        let time = t as f64;
        let pc = [body.center(previous.state), body.center(p.state)];

        if let Some(window) = &mut recovery {
            if window.contacts_disabled(t) {
                previous = p;
                continue;
            }
            if t <= window.still_through {
                // Keep the short interval between the two protection clocks
                // open. The grounded rival cannot approach on these updates.
                if !swept(
                    pc,
                    [origin; 2],
                    (body.hw + enemy.hw + 1., body.hh + enemy.hh + 1.),
                ) {
                    previous = p;
                    continue;
                }
                // A physical encounter here can interrupt the measured clip.
                // Future protection is no longer implied by its old clock.
                recovery = None;
                nominal_contact.get_or_insert(t);
                worst = worst.max(if t <= commit { 95.0 } else { 45.0 });
                previous = p;
                continue;
            }
        }
        let interval = nominal.interval(i, enemy, origin, (vx, if grounded { 0.0 } else { vy }));
        if swept(
            pc,
            interval,
            (body.hw + enemy.hw + 1.0, body.hh + enemy.hh + 1.0),
        ) {
            nominal_contact.get_or_insert(t);
            // After the predicted bounce our ordinary uncertainty applies
            // again. Projectile, falling and walking-enemy costs are separate.
            let still_above = stationary_until.is_some_and(|end| t <= end)
                && !p.state.grounded
                && pc
                    .iter()
                    .all(|(_, y)| y + body.hh <= origin.1 - enemy.hh + 1.);
            if !locked_stomp.is_some_and(|frame| t <= frame || still_above) {
                worst = worst.max(if t <= commit { 95.0 } else { 45.0 });
            }
        } else if swept(
            pc,
            [origin; 2],
            (
                body.hw + enemy.hw + 4.0 * time,
                body.hh + enemy.hh + 4.5 * time,
            ),
        ) {
            reachable.get_or_insert(t);
            // This envelope permits movement in both directions at once.
            // Near the forecast boundary a one-frame shift can otherwise
            // switch the full penalty on and off at successive decisions.
            let cost = if t <= commit { 32.0 } else { 12.0 };
            worst = worst.max(cost);
        }
        previous = p;
    }

    let mut detail = json!({"alive":true,"nominal_contact_frame":nominal_contact,
        "reachability_frame":reachable,"penalty":worst*factor,"hard_veto":false,
        "nominal_model":"applied_input_physics_prefix_then_legacy_linear",
        "nominal_assumption":"current_applied_ram_input_held_constant",
        "input_source":if world.player == 0 {"observation.labels.player1.held"} else {"observation.labels.player0.held"},
        "observed_held":nominal.held,"physics_frames":nominal.points.len(),
        "physics_end_reason":nominal.reason,
        "fallback_frames":points.len().min(24).saturating_sub(nominal.points.len()),
        "fallback_model":"legacy_linear_with_reachability_uncertainty",
        "conditional_contact":contact});
    if let Some(frame) = locked_stomp {
        detail["locked_rival_stomp_frame"] = json!(frame);
    }

    if let Some(shape) = shape {
        detail["body"] = shape;
    }
    (worst * factor, detail)
}
