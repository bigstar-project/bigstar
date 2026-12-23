//! Avoid losing Fire to an identified eight-coin item during its observed vertical fall.
use super::{evaluate, geometry::Body, known_tile, potential_pickup_frame};
use crate::junior::types::{Assessment, Candidate, GoalKind, World};
use crate::junior::{
    observation::{array, buttons, wrap},
    physics::Point,
};
use serde_json::Value;

struct Falling {
    x: f64,
    mini: bool,
    depths: Vec<f64>,
    rest_from: Option<usize>,
}

impl Falling {
    fn observe(w: &World<'_>, e: &Value) -> Option<Self> {
        Self::project(w, e, false)
    }

    fn project(w: &World<'_>, e: &Value, follow_shell: bool) -> Option<Self> {
        let mini = match (e["itemKindRaw"].as_i64(), e["settings"].as_i64()) {
            (Some(8), Some(0x108b | 0x1108b)) => false,
            (Some(13), Some(0x1099 | 0x11099)) => true,
            _ => return None,
        };
        if e["objectId"] != 31
            || e["state"] != 1
            || e["itemBehaviorFunctionRaw"] != 0x020d3e88
            || e["itemBehaviorStepRaw"] != 1
            || e["vel"]["x"] != 0
            || e["entityUpdateStateRaw"] != 0
        {
            return None;
        }
        let x = e["pos"]["x"].as_f64()? / 4096.;
        let depth = -e["pos"]["y"].as_f64()? / 4096.;
        let vy = -e["vel"]["y"].as_f64()? / 4096.;
        let follow_to_floor = follow_shell && !mini;
        let max_flight_speed = if follow_to_floor { 6.5625 } else { 6.5 };
        if !(0. ..=max_flight_speed).contains(&vy)
            || vy == 0.
            || wrap(x, w.motion.x).abs() > 48.
            || !(-16. ..=160.).contains(&(w.motion.depth - depth))
        {
            return None;
        }
        Self::trace(w, x, depth, vy, mini, follow_to_floor, 36)
    }

    fn trace(
        w: &World<'_>,
        x: f64,
        mut depth: f64,
        mut vy: f64,
        mini: bool,
        follow_to_floor: bool,
        horizon: usize,
    ) -> Option<Self> {
        let max_flight_speed = if follow_to_floor { 6.5625 } else { 6.5 };
        let mut depths = Vec::new();
        let mut rest_from = None;
        for _ in 0..horizon {
            vy += 640. / 4096.;
            let next = depth + vy;
            let tile_y = (next / 16.).floor() as i64;
            let top = tile_y as f64 * 16.;
            // Ordinary solid ground cannot be emptied by bumping a brick.
            // Use the last measured flying speed through the landing update only.
            if follow_to_floor
                && depth < top
                && w.navigator
                    .mask((((x / 16.).floor() as i64).rem_euclid(64), tile_y))
                    == Some(1)
                && known_tile(w, x, top - 1.) == Some(false)
            {
                rest_from = Some(depths.len());
                depths.resize(horizon, top);
                break;
            }
            if vy > max_flight_speed || known_tile(w, x, next) != Some(false) {
                break;
            }
            depths.push(next);
            depth = next;
        }
        // Subtype 25 moves its pickup rectangle one pixel to the right.
        // Terrain checks above use the actor origin for both subtypes.
        (!depths.is_empty()).then_some(Self {
            x: x + f64::from(u8::from(mini)),
            mini,
            depths,
            rest_from,
        })
    }

    fn contact(&self, body: Body, path: &[Point], margin: f64) -> Option<usize> {
        path.iter()
            .zip(&self.depths)
            .enumerate()
            .position(|(i, (p, depth))| {
                if self.rest_from.is_some_and(|start| i >= start) {
                    return touches_blue_shell(body, p.state, self.x, *depth, margin);
                }
                self.touches_falling(body, p.state, *depth, margin)
            })
            .map(|idx| idx + 1)
    }

    fn touches_falling(
        &self,
        body: Body,
        motion: crate::junior::physics::Motion,
        depth: f64,
        margin: f64,
    ) -> bool {
        // The blue shell already has its full pickup rectangle before landing.
        // Mini has a different subtype, horizontal offset and pickup size.

        let (x, y) = body.center(motion);
        wrap(x, self.x).abs() < body.hw + 6. + margin
            && (y - (depth - 5.)).abs() < body.hh + 5. + margin
    }
}

