//! After showing no horizontal progress below the same elevated star,
//! choose a whole run-up with a takeoff. Otherwise reevaluating the first
//! step of a run-up can change the approach side on every observation.
use crate::junior::{
    candidates, evaluation, self_forecast,
    types::{Assessment, Candidate, Goal, GoalKind, World},
};
use crate::junior::{
    observation::{buttons, delta, flag, wrap},
    physics::Point,
};
use serde_json::json;

mod crossing;

mod passage;

const PLAN: &str = "finish_stalled_runup";
// Include running away, returning with speed, the jump, and its landing.
// Only self movement is projected past the normal risk horizon.
const LOOK: usize = 180;

#[derive(Default)]
pub(crate) struct State {
    last: Option<Watch>,

    detour: passage::State,
}

struct Watch {
    frame: i64,
    first: i64,
    site: (f64, f64),
    anchor: f64,
    scores: (i64, i64),
    form: i64,
}

impl State {
    fn observe(&mut self, w: &World<'_>, star: &Goal) -> i64 {
        let site = (star.x, star.depth);
        let scores = (w.stars, w.other_stars);
        if let Some(a) = self.last.as_mut() {
            if a.frame + 6 == w.frame
                && a.scores == scores
                && a.form == w.form
                && a.site == site
                && wrap(w.motion.x, a.anchor).abs() <= 44.
            {
                a.frame = w.frame;

                return w.frame - a.first;
            }
        }
        self.last = Some(Watch {
            frame: w.frame,
            first: w.frame,
            site,
            anchor: w.motion.x,
            scores,
            form: w.form,
        });
        0
    }

    pub(crate) fn choose(
        &mut self,
        w: &World<'_>,
        plans: &[Candidate],
        i: usize,
        active: Option<&(i64, Candidate)>,
    ) -> Option<(Candidate, Assessment)> {
        if let Some(p) = self.detour.choose(w, plans, i, active) {
            self.last = None;
            return Some(p);
        }
        if w.step != 6
            || w.input_delay != 2
            || w.decision["observation"]["stage"]["id"] != 0
            || !matches!(w.form, 0..=2)
            || flag(&w.me["dead"])
            || w.raw["controlStateRaw"] != 0
            || w.raw["damageStateRaw"] != 0
            || w.raw["transitioningRaw"] != 0
            || !flag(&w.other["found"])
            || flag(&w.other["visual"]["starInvincible"])
            || flag(&w.other["visual"]["mega"])
            || !flag(&w.other["dead"]) && delta(&w.other["pos"], &w.me["pos"]).0.abs() < 112.
            || candidates::nearby_opposing_shot(w)
            || plans.iter().any(|p| p.goal.kind == GoalKind::DroppedStar)
        {
            self.last = None;
            return None;
        }
        let goal = &plans
            .iter()
            .find(|p| p.goal.kind == GoalKind::NaturalStar)?
            .goal;
        let elapsed = self.observe(w, goal);

        let continuing = active.filter(|(_, p)| p.id == PLAN);
        if !(self_forecast::enabled(w) && evaluation::ordinary_state(w)
            || self_forecast::pressing_wall(w)
            || continuing.is_some() && self_forecast::grounded_after_spin(w))
            || plans[i].inputs.first()? & (1024 | 128) != 0
        {
            return None;
        }
        if let Some((start, prior)) = continuing {
            if start + 6 != w.frame
                || prior.inputs.len() <= 6
                || prior.inputs[0] != w.previous
                || prior.goal.x != goal.x
                || prior.goal.depth != goal.depth
            {
                return None;
            }
            let mut remaining = prior.clone();
            remaining.inputs.drain(..6);
            return verify(w, remaining);
        }
        if elapsed < 144
            || !w.motion.grounded
            || w.previous & 3 != 0
            || plans[i].goal.kind != GoalKind::NaturalStar
        {
            return None;
        }
        let below = wrap(goal.x, w.motion.x).abs() <= 72.
            && (40. ..=104.).contains(&(w.motion.depth - goal.depth));

        if !below {
            return None;
        }
        self.last = None;
        search(w, goal)
    }
}

fn finish(w: &World<'_>, target: &Goal, path: &[Point]) -> Option<(usize, usize)> {
    let t = evaluation::potential_pickup_frame(w, target, path)?;
    let end = path.get(t - 1..)?.windows(5).position(|seq| {
        seq.iter().all(|p| {
            let m = p.state;
            m.grounded
                && m.depth <= 272.
                && [-5., 5.]
                    .iter()
                    .all(|d| evaluation::known_tile(w, m.x + d, m.depth + 1.) == Some(true))
        })
    })? + t
        + 4;
    if path[..end]
        .iter()
        .any(|p| p.state.depth > 272. || p.contact == Some("ceiling"))
    {
        return None;
    }
    Some((t, end))
}

