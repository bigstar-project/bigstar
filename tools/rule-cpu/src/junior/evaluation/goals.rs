use super::{
    geometry::{swept, Body},
    initial_point, ordinary_state, pickup, remaining, terminal_support,
};
use crate::junior::types::{Candidate, Goal, GoalKind, World};
use crate::junior::{actors, observation::*, physics::Point};
use serde_json::{json, Value};

// A saved-state research override only. The production expression remains
// exactly world.horizon.max(1), including when this crate has no test harness.
fn discount_horizon(world: &World<'_>) -> f64 {
    world.horizon.max(1) as f64
}

pub(super) struct GoalAssessment {
    pub utility: f64,
    pub detail: Value,
}

#[derive(Clone, Copy)]
struct TargetPoint {
    x: f64,
    depth: f64,
    collectable: bool,
    confidence: f64,
}

const UNSUPPORTED_CURRENT_ANCHOR: &str = "unsupported_item_current_anchor";

pub(super) fn uses_current_anchor(world: &World<'_>, goal: &Goal) -> bool {
    track(world, goal, 1).1 == UNSUPPORTED_CURRENT_ANCHOR
}

pub(super) fn actor<'a>(world: &'a World<'_>, id: &str) -> Option<&'a Value> {
    let wanted = id.strip_prefix("entity:")?;
    array(&world.decision["observation"]["entities"])
        .iter()
        .find(|e| match e["actorGuid"].as_u64() {
            Some(guid) => wanted.parse::<u64>() == Ok(guid),
            None => e["actorGuid"].as_str() == Some(wanted),
        })
}

fn track(world: &World<'_>, g: &Goal, frames: usize) -> (Vec<TargetPoint>, &'static str) {
    if g.kind == GoalKind::Attack {
        // Their observed velocity is not a 72-frame commitment. Short contact
        // reachability remains separate from this current-position route anchor.
        return (
            (0..frames)
                .map(|_| TargetPoint {
                    x: g.x,
                    depth: g.depth,
                    collectable: false,
                    confidence: 1.0,
                })
                .collect(),
            "current_opponent_position_route_anchor",
        );
    }
    let unmodelled_item = matches!(g.kind, GoalKind::Equipment | GoalKind::DroppedStar)
        || (g.kind == GoalKind::NaturalStar && (g.vx != 0.0 || g.vy != 0.0));
    let mut out: Vec<_> = (1..=frames)
        .map(|t| TargetPoint {
            x: g.x
                + if unmodelled_item {
                    0.0
                } else {
                    g.vx * t as f64
                },
            depth: g.depth
                + if unmodelled_item {
                    0.0
                } else {
                    g.vy * t as f64
                },
            collectable: !unmodelled_item,
            confidence: if g.kind == GoalKind::NaturalStar && g.vx == 0.0 && g.vy == 0.0 {
                1.0
            } else {
                0.35
            },
        })
        .collect();
    let Some(e) = actor(world, &g.id) else {
        if g.kind == GoalKind::DroppedStar && g.id.starts_with("drop-") {
            return (out, "dropped_star_approach_on_support");
        }
        return (
            out,
            if unmodelled_item {
                UNSUPPORTED_CURRENT_ANCHOR
            } else {
                "observed_goal_linear_assumption"
            },
        );
    };
    if g.kind == GoalKind::NaturalStar && g.vx == 0.0 && g.vy == 0.0 {
        return (out, "stationary_natural_star_point");
    }
    if g.kind != GoalKind::Equipment {
        return (out, UNSUPPORTED_CURRENT_ANCHOR);
    }

    let occupied = |x, y| world.navigator.occupied(x, y);
    let (prediction, model) = if let Some(p) = actors::falling_flower(e, &occupied, frames) {
        (Some(p), "known_falling_flower")
    } else {
        (
            actors::emerging(e, &occupied, frames),
            "known_emerging_mushroom",
        )
    };
    let Some(prediction) = prediction else {
        return (out, UNSUPPORTED_CURRENT_ANCHOR);
    };
    for (p, target) in prediction.iter().zip(&mut out) {
        *target = TargetPoint {
            x: p.x,
            depth: p.depth,
            collectable: p.collectable,
            confidence: 0.9,
        };
    }
    if let Some(last) = prediction.last() {
        // Falling-flower returns at known support. Extending that stationary
        // endpoint is conditional on no other player collecting/knocking it.
        if last.phase == "landed" {
            for target in out.iter_mut().skip(prediction.len()) {
                *target = TargetPoint {
                    x: last.x,
                    depth: last.depth,
                    collectable: true,
                    confidence: 0.8,
                };
            }
        }
    }
    (out, model)
}

fn distance(x: f64, y: f64, tx: f64, ty: f64) -> f64 {
    wrap(x, tx).hypot((y - ty) * 1.15)
}

fn potential_on_track(
    world: &World<'_>,
    goal: &Goal,
    points: &[Point],
    body: Body,
    targets: &[TargetPoint],
    shape: pickup::Shape,
) -> Option<(usize, f64)> {
    if !body.known
        || !matches!(
            goal.kind,
            GoalKind::NaturalStar | GoalKind::DroppedStar | GoalKind::Equipment
        )
    {
        return None;
    }
    let first = initial_point(world.motion);
    let mut before = &first;
    let mut target_before = (goal.x + shape.cx, goal.depth - shape.cy);
    for (i, (p, target)) in points.iter().zip(targets).enumerate() {
        let now = (target.x + shape.cx, target.depth - shape.cy);
        if target.collectable
            && swept(
                [body.center(before.state), body.center(p.state)],
                [target_before, now],
                (body.hw + shape.hw, body.hh + shape.hh),
            )
        {
            return Some((
                i + 1,
                target.confidence * (1.0 - 0.15 * (i + 1) as f64 / discount_horizon(world)),
            ));
        }
        before = p;
        target_before = now;
    }
    None
}

