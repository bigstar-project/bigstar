//! A long sprint may look safe until a walking enemy enters the short
//! contact forecast. Look for an elevated step *before* reaching that point.
//! The second launch must be possible at an actual input boundary.
use super::{landing, supported, Chase, LOOK, RUN};
use crate::junior::{
    evaluation, self_forecast,
    types::{Assessment, Candidate, GoalKind, World},
};
use crate::junior::{
    observation::{array, buttons, wrap},
    physics::Point,
};
use serde_json::json;

const ID: &str = "escape_over_walker";

fn crosses_walker(w: &World<'_>, path: &[Point]) -> bool {
    array(&w.decision["observation"]["entities"])
        .iter()
        .any(|e| {
            if e["category"] != "enemy_goomba" || e["state"] != 1 || e["entityUpdateStateRaw"] != 0
            {
                return false;
            }
            let (Some(x), Some(y), Some(vx)) = (
                e["pos"]["x"].as_f64(),
                e["pos"]["y"].as_f64(),
                e["vel"]["x"].as_f64(),
            ) else {
                return false;
            };
            if vx.abs() > 4096. {
                return false;
            }
            // Only a reason to look for an alternative. Do not credit a stomp,
            // or assume a held shell will dispose of every enemy in the lane.
            path.iter().take(RUN).enumerate().any(|(i, p)| {
                let proj = (x + vx * (i + 1) as f64) / 4096.;
                wrap(p.state.x, proj).abs() <= 20. && (p.state.depth + y / 4096.).abs() <= 26.
            })
        })
}

fn check(w: &World<'_>, plan: Candidate) -> Option<(Candidate, Assessment)> {
    let mut applied = w.pending_inputs.clone();
    applied.extend_from_slice(&plan.inputs);
    let until = applied.len();
    applied.resize(until + 60, applied[until - 1] & !3);
    // Long jumps may still be airborne at 96f. Only the movement check
    // reaches beyond that horizon. Renew on each observation because old
    // positions of pipes destroyed by Mega can no longer be trusted.
    let path = self_forecast::forecast(w, &applied).0;
    let land = path
        .get(until..)?
        .windows(4)
        .position(|ps| ps.iter().all(|p| supported(w, p)))?
        + until
        + 4;
    if path[..land].iter().any(|p| p.state.depth > 272.) {
        return None;
    }
    let span = land.min(LOOK);
    let long = World {
        horizon: span,
        pending_inputs: w.pending_inputs.clone(),
        ..*w
    };
    let mut a = evaluation::evaluate(&long, &plan);
    if a.immediate_danger
        || !a.score.is_finite()
        || a.points.len() != span
        || a.components["risk"]["pit_penalty"] != 0.
        || a.components["unsupported_descent_penalty"] != 0.
        || a.components["incidental_item_cost"].as_f64().unwrap_or(0.) > 0.
        || array(&a.components["risk"]["entities"])
            .iter()
            .any(|e| e["contact_frame"].is_number())
        // Once airborne, a possible walker far ahead isn't a reason to
        // cut the jump short. Keep checking observed contact and terrain.
        || (w.motion.grounded && crosses_walker(w, &a.points))
        || a.points
            .iter()
            .any(|p| p.state.depth > 272. || p.contact == Some("ceiling"))
    {
        return None;
    }
    a.components["vault_landing"] = json!(land);
    a.components["vault_remaining"] = json!(plan.inputs.len());
    Some((plan, a))
}

pub(crate) fn choose(
    w: &World<'_>,
    current: &Candidate,
    old: &Assessment,
    active: Option<&(i64, Candidate)>,
) -> Option<(Candidate, Assessment)> {
    let chase = Chase::read(w)?;
    let dash = 2048 | buttons(chase.dir as i64);
    if let Some((f, prior)) = active.filter(|(_, p)| p.id == ID) {
        if w.frame - *f != w.step as i64
            || prior.inputs.len() <= w.step
            || prior.inputs[0] != w.previous
            || w.previous & !3 != dash
        {
            return None;
        }
        let mut plan = prior.clone();
        plan.inputs.drain(..w.step);
        return check(w, plan);
    }
    if !w.motion.grounded
        || w.previous != dash
        || w.motion.vx * chase.dir < 2.
        || matches!(
            current.goal.kind,
            GoalKind::NaturalStar | GoalKind::DroppedStar
        ) && old.components["target"]["potential_overlap_frame"].is_number()
    {
        return None;
    }
    let mut applied = w.pending_inputs.clone();
    applied.resize(LOOK + 36, dash);
    let straight = self_forecast::forecast(w, &applied).0;
    if !crosses_walker(w, &straight) {
        return None;
    }
    for first in [18, 12, 24, 30] {
        let mut trail = applied.clone();
        trail[w.input_delay..w.input_delay + first].fill(dash | 2);
        let leg = self_forecast::forecast(w, &trail).0;
        let Some(next) = ((first + w.step)..=54).step_by(w.step).find(|&n| {
            leg.get(n + w.input_delay - 1).is_some_and(|p| {
                p.state.depth + 24. <= w.motion.depth
                    && p.state.vx * chase.dir > 2.
                    && p.state.grounded
                    && evaluation::known_tile(w, p.state.x, p.state.depth + 1.) == Some(true)
            })
        }) else {
            continue;
        };
        for hold in [24, 12, 18] {
            let mut both = trail.clone();
            both[w.input_delay + next..w.input_delay + next + hold].fill(dash | 2);
            let path = self_forecast::forecast(w, &both).0;
            let Some(end) = landing(w, &path) else {
                continue;
            };
            // Do not buy height at the cost of being caught.
            if chase.slack(w, &path, RUN)? < 12.
                || chase.merit(w, &path)? + 3. < chase.merit(w, &straight)?
            {
                continue;
            }
            let mut goal = current.goal.clone();
            goal.id = ID.into();
            goal.kind = GoalKind::Retreat;
            goal.waypoint = None;
            goal.waypoint_jump = false;
            goal.x = path[end - 1].state.x;
            goal.depth = path[end - 1].state.depth;
            goal.vx = 0.;
            goal.vy = 0.;
            let plan = Candidate {
                id: ID.into(),
                goal,
                inputs: both[w.input_delay..w.input_delay + next + hold + w.step].to_vec(),
                reason: "Use the next high support to pass a walker without giving up speed".into(),
            };
            if let Some((p, mut a)) = check(w, plan) {
                a.components["vault"] =
                    json!({"first":first,"second":next,"hold":hold,"landing":end});
                return Some((p, a));
            }
        }
    }
    None
}
