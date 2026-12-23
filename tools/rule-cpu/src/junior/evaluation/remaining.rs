//! Endpoint value, independent of the current route's moving first waypoint.
use super::{geometry::Body, known_tile, ordinary_state};
use crate::junior::types::{Candidate, Goal, GoalKind, World};
use crate::junior::{
    observation::wrap,
    physics::{Motion, Point},
};
use serde_json::{json, Value};

pub(super) struct Remaining {
    pub cost: f64,
    pub extra_frames: usize,
    pub valid: bool,
    pub detail: Value,
}

// This is only a bounded way to justify a route anchor. It neither extends
// the NPC risk horizon nor grants pickup reward beyond the original horizon.
const MAX_SUPPORT_TAIL: usize = 36;

fn unresolved(model: &str) -> Remaining {
    Remaining {
        cost: 0.0,
        extra_frames: 0,
        valid: false,
        detail: json!({"model":model,"cost":null,"residual_value_available":false}),
    }
}

fn full_support(world: &World<'_>, state: Motion, body: Body) -> bool {
    if !state.grounded || !body.known {
        return false;
    }
    let radius = body.hw + 1.0;
    let start = state.x.min(state.x + state.vx * world.step as f64) - radius;
    let finish = state.x.max(state.x + state.vx * world.step as f64) + radius;
    ((start / 16.0).floor() as i64..=(finish / 16.0).floor() as i64)
        .all(|col| known_tile(world, col as f64 * 16.0 + 8.0, state.depth + 0.5) == Some(true))
}

fn known_body_path(world: &World<'_>, state: Motion, body: Body, height: f64) -> bool {
    let radius = body.hw + 1.0;
    (((state.x - radius) / 16.0).floor() as i64..=((state.x + radius) / 16.0).floor() as i64).all(
        |col| {
            (((state.depth - height) / 16.0).floor() as i64
                ..=((state.depth + 1.0) / 16.0).floor() as i64)
                .all(|row| world.navigator.mask((col.rem_euclid(64), row)).is_some())
        },
    )
}

fn same_motion(a: Motion, b: Motion) -> bool {
    a.x == b.x
        && a.depth == b.depth
        && a.vx == b.vx
        && a.vy == b.vy
        && a.grounded == b.grounded
        && a.facing == b.facing
        && a.turn_remaining == b.turn_remaining
        && a.edge_remaining == b.edge_remaining
}

