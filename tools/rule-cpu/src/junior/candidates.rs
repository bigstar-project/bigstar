//! Stateless, bounded movement proposals. Safety and utility are evaluated once
//! by the shared evaluator; generating a proposal never commits controller state.
use crate::junior::types::{Candidate, Goal, GoalKind, World};
use crate::junior::{
    observation::{array, buttons, flag, int, wrap},
    physics::Motion,
};
use serde_json::Value;

const RUN: i64 = 2048;
const JUMP: i64 = 2;
const MAX_CANDIDATES: usize = 96;
pub(crate) const EVEN_SCORE_RETREAT_VALUE: f64 = 20.0;
mod drop_rendezvous;
mod falling_star;

pub(crate) use falling_star::prefer_supported_drop;
mod landing;
mod over_spawn_pipe;
mod runup;
mod shooting;

pub(crate) use shooting::{is_pulse_variant, pulse_variants};

pub(crate) fn position(value: &Value) -> Option<(f64, f64)> {
    let x = value["pos"]["x"].as_f64()? / 4096.0;
    let depth = -value["pos"]["y"].as_f64()? / 4096.0;
    (x.is_finite() && depth.is_finite()).then_some((x, depth))
}

fn velocity(value: &Value) -> (f64, f64) {
    let finite = |axis: &str| {
        value["vel"][axis]
            .as_f64()
            .filter(|v| v.is_finite())
            .unwrap_or(0.0)
            / 4096.0
    };
    (finite("x"), -finite("y"))
}

fn sign(value: f64) -> i64 {
    if value > 1.0 {
        1
    } else if value < -1.0 {
        -1
    } else {
        0
    }
}

pub(crate) fn entity_goal(
    entity: &Value,
    kind: GoalKind,
    value: f64,
    fallback: &str,
) -> Option<Goal> {
    let (x, depth) = position(entity)?;
    let (vx, vy) = velocity(entity);
    let id = entity["actorGuid"].as_i64().map_or_else(
        || format!("{fallback}:{x:.3}:{depth:.3}"),
        |guid| format!("entity:{guid}"),
    );
    Some(Goal {
        id,
        kind,
        x,
        depth,
        vx,
        vy,
        value,
        waypoint: None,
        waypoint_jump: false,
    })
}

fn distance(world: &World<'_>, goal: &Goal) -> f64 {
    wrap(goal.x, world.motion.x).abs() + 1.5 * (goal.depth - world.motion.depth).abs()
}

fn closest(world: &World<'_>, mut goals: Vec<Goal>, count: usize) -> Vec<Goal> {
    goals.sort_by(|a, b| {
        distance(world, a)
            .total_cmp(&distance(world, b))
            .then(a.id.cmp(&b.id))
    });
    goals.dedup_by(|a, b| a.id == b.id);
    goals.truncate(count);
    goals
}

fn equipment(entity: &Value, player: usize) -> bool {
    if entity["objectId"].as_i64() != Some(31) {
        return false;
    }
    // The actor can outlive collection by one sample. In the US build
    // +0x0e still reports a live actor, but +0x0f already marks its removal.
    // Stop refreshing this id even if the recipient's form hasn't changed.

    if let Some(kind) = entity["itemKindRaw"].as_i64() {
        return matches!(kind, 0 | 1);
    }
    let observed = entity["kindByPlayer"].get(player);
    observed
        .is_some_and(|kind| int(&kind["confidence"]) >= 2 && matches!(int(&kind["kind"]), 1 | 2))
        || matches!(entity["settings"].as_i64(), Some(0x80000 | 0x90000))
}

// Picking up a flower as Blue Shell returns it to the reserve without
// equipping Fire. Avoid valuing a duplicate above a visible star. Keep
// routes to contested items for denying the other player an upgrade.

fn equipment_value(world: &World<'_>, entity: &Value) -> f64 {
    // The small rival is already at this distant box mushroom. A Super
    // player can gain a spare there but needs a flower to gain firepower.

    if crate::junior::evaluation::falling_blue_shell::obstructs_spare_flower(world, entity) {
        return 0.;
    }

    // A second Fire Flower cannot improve either known equipment slot.
    // Keep the goal and its source-box relationship; unknown slots and other
    // items retain their existing value. Denying an opponent is not self gain.
    if world.raw["currentPowerupRaw"].as_i64() == Some(2)
        && world.raw["inventoryPowerupRaw"].as_i64() == Some(2)
        && entity["itemKindRaw"].as_i64() == Some(1)
    {
        return 0.0;
    }
    match world.form {
        0 => 115.0,
        1 => 90.0,
        _ => 50.0,
    }
}

