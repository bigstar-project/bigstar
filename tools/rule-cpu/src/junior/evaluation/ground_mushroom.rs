//! Intercept a normal mushroom rolling on an uninterrupted strip of grass.
use super::{known_tile, ordinary_state, Assessment, Body, Candidate, Point, World};
use crate::junior::observation::{array, wrap};
use crate::junior::types::GoalKind;

struct Track {
    x: f64,
    floor: f64,
    speed: f64,
    frames: usize,
}

impl Track {
    fn observe(w: &World<'_>, guid: i64) -> Option<Self> {
        let e = array(&w.decision["observation"]["entities"])
            .iter()
            .find(|e| e["actorGuid"] == guid)?;
        if e["objectId"] != 31
            || !matches!(e["settings"].as_i64(), Some(0x80000 | 0x90000))
            || e["itemKindRaw"] != 0
            || e["state"] != 1
            || e["entityUpdateStateRaw"] != 0
            || e["itemBehaviorFunctionRaw"] != 0x020d3a30
            || e["itemBehaviorStepRaw"] != 1
            || e["itemRollingSuppressedRaw"] != 0
            || e["vel"]["y"] != 0
        {
            return None;
        }
        let speed = match (e["vel"]["x"].as_i64()?, e["itemDirectionRaw"].as_i64()?) {
            (4096, 0) => 1.0,
            (-4096, 1) => -1.0,
            _ => return None,
        };
        let x = e["pos"]["x"].as_i64()? as f64 / 4096.;
        let floor = -e["pos"]["y"].as_i64()? as f64 / 4096.;
        if (floor - w.motion.depth).abs() > 36.0 || wrap(x, w.motion.x).abs() > 64.0 {
            return None;
        }
        let pipes = crate::junior::self_forecast::spawn_pipe::registered(w);
        let frames = (0..=36)
            .take_while(|&f| {
                let center = x + speed * f as f64;
                // Plain ground cannot be bumped from underneath. At a left wall
                // the sensor includes its rightmost fixed-point boundary.
                [-8.0 - 1.0 / 4096.0, 0.0, 8.0].into_iter().all(|off| {
                    let col = center + off;
                    let key = (
                        ((col / 16.0).floor() as i64).rem_euclid(64),
                        (floor / 16.0).floor() as i64,
                    );
                    w.navigator.mask(key) == Some(1)
                        && known_tile(w, col, floor - 1.) == Some(false)
                        && known_tile(w, col, floor - 14.) == Some(false)
                }) && !pipes.iter().any(|p| {
                    p.active(f)
                        && floor > p.top
                        && floor - 15.0 < p.bottom
                        && p.overlap(center - 8., center + 8.)
                })
            })
            .count()
            .saturating_sub(1);
        (frames > w.input_delay).then_some(Self {
            x,
            floor,
            speed,
            frames,
        })
    }

    fn contact(&self, body: Body, points: &[Point]) -> Option<usize> {
        points
            .iter()
            .take(self.frames)
            .enumerate()
            .find_map(|(i, p)| {
                let (x, depth) = body.center(p.state);
                let item_x = self.x + self.speed * (i + 1) as f64;
                // Exclude grazing a hitbox corner and require feet on the same floor.
                (p.state.grounded
                    && p.state.depth == self.floor
                    && wrap(x, item_x).abs() <= body.hw + 6.
                    && (depth - self.floor + 8.).abs() <= body.hh + 7.)
                    .then_some(i + 1)
            })
    }
}

fn clear_landing(w: &World<'_>) -> bool {
    if w.motion.grounded
        || w.motion.vy >= 0.0
        || w.raw["physicsFlagRaw"] != 2050
        || w.raw["collisionFlagRaw"] != 8192
        || w.raw["actionFlagRaw"] != 0x100000
        || w.raw["behaviorFuncRaw"] != 0x021135b8
        || w.raw["damageStateRaw"] != 0
        || w.raw["updateLockedRaw"] != 0
        || w.raw["transitioningRaw"] != 0
        || w.raw["controlStateRaw"] != 0
        || w.input_delay != 2
        || w.pending_inputs.len() != 2
        || w.other["pos"]["x"]
            .as_f64()
            .is_none_or(|x| wrap(x / 4096., w.motion.x).abs() < 128.)
    {
        return false;
    }
    !array(&w.decision["observation"]["entities"])
        .iter()
        .any(|e| {
            let active = match e["category"].as_str() {
                // Projectile records have no NPC update-state field.
                Some("player_fireball") => e["state"] == 1,
                Some("enemy_goomba" | "enemy_koopa") => {
                    e["state"] == 1 && e["entityUpdateStateRaw"] != 2
                }
                _ => false,
            };
            active
                && e["pos"]["x"]
                    .as_f64()
                    .is_some_and(|x| wrap(x / 4096., w.motion.x).abs() < 112.)
                && e["pos"]["y"]
                    .as_f64()
                    .is_some_and(|y| (-y / 4096. - w.motion.depth).abs() < 72.)
        })
}

pub(crate) fn choose(
    w: &World<'_>,
    base: &Candidate,
    old: &Assessment,
) -> Option<(Candidate, Assessment)> {
    if w.form != 0
        || base.goal.kind != GoalKind::Equipment
        || old.immediate_danger
        || (!w.motion.grounded && w.motion.vy >= 0.)
        || (!ordinary_state(w) && !clear_landing(w))
    {
        return None;
    }
    let body = Body::player(w.me, w.form);
    let guid = base.goal.id.strip_prefix("entity:")?.parse().ok()?;
    let track = Track::observe(w, guid)?;
    if !body.known || track.contact(body, &old.points).is_some() {
        return None;
    }
    let risk = old.components["risk_penalty"].as_f64()?;
    let mut best: Option<(usize, Candidate, Assessment)> = None;
    for direction in [16, 32] {
        let mut plan = base.clone();
        // Run through the meeting point, then forecast coasting to a supported stop.
        plan.inputs = (0..w.horizon)
            .map(|f| {
                if f < track.frames {
                    2048 | direction
                } else {
                    0
                }
            })
            .collect();
        plan.id = format!("ground_mushroom:{guid}:{direction}");
        plan.reason = "Run to intercept the rolling mushroom on the same floor".into();
        let score = super::evaluate(w, &plan);
        let Some(at) = track.contact(body, &score.points) else {
            continue;
        };
        if !score.immediate_danger
            && score.components["risk_penalty"].as_f64()? <= risk
            && score.points.len() == w.horizon
            && score.components["terminal"]["full_next_step_footprint"] == true
            && score.components["terminal"]["stable_last_step"] == true
            && best
                .as_ref()
                .is_none_or(|(t, _, s)| at < *t || (at == *t && score.score > s.score))
        {
            best = Some((at, plan, score));
        }
    }
    best.map(|(_, p, s)| (p, s))
}