/// Compare route progress only at physically confirmed support. A bounded tail
/// is reforecast from the original state so hidden skid history is preserved.
pub(super) fn assess(
    world: &World<'_>,
    candidate: &Candidate,
    points: &[Point],
    body: Body,
    target_body: Body,
    height: f64,
    target_at: impl Fn(usize) -> (f64, f64),
) -> Remaining {
    let horizon = world.horizon.clamp(1, 96);
    let end = points.last().map_or(world.motion, |p| p.state);
    let goal = &candidate.goal;
    let target = target_at(horizon);
    let direct = cost(world, goal, end, target_body, height, target, horizon);
    if matches!(goal.kind, GoalKind::Hold | GoalKind::Landing)
        || (direct.valid && full_support(world, end, body))
    {
        return direct;
    }

    let mut tail_detail = json!({"attempted":false});
    if !end.grounded && points.len() == horizon && ordinary_state(world) && body.known {
        let limit = horizon + MAX_SUPPORT_TAIL;
        let mut applied: Vec<_> = world.pending_inputs.iter().copied().take(limit).collect();
        applied.extend(
            candidate
                .inputs
                .iter()
                .copied()
                .take(limit.saturating_sub(applied.len())),
        );
        let provided = applied.len();
        let last = applied.last().copied().unwrap_or(world.previous);
        applied.resize(limit, last);
        let (extended, reason) = crate::junior::self_forecast::forecast(world, &applied);
        let prefix_matches = extended.len() >= horizon
            && extended[..horizon]
                .iter()
                .zip(points)
                .all(|(a, b)| same_motion(a.state, b.state));
        tail_detail = json!({"attempted":true,"limit_frames":MAX_SUPPORT_TAIL,
            "reforecast_from_original_state":true,"original_prefix_matches":prefix_matches,
            "pending_frames":world.pending_inputs.len(),
            "provided_candidate_tail_frames":provided.saturating_sub(horizon),
            "extrapolated_last_input_frames":limit-provided,"extrapolated_input":last,
            "forecast_reason":reason,"forecast_frames":extended.len(),
            "self_forecast_model":crate::junior::self_forecast::model(world),
            "risk_horizon_not_extended":true,"new_pickup_reward_not_granted":true});
        if prefix_matches {
            for (index, point) in extended.iter().enumerate().skip(horizon) {
                if !known_body_path(world, point.state, body, height) {
                    tail_detail["stopped_at_unknown_terrain"] = json!(index + 1);
                    break;
                }
                let stable = index + 1 >= world.step
                    && extended[index + 1 - world.step..=index]
                        .iter()
                        .all(|p| p.state.grounded);
                if !stable || !full_support(world, point.state, body) {
                    continue;
                }
                let mut remaining = cost(
                    world,
                    goal,
                    point.state,
                    target_body,
                    height,
                    target_at(index + 1),
                    index + 1,
                );
                if remaining.valid {
                    remaining.extra_frames = index + 1 - horizon;
                    remaining.detail["support_resolution"] = json!("bounded_tail");

                    remaining.detail["support_frame"] = json!(index + 1);
                    remaining.detail["additional_completion_frames"] =
                        json!(remaining.extra_frames);
                    remaining.detail["tail"] = tail_detail;
                    return remaining;
                }
            }
        }
    }

    // An intermediate predicted landing is not the endpoint of this plan:
    // borrowing its value would reward a different, unsubmitted stopping plan.
    // Only an observed starting support can hold value without new progress.
    if full_support(world, world.motion, body) {
        let mut held = cost(
            world,
            goal,
            world.motion,
            target_body,
            height,
            target,
            horizon,
        );
        if held.valid {
            held.detail = json!({"model":"support_progress_held","cost":held.cost,
                "support_frame":0,"support_position":[world.motion.x,world.motion.depth],
                "unsupported_endpoint":[end.x,end.depth],"graph":held.detail,
                "completion_clock_frames":horizon,"tail":tail_detail});
            return held;
        }
    }
    let mut unavailable = unresolved("no_confirmed_support_route");
    unavailable.detail["tail"] = tail_detail;
    unavailable
}

fn geometric(end: Motion, x: f64, depth: f64, body: Body) -> f64 {
    let horizontal = (wrap(end.x + body.cx, x).abs() - body.hw).max(0.0);
    let vertical = ((end.depth - body.cy - depth).abs() - body.hh).max(0.0);
    horizontal.hypot(vertical * 1.5)
}

