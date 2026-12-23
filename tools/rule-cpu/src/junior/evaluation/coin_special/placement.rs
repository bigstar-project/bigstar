//! Set the column of our own eight-coin award while it still follows us.
//! A low ceiling can otherwise intercept the whole fall. Include the queued
//! keys before forecasting the column and require a catch before the bounce.
use super::{
    array, buttons, evaluate, on_solid_ground, ordinary_state, potential_pickup_frame, wrap, Body,
    Special,
};
use crate::junior::observation::flag;
use crate::junior::{
    self_forecast,
    types::{Assessment, Candidate, Goal, GoalKind, World},
};
use serde_json::json;

pub(crate) mod challenge;

pub(crate) mod defer;

fn wait_inputs(w: &World<'_>, lock: usize, horizon: usize) -> Vec<Vec<i64>> {
    // Both cutting the stick and braking can be useful. While airborne
    // the deceleration can take longer than the remaining time to land.
    let reverse = buttons(-w.motion.vx.signum() as i64);
    let mut tapes = Vec::new();
    let latest = lock / w.step * w.step;
    let mut jumps = vec![None, Some(latest), Some(latest + w.step)];
    jumps.extend(
        [6, 18, 30]
            .into_iter()
            .filter_map(|n| latest.checked_sub(n))
            .map(Some),
    );
    for brake in (0..=30.min(latest + w.step)).step_by(w.step) {
        if brake > 0 && w.motion.vx.abs() < 0.1 {
            break;
        }
        for &delay in &jumps {
            let mut keys = vec![2048; horizon];
            keys[..brake].fill(2048 | reverse);
            if let Some(delay) = delay {
                keys[delay..delay + 30].iter_mut().for_each(|m| *m |= 2);
            }
            tapes.push(keys);
        }
    }
    tapes
}

// Only override the coarse uncertainty interval for a verified normal ball.
// The ROM-based flight must cover the *entire* horizon used in that interval.
// Keep any other hazard and all penalties on an ambiguous collision.

