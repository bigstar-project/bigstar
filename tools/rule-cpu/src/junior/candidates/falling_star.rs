use super::Goal;
use crate::junior::{navigation::GrassNavigator, observation::solid};

pub(super) fn late_from_bank(
    nav: &GrassNavigator,
    x: f64,
    feet: f64,
    speed: f64,
    star: &Goal,
) -> bool {
    use crate::junior::observation::wrap;
    const FLOOR: f64 = 272.;
    if star.vy != 4.
        || star.vx.abs() != 1.
        || feet > FLOOR + 1.
        || !(240. ..352.).contains(&star.depth)
    {
        return false;
    }
    let Some((left, right)) = crate::junior::shaft_geometry::banks(nav, star.x) else {
        return false;
    };
    let time_to_floor = ((FLOOR - star.depth) / star.vy).ceil().max(0.);
    let mouth = star.x + star.vx * time_to_floor;
    if time_to_floor > 0. && !(6. ..=right - left - 6.).contains(&wrap(mouth, left)) {
        return false;
    }
    let col = (left / 16.).floor() as i64;
    for y in 17..=24 {
        for dx in 0..=1 {
            if !nav
                .mask(((col + dx).rem_euclid(64), y))
                .is_some_and(|m| !solid(Some(m)))
            {
                return false;
            }
        }
        if y <= 21
            && ![-1, 2].iter().all(|&dx| {
                nav.mask(((col + dx).rem_euclid(64), y))
                    .is_some_and(|m| solid(Some(m)))
            })
        {
            return false;
        }
    }
    // Give the player top horizontal speed immediately and a full 12px of
    // reach across the lip. Once the star is a body length below the bank,
    // ordinary free fall cannot close on another body at terminal speed.
    let from_left = wrap(x, left);
    let distance = (-from_left).max(from_left - (right - left)).max(0.);
    let earliest = (distance - 12.).max(0.) / speed.abs().max(3.);
    distance > 12. && star.depth + earliest * star.vy > FLOOR + 24.
}

/// The drop can remain visible after passing the bottom of a grassland shaft.
/// Allow a generous 24px pickup margin and twice the ordinary terminal speed
/// for a player trying to catch it. Keep any drop that might still bounce.
pub(super) fn out_of_reach(nav: &GrassNavigator, feet: f64, goal: &Goal) -> bool {
    const DEATH_DEPTH: f64 = 360.;
    const MARGIN: f64 = 24.;
    if goal.depth < 288. || goal.vy != 4. || goal.vx.abs() != 1. {
        return false;
    }
    let remaining = ((DEATH_DEPTH + MARGIN - goal.depth) / goal.vy)
        .ceil()
        .max(0.);
    if goal.depth - feet <= MARGIN + (8. - goal.vy) * remaining {
        return false;
    }
    // Horizontal reflection inside a shaft does not increase horizontal speed.
    // Include both directions and the item's width. A new upper surface in
    // this envelope or an unknown cell leaves the goal available.
    let reach = remaining * goal.vx.abs() + 8.;
    let left = ((goal.x - reach) / 16.).floor() as i64;
    let right = ((goal.x + reach) / 16.).floor() as i64;
    let first = (goal.depth / 16.).floor() as i64;
    // The recorded bottom rows of Grassland are empty below the death plane.
    // Include them to preserve rebounds from lower platforms if present.
    for x in left..=right {
        let col = x.rem_euclid(64);
        for row in first..=28 {
            let Some(mask) = nav.mask((col, row)) else {
                return false;
            };
            if solid(Some(mask)) && !nav.mask((col, row - 1)).is_some_and(|m| solid(Some(m))) {
                return false;
            }
        }
    }
    true
}

pub(crate) fn prefer_supported_drop(
    w: &crate::junior::types::World<'_>,
    plans: &[crate::junior::types::Candidate],
    scores: &[crate::junior::types::Assessment],
    selected: usize,
) -> Option<usize> {
    use crate::junior::observation::array;
    use crate::junior::types::GoalKind;

    let current = &plans[selected].goal;
    if current.kind != GoalKind::DroppedStar || !matches!(w.form, 0..=2) {
        return None;
    }
    let id = current.id.strip_prefix("entity:")?.parse::<i64>().ok()?;
    if current.depth < 240. || current.vy != 4. || current.vx.abs() != 1. {
        return None;
    }
    let actors = array(&w.decision["observation"]["entities"]);
    if !actors
        .iter()
        .any(|a| a["actorGuid"] == id && a["objectId"] == 34 && a["state"] == 1)
        || !crate::junior::self_forecast::spawn_pipe::registered(w).is_empty()
        || !(late_from_bank(
            w.navigator,
            w.motion.x,
            w.motion.depth,
            w.motion.vx,
            current,
        ) || out_of_reach(w.navigator, w.motion.depth, current))
    {
        return None;
    }
    let old = &scores[selected].components;
    let risk = old["risk_penalty"].as_f64()?;
    let descent = old["unsupported_descent_penalty"].as_f64()?;
    (0..plans.len())
        .filter(|&i| {
            let goal = &plans[i].goal;
            let score = &scores[i];
            // Only first_support creates this anchor after tracing the moving
            // drop to a visible floor. Shadowing an airborne actor is insufficient.
            goal.kind == GoalKind::DroppedStar
                && goal.id.starts_with("drop-support:")
                && goal.depth <= 272.
                && !score.immediate_danger
                && score.score.is_finite()
                && score.predicted_frames >= w.input_delay + w.step
                && score.components["risk_penalty"]
                    .as_f64()
                    .is_some_and(|p| p <= risk)
                && score.components["unsupported_descent_penalty"]
                    .as_f64()
                    .is_some_and(|p| p <= descent)
        })
        .max_by(|&a, &b| {
            crate::junior::controller::compare(&plans[a], &scores[a], &plans[b], &scores[b])
        })
}
