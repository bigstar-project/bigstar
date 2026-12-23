//! Conditional, short-prefix loss of Fire through an incidental Mini pickup.
//! This is a hand-authored preference, not a probability, contact guarantee or
//! state-transition simulator. It neither relabels targets nor changes inputs.
use super::geometry::Body;
use crate::junior::types::World;
use crate::junior::{observation::*, physics::Point};
use serde_json::{json, Value};

const HORIZON: usize = 24;
// One loss of the current Fire ability, not one charge per overlap frame/item.
// Deliberately below a known lethal/pit risk; compare native behavior before use.
const FIRE_LOSS_COST: f64 = 50.0;

pub(crate) const fn enabled() -> bool {
    false
}

pub(super) struct Assessment {
    pub cost: f64,
    pub detail: Value,
}

#[derive(Clone, Copy)]
struct ItemMotion {
    x: f64,
    depth: f64,
    vy: f64,
}

fn seed(e: &Value) -> Option<ItemMotion> {
    let settings = u32::try_from(e["settings"].as_i64()?).ok()?;
    if e["objectId"].as_i64() != Some(31)
        || e["itemKindRaw"].as_i64() != Some(13)
        || settings & 31 != 25
        || (settings >> 28) & 7 != 0
        || !matches!(e["state"].as_i64(), Some(1..=3))
        || e["itemBehaviorFunctionRaw"].as_i64() != Some(0x020d3a30)
        || e["itemBehaviorStepRaw"].as_i64() != Some(1)
        || e["itemRollingSuppressedRaw"].as_i64() != Some(0)
        // Only the observed right-moving, descending phase is calibrated.
        || e["itemDirectionRaw"].as_i64() != Some(0)
        || e["vel"]["x"].as_i64() != Some(4096)
        || !(-16384..=0).contains(&e["vel"]["y"].as_i64()?)
        || e["actorGuid"].as_u64().is_none()
    {
        return None;
    }
    Some(ItemMotion {
        x: e["pos"]["x"].as_i64()? as f64 / 4096.0,
        depth: -e["pos"]["y"].as_i64()? as f64 / 4096.0,
        vy: e["vel"]["y"].as_i64()? as f64 / 4096.0,
    })
}

fn empty_swept_region(
    from: ItemMotion,
    to: ItemMotion,
    tile: &impl Fn(i64, i64) -> Option<bool>,
) -> Result<(), &'static str> {
    // Conservative full rectangle, rather than assuming the exact terrain
    // sensor/callback order. Stop before ANY floor, wall, ceiling or unknown.
    let left = ((from.x.min(to.x) - 5.0) / 16.0).floor() as i64;
    let right = ((from.x.max(to.x) + 7.0) / 16.0).floor() as i64;
    let top = ((from.depth.min(to.depth) - 10.0) / 16.0).floor() as i64;
    let bottom = (from.depth.max(to.depth) / 16.0).floor() as i64;
    for x in left..=right {
        for y in top..=bottom {
            match tile(x.rem_euclid(64), y) {
                Some(false) => (),
                Some(true) => return Err("terrain_contact_unsupported"),
                None => return Err("unknown_item_terrain"),
            }
        }
    }
    Ok(())
}

fn track(
    mut state: ItemMotion,
    frames: usize,
    tile: &impl Fn(i64, i64) -> Option<bool>,
) -> (Vec<ItemMotion>, &'static str) {
    let mut points = Vec::new();
    for _ in 0..frames.min(HORIZON) {
        let previous = state;
        state.vy = (state.vy - 0.1875).max(-4.0);
        state.x += 1.0;
        state.depth -= state.vy;
        if let Err(reason) = empty_swept_region(previous, state, tile) {
            return (points, reason);
        }
        points.push(state);
    }
    (points, "free_fall_prefix")
}

pub(super) fn assess(world: &World<'_>, points: &[Point], body: Body) -> Assessment {
    let eligible = super::ordinary_state(world)
        && world.form == 2
        && world.raw["requestedPowerupRaw"].as_i64() == Some(2)
        && [
            "powerupPhaseRaw",
            "controlStateRaw",
            "transitioningRaw",
            "defeatedRaw",
        ]
        .iter()
        .all(|key| world.raw[*key].as_i64() == Some(0))
        && body.known
        && ["centerOffsetX", "centerOffsetY", "halfWidth", "halfHeight"]
            .iter()
            .all(|key| world.me["hitbox"][*key].as_i64().is_some())
        && [body.cx, body.cy, body.hw, body.hh]
            .iter()
            .all(|v| v.is_finite())
        && world.decision["observation"]["stage"]["group"].as_i64() == Some(9)
        && world.decision["observation"]["stage"]["id"].as_i64() == Some(0)
        && world.decision["observation"]["stage"]["vsMode"].as_i64() == Some(1);
    let mut events = Vec::new();
    let mut cost: f64 = 0.0;
    if eligible {
        for e in array(&world.decision["observation"]["entities"]) {
            let Some(start) = seed(e) else { continue };
            let (item, reason) = track(start, points.len(), &|x, y| {
                world.navigator.mask((x, y)).map(|v| solid(Some(v)))
            });
            let first = points
                .iter()
                .zip(&item)
                .position(|(p, item)| {
                    let (x, depth) = body.center(p.state);
                    wrap(x, item.x + 1.0).abs() < body.hw + 6.0
                        && (depth - (item.depth - 5.0)).abs() < body.hh + 5.0
                })
                .map(|i| i + 1);
            if first.is_some() {
                cost = FIRE_LOSS_COST;
            }
            events.push(
                json!({"actor_guid":e["actorGuid"],"checked_frames":item.len(),
                "stop_reason":reason,"first_possible_contact_frame":first,
                "in_pending_prefix":first.is_some_and(|f| f<=world.input_delay)}),
            );
        }
    }
    Assessment {
        cost,
        detail: json!({"model":"known_fire_mini_free_fall_preference_v1",
        "eligible":eligible,"horizon_limit":HORIZON,"possible_only":true,
        "cost":cost,"fire_loss_preference":FIRE_LOSS_COST,"cost_is_probability":false,
        "item_link_scale_and_callback_guards_unobserved":true,
        "post_contact_player_motion_unmodelled":true,"candidate_goal_label_used":false,
        "ordinary_risk_unchanged":true,"events":events}),
    }
}
