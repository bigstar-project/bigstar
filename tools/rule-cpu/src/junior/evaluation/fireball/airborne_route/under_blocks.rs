//! A running jump can strike a low block exactly when a visible shot arrives.
//! Plan the takeoff and direction together. Try fractional starts only if no
//! equally safe six-frame route clears both the block and all approaching shots.
use super::{contact, flights, Body, Flight, Point, World, HORIZON};
use crate::junior::observation::{flag, wrap};
use crate::junior::{
    evaluation, self_forecast,
    types::{Assessment, Candidate},
};
use serde_json::json;

const STEP: usize = 6;
const RUN: i64 = 2048;
const JUMP: i64 = 2;

#[derive(Default)]
pub(crate) struct State(Option<Course>);

struct Course {
    start: i64,
    last: i64,
    masks: Vec<i64>,
    positions: Vec<(f64, f64)>,
    until: usize,
    form: i64,
    stars: i64,
}

fn clear(w: &World<'_>, shots: &[Flight], path: &[Point], until: usize) -> bool {
    let body = Body::player(w.me, w.form);
    body.known
        && path.len() >= until
        && !path[..until]
            .iter()
            .any(|p| p.state.depth > 276. || p.contact == Some("ceiling"))
        && shots.iter().all(|s| {
            s.track.points.len() >= until && contact(w, s, body, &path[..until], 1.).is_none()
        })
}

fn footing_ok(old: &Assessment, new: &Assessment) -> bool {
    let a = &old.components;
    let b = &new.components;
    let bounded = |x: &serde_json::Value, y: &serde_json::Value| {
        x.as_f64().zip(y.as_f64()).is_some_and(|(x, y)| y <= x)
    };
    !new.immediate_danger
        && bounded(&a["risk"]["pit_penalty"], &b["risk"]["pit_penalty"])
        && bounded(
            &a["unsupported_descent_penalty"],
            &b["unsupported_descent_penalty"],
        )
        && bounded(
            &a["risk"]["opponent"]["penalty"],
            &b["risk"]["opponent"]["penalty"],
        )
        && bounded(
            &a["unknown_terrain_fraction"],
            &b["unknown_terrain_fraction"],
        )
        && b["risk"]["entities"]
            .as_array()
            .is_some_and(|es| es.iter().all(|e| e["category"] == "player_fireball"))
}

fn continued(
    w: &World<'_>,
    c: &Course,
    base: &Candidate,
    old: &Assessment,
) -> Option<(Candidate, Assessment)> {
    let age = usize::try_from(w.frame - c.start).ok()?;
    if age == 0
        || w.frame != c.last + 6
        || age >= c.until
        || w.stars != c.stars
        || w.form != c.form
        || c.masks.get(age - 1) != Some(&w.previous)
    {
        return None;
    }
    let &(x, y) = c.positions.get(age - 1)?;
    if wrap(w.motion.x, x).abs() > 3. || (w.motion.depth - y).abs() > 3. {
        return None;
    }
    let shots = flights(w)?;
    if shots.is_empty() {
        return None;
    }
    let p = Candidate {
        goal: base.goal.clone(),
        id: "pass_under_shots:continue".into(),
        reason: "Finish the passage while its position and escape remain valid".into(),
        inputs: c.masks.get(age..)?.to_vec(),
    };
    let mut s = evaluation::evaluate(w, &p);
    if !footing_ok(old, &s) || !clear(w, &shots, &s.points, c.until - age) {
        return None;
    }
    s.components["under_blocks"] = json!({"age":age,"until":c.until});
    Some((p, s))
}

fn prefix(dir: i64, wait: usize, turn: usize) -> Vec<i64> {
    (0..HORIZON)
        .map(|t| {
            let steering = if t < turn {
                dir
            } else if dir != 0 {
                dir ^ 48
            } else {
                0
            };
            let release = wait.next_multiple_of(STEP) + 18;
            let jump = if (wait..release).contains(&t) {
                JUMP
            } else {
                0
            };
            RUN | steering | jump
        })
        .collect()
}

struct Search<'a, 'w> {
    w: &'a World<'w>,
    base: &'a Candidate,
    old: &'a Assessment,
    shots: &'a [Flight],
    until: usize,
    impact: usize,
}

