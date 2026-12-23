//! Give up a contested stair lip before getting pinned. Only for a lead:
//! when we are behind the same delay can give away an attack or the star.
use super::{array, wrap, Assessment, Candidate, GoalKind, Opening, World};

pub(super) fn risk(w: &World<'_>, base: &Candidate, old: &Assessment, opening: &Opening) -> bool {
    if w.stars <= w.other_stars
        || w.other_raw["currentPowerupRaw"] != 2
        || w.other_raw["damageStateRaw"] != 0
        || w.other_raw["transitioningRaw"] != 0
        || w.other_raw["controlStateRaw"] != 0
        || matches!(base.goal.kind, GoalKind::Landing | GoalKind::Box)
        || array(&w.decision["observation"]["entities"])
            .iter()
            .any(|e| e["category"] == "dropped_star_item" && e["state"] == 1)
    {
        return false;
    }
    let Some((x, depth)) = crate::junior::candidates::position(w.other) else {
        return false;
    };
    let Some(vx) = w.other["vel"]["x"].as_f64() else {
        return false;
    };
    let inward = opening.across as f64;
    let lip = inward * wrap(opening.middle, w.motion.x);
    let distance = inward * wrap(w.motion.x, x);
    if !(15. ..=46.).contains(&lip)
        || !(8. ..=120.).contains(&distance)
        || !(116. ..=264.).contains(&depth)
    {
        return false;
    }
    // Allow one jump to get across while the rival is still climbing the
    // outside steps. Do not assume the rival will change direction at range.
    let closing = inward * vx / 4096.;
    if distance > 54. && (closing < 0.5 || distance - closing * 24. > 54.) {
        return false;
    }
    // If already jumping clear, don't spend the lead on a second evasion.
    old.points
        .iter()
        .skip(w.input_delay)
        .take(18)
        .filter(|p| {
            let d = inward * wrap(opening.middle, p.state.x);
            (8. ..=46.).contains(&d) && p.state.depth >= opening.floor - 32.
        })
        .count()
        >= w.step
}
