//! A distant star can be outside the local map. When several approaches
//! have gone nowhere, aim for a reachable intermediate landing in its direction.

use super::{buttons, evaluation, self_forecast, wrap, Assessment, Candidate, Goal, Point, World};

use serde_json::json;

// Leave time to run off a ledge, land, take off again, and touch down
// across a gap, still within the evaluator's 96-frame bound.
const LOOK: usize = 2 + 15 * 6;

fn supported(w: &World<'_>, p: &Point) -> bool {
    p.state.grounded
        && [-5., 5.]
            .into_iter()
            .all(|dx| evaluation::known_tile(w, p.state.x + dx, p.state.depth + 1.) == Some(true))
}

pub(super) fn landing(w: &World<'_>, path: &[Point], dir: f64, gap: Option<f64>) -> Option<usize> {
    let release = path.iter().position(|p| p.launch)?;
    let i = release + path[release..].iter().position(|p| p.state.grounded)?;
    let floor = path[i].state;
    // Either step up out of a blocked lane or land beyond the pit. Do not
    // count a jump on the spot on top of the original platform.
    let distance = wrap(floor.x, w.motion.x) * dir;
    let above = w.motion.depth - floor.depth >= 24. && distance >= 12.;
    let over = gap.is_some_and(|edge| distance >= edge + 8.);
    if !(above || over)
        || !path.get(i..i + 4)?.iter().all(|p| supported(w, p))
        || path[..=i]
            .iter()
            .any(|p| p.contact == Some("ceiling") || p.state.depth > 272.)
    {
        return None;
    }
    Some(i + 1)
}

pub(super) fn evaluate(w: &World<'_>, plan: Candidate) -> Option<(Candidate, Assessment)> {
    let (x, y) = plan.goal.waypoint?;
    let ahead = w.pending_inputs.len() + plan.inputs.len();
    let w = World {
        horizon: ahead,
        pending_inputs: w.pending_inputs.clone(),
        ..*w
    };
    let mut score = evaluation::evaluate(&w, &plan);

    let discount = super::passage::distant_reach(&w, &plan, &score);

    if score.immediate_danger
        || !score.score.is_finite()
        || (score.components["risk_penalty"].as_f64()? > 0. && !discount)
        || score.components["unknown_terrain_fraction"] != 0.
        || score.components["incidental_item_cost"]
            .as_f64()
            .unwrap_or_default()
            > 0.
    {
        return None;
    }
    let mut path = score.points.iter().take(ahead);
    let land = path.position(|p| {
        (p.state.depth - y).abs() < 0.01 && wrap(p.state.x, x).abs() <= 3. && supported(&w, p)
    })?;
    if !score
        .points
        .get(land..land + 4)?
        .iter()
        .all(|p| supported(&w, p))
    {
        return None;
    }
    score.components["route_landing"] = json!({"frame":land+1,"x":x,"depth":y});
    Some((plan, score))
}

// In the grass arena the base row at y=272 separates the actual pits
// from descents off pipes or bricks. Unknown tiles invalidate this test.
pub(super) fn far_edge(w: &World<'_>, dir: f64, distance: f64) -> Option<f64> {
    let mut open = false;
    for dx in (0..=144)
        .step_by(4)
        .map(f64::from)
        .take_while(|x| *x < distance)
    {
        let solid = evaluation::known_tile(w, w.motion.x + dir * dx, 273.)?;
        if solid && open {
            return Some(dx);
        }
        open |= !solid;
    }
    None
}

pub(super) fn search(w: &World<'_>, g: &Goal, route: &str) -> Option<(Candidate, Assessment)> {
    let dir = wrap(g.x, w.motion.x).signum();
    let run = buttons(dir as i64) | 2048;
    let back = run ^ 48;
    let gap = far_edge(w, dir, wrap(g.x, w.motion.x).abs());
    let mut options = vec![];
    for away in [0, 6, 12] {
        let limit = if gap.is_some() { 48 - away } else { 18 };
        let mut masks = vec![run; LOOK];
        masks[..w.input_delay].copy_from_slice(&w.pending_inputs);
        masks[w.input_delay..w.input_delay + away].fill(back);
        let runup = self_forecast::forecast(w, &masks[..w.input_delay + away + limit]).0;
        for approach in (0..=limit).step_by(w.step) {
            let at = w.pending_inputs.len() + away + approach;
            if !runup.get(at - 1).is_some_and(|p| p.state.grounded) {
                continue;
            }
            for hold in [12, 18, 30] {
                masks[at..at + hold].fill(run | 2);
                let points = self_forecast::forecast(w, &masks).0;
                masks[at..at + hold].fill(run);
                let Some(frame) = landing(w, &points, dir, gap) else {
                    continue;
                };
                let m = points[frame - 1].state;
                let end = (frame + 3 - w.input_delay).div_ceil(w.step) * w.step;
                let Some(actions) = masks.get(w.input_delay..w.input_delay + end) else {
                    continue;
                };
                let mut inputs = actions.to_vec();
                inputs[(away + approach)..(away + approach + hold).min(end)].fill(run | 2);
                options.push((frame, away, approach, hold, (m.x, m.depth), inputs));
            }
        }
    }
    options.sort_by_key(|&(t, back, run, ..)| (t, back, run));
    for (t, back, run, hold, point, inputs) in options.into_iter().take(5) {
        let mut goal = g.clone();
        goal.waypoint = Some(point);
        goal.waypoint_jump = false;
        let plan = Candidate {
            id: route.to_owned(),
            goal,
            inputs,
            reason: format!("Reach the next foothold in {t}f, back {back}, run {run}, jump {hold}"),
        };
        if let Some(choice) = evaluate(w, plan) {
            return Some(choice);
        }
    }
    None
}
