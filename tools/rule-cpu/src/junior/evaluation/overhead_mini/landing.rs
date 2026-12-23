//! Shorten an existing jump only if it still reaches a raised support
//! and passes the falling coin Mini's column before it can touch us.
use super::{momentum, Assessment, Body, Candidate, GoalKind, World};
use crate::junior::evaluation::{evaluate, known_tile, ordinary_state, risk_until_handoff};
use crate::junior::observation::wrap;
use serde_json::Value;

pub(super) fn shorten(
    w: &World<'_>,
    item: &Value,
    base: &Candidate,
    old: &Assessment,
) -> Option<(Candidate, Assessment)> {
    if w.form != 2
        || !ordinary_state(w)
        || w.raw["requestedPowerupRaw"] != 2
        || w.raw["controlStateRaw"] != 0
        || w.raw["transitioningRaw"] != 0
        || w.motion.grounded
        || w.motion.vy <= 0.
        || w.previous & 3 == 0
        || base.inputs.first()? & 3 == 0
        || !matches!(base.goal.kind, GoalKind::Retreat | GoalKind::Hold)
        || !matches!(item["settings"].as_i64(), Some(0x1099 | 0x11099))
        || item["entityUpdateStateRaw"] != 0
    {
        return None;
    }
    let clock = &item["coinDisplayClock"];
    if clock["phase"] != 0
        || clock["anchorModeRaw"] != 0
        || clock["playerIndexRaw"].as_u64() != Some(w.player as u64)
    {
        return None;
    }
    let first = usize::try_from(clock["remaining"].as_u64()?)
        .ok()?
        .checked_add(2)?;
    let depth = -item["pos"]["y"].as_f64()? / 4096.;
    let body = Body::player(w.me, w.form);
    if !body.known
        || first > w.horizon
        || momentum::touches(w, &old.points, body, depth, first, 0.) != Some(true)
    {
        return None;
    }
    let mut plan = base.clone();
    for h in &mut plan.inputs {
        *h &= !3;
    }
    let mut score = evaluate(w, &plan);
    let end = score.points.iter().position(|p| p.state.grounded)?;
    let landing = score.points[end].state;
    // A pipe lip can catch the leading foot before the centre crosses the
    // edge. Require movement into the platform, never away from its edge.
    let support = landing.x + landing.vx.signum() * 5.;
    let target = known_tile(w, support, landing.depth + 1.)?;
    if end + 1 < first
        || landing.depth > 256.
        || !target
        || score.immediate_danger
        || score.points[..=end]
            .iter()
            .any(|p| p.contact == Some("incoming_fire_hit"))
        || risk_until_handoff(w, &score.points, end + 1)
            > risk_until_handoff(w, &old.points, end + 1)
    {
        return None;
    }
    // The item's horizontal anchor is the owner's position one update before
    // free fall. Verify the head clears that frame too. Later we can safely
    // stop projecting vertical motion once the horizontal intervals separate.
    let anchor = score.points[first - 2].state;
    let mut separated = false;
    for (i, p) in score.points[first - 2..=end].iter().enumerate() {
        let t = i as f64;
        let (x, y) = body.center(p.state);
        let gap = wrap(x, anchor.x + 1.);
        if gap.abs() > body.hw + 7. {
            separated = true;
            if gap * p.state.vx < 0. {
                return None;
            }
        } else if separated || y - body.hh <= depth + 0.15625 * t * (t + 1.) / 2. + 1. {
            return None;
        }
    }
    if !separated {
        return None;
    }
    plan.id = "short_jump_past_coin_mini".into();
    plan.reason = "Release jump below the falling Mini while keeping the raised landing".into();
    score.components["mini_landing"] = serde_json::json!({"guid":item["actorGuid"],"first_down":first,"column":anchor.x,"landing":[end+1,landing.x,landing.depth]});
    Some((plan, score))
}