impl Search<'_, '_> {
    fn best(&self, waits: &[usize]) -> Option<(Candidate, Assessment)> {
        let w = self.w;
        let mut proposals = Vec::new();
        // Keep the steering frozen through the current decision. A later
        // counter-steer is permitted to settle on the same side of a pit.
        for dir in [16, 32, 0] {
            for &wait in waits {
                if wait >= self.impact && wait != HORIZON {
                    continue;
                }
                for turn in [HORIZON, 12] {
                    if dir == 0 && turn == 12 {
                        continue;
                    }
                    let keys = prefix(dir, wait, turn);
                    let mut applied = w.pending_inputs.clone();
                    applied.extend(keys.iter().take(self.until - w.input_delay));
                    let points = self_forecast::forecast(w, &applied).0;
                    if !clear(w, self.shots, &points, self.until) {
                        continue;
                    }
                    if wait != HORIZON
                        && !points
                            .iter()
                            .skip(wait + w.input_delay)
                            .take(2)
                            .any(|p| p.launch)
                    {
                        continue;
                    }
                    let x = points[self.until - 1].state.x;
                    let diff = wrap(x, self.base.goal.x).abs();
                    proposals.push((diff, wait, dir, turn, keys));
                }
            }
        }
        proposals.sort_by(|a, b| a.0.total_cmp(&b.0));
        let mut best = None;
        for (_, wait, dir, turn, inputs) in proposals.into_iter().take(8) {
            let p = Candidate {
                goal: self.base.goal.clone(),
                id: format!("pass_under_shots:{wait}:{dir}:{turn}"),
                reason: format!(
                    "Clear a low ceiling before an incoming shot in {}f",
                    self.impact
                ),
                inputs,
            };
            let mut s = evaluation::evaluate(w, &p);
            // Full jumps over a gap may take more than the 48-frame shot
            // projection. Use the evaluator's longer motion horizon to land.
            let land = if wait == HORIZON {
                0
            } else {
                wait + w.input_delay + 2
            };
            if !footing_ok(self.old, &s)
                || !clear(w, self.shots, &s.points, self.until)
                || !s
                    .points
                    .windows(STEP)
                    .skip(land)
                    .any(|a| a.iter().all(|p| p.state.grounded && p.state.depth <= 272.5))
            {
                continue;
            }
            if best
                .as_ref()
                .is_none_or(|(_, b): &(Candidate, Assessment)| s.score > b.score)
            {
                s.components["under_blocks"] = json!({"expected_hit":self.impact,"until":self.until,
                    "delay":wait,"steer":dir,"reverse":turn,"origin":self.base.id});
                best = Some((p, s));
            }
        }
        best
    }
}

// Test a jump at the next few decision points, while the player still has
// room to slow down in front of a low row. A predicted hit while sprinting
// by itself is not enough. We also require a head bump on the escape jump
// and a shot that reaches that trajectory.

fn closing_window(
    w: &World<'_>,
    first: i64,
    shots: &[Flight],
    impact: usize,
    until: usize,
) -> bool {
    if impact < 15 || w.motion.vx.abs() < 0.75 || first & 48 == 0 {
        return false;
    }
    let body = Body::player(w.me, w.form);
    let mut applied = w.pending_inputs.clone();
    applied.resize(until, first);
    for delay in (6..=18).step_by(STEP) {
        let edge = w.input_delay + delay;
        if edge + 3 >= impact {
            break;
        }
        applied[edge..].fill(first | JUMP);
        let q = self_forecast::forecast(w, &applied).0;
        applied[edge..].fill(first);
        if !q
            .get(edge..edge + 2)
            .is_some_and(|v| v.iter().any(|p| p.launch))
        {
            continue;
        }
        let Some(bump) = q
            .iter()
            .take(impact)
            .position(|p| p.contact == Some("ceiling"))
        else {
            continue;
        };
        if shots
            .iter()
            .any(|shot| contact(w, shot, body, &q, 0.).is_some_and(|n| n > bump))
        {
            return true;
        }
    }
    false
}

impl State {
    pub(crate) fn choose(
        &mut self,
        w: &World<'_>,
        base: &Candidate,
        old: &Assessment,
    ) -> Option<(Candidate, Assessment)> {
        let pass = self.0.take();
        if w.step != STEP
            || w.input_delay != 2
            || w.stars == 0
            || !matches!(w.form, 0..=2)
            || w.raw["damageCooldownRaw"] != 0
            || w.raw["controlStateRaw"] != 0
            || w.raw["transitioningRaw"] != 0
            || flag(&w.me["visual"]["starInvincible"])
            || base.inputs.first()? & (192 | 1024) != 0
            || !evaluation::ordinary_state(w)
            || !self_forecast::enabled(w)
        {
            return None;
        }
        if let Some(mut c) = pass {
            if let Some(choice) = continued(w, &c, base, old) {
                c.last = w.frame;
                self.0 = Some(c);
                return Some(choice);
            }
        }
        let running = base.inputs[0] & 3 == 0;
        if !w.motion.grounded || w.previous & 3 != 0 {
            return None;
        }
        let latest = if running {
            HORIZON - 12
        } else {
            if !old
                .points
                .iter()
                .take(20)
                .any(|p| p.contact == Some("ceiling"))
            {
                return None;
            }
            30
        };
        let shots = flights(w)?;
        let body = Body::player(w.me, w.form);
        let impact = shots
            .iter()
            .filter_map(|f| contact(w, f, body, &old.points, 0.))
            .min()?;
        if impact <= w.input_delay || impact > latest {
            return None;
        }
        let until = impact + 12;
        if shots.iter().any(|s| s.track.points.len() < until) {
            return None;
        }

        if running && !closing_window(w, base.inputs[0], &shots, impact, until) {
            return None;
        }
        let search = Search {
            w,
            base,
            old,
            shots: &shots,
            until,
            impact,
        };
        let (mut plan, score) = search
            .best(&[0, 6, 12, 18, 24, HORIZON])
            .or_else(|| search.best(&[1, 2, 3, 4, 5]))?;
        if running {
            plan.id.push_str(":early");
        }
        self.0 = Some(Course {
            start: w.frame,
            last: w.frame,
            form: w.form,
            stars: w.stars,
            masks: plan.inputs.clone(),
            positions: score
                .points
                .iter()
                .map(|p| (p.state.x, p.state.depth))
                .collect(),
            until,
        });
        Some((plan, score))
    }
}
