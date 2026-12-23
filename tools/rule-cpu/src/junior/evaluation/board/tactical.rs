//! Shared existing tactical position utilities, not expected star gains.
//! The world-only catalog is independent of candidate labels and input budgets.
use super::*;
use crate::junior::observation::{flag, solid, wrap};
use serde_json::Value;

pub(super) const MAX_TACTICAL: usize = 6;

fn position_goal(id: String, kind: GoalKind, x: f64, depth: f64, value: f64) -> Goal {
    Goal {
        id,
        kind,
        x,
        depth,
        vx: 0.0,
        vy: 0.0,
        value,
        // Evaluation uses the final goal and recomputes endpoint graph cost;
        // its source does not read proposal waypoint or waypoint_jump.
        waypoint: None,
        waypoint_jump: false,
    }
}

fn known_solid(world: &World<'_>, x: f64, depth: f64) -> Option<bool> {
    world
        .navigator
        .mask((
            ((x / 16.0).floor() as i64).rem_euclid(64),
            (depth / 16.0).floor() as i64,
        ))
        .map(|mask| solid(Some(mask)))
}

// Preserved from the finite research control; the generator is unchanged.
// Regression tests compare its emitted goal definitions, including wrap.
fn landing_goals(world: &World<'_>) -> Vec<Goal> {
    if world.motion.grounded {
        return Vec::new();
    }
    let height = if world.form == 0 { 16.0 } else { 27.0 };
    let half = if world.form == 0 { 4.0 } else { 6.0 };
    let mut result = Vec::new();
    for side in [-1, 1] {
        let node = world
            .navigator
            .nodes
            .iter()
            .filter(|&&(x, y)| {
                let dx = wrap(x as f64, world.motion.x);
                dx * side as f64 > 0.0
                    && dx.abs() <= 144.0
                    && (y as f64 - world.motion.depth).abs() <= 96.0
                    && [-half - 1.0, 0.0, half + 1.0].iter().all(|offset| {
                        known_solid(world, x as f64 + offset, y as f64 + 1.0) == Some(true)
                            && [2.0, height / 2.0, height].iter().all(|up| {
                                known_solid(world, x as f64 + offset, y as f64 - up) == Some(false)
                            })
                    })
            })
            .min_by(|&&(ax, ay), &&(bx, by)| {
                let cost = |x, y| {
                    wrap(x as f64, world.motion.x).abs() + (y as f64 - world.motion.depth).abs()
                };
                cost(ax, ay)
                    .total_cmp(&cost(bx, by))
                    .then((ax, ay).cmp(&(bx, by)))
            });
        if let Some(&(x, depth)) = node {
            result.push(position_goal(
                format!("landing:{x}:{depth}"),
                GoalKind::Landing,
                x as f64,
                depth as f64,
                8.0,
            ));
        }
    }
    result
}

pub(super) fn goals(world: &World<'_>) -> Vec<Goal> {
    let mut result = Vec::new();
    if flag(&world.other["found"]) && !flag(&world.other["dead"]) {
        let position = world.other["pos"]["x"]
            .as_f64()
            .zip(world.other["pos"]["y"].as_f64());
        if let Some((raw_x, raw_y)) = position.filter(|(x, y)| x.is_finite() && y.is_finite()) {
            let x = raw_x / 4096.0;
            let mut attack = position_goal(
                format!("opponent:{}", world.player ^ 1),
                GoalKind::Attack,
                x,
                -raw_y / 4096.0,
                35.0 + 4.0 * world.other_stars.min(10) as f64,
            );
            let velocity = |axis: &str| {
                world.other["vel"][axis]
                    .as_f64()
                    .filter(|v| v.is_finite())
                    .unwrap_or(0.0)
                    / 4096.0
            };
            attack.vx = velocity("x");
            attack.vy = -velocity("y");
            result.push(attack);
            let away = if wrap(x, world.motion.x) >= 0.0 {
                -1.0
            } else {
                1.0
            };
            result.push(position_goal(
                "retreat".into(),
                GoalKind::Retreat,
                world.motion.x + away * 112.0,
                world.motion.depth,
                20.0 + 5.0 * (world.stars - world.other_stars).max(0) as f64,
            ));
        }
    }
    result.extend(landing_goals(world));
    for side in [-1, 1] {
        result.push(position_goal(
            format!("patrol:{side}"),
            GoalKind::Patrol,
            world.motion.x + side as f64 * 96.0,
            world.motion.depth,
            5.0,
        ));
    }
    assert!(result.len() <= MAX_TACTICAL);
    result
}

pub(super) fn annotate(detail: &mut Value, goals: &[Goal]) {
    let entries = detail["board_opportunities"]
        .as_array()
        .expect("board opportunities");
    let tactical = |kind: &str| matches!(kind, "attack" | "retreat" | "patrol" | "landing");
    let maximum = |wanted| {
        entries
            .iter()
            .filter(|entry| tactical(entry["kind"].as_str().unwrap_or("")) == wanted)
            .filter_map(|entry| entry["utility"].as_f64())
            .filter(|v| v.is_finite())
            .fold(0.0_f64, f64::max)
    };
    let observed_max = maximum(false);
    let tactical_max = maximum(true);
    detail["board_model"] = json!("diagnostic_shared_observed_plus_tactical_max_v1");
    detail["board_goal_limit"] = json!(MAX_GOALS + MAX_TACTICAL);
    detail["board_observed_goal_limit"] = json!(MAX_GOALS);
    detail["board_tactical_goal_limit"] = json!(MAX_TACTICAL);
    detail["board_observed_max_utility"] = json!(observed_max);
    detail["board_tactical_max_utility"] = json!(tactical_max);
    detail["diagnostic_tactical_catalog"] = json!(goals
        .iter()
        .filter(|g| matches!(
            g.kind,
            GoalKind::Attack | GoalKind::Retreat | GoalKind::Patrol | GoalKind::Landing
        ))
        .collect::<Vec<_>>());
    detail["tactical_values_are_hand_authored_position_utilities"] = json!(true);
}