pub(super) fn cost(
    world: &World<'_>,
    goal: &Goal,
    end: Motion,
    body: Body,
    height: f64,
    target: (f64, f64),
    _elapsed: usize,
) -> Remaining {
    let (x, depth) = target;
    let feet_goal = matches!(
        goal.kind,
        GoalKind::Attack
            | GoalKind::Retreat
            | GoalKind::Patrol
            | GoalKind::Landing
            | GoalKind::Hold
    );
    let direct = if feet_goal {
        wrap(end.x, x).hypot((end.depth - depth) * 1.5)
    } else {
        geometric(end, x, depth, body)
    };
    if matches!(goal.kind, GoalKind::Hold | GoalKind::Landing) {
        return Remaining {
            cost: direct,
            extra_frames: 0,
            valid: true,
            detail: json!({"model":"tactical_geometric","cost":direct}),
        };
    }
    if !end.grounded {
        return unresolved("unconfirmed_support");
    }
    let route_depth = if goal.kind == GoalKind::Box {
        depth + 8.0 + height
    } else if feet_goal {
        depth
    } else {
        depth + body.cy
    };
    let Some(route) = crate::junior::star_routes::remaining_route(
        world,
        goal,
        (end.x, end.depth),
        (x, route_depth),
        goal.kind == GoalKind::Box,
    ) else {
        return unresolved("missing_graph");
    };
    let Some(&(ax, ay)) = route.path.first() else {
        return unresolved("missing_graph_anchor");
    };
    // A supported endpoint is attached only to the same physical support
    // height and an adjacent node. No current-state closest-node heuristic.
    if (ay as f64 - end.depth).abs() > 1.0 || wrap(ax as f64, end.x).abs() > 16.0 {
        return unresolved("unsupported_graph_anchor");
    }
    let mut cost = wrap(ax as f64, end.x).abs();

    let pipes = crate::junior::self_forecast::spawn_pipe::registered(world);

    let mut wait = waiting_on_walk(&pipes, end.x, ax as f64, end.depth, _elapsed as f64);

    for edge in route.path.windows(2) {
        let [(px, py), (qx, qy)] = edge else {
            unreachable!()
        };
        let dx = wrap(*qx as f64, *px as f64).abs();
        let fall = (*qy - *py) as f64;
        let walk = world.navigator.walk_edge((*px, *py), (*qx, *qy));

        if walk {
            wait += waiting_on_walk(
                &pipes,
                *px as f64,
                *qx as f64,
                *py as f64,
                _elapsed as f64 + cost / 3. + wait,
            );
        }
        cost += dx + if walk { 0.0 } else { 45.0 + (-fall).max(0.0) };
    }
    let &(gx, gy) = route.path.last().expect("nonempty route");
    let mut final_node = end;
    final_node.x = gx as f64;
    final_node.depth = gy as f64;
    let final_cost = if goal.kind == GoalKind::Box {
        let dx = (wrap(final_node.x, x).abs() - 8.0).max(0.0);
        let vertical = (final_node.depth - height - (depth + 8.0)).abs();
        dx.hypot(vertical * 1.5)
    } else if feet_goal {
        wrap(final_node.x, x).hypot((final_node.depth - depth) * 1.5)
    } else {
        geometric(final_node, x, depth, body)
    };
    cost += final_cost;
    let detail = json!({"model":"supported_endpoint_graph","cost":cost,"anchor":[ax,ay],
        "graph_goal":[gx,gy],"path":route.path,"final_approach_cost":final_cost});

    let detail = {
        let mut detail = detail;
        if wait > 0. {
            detail["walk_cost_before_pipe_wait"] = json!(cost);
            detail["temporary_pipe_wait_frames"] = json!(wait);
            cost += 3. * wait;
            detail["cost"] = json!(cost);
        }
        detail
    };
    Remaining {
        cost,
        extra_frames: 0,
        valid: true,
        detail,
    }
}

fn waiting_on_walk(
    pipes: &[crate::junior::self_forecast::spawn_pipe::Pipe],
    x: f64,
    to: f64,
    depth: f64,
    elapsed: f64,
) -> f64 {
    let dx = wrap(to, x);
    let dir = dx.signum();
    // A walking edge crossing a registered face must first wait for removal.
    // Distances use the same 3 px/frame conversion as other graph links.
    // A jump edge has its own cost and does not use this walking constraint.
    pipes
        .iter()
        .filter(|p| depth - 4. > p.top && depth - 4. < p.bottom)
        .filter_map(|p| {
            let limit = if dx > 0. { p.left - 8. } else { p.right + 9. };
            let approach = wrap(limit, x) * dir;
            if approach < 0. || approach >= dx.abs() {
                return None;
            }
            Some((p.remaining as f64 - elapsed - approach / 3.).max(0.))
        })
        .fold(0., f64::max)
}
