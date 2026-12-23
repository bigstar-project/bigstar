//! Strike an active block under a grounded opponent. A used box with the
//! same silhouette stops ascent but does not produce the observed knockdown.
use super::{geometry::Body, opponent, ordinary_state, risks};
use crate::junior::observation::{flag, terrain_cell, wrap};
use crate::junior::{candidates::position, self_forecast, types::World};

pub(crate) struct Hit {
    pub held: i64,
    pub at: usize,
    pub tile: (i64, i64),
}

pub(crate) fn intercept(w: &World<'_>) -> Option<Hit> {
    if !w.motion.grounded
        || w.other_stars < 1
        || !matches!(w.form, 1 | 2)
        || w.step != 6
        || w.input_delay != 2
        || w.previous & 3 != 0
        || !flag(&w.other["contact"]["tileGround"])
        || flag(&w.other["contact"]["colliderGround"])
        || flag(&w.other["dead"])
        || !flag(&w.other["found"])
        || flag(&w.other["visual"]["mega"])
        || w.other_raw["damageCooldownRaw"] != 0
        || w.other_raw["damageGuardFlagRaw"] != 0
        || w.other_raw["damageGuardTimerRaw"] != 0
        || w.other_raw["physicsFlagRaw"].as_u64()? & 0x20 != 0
        || !ordinary_state(w)
    {
        return None;
    }
    let (x, depth) = position(w.other)?;
    let center = (x / 16.).floor() * 16. + 8.;
    if (w.motion.depth - depth - 64.).abs() > 0.01
        || depth.rem_euclid(16.) != 0.
        || wrap(w.motion.x, center).abs() > 32.
    {
        return None;
    }
    let standing_on_brick = terrain_cell(w.other, 0., 1.) == Some(0x8011)
        && terrain_cell(w.me, wrap(center, w.motion.x), -63.) == Some(0x8011);

    let body = Body::player(w.me, w.form);
    if !body.known {
        return None;
    }
    // Only count a launch that hits before the next input can substantially
    // steer it. Re-evaluate the changed floor and loose star on the next tick.
    let limit = w.input_delay + w.step + 1;
    let rival = opponent::forecast(w, limit + 1);
    let mut best = None;
    let mut best_offset = f64::INFINITY;
    for held in [2066, 2082, 2050] {
        let mut keys = w.pending_inputs.clone();
        keys.resize(limit, held);
        let (path, _) = self_forecast::forecast(w, &keys);
        let Some(index) = path.iter().position(|p| p.contact == Some("ceiling")) else {
            continue;
        };
        let at = index + 1;
        let head = path[index].state;
        let fixed = standing_on_brick
            && (-6. ..7.).contains(&wrap(head.x, center))
            && rival
                .points
                .get(..=at)?
                .iter()
                .all(|r| r.grounded && r.depth == depth && wrap(r.x, center).abs() < 8.);
        let tile_x = if fixed {
            center
        } else {
            {
                let Some(tile) = moving_target(w, &rival, at, head.x, depth) else {
                    continue;
                };
                tile
            }
        };
        let offset = wrap(head.x, tile_x);
        // The left head sensor can straddle a tile boundary while the
        // centre and right sensor hit this block. Never choose between two
        // solids on this evidence; require observed air beside the tile.
        let outer_edge = (-7. ..-6.).contains(&offset)
            && super::known_tile(w, tile_x - 16., depth + 1.) == Some(false);
        if !path.get(w.input_delay).is_some_and(|p| p.launch)
            || (head.depth - depth - 43.).abs() > 0.01
            || !((-6. ..7.).contains(&offset) || outer_edge)
            || offset.abs() >= best_offset
        {
            continue;
        }
        let risk = risks::assess(w, &path[..at], body, true, w.input_delay + w.step);
        if risk.detail["pit_penalty"] != 0. || !risk.detail["entities"].as_array()?.is_empty() {
            continue;
        }
        best_offset = offset.abs();
        best = Some(Hit {
            held,
            at,
            tile: (
                ((tile_x / 16.).floor() as i64).rem_euclid(64),
                (depth / 16.) as i64,
            ),
        });
    }
    best
}

// The upward collision modifies the tile first. The opponent reacts one tick
// later. Check their footprint at both updates, including a tile boundary
// crossed during our ascent. This is a conservative overlap test, not an
// assertion about the game's exact radius for knocking a player over.

fn moving_target(
    w: &World<'_>,
    rival: &opponent::Nominal,
    at: usize,
    head_x: f64,
    depth: f64,
) -> Option<f64> {
    let (x, _) = position(w.other)?;
    let tile = (head_x / 16.).floor() * 16. + 8.;
    let mask = terrain_cell(w.me, wrap(tile, w.motion.x), -63.)?;
    if !(mask == 0x8011 || (mask == 0x9005) || (mask == 0x8005))
        || terrain_cell(w.other, wrap(tile, x), 1.) != Some(mask)
    {
        return None;
    }
    let path = rival.points.get(..=at)?;
    let body = Body::player(w.other, w.other_raw["currentPowerupRaw"].as_i64()?);
    if !body.known || path.iter().any(|p| !p.grounded || p.depth != depth) {
        return None;
    }
    let distance = |i: usize| wrap(path[i].x + body.cx, tile).abs();
    let edge = 8. + body.hw;
    (distance(at - 1) <= edge - 1. && distance(at) <= edge - 2.).then_some(tile)
}
