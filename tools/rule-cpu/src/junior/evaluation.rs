//! One common, bounded evaluator; it never changes a candidate's command.
//! Scores are initial hand-authored utilities, not calibrated probabilities.

mod board;
pub(crate) mod carry_star;
pub(crate) mod change_bank;
mod contact;
pub(crate) mod falling_blue_shell;
pub(crate) mod fire_recoil;
mod fireball;
pub(crate) mod incoming_burst;
pub(crate) mod walker_overlap;

pub(crate) use fireball::airborne_route;

pub(crate) use fireball::carrier_route;
pub(crate) mod approach_screen;
pub(crate) mod drop_course;
mod drop_flight;
pub(crate) mod enemy_air_brake;
mod geometry;
mod goals;
mod goomba;
pub(crate) mod projectile_motion;
mod star_exit;
pub(crate) mod upper_walk;
pub(crate) use goomba::StompSurface;
pub(crate) mod ground_mushroom;
mod incidental_item;
mod opponent;
pub(crate) mod overhead_mini;
mod pickup;
mod pound_landing;
pub(crate) mod star_landing;
pub(crate) mod strike_rival_footing;

pub(crate) use pickup::grounded_star_finish;
mod coin_fall;
pub(crate) mod coin_special;
pub(crate) mod contest_bonus;
pub(crate) mod flower_surface;
pub(crate) mod mega_carrier;
pub(crate) mod mega_escape;
mod remaining;
mod risks;
mod special_rival;

pub(crate) use risks::projected_shot_interception;
pub(crate) mod return_flower;
pub(crate) mod rolling_mini;
mod shooting;
pub(crate) use shooting::own_projectiles;
mod viability;

use crate::junior::types::{Assessment, Candidate, Goal, World};
use crate::junior::{
    observation::*,
    physics::{Motion, Point},
};
pub(crate) use board::BoardGoals;
use geometry::Body;

pub(crate) use incidental_item::enabled as incidental_mini_enabled;
use serde_json::json;

/// First geometric pickup contact, indexed from 1 in the supplied trajectory.
/// A pending-input prefix in `points` is included in this index. This has no
/// route/risk evaluation or JSON construction and never promises actual gain.
pub fn potential_pickup_frame(world: &World<'_>, goal: &Goal, points: &[Point]) -> Option<usize> {
    goals::potential(world, goal, points).map(|p| p.0)
}

pub(crate) fn rival_can_contest_lower_takeoff(w: &World<'_>, star: &Goal, frames: usize) -> bool {
    if w.stars <= w.other_stars || flag(&w.other["dead"]) {
        return false;
    }
    let Some(form @ 0..=2) = w.other_raw["currentPowerupRaw"].as_i64() else {
        return true;
    };
    let body = Body::player(w.other, form);
    let rect = pickup::shape(w, star);
    if !body.known || rect.source != pickup::NATURAL_STAR_RECT {
        return true;
    }
    let x = num(&w.other["pos"]["x"]) / 4096. + body.cx;
    let dx = wrap(star.x + rect.cx, x);
    let mut speed = (dx.signum() * num(&w.other["vel"]["x"]) / 4096.).max(0.);
    let mut reach = body.hw + rect.hw;
    for _ in 0..frames {
        speed = crate::junior::physics::ground_velocity(speed, 1, true);
        reach += speed;
    }
    dx.abs() <= reach
}

/// An unmodelled item is pursued at its observed position; callers must not
/// independently extrapolate its velocity after pickup evidence was withheld.
pub(crate) fn pickup_uses_current_anchor(world: &World<'_>, goal: &Goal) -> bool {
    goals::uses_current_anchor(world, goal)
}

pub fn evaluate(world: &World<'_>, candidate: &Candidate) -> Assessment {
    let board = prepare_board(world);
    evaluate_prepared(world, candidate, board.as_ref())
}

/// Build the bounded opportunity catalog once per decision, shared by every
/// original, continuing, and shooting proposal. Disabled builds keep v14/v15.
pub(crate) fn prepare_board(world: &World<'_>) -> Option<BoardGoals> {
    false.then(|| board::prepare(world))
}

pub(crate) fn evaluate_prepared(
    world: &World<'_>,
    candidate: &Candidate,
    board: Option<&BoardGoals>,
) -> Assessment {
    assess_with_paths(world, candidate, board, None)
}

