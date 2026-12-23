//! A registered spawn pipe can be the first landing on the way to raised terrain.
use super::{buttons, wrap, Candidate, Goal, GoalKind, World, JUMP, RUN};
use crate::junior::self_forecast::{self, spawn_pipe::Pipe};

fn route(w: &World<'_>, pipe: Pipe, direction: i64) -> Option<Vec<i64>> {
    let walk = RUN | buttons(direction);
    let delay = w.pending_inputs.len();
    let limit = w.horizon + 36;
    let mut inputs = vec![walk; limit];
    let on_pipe = w.motion.grounded && pipe.supports(w.motion.x, w.motion.depth, 0);
    let previous_jump = w.pending_inputs.last().copied().unwrap_or(w.previous) & 3 != 0;
    let release = if previous_jump { w.step } else { 0 };
    let second = if on_pipe {
        release
    } else {
        let hold = if w.motion.grounded {
            18_usize.div_ceil(w.step) * w.step
        } else if previous_jump && w.motion.vy > 0. {
            w.step
        } else {
            0
        };
        let start = if w.motion.grounded { release } else { 0 };
        for mask in inputs.get_mut(start..start + hold)? {
            *mask |= JUMP;
        }
        let mut applied = w.pending_inputs.clone();
        applied.extend_from_slice(&inputs[..w.horizon]);
        let (first, _) = self_forecast::forecast(w, &applied);
        // Each point is the state AFTER its corresponding input frame.
        let landed = first.iter().enumerate().find_map(|(index, p)| {
            (p.state.grounded && pipe.supports(p.state.x, p.state.depth, index + 1))
                .then_some(index + 1)
        })?;
        let next = landed.saturating_sub(delay).div_ceil(w.step) * w.step;
        if next < start + hold + usize::from(hold > 0) {
            return None;
        }
        next
    };
    let hold = 24_usize.div_ceil(w.step) * w.step;
    for mask in inputs.get_mut(second..second + hold)? {
        *mask |= JUMP;
    }
    let mut applied = w.pending_inputs.clone();
    applied.extend_from_slice(&inputs);
    let (points, _) = self_forecast::forecast(w, &applied);
    let launch = second + delay;
    if !points.get(launch).is_some_and(|p| p.launch) {
        return None;
    }
    let far = if direction > 0 { pipe.right } else { pipe.left };
    let landed_outside = points.get(launch + 1..)?.windows(w.step).any(|window| {
        window.iter().all(|p| {
            p.state.grounded
                && p.state.depth <= pipe.top
                && wrap(p.state.x, far) * direction as f64 > 8.
                && [-5., 4.]
                    .into_iter()
                    .all(|dx| w.navigator.occupied(p.state.x + dx, p.state.depth + 1.))
        })
    });
    landed_outside.then_some(inputs)
}

pub(super) fn routes(w: &World<'_>, goals: &[Goal]) -> Vec<Candidate> {
    let mut result = Vec::new();
    if !matches!(w.form, 0..=2) || !self_forecast::enabled(w) {
        return result;
    }
    for pipe in self_forecast::spawn_pipe::registered(w) {
        for direction in [-1, 1] {
            let sign = direction as f64;
            let near = if direction > 0 { pipe.left } else { pipe.right };
            let far = if direction > 0 { pipe.right } else { pipe.left };
            if !(-35. ..=32.).contains(&(wrap(near, w.motion.x) * sign))
                || !(pipe.top - 64. ..=pipe.bottom + 1.).contains(&w.motion.depth)
            {
                continue;
            }
            let mut goals = goals
                .iter()
                .filter(|g| {
                    matches!(
                        g.kind,
                        GoalKind::Box
                            | GoalKind::Equipment
                            | GoalKind::NaturalStar
                            | GoalKind::DroppedStar
                    ) && wrap(g.x, w.motion.x) * sign > 0.
                        && wrap(g.x, far) * sign > 8.
                })
                .peekable();
            if goals.peek().is_none() {
                continue;
            }
            if let Some(inputs) = route(w, pipe, direction) {
                for goal in goals {
                    result.push(Candidate {
                        id: format!("{}:jump_via_spawn_pipe_{}", goal.id, direction),
                        goal: goal.clone(),
                        inputs: inputs.clone(),
                        reason: "Jump from the observed pipe to a forecast landing on raised stage tiles".into(),
                    });
                }
            }
        }
    }
    result
}