fn has_full_fire(world: &World<'_>) -> bool {
    [
        "currentPowerupRaw",
        "requestedPowerupRaw",
        "inventoryPowerupRaw",
    ]
    .iter()
    .all(|key| world.raw[*key].as_i64() == Some(2))
}

fn box_value(world: &World<'_>, x: f64) -> f64 {
    // A second flower cannot improve either occupied Fire slot. Keep the
    // movement proposals (and contested boxes) available for other purposes.
    if has_full_fire(world)
        && flag(&world.other["found"])
        && world.other["pos"]["x"]
            .as_i64()
            .is_some_and(|raw_x| wrap(raw_x as f64 / 4096., x).abs() > 160.)
    {
        return 0.;
    }
    match world.form {
        0 => 85.,
        1 => 65.,
        _ => 25.,
    }
}

fn routed(world: &World<'_>, mut goal: Goal) -> Goal {
    let under = goal.kind == GoalKind::Box;
    let route_depth = goal.depth + if under { 56.0 } else { 0.0 };
    if let Some(waypoint) = crate::junior::star_routes::route(
        world,
        &goal,
        (world.motion.x, world.motion.depth),
        (goal.x, route_depth),
        under,
    ) {
        goal.waypoint = Some((waypoint.x, waypoint.depth));
        goal.waypoint_jump = waypoint.jump;
    }
    goal
}

pub(crate) fn goals(world: &World<'_>) -> Vec<Goal> {
    let obs = &world.decision["observation"];
    let mut result = Vec::new();
    let natural = &obs["targets"]["bigStarActor"];
    if flag(&natural["found"]) {
        if let Some(goal) = entity_goal(natural, GoalKind::NaturalStar, 100.0, "natural_star") {
            result.push(goal);
        }
    }
    let mut dropped = Vec::new();
    let mut items = Vec::new();
    for entity in array(&obs["entities"]) {
        if entity["category"].as_str() == Some("dropped_star_item")
            || (entity["objectId"].as_i64() == Some(34)
                && matches!(int(&entity["settings"]) & 0x7fff_ffff, 0x2102 | 0x3102 | 3))
        {
            // The high byte at actor+0x0f is the destroy flag. On the award
            // frame the actor can still be enumerated with lifecycle 1, but
            // its star is already in a player's score.

            if let Some(goal) = entity_goal(entity, GoalKind::DroppedStar, 110.0, "dropped_star") {
                let goal = drop_rendezvous::approach(world, entity, goal);
                dropped.push(goal);
            }
        }
        if equipment(entity, world.player) {
            let value = equipment_value(world, entity);
            if let Some(goal) = entity_goal(entity, GoalKind::Equipment, value, "equipment") {
                items.push(goal);
            }
        }
    }
    result.extend(closest(world, dropped, 2));
    // A visible item is a separate goal, with its own actor identity. Do not
    // pretend it has already been acquired or mutate an old box retry timer.
    let mut boxes = Vec::new();
    for &(tx, ty) in &world.navigator.boxes {
        if !world
            .navigator
            .box_active
            .get(&(tx, ty))
            .copied()
            .unwrap_or(false)
        {
            continue;
        }
        let x = (tx * 16 + 8) as f64;
        let depth = (ty * 16 + 8) as f64;
        // A source box with its emerging item is represented by the item goal.
        // This is an observable identity relationship, not a timed cooldown.
        if items.iter().any(|item| {
            wrap(item.x, x).abs() < 20.0 && (-48.0..=16.0).contains(&(item.depth - depth))
        }) {
            continue;
        }
        boxes.push(Goal {
            id: format!("box:{tx}:{ty}"),
            kind: GoalKind::Box,
            x,
            depth,
            vx: 0.0,
            vy: 0.0,
            value: box_value(world, x),
            waypoint: None,
            waypoint_jump: false,
        });
    }
    // In the opportunity-cost comparison, leave this actor on the stage and
    // keep its source box occupied. Only an intentional detour for it is removed.

    result.extend(closest(world, items, 2));
    // The box is still solid terrain, and an item already out of it has its
    // own goal. This trial changes only the choice to travel to an unopened box.
    let racing_while_mega = false;
    if !racing_while_mega {
        result.extend(closest(world, boxes, 2));
    }

    result.into_iter().map(|goal| routed(world, goal)).collect()
}

