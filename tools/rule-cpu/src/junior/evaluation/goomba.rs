//! Reuse the existing grounded reflection model, retaining every unknown pause.
use crate::junior::types::World;
use crate::junior::{actors, observation::*};
use serde_json::Value;
use std::cell::Cell;
pub(crate) use stomp::StompSurface;

mod stomp;

pub(super) mod walking_pair;

pub(super) fn branches(
    world: &World<'_>,
    e: &Value,
    frames: usize,
) -> Option<Vec<Vec<(f64, f64)>>> {
    branches_for_groups(world, e, frames, 0)
}

/// Group 6 is a collider category, not a movement transition. This exception
/// covers only an observed ordinary walking Goomba with exclusively that bit,
/// no player-contact distances and no stomp. The complete terrain validation
/// below still has to succeed. Other actors/groups and an already paused or
/// falling Goomba do not acquire a new model through this entry point.
pub(super) fn item_contact_branches(
    world: &World<'_>,
    e: &Value,
    frames: usize,
) -> Option<Vec<Vec<(f64, f64)>>> {
    if e["category"].as_str() != Some("enemy_goomba")
        || e["npcCollidedGroupsRaw"].as_i64() != Some(64)
        || e["npcPlayerContactXRaw"].as_i64() != Some(0)
        || e["npcPlayerContactYRaw"].as_i64() != Some(0)
        || e["goombaBehaviorFunctionRaw"].as_i64() != Some(0x020e1538)
        || !matches!(e["vel"]["x"].as_i64(), Some(-2048 | 2048))
        || e["pos"]["x"].as_i64().is_none()
        || e["pos"]["y"].as_i64().is_none()
    {
        return None;
    }
    branches_for_groups(world, e, frames, 64)
}

fn branches_for_groups(
    world: &World<'_>,
    e: &Value,
    frames: usize,
    groups: i64,
) -> Option<Vec<Vec<(f64, f64)>>> {
    let x = num(&e["pos"]["x"]) / 4096.0;
    let depth = -num(&e["pos"]["y"]) / 4096.0;
    let vx = num(&e["vel"]["x"]) / 4096.0;
    let walking = e["goombaBehaviorFunctionRaw"].as_i64() == Some(0x020e1538)
        && matches!(e["vel"]["x"].as_i64(), Some(-2048 | 2048));
    let turning = e["goombaBehaviorFunctionRaw"].as_i64() == Some(0x020e1478)
        && e["vel"]["x"].as_i64() == Some(0);
    if e["objectId"].as_i64() != Some(83)
        || e["entityUpdateStateFound"].as_i64() != Some(1)
        || e["entityUpdateStateRaw"].as_i64() != Some(0)
        || e["npcCollidedGroupsRaw"].as_i64() != Some(groups)
        || e["npcStompTriggerRaw"].as_i64() != Some(0)
        || !flag(&e["npcContactFound"])
        || e["vel"]["y"].as_i64() != Some(0)
        || depth.rem_euclid(16.0) != 0.0
        || !(walking || turning)
    {
        return None;
    }
    let uncertain = Cell::new(false);
    let occupied = |px: f64, py: f64| {
        let key = (
            ((px / 16.0).floor() as i64).rem_euclid(64),
            (py / 16.0).floor() as i64,
        );
        let Some(mask) = world.navigator.mask(key) else {
            uncertain.set(true);
            return false;
        };
        // Moving/destructible, partial and sloped terrain are outside this
        // grounded-only model. In particular, do not freeze a bumped box floor.
        if mask & (4 | 8 | 16 | 32 | 512 | 4096 | 8192 | 16384) != 0 {
            uncertain.set(true);
        }
        solid(Some(mask))
    };
    // ground_goomba checks support during walking, but not while paused.
    if !occupied(x, depth + 0.01) {
        return None;
    }
    if turning && occupied(x + 7.01, depth - 8.0) == occupied(x - 8.01, depth - 8.0) {
        return None;
    }
    let pauses: &[i64] = if turning { &[1, 2, 3, 4, 5] } else { &[0] };
    let mut branches = Vec::with_capacity(pauses.len());
    for &pause in pauses {
        let (points, reason) = actors::ground_goomba(x, depth, vx, &occupied, frames, pause);
        if reason != "horizon" || points.len() != frames || uncertain.get() {
            return None;
        }
        branches.push(points.iter().map(|p| (p.x, p.depth)).collect());
    }
    Some(branches)
}
