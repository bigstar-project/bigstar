//! Supported endpoints for pickup passage and object-independent airborne plans.
use super::{guided_column, push, Guidance};
use crate::junior::observation::{solid, wrap};
use crate::junior::types::{Candidate, Goal, GoalKind, World};

fn known_solid(world: &World<'_>, x: f64, depth: f64) -> Option<bool> {
    world
        .navigator
        .mask((
            ((x / 16.0).floor() as i64).rem_euclid(64),
            (depth / 16.0).floor() as i64,
        ))
        .map(|mask| solid(Some(mask)))
}

/// Choose a known support on each horizontal side of a reference. The actual
/// reachable landing, velocity and next-step support remain evaluator decisions.
pub(super) fn support_points(world: &World<'_>, reference: (f64, f64)) -> Vec<(i64, f64, f64)> {
    let height = if world.form == 0 { 16.0 } else { 27.0 };
    let half = if world.form == 0 { 4.0 } else { 6.0 };
    let mut result = Vec::with_capacity(2);
    for side in [-1, 1] {
        let node = world
            .navigator
            .nodes
            .iter()
            .filter(|&&(x, y)| {
                let dx = wrap(x as f64, reference.0);
                dx * side as f64 > 0.0
                    && dx.abs() <= 144.0
                    && (y as f64 - reference.1).abs() <= 96.0
                    && [-half - 1.0, 0.0, half + 1.0].iter().all(|offset| {
                        known_solid(world, x as f64 + offset, y as f64 + 1.0) == Some(true)
                            && [2.0, height / 2.0, height].iter().all(|up| {
                                known_solid(world, x as f64 + offset, y as f64 - up) == Some(false)
                            })
                    })
            })
            .min_by(|&&(ax, ay), &&(bx, by)| {
                let cost =
                    |x, y| wrap(x as f64, reference.0).abs() + (y as f64 - reference.1).abs();
                cost(ax, ay)
                    .total_cmp(&cost(bx, by))
                    .then((ax, ay).cmp(&(bx, by)))
            });
        if let Some(&(x, y)) = node {
            result.push((side, x as f64, y as f64));
        }
    }
    result
}

pub(super) fn independent(result: &mut Vec<Candidate>, world: &World<'_>) {
    if world.motion.grounded {
        return;
    }
    for (_, x, depth) in support_points(world, (world.motion.x, world.motion.depth)) {
        let goal = Goal {
            id: format!("landing:{x:.0}:{depth:.0}"),
            kind: GoalKind::Landing,
            x,
            depth,
            vx: 0.0,
            vy: 0.0,
            value: 8.0,
            waypoint: None,
            waypoint_jump: false,
        };
        for (name, jump_at, jump_hold) in [("release", None, 0), ("hold_jump", Some(0), 36)] {
            let inputs = guided_column(
                world,
                Guidance {
                    target: (x, depth),
                    pickup_landing: None,
                    jump_at,
                    jump_hold,
                    vertical_for: 0,
                    prefix: vec![],
                },
            );
            push(result, world, &goal, name, inputs,
                format!("airborne support ({x:.1},{depth:.1}), independent of any collectible remaining"));
        }
    }
}