pub(crate) fn choose(
    w: &World<'_>,
    base: &Candidate,
    old: &Assessment,
    active: Option<&(i64, Candidate)>,
) -> Option<(Candidate, Assessment)> {
    let obs = &w.decision["observation"];
    let mut shown = array(&obs["entities"]).iter().filter_map(|e| {
        let item = Special::read_for(w, e, w.player, 60)?;
        Some((e["actorGuid"].as_u64()?, item))
    });
    let (guid, item) = shown.next()?;
    let id = format!("place_own_award:{guid}");
    let prior = active.filter(|(start, last)| last.id == id && w.frame - *start == 6);
    let lock = item.anchor_in;
    if shown.next().is_some()
        || (lock == 0 && prior.is_none())
        || w.step != 6
        || w.input_delay != 2
        || w.pending_inputs.len() != 2
        || w.horizon < 60
        || obs["stage"]["id"] != 0
        || obs["stage"]["group"] != 9
        || !(ordinary_state(w) || self_forecast::walking_shell_climb(w))
        || !self_forecast::enabled(w)
        || w.raw["requestedPowerupRaw"] != w.form
        || old.immediate_danger
        || base.inputs.first()? & (128 | 1024) != 0
        || [w.me, w.other]
            .iter()
            .any(|p| flag(&p["visual"]["starInvincible"]) || flag(&p["visual"]["mega"]))
    {
        return None;
    }
    let body = Body::player(w.me, w.form);
    if !body.known {
        return None;
    }
    let horizon = w.horizon.max(lock + 72);
    let mut applied = w.pending_inputs.clone();
    applied.extend_from_slice(&base.inputs[..base.inputs.len().min(horizon - 2)]);
    applied.resize(horizon, *base.inputs.last()?);
    let original = self_forecast::forecast(w, &applied).0;

    let preserve = true;
    if preserve && item.touch(w, body, &original, 0.).is_some() {
        return None;
    }
    let star = matches!(
        base.goal.kind,
        GoalKind::NaturalStar | GoalKind::DroppedStar
    ) && potential_pickup_frame(w, &base.goal, &old.points).is_some_and(|t| t <= 48);
    let rival = super::super::opponent::forecast(w, horizon);
    let their_body = Body::player(w.other, w.other_raw["currentPowerupRaw"].as_i64()?);
    let mut proposals = wait_inputs(w, lock, horizon);
    if let Some((_, plan)) = prior {
        if let Some(rest) = plan.inputs.get(w.step..) {
            let mut v = rest.to_vec();
            v.resize(horizon, 2048);
            proposals.insert(0, v);
        }
    }
    let mut feasible = Vec::new();
    for (index, keys) in proposals.into_iter().enumerate() {
        applied[2..].copy_from_slice(&keys[..horizon - 2]);
        let path = self_forecast::forecast(w, &applied).0;
        let Some(hit) = item.contact(w, body, &path, 2., |i, x, y| {
            let Some(p) = rival.points.get(i) else {
                return false;
            };
            let (cx, cy) = their_body.center(*p);
            let (hw, hh) = if item.kind == 4 { (14., 16.) } else { (7., 8.) };
            wrap(cx, x).abs() < their_body.hw + hw && (cy - (y - hh)).abs() < their_body.hh + hh
        }) else {
            continue;
        };
        if hit <= w.input_delay
            || !on_solid_ground(w, &path, hit)
            || path[..hit].iter().any(|p| p.contact == Some("ceiling"))
            || (star && potential_pickup_frame(w, &base.goal, &path[..hit]).is_none())
        {
            continue;
        }
        let x = if lock == 0 {
            item.x
        } else {
            path[lock - 1].state.x
        };
        let off = wrap(x, path[hit - 1].state.x).abs();
        let keep = index == 0 && prior.is_some();
        let rank = hit + off.ceil() as usize + if keep { 0 } else { w.step };
        feasible.push((rank, hit, x, keys, keep));
    }
    feasible.sort_by_key(|f| f.0);
    for (_, hit, x, keys, keep) in feasible.into_iter().take(8) {
        let mut plan = Candidate {
            id: id.clone(),
            goal: Goal {
                kind: GoalKind::Equipment,
                id: format!("entity:{guid}"),
                x,
                depth: item.depth,
                vx: 0.,
                vy: item.speed,
                value: 80.,
                waypoint: None,
                waypoint_jump: false,
            },
            inputs: keys,
            reason: format!("Guide our award toward x={x:.1} for a catch at +{hit}f"),
        };
        let mut a = evaluate(w, &plan);
        // The first step off a ledge can still have a foot over the gap.
        // Only the *current* footprint can be shared with the prior plan.
        // Prove a stable landing before the display stops, never waive a
        // path hazard or a descent still in progress at the horizon.
        let v = &a.components["viability"];
        let clears_edge = v["current"]["class"] == "known_unsupported_descent_requires_recovery"
            && v["current"]["penalty"].as_f64() == Some(40.)
            && (v["endpoint"]["class"] == "known_floor_below"
                || v["endpoint"]["class"] == "grounded_footprint_checked_separately");
        let clears_edge = clears_edge
            && a.components["risk_penalty"].as_f64() == Some(40.)
            && a.components["risk"]["pit_penalty"].as_f64() == Some(0.)
            && on_solid_ground(w, &a.points[..lock.min(36).min(a.points.len())], 1);

        let risk = a.components["risk_penalty"].as_f64()?;
        if a.immediate_danger
            || (!clears_edge && risk > 12.)
            || a.components["unknown_terrain_fraction"].as_f64()? > 0.
            || (!clears_edge && a.components["unsupported_descent_penalty"].as_f64()? > 0.)
            || (star && potential_pickup_frame(w, &base.goal, &a.points).is_none())
        {
            continue;
        }
        a.components["award_placement"] = json!({"id":guid,"kind":item.kind,"lock":lock,
            "at":x,"hit":hit,"previous":base.id,"resumed":keep});
        plan.inputs.truncate(hit);
        return Some((plan, a));
    }
    None
}