#[derive(Clone)]
struct PathEvidence {
    points: Vec<Point>,
    end: &'static str,
    risk: risks::Risk,
    viability: viability::Viability,
    unknown_fraction: f64,
}

// Each call to this constructor binds the map to one immutable observation.
// Goal, route, and opponent preferences must be evaluated separately even
// when a star and a box initially call for precisely the same buttons.
pub(crate) fn decision_scorer<'a>(
    world: &'a World<'_>,
    board: Option<&'a BoardGoals>,
) -> impl FnMut(&Candidate) -> Assessment + 'a {
    let mut paths = false.then(std::collections::HashMap::new);
    move |plan| assess_with_paths(world, plan, board, paths.as_mut())
}

fn assess_with_paths(
    world: &World<'_>,
    candidate: &Candidate,
    board: Option<&BoardGoals>,
    paths: Option<&mut std::collections::HashMap<Vec<i64>, PathEvidence>>,
) -> Assessment {
    let body = Body::player(world.me, world.form);
    let ordinary = ordinary_state(world);
    let horizon = world.horizon.clamp(1, 96);
    let mut applied: Vec<i64> = world.pending_inputs.iter().copied().take(horizon).collect();
    applied.extend(
        candidate
            .inputs
            .iter()
            .copied()
            .take(horizon.saturating_sub(applied.len())),
    );
    let provided_frames = applied.len();
    // A short continuation has no free safe endpoint: its last command is
    // explicitly extrapolated over the same horizon as every other proposal.
    let last = applied.last().copied().unwrap_or(world.previous);
    applied.resize(horizon, last);
    let height = if world.form == 0 { 16.0 } else { 27.0 };
    let commit = (world.pending_inputs.len() + world.step).min(horizon);
    let forecast = || {
        let waypoint = candidate
            .goal
            .waypoint
            .filter(|_| candidate.id.starts_with("climb_star_waypoint:"));

        let (points, end) = match waypoint {
            Some(_) if candidate.id.starts_with("climb_star_waypoint:first_step:") => {
                crate::junior::self_forecast::stair_forecast(world, &applied)
            }
            Some(target) => {
                crate::junior::self_forecast::waypoint_forecast(world, &applied, target)
            }
            None => crate::junior::self_forecast::forecast(world, &applied),
        };

        let risk = risks::assess(world, &points, body, ordinary, commit);
        let viability = viability::assess(world, &points, body);
        let unknown_fraction = unknown_fraction(world, &points, body);
        PathEvidence {
            points,
            end,
            risk,
            viability,
            unknown_fraction,
        }
    };
    // A waypoint can change the motion model for identical buttons. Bypass
    // sharing for all such routes, including special first-step forecasts.
    let PathEvidence {
        points,
        end,
        risk,
        viability,
        unknown_fraction,
    } = if let Some(paths) = paths.filter(|_| !candidate.id.starts_with("climb_star_waypoint:")) {
        if let Some(saved) = paths.get(applied.as_slice()) {
            saved.clone()
        } else {
            let result = forecast();
            paths.insert(applied.clone(), result.clone());
            result
        }
    } else {
        forecast()
    };
    let self_validated = ordinary;
    let progress = points.as_slice();
    let support = terminal_support(world, progress, body);
    let target = if let Some(board) = board {
        board::assess(world, board, &candidate.inputs, progress, body, height)
    } else {
        goals::assess(world, candidate, progress, body, height)
    };

    let shortfall = (horizon - progress.len()) as f64 / horizon as f64;
    let uncertainty = if self_validated { 0.0 } else { 40.0 }
        + if body.known { 0.0 } else { 8.0 }
        + 25.0 * unknown_fraction
        + if progress.len() == points.len() && (end == "horizon" || end == "deep") {
            0.0
        } else {
            15.0 + 20.0 * shortfall
        }
        + if world.pending_inputs.len() == world.input_delay {
            0.0
        } else {
            20.0
        };
    let confidence = if self_validated { 1.0 } else { 0.2 };
    // Replace only the existing pit component's lower bound, not independent
    // NPC/opponent costs. The endpoint check also exists for an empty forecast.
    let total_risk = combined_risk(&risk, viability.penalty);
    let score = confidence * target.utility + support.utility - total_risk - uncertainty;
    let incidental =
        incidental_mini_enabled().then(|| incidental_item::assess(world, &points, body));
    let score = incidental
        .as_ref()
        .map_or(score, |event| score - event.cost);
    let shot = { shooting::assess(world, &applied, &points) };
    let mut result = Assessment {
        tactical_score: shot.value,
        score: if score.is_finite() {
            score
        } else {
            -1_000_000.0
        },
        immediate_danger: risk.immediate,
        forecast_reason: if self_validated {
            end.into()
        } else {
            format!("unvalidated_player_state:{end}")
        },
        predicted_frames: points.len(),
        components: json!({
            "target":target.detail,"target_utility":confidence * target.utility,
            "risk":risk.detail,"risk_penalty":total_risk,
            "viability":viability.detail,"unsupported_descent_penalty":viability.penalty,
            "terminal":support.detail,"terminal_utility":support.utility,
            "uncertainty_penalty":uncertainty,"unknown_terrain_fraction":unknown_fraction,
            "ordinary_model":ordinary,"body_observed":body.known,"physics_height":height,
            "commit_frames":commit,"pending_frames":world.pending_inputs.len(),
            "provided_frames":provided_frames,"assumed_tail_frames":horizon-provided_frames,
            "forecast_frames":points.len(),"evaluation_horizon":horizon,
            "self_forecast_model":crate::junior::self_forecast::model(world),
            "shot_opportunity":shot.detail,
        }),
        points,
    };

    if let Some(cost) = special_rival::cost(world, candidate, &result) {
        result.score -= cost;
        result.components["special_rival_cost"] = json!(cost);
    }

    if let Some(event) = incidental {
        result.components["incidental_item"] = event.detail;
        result.components["incidental_item_cost"] = json!(event.cost);
    }

    result
}