fn touches_blue_shell(
    body: Body,
    motion: crate::junior::physics::Motion,
    shell_x: f64,
    shell_depth: f64,
    margin: f64,
) -> bool {
    blue_shell_clearance(body, motion, shell_x, shell_depth) <= margin
}

fn blue_shell_clearance(
    body: Body,
    motion: crate::junior::physics::Motion,
    shell_x: f64,
    shell_depth: f64,
) -> f64 {
    // Object 31 subtype 11 keeps the default (0, 8; 7, 8) pickup rectangle.
    let (x, depth) = body.center(motion);
    (wrap(x, shell_x).abs() - (body.hw + 7.))
        .max((depth - (shell_depth - 8.)).abs() - (body.hh + 8.))
}

fn fire_body(w: &World<'_>) -> Option<Body> {
    if w.form != 2
        || w.raw["requestedPowerupRaw"] != 2
        || w.raw["damageStateRaw"] != 0
        || w.raw["controlStateRaw"] != 0
        || w.raw["updateLockedRaw"] != 0
    {
        return None;
    }
    let body = Body::player(w.me, w.form);
    body.known.then_some(body)
}

pub(crate) fn choose(
    w: &World<'_>,
    base: &Candidate,
    old: &Assessment,
) -> Option<(Candidate, Assessment)> {
    let body = fire_body(w)?;

    clear_path(w, base, old, body)
}

fn clear_path(
    w: &World<'_>,
    base: &Candidate,
    old: &Assessment,
    body: Body,
) -> Option<(Candidate, Assessment)> {
    if let Some(route) = resting::descent::brake(w, base, old, body) {
        return Some(route);
    }

    if let Some(route) = resting::cross(w, base, old, body) {
        return Some(route);
    }
    let mut falling = array(&w.decision["observation"]["entities"])
        .iter()
        .filter_map(|e| Falling::observe(w, e));
    let item = falling.next()?;

    if falling.next().is_some() {
        return None;
    }
    let contact = item.contact(body, &old.points, 0.)?;

    if contact <= w.input_delay {
        return None;
    }
    let risk = old.components["risk_penalty"].as_f64()?;
    let star = matches!(
        base.goal.kind,
        GoalKind::NaturalStar | GoalKind::DroppedStar
    ) && potential_pickup_frame(w, &base.goal, &old.points)
        .is_some_and(|f| f <= contact);
    // Keep the short escape whenever it clears the item. A player stalled at a
    // wall may need to accelerate until the shell passes before turning back.

    let longer = (item.depths.len() > 18).then_some(item.depths.len());

    for steering_frames in [Some(18), longer].into_iter().flatten() {
        let mut best: Option<(Candidate, Assessment)> = None;
        for dir in [-1, 1] {
            let held = buttons(dir) | 2048;
            let compare_frames = steering_frames;
            if base.inputs.iter().take(compare_frames).all(|m| *m == held) {
                continue;
            }
            let mut plan = base.clone();
            for input in plan.inputs.iter_mut().take(steering_frames) {
                *input = held;
            }
            let name = if item.mini { "coin_mini" } else { "blue_shell" };
            plan.id = format!("avoid_falling_{name}:{dir}");
            plan.reason = "Preserve Fire while the descending coin item passes".into();
            let score = evaluate(w, &plan);
            // Check the alternative's own clearance in both dimensions for
            // every forecast frame: stepping down can also clear the shell.
            let margin = 1.;
            if score.immediate_danger
                || score.components["risk_penalty"].as_f64()? > risk
                || score.points.len() < item.depths.len()
                || (star && potential_pickup_frame(w, &base.goal, &score.points).is_none())
            {
                continue;
            }
            if item.contact(body, &score.points, margin).is_some() {
                continue;
            }
            if best.as_ref().is_none_or(|(_, s)| score.score > s.score) {
                best = Some((plan, score));
            }
        }
        if best.is_some() {
            return best;
        }
    }
    None
}

mod resting;

pub(crate) use resting::obstructs_spare_flower;

pub(crate) use resting::resume;

pub(crate) use resting::touches_post_shell;
