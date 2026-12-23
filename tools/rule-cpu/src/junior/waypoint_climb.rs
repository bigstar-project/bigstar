//! Realize one upward navigation edge, then choose the next edge from the actual landing.

pub(crate) mod airborne_landing;

mod stalled;

use crate::junior::{
    candidates, evaluation, self_forecast,
    types::{Assessment, Candidate, GoalKind, World},
};
use crate::junior::{
    observation::{buttons, delta, flag, wrap},
    physics::Point,
};

#[derive(Default)]
pub(crate) struct State {
    active: Option<Climb>,

    stalled: stalled::State,
}

struct Climb {
    site: (f64, f64),
    waypoint: (f64, f64),
    remaining: Vec<i64>,
    last: i64,
}

pub(crate) fn arrival(w: &World<'_>, path: &[Point], target: (f64, f64)) -> Option<usize> {
    path.windows(w.step + 1).position(|segment| {
        segment.iter().all(|p| {
            p.state.grounded && p.state.depth == target.1 && wrap(p.state.x, target.0).abs() <= 32.
        }) && {
            let dx = wrap(segment[0].state.x, target.0);
            (0..=4).all(|i| {
                w.navigator
                    .occupied(target.0 + dx * f64::from(i) / 4., target.1 + 1.)
            })
        }
    })
}

fn search(w: &World<'_>, target: (f64, f64)) -> Option<Vec<i64>> {
    let direction = wrap(target.0, w.motion.x).signum() as i64;
    let run = buttons(direction) | 2048;
    let mut best = None;
    for steer_at in [0, 12, 18, 24] {
        for hold_jump in [18, 30, 36] {
            let keys: Vec<_> = (0..60)
                .map(|f| {
                    let horizontal = if f < steer_at { 2048 } else { run };
                    if f < hold_jump {
                        horizontal | 2
                    } else {
                        horizontal
                    }
                })
                .collect();
            let mut applied = w.pending_inputs.clone();
            applied.extend(&keys);
            let (path, _) = self_forecast::waypoint_forecast(w, &applied, target);
            if !path.iter().any(|p| p.launch) {
                continue;
            }
            let Some(at) = arrival(w, &path, target) else {
                continue;
            };
            if path[..=at].iter().any(|p| p.contact == Some("ceiling")) {
                continue;
            }
            let rank = at as f64 + wrap(path[at].state.x, target.0).abs() * 0.25;
            if best.as_ref().is_none_or(|(previous, _)| rank < *previous) {
                best = Some((rank, keys));
            }
        }
    }
    best.map(|(_, keys)| keys)
}

impl State {
    pub(crate) fn choose(
        &mut self,
        w: &World<'_>,
        plans: &[Candidate],
        selected: usize,
        old: &Assessment,
    ) -> Option<(Candidate, Assessment)> {
        let previous = self.active.take();
        let base = &plans[selected];

        if let Some(climb) = self.stalled.choose(w, plans, base, old) {
            return Some(climb);
        }

        // A routine landing can take over the instant a jump leaves the floor.
        // Follow the already verified upper landing while that same star exists.
        let goal = match base.goal.kind {
            GoalKind::NaturalStar => &base.goal,

            GoalKind::Landing | GoalKind::Retreat if previous.is_some() && !w.motion.grounded => {
                let site = previous.as_ref()?.site;
                &plans
                    .iter()
                    .find(|p| {
                        p.goal.kind == GoalKind::NaturalStar && (p.goal.x, p.goal.depth) == site
                    })?
                    .goal
            }
            _ => return None,
        };
        if w.step != 6
            || goal.vx != 0.
            || goal.vy != 0.
            || !((evaluation::ordinary_state(w)) || self_forecast::walking_shell_climb(w))
            || !flag(&w.other["found"])
            || (!flag(&w.other["dead"]) && delta(&w.other["pos"], &w.me["pos"]).0.abs() < 112.)
            || (base.goal.kind == GoalKind::NaturalStar
                && old.components["target"]["potential_overlap_frame"]
                    .as_u64()
                    .is_some())
        {
            return None;
        }
        let site = (goal.x, goal.depth);
        let active = previous.filter(|c| {
            c.last + w.step as i64 == w.frame
                && c.site == site
                && !(w.motion.grounded && w.motion.depth == c.waypoint.1)
        });
        let closer_shot = candidates::nearby_opposing_shot(w);
        if closer_shot {
            return None;
        }
        let (target, keys) = if let Some(c) = active {
            (c.waypoint, c.remaining)
        } else {
            let target = goal.waypoint?;
            if w.previous & 3 != 0
                || w.pending_inputs.iter().any(|k| k & 3 != 0)
                || !(32. ..=80.).contains(&(w.motion.depth - target.1))
                || wrap(target.0, w.motion.x).abs() > 64.
                || arrival(w, &old.points, target).is_some()
            {
                return None;
            }
            let immediate = (w.motion.grounded && flag(&w.me["contact"]["tileGround"]))
                .then(|| search(w, target))
                .flatten();

            (target, immediate?)
        };
        if keys.len() < w.step {
            return None;
        }
        let mut plan = Candidate {
            id: format!("climb_star_waypoint:{}", goal.id),
            goal: goal.clone(),
            inputs: keys.clone(),
            reason: "Land on the next raised support on the star route".into(),
        };
        plan.inputs.resize(w.horizon, 2048);
        plan.goal.waypoint = Some(target);
        let mut score = evaluation::evaluate(w, &plan);
        let at = arrival(w, &score.points, target)?;

        // Stop at the validated upper landing. Extrapolating a run through
        // the far side of the block describes a different, later decision.
        let handoff = at + w.step + 1;
        if score.immediate_danger
            || evaluation::risk_until_handoff(w, &score.points, handoff)
                > evaluation::risk_until_handoff(w, &old.points, handoff)
        {
            return None;
        }
        score.components["waypoint_landing"] = serde_json::json!({"xy": target, "after": at+1});
        self.active = Some(Climb {
            site,
            waypoint: target,
            remaining: keys[w.step..].to_vec(),
            last: w.frame,
        });
        Some((plan, score))
    }
}