fn combined_risk(risk: &risks::Risk, viability: f64) -> f64 {
    risk.penalty + (viability - num(&risk.detail["pit_penalty"])).max(0.)
}

pub(crate) fn risk_until_handoff(w: &World<'_>, points: &[Point], horizon: usize) -> f64 {
    let path = &points[..points.len().min(horizon)];
    let body = Body::player(w.me, w.form);
    let risk = risks::assess(w, path, body, ordinary_state(w), w.input_delay + w.step);
    let viability = viability::assess(w, path, body);
    combined_risk(&risk, viability.penalty)
}

pub(super) fn trailing_shot(w: &World<'_>, dir: f64) -> bool {
    array(&w.decision["observation"]["entities"])
        .iter()
        .any(|e| {
            if e["category"] != "player_fireball"
                || e["state"] != 1
                || !flag(&e["ownerVerified"])
                || e["owner"].as_u64() != Some((1 - w.player) as u64)
                || e["kind"] != e["owner"]
                || e["flags"] != 0
            {
                return false;
            }
            let (Some(x), Some(y), Some(vx)) = (
                e["pos"]["x"].as_i64(),
                e["pos"]["y"].as_i64(),
                e["vel"]["x"].as_i64(),
            ) else {
                return false;
            };
            dir * vx as f64 == 14848.
                && (0. ..=160.).contains(&(dir * wrap(w.motion.x, x as f64 / 4096.)))
                && (-112. ..=112.).contains(&(-(y as f64) / 4096. - w.motion.depth))
        })
}

pub(crate) fn ordinary_state(world: &World<'_>) -> bool {
    ordinary_movement(world, false)
}

fn ordinary_movement(world: &World<'_>, allow_ceiling_contact: bool) -> bool {
    // 128 is an invulnerability/shot flag, not the 1024 control-lock state.
    let physics = world.raw["physicsFlagRaw"].as_i64();
    // The aerial update can retain its head-contact bit after a bump. The
    // movement forecast already checks the active sensors and controllability.
    let falling_after_bump = allow_ceiling_contact
        && physics == Some(0x802)
        && matches!(world.form, 1 | 2)
        && !world.motion.grounded
        && world.motion.vy <= 0.
        && world.raw["behaviorFuncRaw"] == 0x021135b8
        && crate::junior::self_forecast::enabled(world);
    matches!(world.form, 0..=2)
        && world.raw["damageStateRaw"].as_i64() == Some(0)
        && world.raw["updateLockedRaw"].as_i64() == Some(0)
        && (matches!(physics, Some(0 | 2 | 128 | 130)) || falling_after_bump)
        && matches!(world.raw["actionFlagRaw"].as_i64(), Some(0 | 0x100000))
        && !flag(&world.me["dead"])
        && world.pending_inputs.len() == world.input_delay
        && world.input_delay < world.step
}

