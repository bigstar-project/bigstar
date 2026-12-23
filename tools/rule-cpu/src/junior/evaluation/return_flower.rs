//! Intercept a stocked flower called on the first protected Mega exit tick.
//! The flower tracks its owner until it starts to fall. Braking *before*
//! release changes both the landing point and the player's closing speed.
use super::{
    airborne_route::ApproachShots, evaluate, known_tile, ordinary_state,
    star_exit::exit_after_contact, Body,
};
use crate::junior::types::{Assessment, Candidate, Goal, GoalKind, World};
use crate::junior::{
    observation::{array, buttons, wrap},
    physics::Point,
};
use serde_json::json;

// Relative to the inventory input on Grass with two pending controls.
// At +102 the flower still follows. At +108 it has fallen five ticks,
// vy = -3200 and y = -533888. Never extrapolate through an unseen floor.
const LOCK: usize = 103;
const START_DEPTH: f64 = 128.;
const ACCEL: f64 = 640. / 4096.;

struct Flower {
    id: i64,
    x: f64,
    elapsed: usize,
}

impl Flower {
    fn depth(elapsed: usize) -> f64 {
        let t = elapsed.saturating_sub(LOCK) as f64;
        START_DEPTH + ACCEL * t * (t + 1.) / 2.
    }

    fn observe(w: &World<'_>, elapsed: usize) -> Option<Self> {
        if !(72..=132).contains(&elapsed)
            || !elapsed.is_multiple_of(6)
            || w.step != 6
            || w.input_delay != 2
            || w.form != 1
            || w.raw["powerupPhaseRaw"] != 0
            || w.raw["requestedPowerupRaw"] != 1
            || !ordinary_state(w)
            || !crate::junior::self_forecast::enabled(w)
        {
            return None;
        }
        let settings = if w.player == 0 { 0x1089 } else { 0x11089 };
        let mut items = array(&w.decision["observation"]["entities"])
            .iter()
            .filter(|e| {
                e["objectId"] == 31
                    && e["settings"] == settings
                    && e["state"] == 1
                    && e["itemKindRaw"] == 1
                    && e["itemBehaviorFunctionRaw"] == 0x020d3e88
                    && e["itemBehaviorStepRaw"] == 1
                    && e["vel"]["x"] == 0
            });
        let e = items.next()?;
        let x = e["pos"]["x"].as_i64()? as f64 / 4096.;
        let depth = -e["pos"]["y"].as_i64()? as f64 / 4096.;
        let vy = e["vel"]["y"].as_i64()?;
        if items.next().is_some()
            || vy != -640 * elapsed.saturating_sub(LOCK) as i64
            || depth != Self::depth(elapsed)
            || (elapsed <= LOCK && wrap(x, w.motion.x).abs() > 1.)
        {
            return None;
        }
        Some(Self {
            id: e["actorGuid"].as_i64()?,
            x,
            elapsed,
        })
    }

    fn contact(&self, w: &World<'_>, body: Body, points: &[Point]) -> Option<usize> {
        let lock = LOCK.saturating_sub(self.elapsed);
        let x = if lock == 0 {
            self.x
        } else {
            points.get(lock - 1)?.state.x
        };
        for (i, p) in points
            .iter()
            .take(144 - self.elapsed)
            .enumerate()
            .skip(lock)
        {
            let y = Self::depth(self.elapsed + i + 1);
            if known_tile(w, x, y) != Some(false) {
                return None;
            }
            let (px, py) = body.center(p.state);
            if wrap(px, x).abs() <= body.hw + 3. && (py - (y - 8.)).abs() <= body.hh + 7. {
                return Some(i + 1);
            }
        }
        None
    }

    fn goal(&self) -> Goal {
        Goal {
            id: format!("entity:{}", self.id),
            kind: GoalKind::Equipment,
            x: self.x,
            depth: Self::depth(self.elapsed),
            vx: 0.,
            vy: ACCEL * self.elapsed.saturating_sub(LOCK) as f64,
            value: 95.,
            waypoint: None,
            waypoint_jump: false,
        }
    }
}

pub(crate) fn choose(
    w: &World<'_>,
    elapsed: usize,
    base: &Candidate,
    old: &Assessment,
) -> Option<(Candidate, Assessment)> {
    let flower = Flower::observe(w, elapsed)?;
    let body = Body::player(w.me, w.form);
    if !body.known
        || old.immediate_danger
        || w.horizon < 48
        || (matches!(
            base.goal.kind,
            GoalKind::NaturalStar | GoalKind::DroppedStar
        ) && old.components["target"]["potential_overlap_frame"].is_number())
        || flower.contact(w, body, &old.points).is_some()
    {
        return None;
    }
    let mut routes = Vec::new();
    let mut seen = std::collections::BTreeSet::new();
    for dir in [0, -1, 1] {
        for steer in [0, 6, 12, 24] {
            if dir == 0 && steer != 0 {
                continue;
            }
            for jump in [0, 12, 30] {
                if jump > 0 && !w.motion.grounded && w.previous & 3 == 0 {
                    continue;
                }
                let mut applied = w.pending_inputs.clone();
                let inputs: Vec<_> = (0..w.horizon)
                    .map(|i| {
                        let x = if steer == 0 || i < steer { dir } else { 0 };
                        buttons(x) | 2048 | if i < jump { 2 } else { 0 }
                    })
                    .collect();
                applied.extend(&inputs);
                let (points, _) = crate::junior::self_forecast::forecast(w, &applied);
                let Some(hit) = flower.contact(w, body, &points) else {
                    continue;
                };
                if hit <= w.input_delay || !seen.insert(inputs[..hit - w.input_delay].to_vec()) {
                    continue;
                }
                routes.push((
                    hit,
                    jump > 0,
                    inputs[0] != base.inputs[0],
                    inputs,
                    points[hit - 1].state.vx,
                ));
            }
        }
    }
    if routes.is_empty() {
        return None;
    }
    let shots = ApproachShots::observe(w, w.horizon + 12 * w.step)?;
    routes.sort_by_key(|&(hit, jump, changed, _, _)| (hit, jump, changed));
    for (hit, _, _, inputs, vx) in routes.into_iter().take(4) {
        let mut plan = Candidate {
            id: format!("meet_return_flower:{}", flower.id),
            goal: flower.goal(),
            inputs,
            reason: "Brake or jump under our own falling stock before the rival can claim it"
                .into(),
        };
        let direction = if vx == 0. { 0 } else { vx.signum() as i64 };
        let Some(exit) = exit_after_contact(w, body, &shots, &plan, hit, direction, old) else {
            continue;
        };
        plan.inputs = exit.inputs;
        let mut score = evaluate(w, &plan);
        if score.immediate_danger || flower.contact(w, body, &score.points) != Some(hit) {
            continue;
        }
        score.components["return_flower"] = json!({"actor":flower.id,"elapsed":elapsed,"contact":hit,
            "supported":exit.through,"risk":exit.risk,"base":base.id});
        return Some((plan, score));
    }
    None
}