pub(super) fn potential(world: &World<'_>, goal: &Goal, points: &[Point]) -> Option<(usize, f64)> {
    let body = Body::player(world.me, world.form);
    let (targets, _) = track(world, goal, points.len());
    potential_on_track(
        world,
        goal,
        points,
        body,
        &targets,
        pickup::shape(world, goal),
    )
}

pub(super) fn handoff(world: &World<'_>, points: &[Point], body: Body, contact: usize) -> bool {
    let support = terminal_support(world, points, body);
    body.known
        && ordinary_state(world)
        && points.len() == world.horizon
        && points.len() >= contact.saturating_add(world.step)
        && flag(&support.detail["full_next_step_footprint"])
        && flag(&support.detail["stable_last_step"])
}

pub(super) fn assess(
    world: &World<'_>,
    candidate: &Candidate,
    points: &[Point],
    body: Body,
    height: f64,
) -> GoalAssessment {
    let g = &candidate.goal;
    let value = if g.value.is_finite() {
        g.value.clamp(0.0, 200.0)
    } else {
        0.0
    };
    let horizon = world.horizon.clamp(1, 96);
    let (targets, model) = track(world, g, horizon);
    let pickup = pickup::shape(world, g);
    let start_center = body.center(world.motion);
    let initial_distance = distance(start_center.0, start_center.1, g.x, g.depth);
    let mut minimum_distance = initial_distance;
    let potential = potential_on_track(world, g, points, body, &targets, pickup);
    let mut box_contact = None;
    for (i, (p, target)) in points.iter().zip(&targets).enumerate() {
        let center = body.center(p.state);
        minimum_distance =
            minimum_distance.min(distance(center.0, center.1, target.x, target.depth));
        if g.kind == GoalKind::Box
            && p.contact == Some("ceiling")
            && wrap(p.state.x, g.x).abs() < 10.0
            && (p.state.depth - height - (g.depth + 8.0)).abs() <= 1.0
        {
            box_contact.get_or_insert(i + 1);
        }
    }
    let end = points.last().map_or(world.motion, |p| p.state);
    let target_end = targets
        .last()
        .map_or((g.x + pickup.cx, g.depth - pickup.cy), |t| {
            (t.x + pickup.cx, t.depth - pickup.cy)
        });
    let target_body = Body {
        hw: body.hw + pickup.hw,
        hh: body.hh + pickup.hh,
        ..body
    };
    let remaining = remaining::assess(
        world,
        candidate,
        points,
        body,
        target_body,
        height,
        |frame| {
            if frame == horizon {
                target_end
            } else {
                track(world, g, frame)
                    .0
                    .last()
                    .map_or((g.x + pickup.cx, g.depth - pickup.cy), |t| {
                        (t.x + pickup.cx, t.depth - pickup.cy)
                    })
            }
        },
    );
    // A common time scale replaces ratios normalized by the changing current
    // distance and rewards for approaching a transient first waypoint.
    // 3px/f is a planning conversion, not guaranteed native travel speed.
    let estimated_frames = remaining
        .valid
        .then_some((horizon + remaining.extra_frames) as f64 + remaining.cost / 3.0);
    let residual_utility = estimated_frames.map_or(0.0, |frames| value / (1.0 + frames / 60.0));
    let pickup_handoff = potential.is_some_and(|(t, _)| handoff(world, points, body, t));
    let potential_reward =
        potential.map_or(
            0.0,
            |(_, quality)| {
                if pickup_handoff {
                    value * quality
                } else {
                    0.0
                }
            },
        );
    let box_reward = box_contact.map_or(0.0, |t| {
        value * 0.55 * (1.0 - 0.15 * t as f64 / discount_horizon(world))
    });
    let landing_handoff = g.kind == GoalKind::Landing && handoff(world, points, body, 0);
    let landing_reward = if landing_handoff {
        value / (1.0 + wrap(end.x, g.x).abs() / 16.0 + (end.depth - g.depth).abs() / 16.0)
    } else {
        0.0
    };
    let utility = if g.kind == GoalKind::Hold {
        value * 0.2 - wrap(end.x, g.x).abs().min(64.0) * 0.1
    } else {
        // Do not double-reward an already traversed pickup plus its residual
        // route. A real potential completion can beat a distant safe endpoint.
        residual_utility
            .max(potential_reward)
            .max(box_reward)
            .max(landing_reward)
    };
    GoalAssessment {
        utility,
        detail: json!({"value":value,"initial_distance":initial_distance,"minimum_distance":minimum_distance,
            "remaining":remaining.detail,"estimated_completion_frames":estimated_frames,
            "residual_utility":residual_utility,"distance_progress_reward":0.0,"waypoint_progress_reward":0.0,
            "potential_overlap_frame":potential.map(|p|p.0),"potential_overlap_confidence":potential.map(|p|p.1),
            "potential_reward":potential_reward,"box_head_contact_frame":box_contact,"box_reward":box_reward,
            "pickup_supported_handoff":pickup_handoff,"geometric_handoff_is_not_npc_safety":true,
            "landing_supported_handoff":landing_handoff,"landing_reward":landing_reward,
            "target_model":model,"pickup_geometry":pickup.source,
            "pickup_center_offset":[pickup.cx,pickup.cy],"pickup_half_size":[pickup.hw,pickup.hh],
            "pickup_link_observed":false,"actual_gain_predicted":false}),
    }
}
