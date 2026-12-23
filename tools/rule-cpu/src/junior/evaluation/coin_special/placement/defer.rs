//! If the first coarse step can continue the current fight or race,
//! reserve a physically supported catch as a fallback. This is a
//! one-step feasibility check, not permission to ignore the display.
use super::{
    buttons, evaluate, flag, on_solid_ground, potential_pickup_frame, self_forecast, wrap,
    Assessment, Body, Candidate, GoalKind, Special, World,
};
use crate::junior::observation::array;

fn witness(
    w: &World<'_>,
    item: &Special,
    base: &Candidate,
    fast: &Candidate,
    preserve_star: bool,
) -> Option<usize> {
    let lock = item.anchor_in;
    if !flag(&w.other["found"])
        || flag(&w.other["dead"])
        || lock <= 2 * w.step
        || fast.inputs.len() <= w.step
        || base.inputs.len() < w.step
        || !base.inputs[..w.step].iter().all(|m| *m == base.inputs[0])
    {
        return None;
    }
    let (foe, _) = crate::junior::candidates::position(w.other)?;
    let gap = wrap(foe, w.motion.x).abs();
    // Leave the current early interception in place if the rival is
    // near enough to challenge the item while its column still moves.
    if gap < 128. {
        return None;
    }
    let body = Body::player(w.me, w.form);
    let horizon = lock + 72;
    let deadline = fast.inputs.len() + w.step;
    let mut applied = w.pending_inputs.clone();
    applied.extend_from_slice(&base.inputs[..w.step]);
    applied.resize(horizon, 2048);
    let defer = w.input_delay + w.step;
    let prefix = self_forecast::forecast(w, &applied[..defer]).0;
    let vx = prefix.last()?.state.vx;
    let reverse = buttons(-vx.signum() as i64);
    let latest = (lock / w.step) * w.step;
    for brake in [0, 12, 24] {
        if brake != 0 && vx.abs() < 0.1 {
            break;
        }
        for start in [
            None,
            Some(latest),
            latest.checked_sub(12),
            latest.checked_sub(24),
        ] {
            if start.is_some_and(|f| f < w.step) {
                continue;
            }
            applied[defer..].fill(2048);
            applied[defer..defer + brake].fill(2048 | reverse);
            if let Some(t) = start {
                for m in &mut applied[t + w.input_delay..t + w.input_delay + 30] {
                    *m |= 2;
                }
            }
            let points = self_forecast::forecast(w, &applied).0;
            let Some(hit) = item.touch(w, body, &points, 3.) else {
                continue;
            };
            let x = points[lock - 1].state.x;
            // Require separation at the actual catch column, not just now.
            // 3px/f is a planning margin; not a bound after a hit.
            if hit > deadline
                || wrap(x, foe).abs() < 3. * (hit as f64) + 24.
                || !on_solid_ground(w, &points, hit)
                || points[..hit].iter().any(|p| p.contact == Some("ceiling"))
                || (preserve_star
                    && potential_pickup_frame(w, &base.goal, &points[..hit]).is_none())
            {
                continue;
            }
            let mut delayed = fast.clone();
            delayed.inputs = applied[w.input_delay..].to_vec();
            delayed.goal.x = x;
            // The ordinary lookahead can stop before the item drops.
            // Never infer the safety of that missing tail.
            let through_touch = World {
                horizon: w.horizon.max(hit),
                pending_inputs: w.pending_inputs.clone(),
                ..*w
            };
            let a = evaluate(&through_touch, &delayed);
            if a.points.len() < hit
                || a.immediate_danger
                || a.components["risk_penalty"].as_f64()? > 0.
                || a.components["unknown_terrain_fraction"].as_f64()? > 0.
                || a.components["unsupported_descent_penalty"].as_f64()? > 0.
            {
                continue;
            }
            return Some(hit);
        }
    }
    None
}

pub(crate) fn can_wait(
    w: &World<'_>,
    base: &Candidate,
    old: &Assessment,
    fast: &Candidate,
    score: &Assessment,
) -> bool {
    let info = &score.components["award_placement"];
    if info["resumed"] != false
        || w.step != 6
        || w.input_delay != 2
        || w.pending_inputs.len() != 2
        || w.form > 2
    {
        return false;
    }
    let Some(item) = array(&w.decision["observation"]["entities"])
        .iter()
        .find(|e| e["actorGuid"] == info["id"])
        .and_then(|e| Special::read_for(w, e, w.player, 60))
    else {
        return false;
    };
    let save_star = matches!(
        base.goal.kind,
        GoalKind::NaturalStar | GoalKind::DroppedStar
    ) && potential_pickup_frame(w, &base.goal, &old.points)
        .is_some_and(|t| t <= 48);
    witness(w, &item, base, fast, save_star).is_some()
}