fn push(
    result: &mut Vec<Candidate>,
    world: &World<'_>,
    goal: &Goal,
    name: &str,
    inputs: Vec<i64>,
    reason: String,
) {
    if inputs.is_empty() || result.len() >= MAX_CANDIDATES {
        return;
    }
    // Identical commands for the same goal add no action choice. Different
    // goals retain identical commands so the evaluator can value each purpose.
    if result
        .iter()
        .any(|c| c.goal.id == goal.id && c.inputs == inputs)
    {
        return;
    }
    debug_assert!(inputs
        .iter()
        .take(world.step)
        .all(|held| *held == inputs[0]));
    result.push(Candidate {
        id: format!("{}:{name}", goal.id),
        goal: goal.clone(),
        inputs,
        reason,
    });
}

fn held_column(world: &World<'_>, direction: i64, jump_frames: usize) -> Vec<i64> {
    let release = if world.motion.grounded && world.previous & 3 != 0 && jump_frames != 0 {
        world.step
    } else {
        0
    };
    let jump_end = release + jump_frames.div_ceil(world.step) * world.step;
    (0..world.horizon)
        .map(|t| {
            buttons(direction)
                | RUN
                | if t >= release && t < jump_end {
                    JUMP
                } else {
                    0
                }
        })
        .collect()
}

struct Guidance {
    target: (f64, f64),
    pickup_landing: Option<(Goal, (f64, f64))>,
    jump_at: Option<usize>,
    jump_hold: usize,
    vertical_for: usize,
    prefix: Vec<i64>,
}

pub(crate) fn steering(state: Motion, x: f64, step: usize) -> i64 {
    let dx = wrap(x, state.x);
    let speed = state.vx.abs();
    if dx.abs() < 2.0 && speed < 0.12 {
        return 0;
    }
    let velocity_sign = if state.vx > 0.0 { 1 } else { -1 };
    let deceleration = if state.grounded && speed >= 2.5 {
        0.09375
    } else if state.grounded {
        0.1875
    } else {
        0.0703125
    };
    let turning = if state.grounded { 3.0 * speed } else { 0.0 };
    let stop = speed * speed / (2.0 * deceleration) + turning + step as f64 * speed * 0.5;
    if speed > 0.12 && (dx.abs() < 2.0 || (dx * state.vx > 0.0 && dx.abs() <= stop)) {
        -velocity_sign
    } else {
        sign(dx)
    }
}

/// Build one finite column by observing its own predicted motion at the same
/// cadence as real decisions. This is proposal generation, not a second runtime
/// controller: no state escapes this function and safety can reject the result.
fn guided_column(world: &World<'_>, guidance: Guidance) -> Vec<i64> {
    let (pending, _) = crate::junior::self_forecast::forecast(world, &world.pending_inputs);
    let mut state = pending.last().map_or(world.motion, |p| p.state);
    let previous = world
        .pending_inputs
        .last()
        .copied()
        .unwrap_or(world.previous);
    let mut passed_pickup = guidance.pickup_landing.as_ref().is_some_and(|(goal, _)| {
        crate::junior::evaluation::potential_pickup_frame(world, goal, &pending).is_some()
    });
    let current_anchor = guidance.pickup_landing.as_ref().is_some_and(|(goal, _)| {
        crate::junior::evaluation::pickup_uses_current_anchor(world, goal)
    });
    let jump_at = guidance.jump_at.map(|t| {
        let release = if t == 0 && state.grounded && previous & 3 != 0 {
            world.step
        } else {
            0
        };
        t.max(release).div_ceil(world.step) * world.step
    });
    let hold = guidance.jump_hold.div_ceil(world.step) * world.step;
    let mut inputs = Vec::with_capacity(world.horizon);
    while inputs.len() < world.horizon {
        let t = inputs.len();
        let vertical = jump_at.is_some_and(|j| t >= j && t < j + guidance.vertical_for);
        let direction = if vertical {
            0
        } else if let Some((goal, landing)) = &guidance.pickup_landing {
            if passed_pickup {
                steering(state, landing.0, world.step)
            } else {
                // Passage has no braking at a potentially unsupported item point.
                let time = if current_anchor {
                    0.0
                } else {
                    (world.pending_inputs.len() + t) as f64
                };
                sign(wrap(goal.x + goal.vx * time, state.x))
            }
        } else {
            steering(state, guidance.target.0, world.step)
        };
        let jumping = jump_at.is_some_and(|j| t >= j && t < j + hold);
        let held = guidance
            .prefix
            .get(t)
            .copied()
            .unwrap_or(buttons(direction) | RUN | if jumping { JUMP } else { 0 });
        let length = world.step.min(world.horizon - t);
        let chunk = vec![held; length];
        inputs.extend(&chunk);
        if inputs.len() == world.horizon {
            break;
        }
        // Re-evaluate the full applied prefix from the observed state. Skid
        // phase is internal to the forecaster, not carried by Motion, so
        // restarting it at every cadence would silently change the model.
        let mut applied = world.pending_inputs.clone();
        applied.extend(&inputs);
        let (points, _) = crate::junior::self_forecast::forecast(world, &applied);
        if points.len() != applied.len() {
            // Do not fabricate physics after an unsupported transition. The
            // evaluator sees the same truncated trajectory and uncertainty.
            inputs.resize(world.horizon, held);
            break;
        }
        state = points.last().expect("nonempty step").state;
        if !passed_pickup {
            if let Some((goal, _)) = &guidance.pickup_landing {
                passed_pickup =
                    crate::junior::evaluation::potential_pickup_frame(world, goal, &points)
                        .is_some();
            }
        }
    }
    inputs
}

