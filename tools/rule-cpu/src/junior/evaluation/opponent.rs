//! A nominal hypothesis from the currently applied RAM input, not the
//! opponent's unknown future command queue. Unsupported intervals retain the
//! old linear risk model in `risks`, including its reachability uncertainty.
use super::{geometry::Body, known_tile};
use crate::junior::types::World;
use crate::junior::{
    observation::*,
    physics::{forecast_edge_skid, ForecastOptions, Motion, Point},
};

pub(super) struct Nominal {
    pub points: Vec<Motion>,
    pub held: Option<i64>,
    pub reason: &'static str,
}

impl Nominal {
    fn unsupported(held: Option<i64>, reason: &'static str) -> Self {
        Self {
            points: vec![],
            held,
            reason,
        }
    }

    /// An interval is wholly physical or wholly legacy linear. In particular,
    /// the first fallback interval never sweeps from the physical endpoint to
    /// a different linear position and invents a contact between the models.
    pub fn interval(
        &self,
        index: usize,
        body: Body,
        origin: (f64, f64),
        velocity: (f64, f64),
    ) -> [(f64, f64); 2] {
        if let Some(now) = self.points.get(index) {
            let before = if index == 0 {
                origin
            } else {
                body.center(self.points[index - 1])
            };
            [before, body.center(*now)]
        } else {
            let t = index as f64;
            [
                (origin.0 + velocity.0 * t, origin.1 + velocity.1 * t),
                (
                    origin.0 + velocity.0 * (t + 1.0),
                    origin.1 + velocity.1 * (t + 1.0),
                ),
            ]
        }
    }
}

pub(super) fn forecast(world: &World<'_>, frames: usize) -> Nominal {
    forecast_inputs(world, frames.min(24), Response::Hold)
}

enum Response {
    Hold,

    Cover(Option<i64>),
}

// For a mid-distance shot, the landing can be later than the original
// opponent horizon. Keep the existing terrain model through the approach.

pub(super) fn approach_lane(world: &World<'_>, frames: usize) -> Nominal {
    forecast_inputs(world, frames.min(60), Response::Cover(None))
}

