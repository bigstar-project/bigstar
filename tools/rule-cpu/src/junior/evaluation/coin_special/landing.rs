//! Catch the vertical drop of a displayed award, before any bounce.
//! While it follows us, the simulated player position determines the drop
//! column. The rival forecast experiment can also use a provisional column,
//! recalculated at every decision from the other player's movement.
use super::{
    array, buttons, evaluate, on_solid_ground, ordinary_state, potential_pickup_frame, wrap, Body,
    Special,
};
use crate::junior::types::{Assessment, Candidate, Goal, GoalKind, World};
use crate::junior::{observation::flag, physics::Point};
use serde_json::json;

const MAX_LEAD: u64 = 23;

pub(crate) fn choose(
    w: &World<'_>,
    base: &Candidate,
    old: &Assessment,
) -> Option<(Candidate, Assessment)> {
    let obs = &w.decision["observation"];
    let mut drops = array(&obs["entities"]).iter().filter_map(|e| {
        let owner = e.get("coinDisplayClock")?.get("playerIndexRaw")?.as_u64()?;
        if owner > 1 {
            return None;
        }
        let item = Special::read_for(w, e, owner as usize, MAX_LEAD);

        let item = item?;
        if wrap(item.x, w.motion.x).abs() > 178. {
            return None;
        }
        Some((e["actorGuid"].as_u64()?, owner as usize, item))
    });
    let (guid, owner, item) = drops.next()?;
    let body = Body::player(w.me, w.form);
    if drops.next().is_some()
        || w.step != 6
        || w.horizon < 60
        || w.input_delay != 2
        || obs["stage"]["id"] != 0
        || obs["stage"]["group"] != 9
        || !ordinary_state(w)
        || !crate::junior::self_forecast::enabled(w)
        || !body.known
        || w.raw["requestedPowerupRaw"] != w.form
        || !matches!(w.form, 0..=2)
        || old.immediate_danger
        || base.inputs.first()? & (128 | 1024) != 0
        || [w.me, w.other]
            .iter()
            .any(|p| flag(&p["visual"]["starInvincible"]) || flag(&p["visual"]["mega"]))
    {
        return None;
    }
    let rival = super::super::opponent::forecast(w, w.horizon);
    let their_body = Body::player(w.other, w.other_raw["currentPowerupRaw"].as_i64()?);
    let intercept = |points: &[Point], inset: f64| {
        item.contact(w, body, points, inset, |i, x, y| {
            let Some(p) = rival.points.get(i) else {
                return false;
            };
            let (cx, cy) = their_body.center(*p);
            let (hw, hh) = if item.kind == 4 { (14., 16.) } else { (7., 8.) };
            wrap(cx, x).abs() < their_body.hw + hw && (cy - (y - hh)).abs() < their_body.hh + hh
        })
    };

    let racing = false;
    let prior_hit = intercept(&old.points, 0.);

    let supported = |path: &[Point], hit| on_solid_ground(w, path, hit);
    if prior_hit.is_some_and(|f| !racing || f <= w.input_delay + w.step) {
        return None;
    }
    let star = matches!(
        base.goal.kind,
        GoalKind::NaturalStar | GoalKind::DroppedStar
    ) && potential_pickup_frame(w, &base.goal, &old.points).is_some_and(|t| t <= 48);
    let goal = Goal {
        kind: GoalKind::Equipment,
        id: format!("entity:{guid}"),
        x: item.x,
        depth: item.depth,
        vx: 0.,
        vy: item.speed,
        value: 80.,
        waypoint: None,
        waypoint_jump: false,
    };

    let mut best = None;
    // First consider preserving the existing vertical inputs. A short counter
    // input followed by coasting often reaches the column without a jump.
    let mut proposals = Vec::new();
    for dir in [-1, 0, 1] {
        let horizontal = buttons(dir);
        for hold in [6, 12, 24, w.horizon] {
            let mut tape = base.inputs.clone();
            tape.resize(w.horizon, *tape.last()?);
            for mask in tape.iter_mut().take(hold) {
                *mask = (*mask & !48) | horizontal;
            }
            proposals.push(tape);
        }
        for delay in [0, 12, 24] {
            let mut tape = vec![2048 | horizontal; w.horizon];
            if delay == 0 && w.motion.grounded && w.previous & 3 != 0 {
                continue;
            }
            for m in tape.iter_mut().skip(delay).take(24) {
                *m |= 2;
            }
            proposals.push(tape);
        }
    }
    // When climbing around a ledge, holding right until after contact can
    // disqualify the whole route by running off the opposite end. Also test
    // coasting and braking before the top of the arc.
    if racing && !w.motion.grounded && w.previous & 3 != 0 && w.motion.vy > 0. {
        let dir = wrap(item.x, w.motion.x).signum() as i64;
        for run in [6, 12, 18, 24, 30] {
            for brake in [0, 12] {
                let mut v = vec![2048; w.horizon];
                v[..run].fill(2048 | buttons(dir));
                v[run..run + brake].fill(2048 | buttons(-dir));
                for b in &mut v[..24] {
                    *b |= 2;
                }
                proposals.push(v);
            }
        }
    }
    let mut feasible = Vec::new();
    for inputs in proposals {
        let mut tape = w.pending_inputs.clone();
        tape.extend_from_slice(&inputs[..(w.horizon - w.input_delay).min(item.anchor_in + 44)]);
        let path = crate::junior::self_forecast::forecast(w, &tape).0;
        let Some(hit) = intercept(&path, 1.5) else {
            continue;
        };
        if hit <= w.input_delay || prior_hit.is_some_and(|old| hit + w.step > old) {
            continue;
        }
        // Prefer retaining a useful run or staying grounded on near-ties.
        let changed = (base.inputs[0] ^ inputs[0]) & 3 != 0;
        let rank = hit + if changed && !racing { 5 } else { 0 };
        feasible.push((rank, hit, inputs));
    }
    feasible.sort_by_key(|(rank, ..)| *rank);
    for (rank, hit, inputs) in feasible.into_iter().take(if racing { 12 } else { 6 }) {
        let mut plan = Candidate {
            id: format!("award_landing:{guid}:{}:{hit}", inputs[0]),
            goal: goal.clone(),
            inputs,
            reason: format!("Meet the falling award before its first bounce at +{hit}f"),
        };
        let mut a = evaluate(w, &plan);
        let risk = a.components["risk_penalty"].as_f64()?;
        let opponent = &a.components["risk"]["opponent"];
        // The reach envelope expands in every direction at once. Allow
        // that same uncertainty on an ascent only if the old route already
        // faced it. Keep predicted contact and environmental hazards out.
        let ascent = racing
            && !w.motion.grounded
            && w.motion.vy > 0.
            && w.previous & plan.inputs[0] & 3 != 0
            && risk <= old.components["risk_penalty"].as_f64()?
            && risk == 32.
            && opponent["penalty"].as_f64() == Some(risk)
            && opponent["nominal_contact_frame"].is_null();

        if a.immediate_danger
            || (risk > 12. && !ascent)
            || a.components["unknown_terrain_fraction"].as_f64()? > 0.
            || a.components["unsupported_descent_penalty"].as_f64()? > 0.
            || !supported(&a.points, hit)
            || intercept(&a.points, 1.5) != Some(hit)
            || (star && potential_pickup_frame(w, &base.goal, &a.points).is_none())
        {
            continue;
        }
        let value = -(rank as f64) - a.components["risk_penalty"].as_f64()? * 0.25;
        if best.as_ref().is_none_or(|(prev, _, _)| value > *prev) {
            a.components["award_landing"] = json!({"id":guid,"owner":owner,"kind":item.kind,
                "anchor_in":item.anchor_in,"hit":hit,"previous":base.id,"previous_held":base.inputs[0]});
            plan.inputs.truncate(w.step);
            best = Some((value, plan, a));
        }
    }
    best.map(|(_, p, a)| (p, a))
}
