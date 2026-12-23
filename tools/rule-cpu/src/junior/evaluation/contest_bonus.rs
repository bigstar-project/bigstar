//! Reach an active eight-coin item on either side of the map. Compare
//! arrivals before deciding, then re-observe after one input interval.
mod motion;

use super::{evaluate, known_tile, ordinary_state, potential_pickup_frame, Body};
use crate::junior::observation::{array, buttons, flag, wrap};
use crate::junior::types::{Assessment, Candidate, Goal, GoalKind, World};
use motion::{Bonus, Rival};

const LOOKAHEAD: usize = 42;

pub(crate) fn choose(
    w: &World<'_>,
    base: &Candidate,
    old: &Assessment,
) -> Option<(Candidate, Assessment)> {
    let obs = &w.decision["observation"];
    let mut items = array(&obs["entities"])
        .iter()
        .filter_map(Bonus::read)
        .filter(|b| wrap(b.x, w.motion.x).abs() <= (LOOKAHEAD * 5) as f64);
    let item = items.next()?;
    let body = Body::player(w.me, w.form);
    if items.next().is_some()
        || w.step != 6
        || w.input_delay != 2
        || obs["stage"]["id"] != 0
        || obs["stage"]["group"] != 9
        || !ordinary_state(w)
        || !crate::junior::self_forecast::enabled(w)
        || !body.known
        || w.raw["requestedPowerupRaw"] != w.form
        || flag(&w.me["visual"]["mega"])
        || flag(&w.me["visual"]["starInvincible"])
        || flag(&w.other["visual"]["mega"])
        || flag(&w.other["visual"]["starInvincible"])
        || old.immediate_danger
        || base.inputs.first()? & (128 | 1024) != 0
    {
        return None;
    }
    let rival = Rival::read(w);
    if item.contact(w, body, &rival, &old.points, 0.).is_some() {
        return None;
    }
    let star = matches!(
        base.goal.kind,
        GoalKind::NaturalStar | GoalKind::DroppedStar
    ) && potential_pickup_frame(w, &base.goal, &old.points)
        .is_some_and(|t| t <= LOOKAHEAD);
    let mut best = None;
    let goal = Goal {
        kind: GoalKind::Equipment,
        id: format!("entity:{}", item.id),
        x: item.x,
        depth: item.y,
        vx: item.vx,
        vy: item.down,
        value: 80.,
        waypoint: None,
        waypoint_jump: false,
    };
    let direction = if wrap(item.x, w.motion.x) < 0. { -1 } else { 1 };
    let near = wrap(item.x, w.motion.x).abs() < 80.;
    let mut seen = Vec::new();
    for (dir, delay, hold) in [
        (direction, 0, 0),
        (direction, 0, 12),
        (direction, 0, 36),
        (direction, 12, 24),
        (0, 0, 0),
        (0, 0, 24),
        (-direction, 0, 0),
        (-direction, 0, 18),
    ] {
        if !near && dir != direction {
            continue;
        }
        if delay > 0 && !w.motion.grounded {
            continue;
        }
        if hold > 0 && (w.previous & 3) != 0 && w.motion.grounded && delay == 0 {
            continue;
        }
        let mask = buttons(dir) | 2048;
        let mut inputs = vec![mask; w.horizon];
        if let Some(jump) = inputs.get_mut(delay..delay + hold) {
            jump.fill(mask | 2);
        } else {
            continue;
        }
        // Most proposals cannot reach the award. Run full risk and combat
        // assessment only for a physically plausible contact.
        let mut tape = w.pending_inputs.clone();
        tape.extend_from_slice(&inputs[..LOOKAHEAD.min(inputs.len())]);
        let path = crate::junior::self_forecast::forecast(w, &tape).0;
        let Some(hit) = item.contact(w, body, &rival, &path, 2.) else {
            continue;
        };
        if hit <= w.input_delay || seen.contains(&(hit, inputs[0])) {
            continue;
        }
        let mut plan = Candidate {
            id: format!("contest_bonus:{}:{dir}:{delay}:{hold}", item.id),
            goal: goal.clone(),
            inputs,
            reason: format!(
                "{} {} in {hit} frames",
                if item.owner == w.player {
                    "Recover"
                } else {
                    "Intercept"
                },
                if item.mega {
                    "Mega Mushroom"
                } else {
                    "Starman"
                }
            ),
        };
        let mut a = evaluate(w, &plan);
        if a.immediate_danger
            || a.components["risk_penalty"].as_f64()? > 18.
            || a.components["unsupported_descent_penalty"].as_f64()? > 0.
            || a.components["unknown_terrain_fraction"].as_f64()? > 0.
            || item.contact(w, body, &rival, &a.points, 2.) != Some(hit)
            || star && potential_pickup_frame(w, &base.goal, &a.points).is_none()
            || !a.points[hit - 1..].windows(w.step).any(|span| {
                span.iter().all(|p| {
                    let s = p.state;
                    s.grounded
                        && [-5., 4.]
                            .into_iter()
                            .all(|dx| known_tile(w, s.x + dx, s.depth + 1.) == Some(true))
                })
            })
        {
            continue;
        }
        seen.push((hit, plan.inputs[0]));
        let rank = (hit, hold > 0, dir != direction);
        if best.as_ref().is_none_or(|(prior, _, _)| rank < *prior) {
            a.components["contest"] = serde_json::json!({
                "guid":item.id, "owner":item.owner,"mega":item.mega,"predicted_frame":hit,
                "previous":base.id,"previous_held":base.inputs[0]
            });
            plan.inputs.truncate(w.step);
            best = Some((rank, plan, a));
        }
    }
    best.map(|(_, p, a)| (p, a))
}
