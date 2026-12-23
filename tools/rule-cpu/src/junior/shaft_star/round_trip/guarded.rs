//! Against a shooter covering the shaft from high ground, let a visible pair
//! of fireballs pass during the protection already earned after recoil.
//! Protection is only required through the kick. Return to the bank is
//! predicted separately and can be cancelled by a new threat or a deviation.
use super::{evaluation, flag, wrap, Candidate, Goal, GoalKind, Route, World};
use crate::junior::{observation::array, physics::ground_velocity};

fn airborne_shots<'a>(w: &'a World<'_>) -> impl Iterator<Item = Option<(f64, f64)>> + 'a {
    array(&w.decision["observation"]["entities"])
        .iter()
        .filter_map(|e| {
            if e["category"] != "player_fireball"
                || (e["entityUpdateStateFound"] == 1 && e["entityUpdateStateRaw"] == 2)
                || (flag(&e["ownerVerified"]) && e["owner"].as_u64() == Some(w.player as u64))
            {
                return None;
            }
            if !flag(&e["ownerVerified"]) || e["owner"].as_u64() != Some((1 - w.player) as u64) {
                return Some(None);
            }
            let (Some(x), Some(vx)) = (e["pos"]["x"].as_f64(), e["vel"]["x"].as_f64()) else {
                return Some(None);
            };
            Some(Some((x / 4096., vx / 4096.)))
        })
}

fn guard(w: &World<'_>) -> usize {
    w.raw["damageCooldownRaw"]
        .as_u64()
        .filter(|f| *f <= 60)
        .unwrap_or_default() as usize
}

pub(super) fn opening(w: &World<'_>, goal: &Goal, plans: &[Candidate]) -> bool {
    if guard(w) == 0
        || w.stars >= w.other_stars
        || !w.motion.grounded
        || !evaluation::ordinary_state(w)
        || !flag(&w.other["found"])
        || flag(&w.other["dead"])
        || w.other_raw["currentPowerupRaw"] != 2
        || w.other_raw["requestedPowerupRaw"] != 2
        || w.other_raw["transitioningRaw"] != 0
        || w.other["visual"]["mega"] != 0
        || w.other["visual"]["starInvincible"] != 0
        || plans.iter().any(|p| p.goal.kind == GoalKind::DroppedStar)
    {
        return false;
    }
    let (Some(x), Some(y), Some(vx)) = (
        w.other["pos"]["x"].as_f64(),
        w.other["pos"]["y"].as_f64(),
        w.other["vel"]["x"].as_f64(),
    ) else {
        return false;
    };
    let dir = wrap(goal.x, w.motion.x).signum();
    if wrap(x / 4096., goal.x) * dir < 96. || vx * dir < 0. || w.motion.depth + y / 4096. < 32. {
        return false;
    }
    // Require a pair from the far bank, both travelling toward our side.
    // Do not assume an off-screen, missing or ambiguous projectile went by.
    let mut n = 0;
    for shot in airborne_shots(w) {
        let Some((x, vx)) = shot else { return false };
        if !(vx * dir <= -3. && (-48. ..=144.).contains(&(wrap(x, w.motion.x) * dir))) {
            return false;
        }
        n += 1;
    }
    n == 2
}

pub(super) fn may_continue(w: &World<'_>) -> bool {
    if w.other["visual"]["mega"] != 0 || w.other["visual"]["starInvincible"] != 0 {
        return false;
    }
    guard(w) > w.input_delay + w.step
        || airborne_shots(w).all(|shot| {
            let Some((x, vx)) = shot else { return false };
            let gap = wrap(x, w.motion.x);
            gap.abs() > 24. && vx * gap > 0.
        })
}

pub(super) fn protected_through_kick(w: &World<'_>, r: &Route) -> bool {
    let Some(touch) = evaluation::potential_pickup_frame(w, &r.goal, &r.path) else {
        return false;
    };
    let Some(kick) = r.path.iter().position(|p| p.launch && !p.was_grounded) else {
        return false;
    };
    let Some(x) = w.other["pos"]["x"].as_f64().map(|v| v / 4096.) else {
        return false;
    };
    let end = w.input_delay + r.controls.len();
    if touch.max(kick) + 1 >= guard(w)
        || kick >= end
        || wrap(r.path[end - 1].state.x, r.goal.x) * wrap(x, r.goal.x) >= 0.
    {
        return false;
    }
    // Budget for the opponent to rush back before the kick even if
    // they stop camping on this very frame.
    let (mut v, mut reach) = (0., 0.);
    r.path[..=kick].iter().all(|p| {
        v = ground_velocity(v, 1, true);
        reach += v;
        wrap(p.state.x, x).abs() > 16. + reach
    })
}
