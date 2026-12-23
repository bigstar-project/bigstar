//! A shot descending onto the top face of a visible block may bounce and
//! catch a retreating jumper. Do not assume a remembered brick still exists.

use super::{contact, Assessment, Body, Candidate, Flight};
use super::{observed_tile, Track, World};
use crate::junior::evaluation::projectile_motion;
use crate::junior::observation::{terrain_cell, wrap};
use serde_json::Value;

pub(super) fn project(w: &World<'_>, e: &Value, horizon: usize) -> Option<Track> {
    let (origin, speed) = projectile_motion::observed(e)?;
    if speed.1 >= 0. {
        return None;
    }
    let row = (origin.1 / 16.).floor() as i64 + 1;
    let top = row as f64 * 16.;
    let mut depth = origin.1;
    let mut vy = speed.1;
    for tick in 1..=w.step.min(horizon) {
        depth -= vy;
        if depth < top {
            vy = (vy - 0.4375).max(-4.);
            continue;
        }
        let x = origin.0 + tick as f64 * speed.0;
        let tile = (((x / 16.).floor() as i64).rem_euclid(64), row);
        let mask = w.navigator.mask(tile)?;
        if !matches!(mask, 0x8005 | 0x9005 | 0x8009 | 0x8011)
            || terrain_cell(w.me, wrap(x, w.motion.x), top + 1. - w.motion.depth) != Some(mask)
        {
            return None;
        }
        // Reinterpret only the downward probe at the time of the crossing.
        // The ordinary hull check still rejects obstructions above the face.
        let track = projectile_motion::project_with_tiles_at::<true>(
            origin,
            speed,
            horizon.min(48),
            &|at, key| {
                if at == tick && key == tile {
                    Some(1)
                } else {
                    observed_tile(w, key)
                }
            },
        );
        return track
            .points
            .get(tick - 1)
            .is_some_and(|p| p.1 == top)
            .then_some(track);
    }
    None
}

pub(super) fn shorter_arc(
    w: &World<'_>,
    base: &Candidate,
    old: &Assessment,
    flights: &[Flight],
    body: Body,
    through: usize,
) -> Option<(Candidate, Assessment)> {
    if w.motion.vy <= 0. || w.previous & 3 == 0 || base.inputs.first()? & 3 == 0 {
        return None;
    }
    // Compare the same horizontal command and a lower arc. A viable exit
    // after the next decision is required: a forecast ending at a pipe wall
    // before the ball arrives is not evidence that the jump is safe.
    for steer in [None, Some(0), Some(16), Some(32)] {
        let mut plan = base.clone();
        for (i, mask) in plan.inputs.iter_mut().enumerate() {
            *mask &= !3;
            if let Some(dir) = steer.filter(|_| i >= w.step) {
                *mask = (*mask & !48) | dir;
            }
        }
        let score = crate::junior::evaluation::evaluate(w, &plan);
        if score.points.len() < through
            || !score.points.last_chunk::<6>().is_some_and(|tail| {
                tail.iter().all(|p| {
                    p.state.grounded
                        && [-5., 5.].iter().all(|dx| {
                            crate::junior::evaluation::known_tile(
                                w,
                                p.state.x + dx,
                                p.state.depth + 1.,
                            ) == Some(true)
                        })
                })
            })
            || score.components["risk"]["pit_penalty"] != 0.
            || score.components["risk"]["opponent"]["penalty"].as_f64()?
                > old.components["risk"]["opponent"]["penalty"].as_f64()?
            || score.components["risk"]["entities"]
                .as_array()?
                .iter()
                .any(|e| e["category"] != "player_fireball")
            || flights.iter().any(|f| {
                let n = score.points.len().min(f.track.points.len());
                let dir = wrap(f.track.points[0].0, f.origin.0).signum();
                let past = dir * wrap(f.track.points[n - 1].0, score.points[n - 1].state.x);
                past <= body.hw + 4. || contact(w, f, body, &score.points[..n], 1.).is_some()
            })
        {
            continue;
        }
        plan.id.push_str(":release_under_visible_shot");
        plan.reason = "Lower the rising arc and land after a visible shot has passed".into();
        return Some((plan, score));
    }
    None
}
