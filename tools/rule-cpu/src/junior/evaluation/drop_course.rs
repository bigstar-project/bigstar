//! Intercept a star while it is still travelling away from the player.
//! A moving target's current tile can send a runner back to an earlier ledge.
use super::{
    airborne_route::ApproachShots,
    drop_flight, evaluate, ordinary_state,
    star_exit::{exit_after_contact, supported_exit},
    Body,
};
use crate::junior::observation::{array, buttons, wrap};
use crate::junior::types::{Assessment, Candidate, GoalKind, World};
use serde_json::json;

pub(crate) mod alternate;

pub(crate) mod pair;

// This exception applies to a landing check, not to the normal candidate
// scores. Any additional fire, NPC or terrain risk keeps the original veto.
pub(super) fn only_rising_contact(
    w: &World<'_>,
    body: Body,
    points: &[crate::junior::physics::Point],
) -> bool {
    if !crate::junior::self_forecast::clears_recoiling_player(w, points) {
        return false;
    }
    let risk = super::risks::assess(w, points, body, ordinary_state(w), w.input_delay + w.step);
    let enemy = &risk.detail["opponent"];
    !risk.immediate
        && enemy["nominal_contact_frame"].is_number()
        && enemy["penalty"].as_f64() == Some(risk.penalty)
        && super::viability::assess(w, points, body).penalty == 0.
}

pub(crate) fn choose(
    w: &World<'_>,
    base: &Candidate,
    old: &Assessment,
    active: Option<&(i64, Candidate)>,
) -> Option<(Candidate, Assessment)> {
    if !matches!(w.form, 1 | 2)
        || !ordinary_state(w)
        || !crate::junior::self_forecast::enabled(w)
        || w.step != 6
        || w.horizon < 48
    {
        return None;
    }
    let previous = active.and_then(|(start, plan)| {
        let id = plan.id.strip_prefix("drop_course:")?.parse::<i64>().ok()?;
        (w.frame - start == w.step as i64 && plan.inputs.get(w.step - 1) == Some(&w.previous))
            .then_some((id, plan))
    });
    let guid = if base.goal.kind == GoalKind::DroppedStar {
        base.goal.id.rsplit_once(':')?.1.parse::<i64>().ok()?
    } else {
        previous?.0
    };
    let actor = array(&w.decision["observation"]["entities"])
        .iter()
        .find(|e| e["actorGuid"].as_i64() == Some(guid) && drop_flight::active_drop(e))?;
    let ready = actor["dropState"]["pickupTimer"].as_u64()? as usize;
    let body = Body::player(w.me, w.form);
    if !body.known || ready > 40 {
        return None;
    }
    let flight = drop_flight::from_launch(w, actor, w.horizon)?;
    if flight.len() <= w.input_delay || flight.len() < ready {
        return None;
    }
    let contact = |points: &[_]| drop_flight::first_contact(&flight, body, points, ready.max(1));
    let shots = ApproachShots::observe(w, w.horizon + 12 * w.step)?;
    if let Some((_, prior)) = previous.filter(|p| p.0 == guid) {
        // Recheck both actor and controlled body from scratch. Drop this
        // route when the new trajectory no longer certifies an intercept.
        let mut plan = prior.clone();
        plan.inputs.drain(..w.step);
        let mut applied = w.pending_inputs.clone();
        applied.extend(&plan.inputs);
        let (points, _) = crate::junior::self_forecast::forecast(w, &applied);
        let t = contact(&points)?;
        let (until, risk) = supported_exit(w, body, &shots, &points, t, old)?;
        let mut score = evaluate(w, &plan);
        if score.immediate_danger {
            return None;
        }
        score.components["drop_course"] =
            json!({"actor":guid,"follow":true,"contact":t,"supported":until,"risk":risk});
        return Some((plan, score));
    }
    // Only start before initial pickup unlock and if the ordinary route
    // would miss. A second star or an incoming hit can change the next plan.
    let dir = actor["vel"]["x"].as_i64()?.signum();
    let ahead = wrap(actor["pos"]["x"].as_f64()? / 4096., w.motion.x) * dir as f64;
    if base.goal.kind != GoalKind::DroppedStar
        || ready == 0
        || !(8. ..=124.).contains(&ahead)
        || contact(&old.points).is_some()
    {
        return None;
    }
    let mut routes = Vec::new();
    for delay in (0..=8 * w.step).step_by(w.step).map(Some).chain([None]) {
        let mut plan = base.clone();
        plan.id = format!("drop_course:{guid}");
        plan.reason = "Reach the moving star after pickup unlock and land on support".into();
        plan.inputs = vec![buttons(dir) | 2048; w.horizon];
        if let Some(d) = delay {
            let end = (d + 5 * w.step).min(w.horizon);
            plan.inputs[d..end].fill(buttons(dir) | 2050);
        }
        let mut applied = w.pending_inputs.clone();
        applied.extend(&plan.inputs);
        let (points, _) = crate::junior::self_forecast::forecast(w, &applied);
        if let Some(t) = contact(&points) {
            routes.push((t, delay, plan));
        }
    }
    routes.sort_by_key(|(t, delay, _)| (*t, *delay));
    for (t, delay, mut plan) in routes.into_iter().take(3) {
        let Some(exit) = exit_after_contact(w, body, &shots, &plan, t, dir, old) else {
            continue;
        };
        plan.inputs = exit.inputs;
        let mut score = evaluate(w, &plan);
        if score.immediate_danger {
            continue;
        }
        score.components["drop_course"] = json!({"actor":guid,"jump":delay,"contact":t,"supported":exit.through,"risk":exit.risk});
        return Some((plan, score));
    }
    None
}
