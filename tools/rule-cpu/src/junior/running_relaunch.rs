//! An approach jump can be safe yet strand us at rest on its landing tile.
//! Test an actual second takeoff and a stable exit before dropping the brake.
use crate::junior::{
    candidates, evaluation, self_forecast,
    types::{Assessment, Candidate, Goal, GoalKind, World},
};
use crate::junior::{
    observation::{buttons, delta, flag, wrap},
    physics::Point,
};

const SPAN: usize = 96;
const PREFIX: &str = "running_relaunch:";

fn witness(w: &World<'_>, g: &Goal, points: &[Point]) -> Option<(usize, usize)> {
    let touch = evaluation::potential_pickup_frame(w, g, points)?;
    let land = points
        .get(touch - 1..)?
        .windows(w.step)
        .position(|landing| {
            landing.iter().all(|p| {
                let m = p.state;
                m.grounded
                    && m.depth <= 272.
                    && [-6., 6.]
                        .iter()
                        .all(|dx| w.navigator.occupied(m.x + dx, m.depth + 1.))
            })
        })?
        + touch;
    let end = land + w.step - 1;
    if points[..end]
        .iter()
        .any(|p| p.contact == Some("ceiling") || p.state.depth > 274.)
    {
        return None;
    }
    Some((touch, end))
}

fn check(w: &World<'_>, plan: Candidate) -> Option<(Candidate, Assessment)> {
    let w = World {
        pending_inputs: w.pending_inputs.clone(),
        horizon: SPAN,
        ..*w
    };
    let score = evaluation::evaluate(&w, &plan);
    witness(&w, &plan.goal, &score.points)?;
    if score.immediate_danger
        || score.components["risk_penalty"].as_f64()? > 0.
        || score.components["unsupported_descent_penalty"].as_f64()? > 0.
        || score.components["unknown_terrain_fraction"].as_f64()? > 0.
    {
        return None;
    }
    Some((plan, score))
}

fn search(w: &World<'_>, star: &Goal) -> Option<(Candidate, Assessment)> {
    let dx = wrap(star.x, w.motion.x);
    if w.motion.grounded
        || !(72. ..=208.).contains(&dx.abs())
        || dx.signum() * w.motion.vx < 0.25
        || w.motion.depth > 232.
        || w.motion.depth < 96.
        || star.depth > 224.
    {
        return None;
    }
    let run = buttons(dx.signum() as i64) | 2048;
    let delay = w.pending_inputs.len();
    let mut best = None;
    // Releasing an existing jump sooner changes the time and speed of the
    // first landing. Probe once per release, then test only aligned takeoffs.
    for release in [0, 12] {
        if release > 0 && w.previous & 3 == 0 {
            continue;
        }
        let mut applied = vec![run; SPAN];
        applied[..delay].copy_from_slice(&w.pending_inputs);
        applied[delay..delay + release].fill(run | 2);
        let (approach, _) = self_forecast::forecast(w, &applied[..48]);
        let Some(first) = approach.iter().position(|p| p.state.grounded) else {
            continue;
        };
        let early = (first + 1).saturating_sub(delay).div_ceil(w.step) * w.step;
        for start in [early, early + w.step, early + 2 * w.step] {
            let at = delay + start;
            if start < release
                || release > 0 && start == release
                || start == 0 && w.previous & 3 != 0
                || at > 44
                || !approach.get(at - 1).is_some_and(|p| p.state.grounded)
            {
                continue;
            }
            for hold in [12, 18, 30] {
                applied[at..at + hold].fill(run | 2);
                let (path, _) = self_forecast::forecast(w, &applied);
                applied[at..at + hold].fill(run);
                if !path.get(at).is_some_and(|p| p.launch) {
                    continue;
                }
                let Some((touch, land)) = witness(w, star, &path) else {
                    continue;
                };
                if touch <= at {
                    continue;
                }
                let key = (touch, land, start, hold, release);
                if best.is_none_or(|old| key < old) {
                    best = Some(key);
                }
            }
        }
    }
    let (touch, land, start, hold, release) = best?;
    let mut inputs = vec![run; SPAN];
    inputs[..release].fill(run | 2);
    inputs[start..start + hold].fill(run | 2);
    let plan = Candidate {
        id: format!("{PREFIX}{}", star.id),
        inputs,
        goal: star.clone(),
        reason: format!(
            "Relaunch at +{start} for {hold}f, contact at +{touch}, supported by +{land}"
        ),
    };
    check(w, plan)
}

pub(crate) fn choose(
    w: &World<'_>,
    base: &Candidate,
    old: &Assessment,
    plans: &[Candidate],
    active: Option<&(i64, Candidate)>,
) -> Option<(Candidate, Assessment)> {
    let last = active.filter(|(_, p)| p.id.starts_with(PREFIX));
    if last.is_none()
        && (base.goal.kind != GoalKind::NaturalStar
            || w.motion.grounded
            || old.immediate_danger
            || !old.components["target"]["potential_overlap_frame"].is_null())
    {
        return None;
    }
    if w.step != 6
        || w.horizon != 72
        || w.input_delay != 2
        || w.pending_inputs.len() != 2
        || !matches!(w.form, 0..=2)
        || !self_forecast::enabled(w)
        || !flag(&w.other["found"])
        || flag(&w.me["dead"])
        || flag(&w.me["visual"]["starInvincible"])
        || flag(&w.other["visual"]["starInvincible"])
        || w.other_raw["currentPowerupRaw"] == 3
        || candidates::nearby_opposing_shot(w)
        || plans.iter().any(|p| p.goal.kind == GoalKind::DroppedStar)
    {
        return None;
    }
    let separation = delta(&w.other["pos"], &w.me["pos"]).0.abs();
    if !flag(&w.other["dead"]) && separation < if last.is_some() { 144. } else { 224. } {
        return None;
    }
    if let Some((t, p)) = last {
        let g = &plans
            .iter()
            .find(|q| q.goal.kind == GoalKind::NaturalStar && q.goal.id == p.goal.id)?
            .goal;
        if *t + w.step as i64 != w.frame
            || p.inputs.get(w.step - 1) != Some(&w.previous)
            || p.inputs.len() < w.step * 2
        {
            return None;
        }
        let mut again = p.clone();
        again.inputs = again.inputs[w.step..].to_vec();
        again.goal = g.clone();
        return check(w, again);
    }
    let dest = old.points.last()?.state;
    if !dest.grounded || dest.vx.abs() > 1. || wrap(dest.x, w.motion.x).abs() > 48. {
        return None;
    }
    search(w, &base.goal)
}
