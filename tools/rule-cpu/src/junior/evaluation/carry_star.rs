//! A short escape after picking up the last loose star. Reconsider the
//! route at every observation. There is no fixed destination or forced turn.
use super::{airborne_route::ApproachShots, geometry::Body, known_tile};
use crate::junior::{
    observation::{array, buttons, flag, wrap},
    physics::Point,
};
use crate::junior::{
    self_forecast,
    types::{Assessment, Candidate, GoalKind, World},
};
use serde_json::json;

pub(crate) const PLAN: &str = "carry_star_to_footing";

#[derive(Default)]
pub(crate) struct State {
    prior: Option<(i64, i64)>,
    acquired: Option<i64>,
}

fn distance_allowed(w: &World<'_>, dx: f64) -> bool {
    w.other_stars == 0 && (52.0..=172.).contains(&dx.abs())
}
fn empty(w: &World<'_>) -> bool {
    let o = &w.decision["observation"];
    w.stars > 0
        && w.other_stars == 0
        && w.form == 2
        && w.other_raw["currentPowerupRaw"] == 2
        && !flag(&o["targets"]["bigStarActor"]["found"])
        && [w.me, w.other].into_iter().all(|p| {
            flag(&p["found"])
                && !flag(&p["dead"])
                && !flag(&p["visual"]["mega"])
                && !flag(&p["visual"]["starInvincible"])
        })
        && !array(&o["entities"]).iter().any(|e| {
            e["state"] == 1
                && (!e["coinDisplayClock"].is_null()
                    || matches!(
                        e["category"].as_str(),
                        Some("big_star_actor" | "dropped_star_item")
                    ))
        })
}
impl State {
    pub(crate) fn observe(&mut self, w: &World<'_>) {
        let last = self.prior.replace((w.frame, w.stars));
        if !empty(w) || !last.is_some_and(|(t, n)| t + 6 == w.frame && n <= w.stars) {
            self.acquired = None;
        } else if last.is_some_and(|(_, n)| n < w.stars) {
            self.acquired = Some(w.frame);
        }
    }
    pub(crate) fn choose(
        &self,
        w: &World<'_>,
        current: &Candidate,
        old: &Assessment,
    ) -> Option<(Candidate, Assessment)> {
        let age = w.frame - self.acquired?;
        if !(0..=60).contains(&age)
            || !matches!(current.goal.kind, GoalKind::Attack | GoalKind::Retreat)
            || w.step != 6
            || w.input_delay != 2
            || w.pending_inputs.len() != 2
            || w.horizon < 66
            || !super::ordinary_state(w)
            || !self_forecast::enabled(w)
            || !empty(w)
            || w.raw["transitioningRaw"] != 0
            || w.raw["controlStateRaw"] != 0
            || w.raw["damageCooldownRaw"] != 0
            || old.points.len() < 30
        {
            return None;
        }
        let (x, depth) = crate::junior::candidates::position(w.other)?;
        let dx = wrap(w.motion.x, x);
        if !distance_allowed(w, dx) {
            return None;
        }
        let side = dx.signum();
        let run = 2048 | buttons(side as i64);
        let initial = *current.inputs.first()?;
        // Leave emergency maneuvers and escaping with the current route alone.
        if initial & !(2048 | 48 | 3) != 0 || initial & 48 == run & 48 || side * w.motion.vx < -1.25
        {
            return None;
        }
        let shots = ApproachShots::observe(w, 54)?;
        let mut choices = vec![];
        let mut keys = [run; 72];
        keys[..2].copy_from_slice(&w.pending_inputs);
        let straight = self_forecast::forecast(w, &keys).0;
        let takeoff = if w.motion.grounded {
            Some(if w.previous & 3 != 0 { 1 } else { 0 })
        } else {
            straight
                .iter()
                .take(28)
                .position(|p| p.state.grounded)
                .map(|j| {
                    (j + 1)
                        .saturating_sub(2)
                        .max(usize::from(w.previous & 3 != 0))
                })
        };
        for hold in [0, 12, 24, 36] {
            let mut input = keys;
            if hold > 0 {
                let Some(start) = takeoff else {
                    continue;
                };
                if start > 5 {
                    continue;
                }
                input[2 + start..2 + start + hold].fill(run | 2);
            }
            let path = if hold == 0 {
                straight.clone()
            } else {
                self_forecast::forecast(w, &input).0
            };
            if let Some((at, gain, lift)) = landing(w, &path, &old.points, side) {
                if !shots.clear_until(w, Body::player(w.me, w.form), &path[..at.min(54)]) {
                    continue;
                }
                // At the same horizontal distance a ledge backing the
                // entrance beats walking away on the bottom floor.
                let foot = path[at - 1].state;
                let rank = (gain.min(90.)
                    + lift.clamp(-16., 64.) * 1.5
                    + (depth - foot.depth).clamp(-32., 32.) * 0.75
                    - hold as f64 * 0.25) as i64;
                choices.push((rank, at, input, foot, gain, lift));
            }
        }
        choices.sort_by_key(|t| std::cmp::Reverse(t.0));
        for (_, at, input, foot, gain, lift) in choices {
            let mut p = current.clone();
            p.id = PLAN.into();
            p.goal.id = PLAN.into();
            p.goal.kind = GoalKind::Retreat;
            p.goal.x = foot.x;
            p.goal.depth = foot.depth;
            p.goal.vx = 0.;
            p.goal.vy = 0.;
            p.goal.waypoint = None;
            p.goal.waypoint_jump = false;
            p.inputs = input[2..].to_vec();
            p.reason = if w.other_stars > 0 {
                "Keep the lead and momentum while the nearby rival is still protected"
            } else {
                "Carry the recovered star out of reach before facing a rival with nothing to drop"
            }
            .into();
            let mut s = super::evaluate(w, &p);
            if !safe(&s, old, at) {
                continue;
            }
            s.components["escape_after_gain"] =
                json!({"age":age,"plan":current.id,"time":at,"progress":gain,"height":lift});
            p.inputs.truncate(w.step);
            return Some((p, s));
        }
        None
    }
}
fn supported(w: &World<'_>, p: &Point) -> bool {
    p.state.grounded
        && [-5., 4.]
            .iter()
            .all(|d| known_tile(w, p.state.x + d, p.state.depth + 1.) == Some(true))
}