fn movement(result: &mut Vec<Candidate>, world: &World<'_>, goal: &Goal) {
    let target = goal.waypoint.unwrap_or((goal.x, goal.depth));

    // This trial does not widen ordinary ground movement. Use the same exact
    // observed rectangle and expiry contract as the forecast, at the current
    // state only. Jump remains a proposal, selected by the unchanged evaluator.
    let pipe_route_jump = false;
    let can_ascent = target.1 <= world.motion.depth + 24.0 || pipe_route_jump;
    for (name, jump_at, hold) in [
        ("stage_dash", None, 0),
        ("stage_jump_short", Some(0), 18),
        ("stage_jump_long", Some(0), 36),
    ] {
        if jump_at.is_some() && !can_ascent {
            continue;
        }
        let inputs = guided_column(
            world,
            Guidance {
                target,
                pickup_landing: None,
                jump_at,
                jump_hold: hold,
                vertical_for: 0,
                prefix: vec![],
            },
        );
        push(
            result,
            world,
            goal,
            name,
            inputs,
            format!(
                "approach real route stage ({:.1},{:.1}) and brake near arrival",
                target.0, target.1
            ),
        );
    }

    if matches!(
        goal.kind,
        GoalKind::NaturalStar | GoalKind::DroppedStar | GoalKind::Equipment
    ) && wrap(goal.x, world.motion.x).abs() <= 144.0
        && (-24.0..=104.0).contains(&(world.motion.depth - goal.depth))
    {
        for (side, x, depth) in landing::support_points(world, (goal.x, goal.depth)) {
            for (name, runup) in [("point_jump", 0), ("point_runup_jump", world.step)] {
                let inputs = guided_column(
                    world,
                    Guidance {
                        target: (goal.x, goal.depth),
                        pickup_landing: Some((goal.clone(), (x, depth))),
                        jump_at: Some(runup),
                        jump_hold: 36,
                        vertical_for: 0,
                        prefix: vec![],
                    },
                );
                push(result, world, goal, &format!("{name}_land_{side}"), inputs,
                    format!("pickup passage, runup={runup}, then support ({x:.1},{depth:.1}); contact is only potential"));
            }
        }
    }

    let toward = sign(wrap(target.0, world.motion.x));
    let obstacle = world.motion.grounded
        && toward != 0
        && [4.0, 12.0].iter().any(|h| {
            world
                .navigator
                .occupied(world.motion.x + toward as f64 * 9.0, world.motion.depth - h)
        });
    if obstacle {
        for (name, away, vertical) in [
            ("vertical_then_stage", false, world.step * 2),
            ("retreat_then_stage", true, world.step),
        ] {
            let prefix = if away {
                vec![buttons(-toward) | RUN; world.step]
            } else {
                vec![]
            };
            let inputs = guided_column(
                world,
                Guidance {
                    target,
                    pickup_landing: None,
                    jump_at: Some(prefix.len()),
                    jump_hold: 36,
                    vertical_for: vertical,
                    prefix,
                },
            );
            push(
                result,
                world,
                goal,
                name,
                inputs,
                "clear the adjacent wall vertically before steering toward the next support".into(),
            );
        }
    }
    if goal.kind == GoalKind::Box {
        box_contact(result, world, goal);
    }
}