fn verify(w: &World<'_>, mut plan: Candidate) -> Option<(Candidate, Assessment)> {
    let mut long = World {
        pending_inputs: w.pending_inputs.clone(),
        horizon: LOOK,
        ..*w
    };
    let mut actions = w.pending_inputs.clone();
    actions.extend_from_slice(&plan.inputs);
    actions.resize(LOOK, *actions.last()?);
    let path = self_forecast::forecast(&long, &actions).0;
    let (t, end) = finish(&long, &plan.goal, &path)?;
    long.horizon = end.clamp(12, 96);
    let mut a = evaluation::evaluate(&long, &plan);
    if a.immediate_danger
        || !a.score.is_finite()
        || a.components["risk_penalty"].as_f64()? > 0.
        || a.components["unknown_terrain_fraction"] != 0.
        || a.components["incidental_item_cost"].as_f64().unwrap_or(0.) > 0.
        || (end <= 96 && finish(&long, &plan.goal, &a.points)? != (t, end))
    {
        return None;
    }
    a.components["stalled_runup"] = json!({"contact":t,"landing":end});
    plan.inputs.truncate(end.div_ceil(w.step) * w.step);
    Some((plan, a))
}

fn search(w: &World<'_>, g: &Goal) -> Option<(Candidate, Assessment)> {
    let toward = if wrap(g.x, w.motion.x) < 0. { -1 } else { 1 };
    let mut goal = g.clone();
    goal.id = PLAN.into();
    goal.waypoint = None;
    goal.waypoint_jump = false;
    let mut options = Vec::new();

    let lower_floor = false;
    // Move away first when the spot directly beneath the star gives us
    // neither the speed for a high jump nor clearance from a pipe wall.
    for dir in [toward, -toward] {
        let launch = buttons(dir) | 2048;
        let back = buttons(-dir) | 2048;
        // A small body below a high star needs far more horizontal runway
        // than the short repositioning beside a pipe.
        let high = w.form == 0 && w.motion.depth - goal.depth >= 88.;
        // When the pickup is under the next platform the turn needs to
        // happen while falling, not only on the starting surface. Look for
        // actual contact with a lower floor before scheduling the jump.
        let retreat = if high {
            24..=60
        } else if lower_floor {
            0..=60
        } else {
            0..=30
        };
        for away in retreat.step_by(w.step) {
            let floor = lower_floor.then(|| {
                let mut run = w.pending_inputs.clone();
                run.resize(82, launch);
                run[w.input_delay..w.input_delay + away].fill(back);
                self_forecast::forecast(w, &run).0
            });
            let approach = if high {
                24..=60.min(108 - away)
            } else if lower_floor {
                0..=78 - away
            } else {
                0..=42 - away
            };
            for ahead in approach.step_by(w.step) {
                let j = away + ahead;
                if let Some(run) = &floor {
                    let Some(p) = run.get(w.input_delay + j - 1) else {
                        continue;
                    };
                    if !p.state.grounded
                        || p.state.depth <= w.motion.depth + 16.
                        || p.state.depth > 272.
                        || wrap(p.state.x, w.motion.x) * toward as f64 <= 0.
                        || wrap(p.state.x, goal.x).abs() > 64.
                    {
                        continue;
                    }
                }
                let mut flight = w.pending_inputs.clone();
                flight.resize((j + 72).min(LOOK), launch);
                flight[w.input_delay..w.input_delay + away].fill(back);
                flight[w.input_delay + j..w.input_delay + j + 36].fill(launch | 2);
                let path = self_forecast::forecast(w, &flight).0;
                if let Some((t, end)) = finish(w, &goal, &path) {
                    options.push((t, end, away, ahead, flight));
                }
            }
        }
    }
    options.sort_by_key(|(t, end, away, ..)| (*t, *end, *away));
    for (_, _, back, run, flight) in options.into_iter().take(6) {
        let p = Candidate {
            id: PLAN.into(),
            goal: goal.clone(),
            inputs: flight[w.input_delay..].to_vec(),
            reason: if lower_floor {
                "Leave the shelf and jump toward the star from the lower floor".into()
            } else {
                format!(
                "Allow {back} frames away, {run} frames of approach, then jump for the high star"
            )
            },
        };
        if let Some(choice) = verify(w, p) {
            return Some(choice);
        }
    }
    None
}