fn forecast_inputs(world: &World<'_>, frames: usize, response: Response) -> Nominal {
    let p = world.other;
    let raw = world.other_raw;
    let labels = &world.decision["observation"]["labels"];
    let label = &labels[if world.player == 0 {
        "player1"
    } else {
        "player0"
    }];
    let held = label["held"].as_i64();
    if label["valid"].as_i64() != Some(1) || label["source"].as_str() != Some("player") {
        return Nominal::unsupported(held, "missing_applied_ram_input");
    }
    let Some(held) = held else {
        return Nominal::unsupported(None, "missing_applied_ram_input");
    };
    if held < 0 || held & !(3 | 16 | 32 | 2048) != 0 || held & 48 == 48 {
        return Nominal::unsupported(Some(held), "unsupported_applied_input");
    }
    let form = raw["currentPowerupRaw"].as_i64();
    let legacy_state = raw["damageStateRaw"].as_i64() == Some(0)
        && raw["updateLockedRaw"].as_i64() == Some(0)
        && matches!(raw["physicsFlagRaw"].as_i64(), Some(0 | 2 | 128 | 130))
        && matches!(raw["actionFlagRaw"].as_i64(), Some(0 | 0x100000));
    if !flag(&p["found"]) || flag(&p["dead"]) || !matches!(form, Some(0..=2)) {
        return Nominal::unsupported(Some(held), "unsupported_player_state");
    }
    let (Some(collision), Some(action), Some(facing)) = (
        raw["collisionFlagRaw"].as_i64(),
        raw["actionFlagRaw"].as_i64(),
        raw["facing"].as_i64(),
    ) else {
        return Nominal::unsupported(Some(held), "missing_motion_state");
    };
    if !flag(&raw["facingKnown"])
        || !matches!(facing, -1 | 1)
        || ["pos", "vel"].iter().any(|key| {
            ["x", "y"]
                .iter()
                .any(|axis| p[*key][*axis].as_i64().is_none())
        })
    {
        return Nominal::unsupported(Some(held), "missing_motion_state");
    }
    let initial = Motion {
        x: num(&p["pos"]["x"]) / 4096.0,
        depth: -num(&p["pos"]["y"]) / 4096.0,
        vx: num(&p["vel"]["x"]) / 4096.0,
        vy: num(&p["vel"]["y"]) / 4096.0,
        grounded: collision & 0x8001 != 0 && action & 4 == 0,
        facing,
        turn_remaining: 0,
        edge_remaining: 0,
    };
    let height = if form == Some(0) { 16.0 } else { 27.0 };
    let horizon = frames;
    let mut inputs = vec![held; horizon];
    let switch: Option<(usize, i64)> = match response {
        Response::Hold => None,

        Response::Cover(reply) => reply.map(|buttons| (world.input_delay, buttons)),
    };
    if let Some((at, buttons)) = switch {
        inputs[at.min(frames)..].fill(buttons);
    }

    // Also check a runner easing off horizontal input and releasing jump
    // on the following decision. No knowledge of the other input queue.

    let measured = match response {
        Response::Hold => true,

        Response::Cover(_) => true,
    };

    let measured_limit = { 24 };

    let measured_limit = if matches!(response, Response::Cover(_)) {
        60
    } else {
        measured_limit
    };

    if measured
        && frames <= measured_limit
        && raw["transitioningRaw"] == 0
        && raw["updateLockedRaw"] == 0
    {
        // Reuse the same observed body and terrain model on either seat. Only
        // the currently applied rival input is available for this hypothesis.
        let rival = World {
            player: world.player ^ 1,
            previous: held,
            // This timeline starts with the next native physics tick. It
            // models a held input, not a submission with our own input delay.
            input_delay: 0,
            pending_inputs: Vec::new(),
            me: world.other,
            other: world.me,
            raw: world.other_raw,
            other_raw: world.raw,
            form: int(&raw["currentPowerupRaw"]),
            stars: world.other_stars,
            other_stars: world.stars,
            motion: initial,
            ..*world
        };
        if crate::junior::self_forecast::model(&rival) != "legacy_edge_skid" {
            let (points, reason) = crate::junior::self_forecast::forecast(&rival, &inputs);
            return checked_path(world, held, initial, height, points, reason);
        }
    }
    if !legacy_state {
        return Nominal::unsupported(Some(held), "unsupported_player_state");
    }
    let (predicted, reason) = forecast_edge_skid(
        initial,
        held,
        &inputs,
        &|x, depth| world.navigator.occupied(x, depth),
        ForecastOptions {
            height,
            counter_landing_turn: true,
        },
    );
    checked_path(world, held, initial, height, predicted, reason)
}

fn checked_path(
    world: &World<'_>,
    held: i64,
    initial: Motion,
    height: f64,
    predicted: Vec<Point>,
    reason: &'static str,
) -> Nominal {
    let mut result = Nominal {
        points: Vec::with_capacity(predicted.len()),
        held: Some(held),
        reason,
    };
    let mut before = initial;
    for point in predicted {
        if !known_motion_region(world, before, point.state, height) {
            result.reason = "unknown_terrain";
            break;
        }
        result.points.push(point.state);
        before = point.state;
    }
    result
}

/// Include every tile crossed by the terrain collision probes: side radius 8,
/// head height, and foot probes 1px below. Unknown tiles cannot be advertised as
/// empty space. This bound is deliberately wider than the active player body.
fn known_motion_region(world: &World<'_>, a: Motion, b: Motion, height: f64) -> bool {
    let left = ((a.x.min(b.x) - 8.0) / 16.0).floor() as i64;
    let right = ((a.x.max(b.x) + 8.0) / 16.0).floor() as i64;
    let top = ((a.depth.min(b.depth) - height) / 16.0).floor() as i64;
    let bottom = ((a.depth.max(b.depth) + 1.0) / 16.0).floor() as i64;
    (left..=right).all(|x| {
        (top..=bottom)
            .all(|y| known_tile(world, x as f64 * 16.0 + 8.0, y as f64 * 16.0 + 8.0).is_some())
    })
}
