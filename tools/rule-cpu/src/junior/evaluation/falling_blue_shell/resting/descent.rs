//! A long fall may put the last steering decision *on* the upper ledge.
//! Look past the floor we are standing on to the first support on descent.
use super::*;
use crate::junior::evaluation::risk_until_handoff;

fn landing(path: &[Point], depth: f64) -> Option<usize> {
    let leave = path.iter().position(|p| !p.state.grounded)?;
    path.iter()
        .enumerate()
        .skip(leave)
        .find(|(_, p)| p.state.grounded && p.state.depth > depth)
        .map(|(i, _)| i)
}

pub(in super::super) fn brake(
    w: &World<'_>,
    base: &Candidate,
    old: &Assessment,
    body: Body,
) -> Option<(Candidate, Assessment)> {
    if w.step != 6
        || w.input_delay != 2
        || w.motion.vx.abs() < 0.25
        || w.motion.vy > 0.
        || !matches!(
            base.goal.kind,
            GoalKind::Retreat | GoalKind::Attack | GoalKind::Hold
        )
        || base.inputs.first()? & !(48 | 2048) != 0
        || !old
            .points
            .iter()
            .take(w.input_delay + w.step)
            .any(|p| !p.state.grounded)
    {
        return None;
    }
    let dir = w.motion.vx.signum();
    let shells: Vec<_> = array(&w.decision["observation"]["entities"])
        .iter()
        .filter_map(|e| RestingShell::within(w, e, 128.))
        .collect();
    let shell = shells.iter().find(|s| {
        let below = s.depth - w.motion.depth;
        let ahead = wrap(s.x, w.motion.x) * dir;
        below > 0.
            && ahead > 0.
            && old
                .points
                .iter()
                .take(8 * w.step)
                .skip(w.input_delay)
                .any(|p| s.touches(body, p, 0.))
    })?;
    let steer = buttons(-dir as i64) | 2048;
    if base.inputs[0] == steer {
        return None;
    }
    let mut plan = base.clone();
    plan.inputs = vec![steer; 8 * w.step];
    plan.id = format!("brake_above_shell:{}", shell.guid);
    plan.reason = "Clear a lower shell on the approach side before losing steering room".into();
    let mut score = evaluate(w, &plan);
    let first = landing(&score.points, w.motion.depth)?;
    let stop = first + 1 + w.step;
    let path = score.points.get(..stop)?;
    let land = path[first].state;
    if score.immediate_danger
        || !score.score.is_finite()
        || ![-4., 4.]
            .iter()
            .all(|dx| known_tile(w, land.x + dx, land.depth + 1.) == Some(true))
        || wrap(shell.x, land.x) * dir <= body.hw + 9.
        || shells
            .iter()
            .any(|s| path.iter().any(|p| s.touches(body, p, 1.)))
        || risk_until_handoff(w, path, stop) > 0.
    {
        return None;
    }
    score.components["descent_clearance"] = serde_json::json!({"guid":shell.guid, "landing_in":first+1, "landing_x":land.x, "landing_depth":land.depth});
    plan.inputs.truncate(w.step);
    Some((plan, score))
}
