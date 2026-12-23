//! A Goomba falling from a high shelf can reach head height after the
//! ordinary risk horizon, when there is no longer room to reverse direction.
use super::{actors, known_tile, num, wrap, Tracks, World};
use serde_json::Value;

pub(super) fn through_fall(
    w: &World<'_>,
    e: &Value,
    available: usize,
    horizon: usize,
) -> Option<(Tracks, &'static str, usize)> {
    let x = num(&e["pos"]["x"]) / 4096.;
    let depth = -num(&e["pos"]["y"]) / 4096.;
    let vx = num(&e["vel"]["x"]) / 4096.;
    if available <= horizon
        || w.raw["damageCooldownRaw"] != 0
        || e["vel"]["y"].as_i64()? >= 0
        || depth >= w.motion.depth
        || wrap(x, w.motion.x).abs() > 104.
    {
        return None;
    }
    // Stop at the first touchdown, wall or unknown cell. A reversal at a
    // corner and subsequent walking need different motion assumptions.
    let (path, _) = actors::short_goomba(e, &|x, y| w.navigator.occupied(x, y), available.min(42));
    let mut track = Vec::new();
    let mut prev = depth;
    for p in path {
        let side = p.x + if vx > 0. { 7. } else { -8. };
        if known_tile(w, side, prev - 8.) != Some(false)
            || known_tile(w, side, p.depth - 8.) != Some(false)
            || known_tile(w, p.x, p.depth + 0.01).is_none()
        {
            break;
        }
        track.push((p.x, p.depth));
        if p.vy == 0. {
            break;
        }
        prev = p.depth;
    }
    let len = track.len();
    (len > horizon).then(|| (vec![track], "overhead_goomba_descent", len))
}
