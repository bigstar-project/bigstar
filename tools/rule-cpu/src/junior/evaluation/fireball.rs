//! Visible normal player fireballs only. Motion can be reproduced on known
//! flat terrain; phase/center overlap is a possibility bound, not a certain hit.

use overlap::{phase_overlap, Body, Point};

mod overlap;

use crate::junior::types::World;

type Position = (f64, f64);

pub(crate) mod airborne_route;

use super::projectile_motion::{project, Track};

fn forecast_to<const STAIR_LIPS: bool>(
    e: &serde_json::Value,
    frames: usize,
    mask: &impl Fn((i64, i64)) -> Option<i64>,
) -> Track {
    let Some((position, velocity)) = super::projectile_motion::observed(e) else {
        return Track {
            points: Vec::new(),
            reason: "unsupported_observed_state",
        };
    };
    project::<STAIR_LIPS>(position, velocity, frames, mask)
}

const CARRIER_HORIZON: usize = 18;

fn nearby_flights(world: &World<'_>) -> Option<Vec<(Position, Track)>> {
    nearby_flights_through(world, CARRIER_HORIZON)
}

fn nearby_flights_through(world: &World<'_>, frames: usize) -> Option<Vec<(Position, Track)>> {
    use crate::junior::observation::{array, flag, wrap};
    let mut flights = Vec::new();
    for e in array(&world.decision["observation"]["entities"]) {
        if e["category"] != "player_fireball"
            || e["state"] != 1
            || (flag(&e["ownerVerified"]) && e["owner"].as_u64() == Some(world.player as u64))
        {
            continue;
        }
        let origin = (
            e["pos"]["x"].as_f64()? / 4096.,
            -e["pos"]["y"].as_f64()? / 4096.,
        );
        if wrap(origin.0, world.motion.x).abs() > 156.
            || (origin.1 - world.motion.depth).abs() > 120.
        {
            continue;
        }
        let track = forecast_to::<false>(e, frames, &|key| world.navigator.mask(key));
        flights.push((origin, track));
    }
    Some(flights)
}

fn first_contact(
    world: &World<'_>,
    body: Body,
    flights: &[(Position, Track)],
    points: &[Point],
    covered: usize,
) -> Option<usize> {
    contact_with_extent(world, body, flights, points, covered, 4.)
}

fn contact_with_extent(
    world: &World<'_>,
    body: Body,
    flights: &[(Position, Track)],
    points: &[Point],
    covered: usize,
    ball_half: f64,
) -> Option<usize> {
    flights
        .iter()
        .filter_map(|(origin, track)| {
            let mut last_self = body.center(world.motion);
            let mut last_ball = *origin;
            track
                .points
                .iter()
                .take(covered)
                .zip(points)
                .position(|(&ball, p)| {
                    let now = body.center(p.state);
                    let hit = phase_overlap(
                        [last_self, now],
                        [last_ball, ball],
                        (body.hw + ball_half, body.hh + ball_half),
                    );
                    last_ball = ball;
                    last_self = now;
                    hit
                })
        })
        .min()
        .map(|i| i + 1)
}

pub(crate) fn carrier_route(
    world: &World<'_>,
    plans: &[crate::junior::types::Candidate],
    scores: &[crate::junior::types::Assessment],
    selected: usize,
) -> Option<usize> {
    use crate::junior::observation::flag;
    use crate::junior::types::GoalKind;

    const FRAMES: usize = CARRIER_HORIZON;
    let base = &plans[selected];
    if world.stars == 0
        || !super::ordinary_state(world)
        || world.raw["damageCooldownRaw"] != 0
        || world.raw["transitioningRaw"] != 0
        || flag(&world.me["visual"]["starInvincible"])
        || !world.raw["animationIDRaw"]
            .as_i64()
            .is_some_and(|id| id >= 0 && !matches!(id, 0x4a..=0x4e | 0x79))
        || base.inputs.first()? & 1024 != 0
    {
        return None;
    }
    let body = Body::player(world.me, world.form);
    if !body.known || body.cx != 0. || !(0. ..=16.).contains(&body.cy) {
        return None;
    }
    let flights = nearby_flights(world)?;
    let covered = flights.iter().map(|(_, t)| t.points.len()).min()?;
    if covered == FRAMES && flights.iter().any(|(_, t)| t.reason != "horizon") {
        return None;
    }
    // Every nearby shot must remain predictable until at least the next
    // opportunity to change an applied input.
    if covered < FRAMES && (covered < world.step + world.input_delay) {
        return None;
    }
    let contact = |points: &[Point]| first_contact(world, body, &flights, points, covered);
    let old = &scores[selected];
    if old.points.len() < covered {
        return None;
    }
    let hit = contact(&old.points)?;
    let immediate_cover = hit <= world.step * 2 + world.input_delay;
    // A longer forecast still requires the same objective. An imminent shot
    // can justify changing objective for the next six-frame decision.
    if covered < FRAMES && !immediate_cover {
        return None;
    }
    let valid = |i: usize| {
        let alt = &plans[i];
        let s = &scores[i];
        !matches!(alt.goal.kind, GoalKind::Hold)
            && alt
                .inputs
                .first()
                .is_some_and(|held| held & 1024 == 0 && Some(held) != base.inputs.first())
            && s.points.len() >= FRAMES
            && s.score.is_finite()
            && !s.immediate_danger
            && s.components["unknown_terrain_fraction"] == 0.0
            && s.components["unsupported_descent_penalty"] == 0.0
            && s.components["risk"]["pit_penalty"] == 0.0
            && s.components["risk"]["opponent"]["penalty"]
                .as_f64()
                .unwrap_or(0.)
                <= old.components["risk"]["opponent"]["penalty"]
                    .as_f64()
                    .unwrap_or(0.)
            && s.components["risk"]["entities"]
                .as_array()
                .is_some_and(|es| {
                    es.iter().all(|e| {
                        if e["category"] == "player_fireball" {
                            return true;
                        }
                        // Landing on a Goomba after the ball passes is a distinct
                        // contact. A possible side hit still rules out this escape.
                        immediate_cover
                            && e["category"] == "enemy_goomba"
                            && e["collider_observed"] == true
                            && e["contact_frame"].is_null()
                            && e["reachability_frame"].is_null()
                            && e["possible_stomp_frame"].as_u64().is_some_and(|at| {
                                at > hit as u64
                                    && e["exact_frames"].as_u64().is_some_and(|end| end >= at)
                            })
                    })
                })
            && contact(&s.points).is_none()
    };
    let best = |same_goal: bool| {
        (0..plans.len())
            .filter(|&i| (plans[i].goal.id == base.goal.id) == same_goal && valid(i))
            .max_by(|&a, &b| {
                crate::junior::controller::compare(&plans[a], &scores[a], &plans[b], &scores[b])
            })
    };
    let near = best(true).or_else(|| if immediate_cover { best(false) } else { None })?;

    Some(near)
}
