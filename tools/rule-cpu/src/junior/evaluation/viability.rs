//! Geometric recovery obligations at a truncated or finite endpoint.
//! A missing forecast tail never erases already observed unsupported descent.
use super::{geometry::Body, known_tile};
use crate::junior::physics::{Motion, Point};
use crate::junior::types::World;
use serde_json::{json, Value};

#[derive(Clone)]
pub(super) struct Viability {
    pub penalty: f64,
    pub detail: Value,
}

fn endpoint(world: &World<'_>, state: Motion, body: Body, deep_penalty: f64) -> (f64, Value) {
    if state.depth > 352.0 {
        return (
            deep_penalty,
            json!({"class":"below_death_depth","depth":state.depth}),
        );
    }
    if state.grounded {
        return (
            0.0,
            json!({"class":"grounded_footprint_checked_separately"}),
        );
    }
    let radius = body.hw + 1.0;
    let left = ((state.x - radius) / 16.0).floor() as i64;
    let right = ((state.x + radius) / 16.0).floor() as i64;
    let first_row = (state.depth / 16.0).ceil() as i64;
    let mut all_known = true;
    let mut floor = None;
    for row in first_row..=22 {
        let mut full = true;
        for col in left..=right {
            let tile = known_tile(world, col as f64 * 16.0 + 8.0, row as f64 * 16.0 + 0.5);
            all_known &= tile.is_some();
            full &= tile == Some(true);
        }
        if full {
            floor = Some(row * 16);
            break;
        }
    }
    // A floor below is a recovery possibility, not an invented wall-slide
    // trajectory or a pickup handoff certificate. Unknown cells stay unknown.
    let needs_lateral_recovery = floor.is_none() && all_known && state.vy < 0.0;
    let penalty = if needs_lateral_recovery {
        40.0 + (state.depth - 288.0).clamp(0.0, 64.0) * 1.2
    } else {
        0.0
    };
    (
        penalty,
        json!({
            "class": if floor.is_some() {"known_floor_below"}
                else if needs_lateral_recovery {"known_unsupported_descent_requires_recovery"}
                else if !all_known {"unknown_support_below"}
                else {"airborne_not_descending"},
            "floor_depth":floor,"all_columns_known":all_known,
            "full_footprint_columns":[left,right],"depth":state.depth,
            "recovery_trajectory_proven":false,"penalty":penalty,
        }),
    )
}

pub(super) fn assess(world: &World<'_>, points: &[Point], body: Body) -> Viability {
    let (current_penalty, current) = endpoint(world, world.motion, body, 600.0);
    let deep_penalty = if points.len() <= world.pending_inputs.len() + world.step {
        600.0
    } else {
        220.0
    };
    let (tail_penalty, tail) = endpoint(
        world,
        points.last().map_or(world.motion, |p| p.state),
        body,
        deep_penalty,
    );
    Viability {
        penalty: current_penalty.max(tail_penalty),
        detail: json!({"current":current,"endpoint":tail,
            "forecast_empty":points.is_empty(),"hard_veto":false}),
    }
}
