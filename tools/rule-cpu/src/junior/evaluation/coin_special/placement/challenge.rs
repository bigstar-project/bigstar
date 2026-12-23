//! Keep fighting for stars if the other player cannot threaten the drop.
//! Applies only to steering the display. Once released, the normal landing
//! solver can still take the item, even when this test rejected a detour.
use crate::junior::observation::{flag, wrap};
use crate::junior::types::{Assessment, Candidate, World};

fn challenge(x: f64, vx: f64, foe: f64, other_vx: f64, remaining: usize) -> bool {
    // A line of approach, not a claim that the owner will coast through a
    // wall. A near rival may turn, including when they are already passing
    // over the owner's head. A distant rival must be closing on the column.
    let column = x + vx * remaining as f64;
    let gap = wrap(column, foe);
    let mut speed = other_vx * gap.signum();
    if wrap(x, foe).abs() >= 128. && speed <= 0. {
        return false;
    }
    // Same pre-bounce horizon as Special::contact. Give the rival 24px
    // of slack for the collision rectangles and the sampling interval.
    let mut reach = 24.;
    for _ in 0..remaining + 44 {
        reach += speed.max(0.);
        speed = (speed + 0.078125).min(3.);
    }
    gap.abs() <= reach
}

pub(crate) fn warranted(
    w: &World<'_>,
    fast: &Candidate,
    score: &Assessment,
    active: Option<&(i64, Candidate)>,
) -> bool {
    // The route remains subject to the physical checks on every decision.
    // Do not cancel an already verified catch because the rival turned away.
    if active.is_some_and(|(t, p)| *t + 6 == w.frame && p.id == fast.id) {
        return true;
    }
    let Some(left @ 1..=61) = score.components["award_placement"]["lock"].as_u64() else {
        return false;
    };
    let (Some(x), Some(vx)) = (w.other["pos"]["x"].as_f64(), w.other["vel"]["x"].as_f64()) else {
        return false;
    };
    flag(&w.other["found"])
        && !flag(&w.other["dead"])
        && challenge(
            w.motion.x,
            w.motion.vx,
            x / 4096.,
            vx / 4096.,
            left as usize,
        )
}
