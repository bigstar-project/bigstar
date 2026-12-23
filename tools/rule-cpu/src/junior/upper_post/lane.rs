//! Enter the upper route with momentum from the middle ledge during a lull.
//! The next collectible, equipment and airborne hazards can still interrupt.
//! This is independent of how long to hold a position once we are up there.
use super::*;

mod stepping;

pub(super) fn route(
    w: &World<'_>,
    base: &Candidate,
    active: Option<&(i64, Candidate)>,
) -> Option<(Candidate, Assessment)> {
    if w.input_delay != 2
        || w.step != 6
        || w.stars <= 0
        || w.other_stars <= 0
        || w.form != 2
        || w.other_raw["currentPowerupRaw"] != 2
        || !matches!(
            base.goal.kind,
            GoalKind::Attack
                | GoalKind::Retreat
                | GoalKind::Patrol
                | GoalKind::Hold
                | GoalKind::Landing
        )
        || base.id.starts_with("prepare_star:")
    {
        return None;
    }

    if let Some(proposal) = stepping::route(w, base, active) {
        return Some(proposal);
    }
    let ongoing = active.is_some_and(|(t, p)| *t + 6 == w.frame && p.id == CLIMB);
    if w.motion.grounded && (w.motion.depth - LEVEL).abs() < 1. {
        // Don't start a new route here. Only stay on a verified section
        // of the shelf while the opponent is in or approaching firing range.
        let shelf = Shelf::find(w)?;
        if !shelf.inside(w.motion.x) {
            return None;
        }
        let dx = wrap(w.other["pos"]["x"].as_f64()? / 4096., w.motion.x);
        let below = -w.other["pos"]["y"].as_f64()? / 4096. - LEVEL;
        if below < 32. || !(32. ..=224.).contains(&dx.abs()) {
            return None;
        }
    } else if !ongoing {
        if !w.motion.grounded || (w.motion.depth - LEVEL - 64.).abs() > 1. {
            return None;
        }
        let shelf = Shelf::find(w)?;
        let toward = shelf.side(w.motion.x);
        let dx = wrap(w.other["pos"]["x"].as_f64()? / 4096., w.motion.x);
        if toward as f64 * w.motion.vx < 1. || dx.abs() < 180. {
            return None;
        }
    }
    // choose checks the current support, other player's motion, visible
    // stars and newly occupied path again before taking another six frames.
    choose(w, base, active)
}
