//! A fire player moving away may leave enough time for a trip below the lip.
//! Check the whole return and a possible reversal, not just the outward jump.
use super::{evaluation, flag, wrap, Candidate, Goal, GoalKind, Route, World};
use crate::junior::{observation::array, physics::ground_velocity};

pub(super) fn departing(w: &World<'_>, goal: &Goal, plans: &[Candidate]) -> bool {
    if w.stars >= w.other_stars
        || !matches!(w.form, 0..=2)
        || !w.motion.grounded
        || w.step != 6
        || !flag(&w.other["found"])
        || flag(&w.other["dead"])
        || w.other_raw["currentPowerupRaw"] != 2
        || w.other_raw["requestedPowerupRaw"] != 2
        || w.other_raw["transitioningRaw"] != 0
        || w.other["visual"]["starInvincible"] != 0
        || w.other["visual"]["mega"] != 0
        || plans.iter().any(|p| p.goal.kind == GoalKind::DroppedStar)
    {
        return false;
    }
    let (Some(x), Some(vx)) = (w.other["pos"]["x"].as_f64(), w.other["vel"]["x"].as_f64()) else {
        return false;
    };
    let x = x / 4096.;
    if wrap(x, goal.x) * vx <= 0. || wrap(x, w.motion.x) * vx <= 0. {
        return false;
    }
    // Leave ordinary distant entries to the established policy. Do not follow
    // a departing player into an inbound shot they have already released.
    let gap = wrap(x, goal.x).abs().min(wrap(x, w.motion.x).abs());
    gap < 240.
        && !array(&w.decision["observation"]["entities"])
            .iter()
            .any(|e| {
                if e["category"] != "player_fireball"
                    || (flag(&e["ownerVerified"]) && e["owner"].as_u64() == Some(w.player as u64))
                    || (e["entityUpdateStateFound"] == 1 && e["entityUpdateStateRaw"] == 2)
                {
                    return false;
                }
                let (Some((x, _)), Some(vx)) = (
                    crate::junior::candidates::position(e),
                    e["vel"]["x"].as_f64(),
                ) else {
                    return true;
                };
                wrap(x, goal.x) * vx <= 0.
            })
}

pub(super) fn has_time(w: &World<'_>, r: &Route) -> bool {
    let Some(x) = w.other["pos"]["x"].as_f64().map(|x| x / 4096.) else {
        return false;
    };
    let Some(touch) = evaluation::potential_pickup_frame(w, &r.goal, &r.path) else {
        return false;
    };
    // Even a new shot fired immediately must not reach the dive before pickup.
    // A 24px margin includes the launch offset and contact widths. The bank is
    // still exposed after the kick. Also allow a full dash back from rest,
    // discarding any help from the opponent's existing outward momentum.
    let mut speed = 0.;
    let mut reach = 0.;
    let end = w.input_delay + r.controls.len();
    r.path.iter().take(end).enumerate().all(|(i, p)| {
        speed = ground_velocity(speed, 1, true);
        reach += speed;
        let gap = wrap(p.state.x, x).abs();
        (i > touch || gap > 24. + 3.625 * (i + 1) as f64) && gap > 16. + reach
    })
}