fn box_contact(result: &mut Vec<Candidate>, world: &World<'_>, goal: &Goal) {
    let dx = wrap(goal.x, world.motion.x);
    let height = if world.form == 0 { 16.0 } else { 27.0 };
    if !world.motion.grounded || dx.abs() > 72.0 || world.motion.depth - height <= goal.depth + 8.0
    {
        return;
    }
    // Two short geometric proposals, not a presumed successful box hit.
    // The common predictor will inspect ceiling contact at the box underside.
    let approach = (dx.abs() / world.motion.vx.abs().max(1.5)).ceil() as usize;
    let approach = approach.div_ceil(world.step) * world.step;
    for (name, runup) in [("box_direct", 0), ("box_align", approach.min(30))] {
        let runup = runup.div_ceil(world.step) * world.step;
        let inputs = guided_column(
            world,
            Guidance {
                target: (goal.x, goal.depth + 56.0),
                pickup_landing: None,
                jump_at: Some(runup),
                jump_hold: 24,
                vertical_for: 0,
                prefix: vec![],
            },
        );
        push(
            result,
            world,
            goal,
            name,
            inputs,
            format!("approach box underside after {runup} frames; then hold jump"),
        );
    }
}

fn support_edges(world: &World<'_>, goal: &Goal) -> Option<(f64, f64, f64)> {
    let rise = world.motion.depth - goal.depth;
    if !world.motion.grounded || !(24.0..=96.0).contains(&rise) || distance(world, goal) > 210.0 {
        return None;
    }
    let row = ((goal.depth + 1.0) / 16.0).floor();
    let tile = (goal.x / 16.0).floor();
    if !world
        .navigator
        .occupied(tile * 16.0 + 8.0, row * 16.0 + 1.0)
    {
        return None;
    }
    let mut left = tile;
    let mut right = tile;
    for _ in 0..8 {
        if !world
            .navigator
            .occupied((left - 1.0) * 16.0 + 8.0, row * 16.0 + 1.0)
        {
            break;
        }
        left -= 1.0;
    }
    for _ in 0..8 {
        if !world
            .navigator
            .occupied((right + 1.0) * 16.0 + 8.0, row * 16.0 + 1.0)
        {
            break;
        }
        right += 1.0;
    }
    Some((left * 16.0 - 10.0, (right + 1.0) * 16.0 + 10.0, row * 16.0))
}

fn side_ascent(result: &mut Vec<Candidate>, world: &World<'_>, goal: &Goal) {
    let Some((left, right, support)) = support_edges(world, goal) else {
        return;
    };
    for (side, edge) in [(-1, left), (1, right)] {
        let takeoff = world.motion.x + wrap(edge, world.motion.x);
        let outward = buttons(side) | RUN;
        let mut submitted = world.pending_inputs.clone();
        submitted.extend(std::iter::repeat_n(outward, world.horizon));
        let (points, _) = crate::junior::self_forecast::forecast(world, &submitted);
        let initial_outside = (world.motion.x - takeoff) * side as f64 >= 0.0;
        let crossing = if initial_outside {
            Some(0)
        } else {
            points
                .iter()
                .enumerate()
                .find(|(_, p)| p.state.grounded && (p.state.x - takeoff) * side as f64 >= 0.0)
                .map(|(i, _)| (i + 1).saturating_sub(world.pending_inputs.len()))
        };
        let Some(crossing) = crossing else {
            continue;
        };
        let coast = crossing.div_ceil(world.step) * world.step;
        if coast + 24 > world.horizon {
            continue;
        }
        // Three phase templates per side, derived from the observed edge and
        // speed. No search over every button or independent hazard veto.
        for (variant, extra, brake, hold) in [
            (0, 0, 0, 24),
            (1, world.step, 0, 30),
            (2, 0, world.step, 24),
        ] {
            let coast = coast + extra;
            let launch = coast + brake;
            if launch + 18 > world.horizon {
                continue;
            }
            let mut prefix = vec![outward; coast];
            prefix.extend(std::iter::repeat_n(buttons(-side) | RUN, brake));
            let inputs = guided_column(
                world,
                Guidance {
                    target: (goal.x, support),
                    pickup_landing: None,
                    jump_at: Some(launch),
                    jump_hold: hold,
                    vertical_for: 0,
                    prefix,
                },
            );
            push(result, world, goal, &format!("side_{side}_{variant}"), inputs,
                format!("leave ceiling at x={takeoff:.1}, coast={coast}, brake={brake}, jump={hold}; return to support={support:.1}"));
        }
    }
}