fn landing(w: &World<'_>, path: &[Point], old: &[Point], side: f64) -> Option<(usize, f64, f64)> {
    let end = path.len().min(old.len()).min(66);
    for n in 30..=end {
        let d = path[n - 1].state;
        if !supported(w, &path[n - 1])
            || !path[n - 6..n]
                .iter()
                .all(|p| supported(w, p) && (p.state.depth - d.depth).abs() < 1.)
        {
            continue;
        }
        if path[..n].iter().any(|p| p.state.depth > 272.25) {
            return None;
        }
        let gain = side * wrap(d.x, old[n - 1].state.x);
        let lift = old[n - 1].state.depth - d.depth;
        if side * wrap(d.x, w.motion.x) < 32.
            || gain < 18.
            || lift < -16.
            || (gain < 30. && lift < 16.)
        {
            continue;
        }
        if w.motion.grounded && d.depth > w.motion.depth + 16. {
            continue;
        }
        return Some((n, gain, lift));
    }
    None
}
fn safe(a: &Assessment, b: &Assessment, at: usize) -> bool {
    let risk = &a.components["risk"];
    !a.immediate_danger
        && a.score.is_finite()
        && a.points.len() >= at
        && risk["pit_penalty"].as_f64() == Some(0.)
        && !array(&risk["entities"])
            .iter()
            .any(|e| e["contact_frame"].as_u64().is_some_and(|k| k <= at as u64))
        && [
            "risk_penalty",
            "incidental_item_cost",
            "unsupported_descent_penalty",
        ]
        .iter()
        .all(|&label| {
            a.components[label].as_f64().unwrap_or(0.) <= b.components[label].as_f64().unwrap_or(0.)
        })
}
