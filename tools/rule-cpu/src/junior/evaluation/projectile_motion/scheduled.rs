//! Time and foot-relative origin of the next shot recorded by the throw clock.
use crate::junior::observation::{flag, wrap};
use crate::junior::types::World;

pub(crate) fn airborne_release(
    w: &World<'_>,
    path: &[crate::junior::physics::Motion],
) -> Option<(usize, f64, f64, f64)> {
    let (delay, offset, speed) = timing(w, 4)?;
    // The hand position at the last pre-release update is foot-relative.
    // Reconstruct the motion of the thrower rather than holding y constant.
    if delay == 1 {
        return scheduled_shot(w, 1);
    }
    let motion = path.get(delay - 2)?;
    Some((delay, motion.x + offset / 4096., motion.depth, speed))
}
pub(crate) fn scheduled_shot(w: &World<'_>, within: usize) -> Option<(usize, f64, f64, f64)> {
    let (delay, offset, speed) = timing(w, within)?;
    let mut x = (w.other["pos"]["x"].as_f64()? + offset) / 4096.;
    if delay > 1 {
        // Grounded throws use the foot position one update before release.
        if !flag(&w.other["contact"]["tileGround"]) {
            return None;
        }
        x += (delay - 1) as f64 * w.other["vel"]["x"].as_f64()? / 4096.;
    }
    let depth = -w.other["pos"]["y"].as_f64()? / 4096.;
    if !(0. ..=160.).contains(&(speed * wrap(w.motion.x, x) / 3.625))
        || (depth - w.motion.depth).abs() > 96.
    {
        return None;
    }
    Some((delay, x, depth, speed))
}

fn timing(w: &World<'_>, within: usize) -> Option<(usize, f64, f64)> {
    let clock = &w.other_raw["fireThrowClock"];
    let current = clock["position"].as_i64()?;
    let speed = clock["speed"].as_i64()?;
    let end = clock["settings"].as_u64()? & 0x3fff_ffff;
    if w.other_raw["behaviorStepRaw"] != 1
        || w.other_raw["currentPowerupRaw"] != 2
        || !flag(&w.other["found"])
        || flag(&w.other["dead"])
        || end <= 16385
        || !(0..=16384).contains(&current)
        || speed <= 0
    {
        return None;
    }
    let delay = usize::try_from((16384 - current) / speed + 1).ok()?;
    if delay > within {
        return None;
    }
    let (offset, speed) = match clock["releaseDirectionRaw"].as_i64()? {
        0 => (58028., 3.625),
        1 => (-52449., -3.625),
        _ => return None,
    };
    Some((delay, offset, speed))
}
