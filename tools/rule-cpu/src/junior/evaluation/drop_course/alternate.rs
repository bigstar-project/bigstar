//! Inspect the motion of every candidate, even when its original route
//! points at an item or a landing. Do not give credit for a static marker.
use super::*;
use crate::junior::types::Goal;
use std::collections::BTreeSet;

pub(crate) fn choose(
    w: &World<'_>,
    plans: &[Candidate],
    scores: &[Assessment],
    selected: usize,
) -> Option<(Candidate, Assessment)> {
    let base = &plans[selected];
    let old = &scores[selected];
    if base.id.starts_with("drop_course:")
        || w.step != 6
        || !matches!(w.form, 1 | 2)
        || !matches!(
            base.goal.kind,
            GoalKind::DroppedStar
                | GoalKind::Landing
                | GoalKind::NaturalStar
                | GoalKind::Attack
                | GoalKind::Retreat
        )
        || (base.goal.kind == GoalKind::NaturalStar
            && old.components["target"]["potential_overlap_frame"].is_number())
    {
        return None;
    }
    let entities = array(&w.decision["observation"]["entities"]);
    let mut drops = entities.iter().filter(|e| drop_flight::active_drop(e));
    let e = drops.next()?;
    // With multiple simultaneous stars a direct switch may concede the other
    // one. A single observed actor lets us check the whole existing route.
    if drops.next().is_some() || !ordinary_state(w) || !crate::junior::self_forecast::enabled(w) {
        return None;
    }
    let ready = e["dropState"]["pickupTimer"].as_u64()? as usize;
    let x = e["pos"]["x"].as_f64()? / 4096.;
    if ready > 40 || wrap(x, w.motion.x).abs() > 144. {
        return None;
    }
    let uid = e["actorGuid"].as_u64()?;
    let body = Body::player(w.me, w.form);
    let flight = drop_flight::from_launch(w, e, w.horizon)?;
    let at = |s: &Assessment| drop_flight::first_contact(&flight, body, &s.points, ready.max(1));
    if !body.known || flight.len() < ready || at(old).is_some() {
        return None;
    }
    let mut candidates = Vec::new();
    let mut seen = BTreeSet::new();
    for (plan, s) in plans.iter().zip(scores) {
        if s.immediate_danger || !s.score.is_finite() {
            continue;
        }
        let Some(t) = at(s) else {
            continue;
        };
        if t <= w.input_delay || t > w.input_delay + plan.inputs.len() {
            continue;
        }
        let used = &plan.inputs[..t - w.input_delay];
        if used.iter().any(|b| b & !(2048 | 48 | 3) != 0) || !seen.insert(used) {
            continue;
        }
        candidates.push((t, plan, s.points[t - 1].state.vx));
    }
    if candidates.is_empty() {
        return None;
    }
    candidates.sort_by_key(|(t, plan, _)| (*t, plan.inputs[0] & 3 != 0, &plan.id));
    let shots = ApproachShots::observe(w, w.horizon + 12 * w.step)?;
    for (hit, route, vx) in candidates.into_iter().take(3) {
        let dir = if vx == 0. { 0 } else { vx.signum() as i64 };
        let Some(exit) = exit_after_contact(w, body, &shots, route, hit, dir, old) else {
            continue;
        };
        let plan = Candidate {
            id: format!("drop_course:{uid}"),
            goal: Goal {
                id: format!("entity:{uid}"),
                kind: GoalKind::DroppedStar,
                x,
                depth: -e["pos"]["y"].as_f64()? / 4096.,
                vx: e["vel"]["x"].as_f64()? / 4096.,
                vy: -e["vel"]["y"].as_f64()? / 4096.,
                value: 110.,
                waypoint: None,
                waypoint_jump: false,
            },
            inputs: exit.inputs,
            reason: "Take the available route that crosses the moving star and reaches safe ground"
                .into(),
        };
        let mut score = evaluate(w, &plan);
        if score.immediate_danger || at(&score) != Some(hit) {
            continue;
        }
        score.components["drop_course"] = json!({"actor":uid,"source":route.id,"contact":hit,
            "supported":exit.through,"risk":exit.risk});
        return Some((plan, score));
    }
    None
}
