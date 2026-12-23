//! Keep moving toward a bank while an incoming fireball could knock the player into an open shaft.
pub(crate) use crate::junior::shaft_geometry::banks;
use crate::junior::{
    evaluation,
    types::{Assessment, Candidate, World},
};

use crate::junior::observation::{array, buttons, flag, wrap};

mod ground_exit;

#[derive(Default)]
pub(crate) struct Crossing {
    active: Option<Approach>,
}

struct Approach {
    edge: f64,
    top: f64,
    dir: i64,
    start: i64,
    last: i64,
}

fn approach(w: &World<'_>) -> Option<Approach> {
    let (left, right) = banks(w.navigator, w.motion.x)?;
    if w.motion.vy > 1. || w.motion.depth < 120. || w.motion.depth > 264. {
        return None;
    }
    let mut dir = None;
    for e in array(&w.decision["observation"]["entities"]) {
        if e["category"] != "player_fireball"
            || !flag(&e["ownerVerified"])
            || e["owner"].as_u64() != Some((1 - w.player) as u64)
            || e["entityUpdateStateRaw"] == 2
            || e["state"] != 1
        {
            continue;
        }
        let (Some(x), Some(y), Some(vx)) = (
            e["pos"]["x"].as_f64(),
            e["pos"]["y"].as_f64(),
            e["vel"]["x"].as_i64(),
        ) else {
            continue;
        };
        if vx.unsigned_abs() != 14848 {
            continue;
        }
        let dx = wrap(x / 4096., w.motion.x);
        let speed = vx as f64 / 4096.;
        let closing = speed - w.motion.vx;
        if closing.abs() < 0.4
            || !(1. ..=20.).contains(&(-dx / closing))
            || (-y / 4096. - w.motion.depth).abs() > 64.
        {
            continue;
        }
        let side = vx.signum();
        if dir.is_some_and(|old| old != side) {
            return None;
        }
        dir = Some(side);
    }
    let dir = dir?;
    let edge = if dir > 0 { right } else { left };
    let x = edge + dir as f64 * 8.;
    let first_y = (w.motion.depth / 16.).floor() as i64;
    let top = (first_y..=17)
        .map(|y| (y * 16) as f64)
        .find(|&y| w.navigator.occupied(x, y + 1.))?;
    if top - w.motion.depth < 6. {
        return None;
    }
    Some(Approach {
        edge,
        top,
        dir,
        start: w.frame,
        last: w.frame,
    })
}

impl Crossing {
    pub(crate) fn choose(
        &mut self,
        w: &World<'_>,
        base: &Candidate,
        old: &Assessment,
    ) -> Option<(Candidate, Assessment)> {
        let previous = self.active.take();

        if let Some(run) = ground_exit::choose(w, base) {
            return Some(run);
        }

        if w.stars < 1
            || w.motion.grounded
            || !evaluation::ordinary_state(w)
            || w.raw["transitioningRaw"] != 0
        {
            return None;
        }

        let mut route = match previous {
            Some(r) if r.last + w.step as i64 == w.frame => r,
            _ => approach(w)?,
        };
        if w.frame - route.start >= 18
            || wrap(w.motion.x, route.edge) * route.dir as f64 >= 5.
            || w.motion.depth > route.top + 1.
        {
            return None;
        }
        let mut alternative = base.clone();
        let mask = (base.inputs[0] & !48) | buttons(route.dir) | 2048;
        let duration = (18 - (w.frame - route.start)) as usize;
        let count = duration.min(alternative.inputs.len());
        alternative.inputs[..count].fill(mask);
        alternative.id = format!("cross_under_fire:{}", base.goal.id);
        alternative.reason =
            "Clear the shaft toward a supported bank before possible knockback".into();
        let score = evaluation::evaluate(w, &alternative);
        if score.immediate_danger && !old.immediate_danger {
            return None;
        }
        // If the player is already flying quickly in the opposite direction,
        // turning toward the shot's far bank can leave them over the shaft
        // at floor height. Require a viable approach in the motion forecast.
        let approach_to_lip = score
            .points
            .iter()
            .take(36)
            .find(|p| p.state.depth >= route.top - 2.)
            .map(|p| wrap(route.edge, p.state.x) * route.dir as f64);
        if !approach_to_lip.is_some_and(|remaining| remaining <= 16.) {
            return None;
        }
        route.last = w.frame;
        self.active = Some(route);
        Some((alternative, score))
    }
}
