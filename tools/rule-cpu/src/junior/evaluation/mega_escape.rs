//! A running Mega can traverse obstacles the ordinary player has to jump.
//! Compare our runway on the near side of the pursuer, including the time
//! lost against steps. Use the wrap only to pick the side, not to teleport
//! the pursuer to the other side halfway through an escape.
use super::{evaluate, known_tile, ordinary_state};
use crate::junior::{
    candidates::position,
    self_forecast,
    types::{Assessment, Candidate, GoalKind, World},
};
use crate::junior::{
    observation::{array, buttons, flag, wrap},
    physics::Point,
};
use serde_json::json;

pub(crate) const PLAN: &str = "outrun_mega";

pub(crate) mod vault;
const LOOK: usize = 96;
const RUN: usize = 72;

struct Chase {
    dir: f64,
    gap: f64,
    closing: f64,
}

impl Chase {
    fn read(w: &World<'_>) -> Option<Self> {
        if w.other_raw["currentPowerupRaw"] != 3
            || !flag(&w.other["visual"]["mega"])
            || !flag(&w.other["found"])
            || flag(&w.other["dead"])
            || w.stars < 1
            || w.step != 6
            || w.input_delay != 2
            || w.decision["observation"]["stage"]["id"] != 0
            || w.raw["transitioningRaw"] != 0
            || w.raw["controlStateRaw"] != 0
            || !ordinary_state(w)
            || !self_forecast::enabled(w)
        {
            return None;
        }
        let ahead = wrap(w.motion.x, position(w.other)?.0);
        let gap = ahead.abs();
        let dir = ahead.signum();
        // The player can still move while the opponent grows. The velocity
        // field retains the pre-pickup value during that animation. Give the
        // opponent no initial momentum, but plan for a possible chase.

        let closing = dir * w.other["vel"]["x"].as_f64()? / 4096.;
        if !(32. ..=384.).contains(&gap) || !(1. ..=4.).contains(&closing) {
            return None;
        }
        Some(Self { dir, gap, closing })
    }

    // Conservative horizontal head start against continued pursuit. At full
    // speed both players travel 3px per frame. Only trust the present velocity
    // briefly. The result does not claim a hit if vertical separation is large.
    fn slack(&self, w: &World<'_>, points: &[Point], n: usize) -> Option<f64> {
        let moved = self.dir * wrap(points.get(n - 1)?.state.x, w.motion.x);
        let coast = n.min(12) as f64;
        Some(self.gap + moved - self.closing * coast - 3. * (n as f64 - coast) - 30.)
    }

    fn merit(&self, w: &World<'_>, points: &[Point]) -> Option<f64> {
        // Penalize both running aground late and being overtaken early.
        let mut low = self.slack(w, points, RUN)?;
        let mut sum = 0.;
        for at in (w.step..=RUN).step_by(w.step) {
            let slack = self.slack(w, points, at)?;
            low = low.min(slack);
            sum += slack;
        }
        Some((low + sum / (RUN / w.step) as f64) / 2.)
    }
}

fn supported(w: &World<'_>, p: &Point) -> bool {
    let m = p.state;
    m.grounded
        && m.depth <= 272.
        && [-5., 5.]
            .into_iter()
            .all(|dx| known_tile(w, m.x + dx, m.depth + 1.) == Some(true))
}

fn landing(w: &World<'_>, points: &[Point]) -> Option<usize> {
    if points.len() < RUN || points[..RUN].iter().any(|p| p.state.depth > 272.) {
        return None;
    }
    let air = points[..RUN].iter().rposition(|p| !p.state.grounded);
    let from = air.map_or(0, |n| n + 1).max(36);
    let at = points
        .get(from..)?
        .windows(4)
        .position(|ps| ps.iter().all(|p| supported(w, p)))?
        + from
        + 4;
    (!points[..at].iter().any(|p| p.state.depth > 272.)).then_some(at)
}

struct Route {
    merit: f64,
    inputs: Vec<i64>,
    at: usize,
    dest: (f64, f64),
}