pub(crate) fn known_tile(world: &World<'_>, x: f64, depth: f64) -> Option<bool> {
    let key = (
        ((x / 16.0).floor() as i64).rem_euclid(64),
        (depth / 16.0).floor() as i64,
    );
    world.navigator.mask(key).map(|m| solid(Some(m)))
}

fn unknown_fraction(world: &World<'_>, points: &[Point], body: Body) -> f64 {
    let mut unknown = 0;
    let mut count = 0;
    for p in points {
        for x in [p.state.x - body.hw, p.state.x, p.state.x + body.hw] {
            for depth in [p.state.depth + 1.0, p.state.depth - body.cy] {
                unknown += usize::from(known_tile(world, x, depth).is_none());
                count += 1;
            }
        }
    }
    if count == 0 {
        1.0
    } else {
        unknown as f64 / count as f64
    }
}

struct Support {
    utility: f64,
    detail: serde_json::Value,
}

fn terminal_support(world: &World<'_>, points: &[Point], body: Body) -> Support {
    let end = points.last().map_or(world.motion, |p| p.state);
    if !end.grounded {
        return Support {
            utility: if end.depth > 288.0 && end.vy < 0.0 {
                -25.0
            } else {
                -3.0
            },
            detail: json!({"supported":false,"x":end.x,"depth":end.depth,"vx":end.vx}),
        };
    }
    // Footprint plus the observed model's 1px position tolerance. Sampling each
    // tile boundary prevents a center-only check from hiding a narrow hole.
    let radius = body.hw + 1.0;
    let start = end.x.min(end.x + end.vx * world.step as f64) - radius;
    let finish = end.x.max(end.x + end.vx * world.step as f64) + radius;
    let mut supported = 0;
    let mut unknown = 0;
    let mut columns = 0;
    let mut pipes = crate::junior::self_forecast::spawn_pipe::observed(world);
    pipes.retain(|p| {
        p.top == end.depth && p.overlap(start, finish) && p.active(points.len() + world.step)
    });
    let samples: Vec<f64> = if pipes.is_empty() {
        ((start / 16.0).floor() as i64..=(finish / 16.0).floor() as i64)
            .map(|col| col as f64 * 16.0 + 8.0)
            .collect()
    } else {
        // Dynamic rectangles need their real boundaries, not tile centers.
        (start.floor() as i64..=finish.ceil() as i64)
            .map(|x| x as f64)
            .collect()
    };
    for x in samples {
        let tile = known_tile(world, x, end.depth + 0.5);
        let support = if pipes
            .iter()
            .any(|p| p.body_overlap(x, end.depth + 0.5, points.len() + world.step))
        {
            Some(true)
        } else {
            tile
        };
        match support {
            Some(true) => supported += 1,
            None => unknown += 1,
            _ => {}
        }
        columns += 1;
    }
    let fraction = supported as f64 / columns.max(1) as f64;
    let stable = points
        .iter()
        .rev()
        .take(world.step)
        .all(|p| p.state.grounded)
        && points.len() >= world.step;
    // Supporting an endpoint is a prerequisite for its route value, not a
    // renewable reward for staying still or pushing into a wall indefinitely.
    let utility = -24.0 * (1.0 - fraction);
    Support {
        utility,
        detail: json!({"supported":true,"full_next_step_footprint":fraction==1.0,
            "support_fraction":fraction,"unknown_columns":unknown,"stable_last_step":stable,
            "x":end.x,"depth":end.depth,"vx":end.vx,"foot_half_width":body.hw,
            "position_margin":1.0,"next_step_linear_span":[start,finish]}),
    }
}

fn initial_point(state: Motion) -> Point {
    Point {
        state,
        contact: None,
        launch: false,
        was_grounded: state.grounded,
    }
}