fn tactical_goal(world: &World<'_>, id: &str, kind: GoalKind, x: f64, value: f64) -> Goal {
    Goal {
        id: id.into(),
        kind,
        x,
        depth: world.motion.depth,
        vx: 0.0,
        vy: 0.0,
        value,
        waypoint: None,
        waypoint_jump: false,
    }
}

pub(crate) fn nearby_opposing_shot(world: &World<'_>) -> bool {
    // A distant rival can still have a shot on screen. Keep evasive alternatives
    // in that case, including when the local fireball owner is uncertain.
    array(&world.decision["observation"]["entities"])
        .iter()
        .any(|e| {
            e["category"] == "player_fireball"
                && !(e["entityUpdateStateFound"] == 1 && e["entityUpdateStateRaw"] == 2)
                && !(flag(&e["ownerVerified"]) && e["owner"].as_u64() == Some(world.player as u64))
                && position(e).is_some_and(|(x, y)| {
                    wrap(x, world.motion.x).abs() <= 112. && (y - world.motion.depth).abs() <= 80.
                })
        })
}

/// Generate at most 112 proposals (96 existing + 16 appended runup proposals).
/// The first decision-step is one held command;
/// future phase changes are suggestions that are re-evaluated before execution.
pub fn generate(world: &World<'_>) -> Vec<Candidate> {
    if world.step == 0 || world.horizon == 0 {
        return Vec::new();
    }
    let goals = goals(world);
    let mut result = Vec::new();
    for goal in &goals {
        movement(&mut result, world, goal);
    }

    if flag(&world.other["found"]) && !flag(&world.other["dead"]) {
        if let Some(mut attack) = entity_goal(
            world.other,
            GoalKind::Attack,
            35.0 + 4.0 * world.other_stars.min(10) as f64,
            "opponent",
        ) {
            attack.id = format!("opponent:{}", world.player ^ 1);

            let rival_x = attack.x;
            let attack = routed(world, attack);
            movement(&mut result, world, &attack);
            if world.form == 2 {
                let direction = sign(wrap(attack.x, world.motion.x));
                let release = if world.previous & RUN != 0 {
                    world.step
                } else {
                    0
                };
                let inputs = (0..world.horizon)
                    .map(|t| buttons(direction) | if t < release { 0 } else { RUN })
                    .collect();
                push(&mut result, world, &attack, "fire_edge", inputs,
                        "release run for one decision if needed, then press to propose a shot while approaching".into());
            }
            let away = if wrap(rival_x, world.motion.x) >= 0.0 {
                -1
            } else {
                1
            };
            let retreat = tactical_goal(
                world,
                "retreat",
                GoalKind::Retreat,
                world.motion.x + away as f64 * 112.0,
                EVEN_SCORE_RETREAT_VALUE + 5.0 * (world.stars - world.other_stars).max(0) as f64,
            );
            movement(&mut result, world, &routed(world, retreat));
        }
    }

    landing::independent(&mut result, world);

    let hold = tactical_goal(world, "hold", GoalKind::Hold, world.motion.x, 0.0);
    push(
        &mut result,
        world,
        &hold,
        "release",
        vec![0; world.horizon],
        "release controls and retain position if momentum permits".into(),
    );
    for side in [-1, 1] {
        let patrol = tactical_goal(
            world,
            &format!("patrol:{side}"),
            GoalKind::Patrol,
            world.motion.x + side as f64 * 96.0,
            5.0,
        );
        push(
            &mut result,
            world,
            &patrol,
            "dash",
            held_column(world, side, 0),
            "short dash for movement when valuable goals are absent".into(),
        );
        push(
            &mut result,
            world,
            &patrol,
            "jump",
            held_column(world, side, 30),
            "jumping movement alternative, subject to common safety evaluation".into(),
        );
    }
    // Reserve ordinary/tactical alternatives first. Up to two nearby elevated
    // goals add six structured ascent columns each, below the global cap.

    let pipe_routes = over_spawn_pipe::routes(world, &goals);
    let elevated: Vec<_> = goals
        .into_iter()
        .filter(|g| g.kind != GoalKind::Box && support_edges(world, g).is_some())
        .collect();
    for goal in closest(world, elevated, 2) {
        side_ascent(&mut result, world, &goal);
    }
    // Append in a separate budget: new movement options cannot evict an
    // existing ordinary, tactical, landing, or side-ascent proposal.
    runup::append(&mut result, world);

    result.extend(pipe_routes);
    result
}