fn routes(w: &World<'_>, chase: &Chase) -> Vec<Route> {
    let run = 2048 | buttons(chase.dir as i64);
    let mut options = Vec::new();
    let mut applied = w.pending_inputs.clone();
    applied.resize(LOOK, run);
    let straight = self_forecast::forecast(w, &applied).0;
    // Delayed launches compete with jumping immediately. A later jump
    // that clears the same step keeps us running on this decision.
    for start in (0..=42).step_by(w.step) {
        let begin = w.input_delay + start;
        let ground = straight.get(begin - 1).is_some_and(|p| p.state.grounded);
        let continuing = start == 0 && w.previous & 3 != 0;
        for hold in [0, 6, 18, 36] {
            if hold == 0 && start > 0 || hold > 0 && !(ground || continuing) {
                continue;
            }
            let mut trail = applied.clone();
            trail[begin..begin + hold].fill(run | 2);
            let jumped;
            let path = if hold == 0 {
                &straight
            } else {
                jumped = self_forecast::forecast(w, &trail).0;
                &jumped
            };
            let Some(at) = landing(w, path) else { continue };
            let Some(merit) = chase.merit(w, path) else {
                continue;
            };
            let goal = path[at - 1].state;
            let cost = if hold == 0 {
                0.
            } else {
                6. + (42 - start) as f64 / 12.
            };
            options.push(Route {
                merit: merit - cost,
                inputs: trail[w.input_delay..].to_vec(),
                at,
                dest: (goal.x, goal.depth),
            });
        }
    }
    options.sort_by(|a, b| b.merit.total_cmp(&a.merit));
    options
}

fn safe(w: &World<'_>, a: &Assessment, old: &Assessment) -> bool {
    !a.immediate_danger
        && a.score.is_finite()
        && a.components["risk"]["pit_penalty"] == 0.
        && a.components["unsupported_descent_penalty"] == 0.
        && a.components["incidental_item_cost"].as_f64().unwrap_or(0.)
            <= old.components["incidental_item_cost"]
                .as_f64()
                .unwrap_or(0.)
        && !array(&a.components["risk"]["entities"])
            .iter()
            .any(|e| e["contact_frame"].is_number())
        && landing(w, &a.points).is_some()
}

pub(crate) fn choose(
    w: &World<'_>,
    current: &Candidate,
    old: &Assessment,
) -> Option<(Candidate, Assessment)> {
    let chase = Chase::read(w)?;
    if current.inputs.first()? & !(2048 | 48 | 3) != 0 {
        return None;
    }
    if matches!(
        current.goal.kind,
        GoalKind::NaturalStar | GoalKind::DroppedStar
    ) && old.components["target"]["potential_overlap_frame"]
        .as_u64()
        .filter(|n| (1..=24).contains(n))
        .and_then(|n| chase.slack(w, &old.points, n as usize))
        .is_some_and(|s| s > 30.)
    {
        return None;
    }
    let before = chase.merit(w, &old.points)?;
    let long = World {
        horizon: LOOK,
        pending_inputs: w.pending_inputs.clone(),
        ..*w
    };
    for route in routes(&long, &chase).into_iter().take(6) {
        if route.merit < before + 15. || route.inputs[0] == current.inputs[0] {
            return None;
        }
        let mut goal = current.goal.clone();
        goal.id = PLAN.into();
        goal.kind = GoalKind::Retreat;
        goal.x = route.dest.0;
        goal.depth = route.dest.1;
        goal.vx = 0.;
        goal.vy = 0.;
        goal.waypoint = None;
        goal.waypoint_jump = false;
        let mut plan = Candidate {
            id: PLAN.into(),
            goal,
            inputs: route.inputs,
            reason: "Carry speed across the next obstacle before Mega catches up".into(),
        };
        let mut a = evaluate(&long, &plan);
        if !safe(&long, &a, old) {
            continue;
        }
        a.components["escape"] = json!({"from":current.id,"gap":chase.gap,"closing":chase.closing,"gain":route.merit-before,"supported":route.at});
        plan.inputs.truncate(w.step);
        return Some((plan, a));
    }
    None
}
