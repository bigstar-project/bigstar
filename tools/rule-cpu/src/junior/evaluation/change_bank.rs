//! An opponent on the same bank can push us into the shaft with a stomp
//! or a shot. Change sides before the hit, using a supported landing.
use super::{evaluate, geometry::Body, known_tile, opponent, ordinary_state};
use crate::junior::{
    observation::{array, buttons, flag, wrap},
    physics::Point,
};
use crate::junior::{
    self_forecast,
    types::{Assessment, Candidate, GoalKind, World},
};

mod lead;

const TASK: &str = "cross_before_bank_contact";
const FLOOR: f64 = 208.;

struct Opening {
    middle: f64,
    across: i64,
    floor: f64,
}

impl Opening {
    fn observed(w: &World<'_>) -> Option<Self> {
        let target = &w.decision["observation"]["targets"]["bigStarActor"];
        if !flag(&target["found"]) || target["pos"]["y"] != -272 * 4096 {
            return None;
        }
        let x = target["pos"]["x"].as_i64()? as f64 / 4096.;
        let (l, r) = crate::junior::shaft_geometry::banks(w.navigator, x)?;
        if (x - (l + r) / 2.).abs() > 1.
            || ![l - 8., r + 8.].into_iter().all(|bank| {
                known_tile(w, bank, FLOOR + 2.) == Some(true)
                    && known_tile(w, bank, FLOOR - 2.) == Some(false)
            })
        {
            return None;
        }
        Some(Self {
            middle: x,
            across: if wrap(x, w.motion.x) > 0. { 1 } else { -1 },
            floor: FLOOR,
        })
    }

    fn pressed(&self, w: &World<'_>, original: &Assessment) -> bool {
        let dir = self.across as f64;
        let Some(ox) = w.other["pos"]["x"].as_f64().map(|v| v / 4096.) else {
            return false;
        };
        let Some(oy) = w.other["pos"]["y"].as_f64().map(|v| -v / 4096.) else {
            return false;
        };
        let from_player = wrap(w.motion.x, ox) * dir;
        let from_gap = wrap(self.middle, ox) * dir;
        let above = w.motion.depth - oy;
        // Someone firing from the far bank would knock us away from the gap.
        if !(15. ..=42.).contains(&wrap(self.middle, w.motion.x).abs())
            || from_gap < 14.
            || !(-5. ..=74.).contains(&from_player)
            || !(-24. ..=92.).contains(&above)
            || (above < 10. && w.other_raw["currentPowerupRaw"] != 2)
        {
            return false;
        }
        // Do not replace a plan that is already taking us clear.
        original
            .points
            .iter()
            .skip(w.input_delay)
            .take(18)
            .filter(|p| {
                let gap = wrap(self.middle, p.state.x) * dir;
                (12. ..=40.).contains(&gap) && (p.state.depth - FLOOR).abs() <= 3.
            })
            .count()
            >= 6
    }

    fn landing(&self, w: &World<'_>, points: &[Point]) -> Option<(usize, f64)> {
        let i = points
            .iter()
            .skip(w.input_delay)
            .position(|p| p.state.grounded)?
            + w.input_delay;
        let landed = points.get(i..i + w.step)?;
        if landed.iter().all(|p| {
            let beyond = wrap(p.state.x, self.middle) * self.across as f64;
            (24. ..=48.).contains(&beyond)
                && p.state.depth == self.floor
                && p.state.grounded
                && [-5., 4.]
                    .into_iter()
                    .all(|dx| known_tile(w, p.state.x + dx, self.floor + 1.) == Some(true))
        }) {
            let end = landed.last()?.state;
            let distance = wrap(end.x, self.middle).abs();
            Some((i, (distance - 34.).abs() + 4. * end.vx.abs()))
        } else {
            None
        }
    }
}

fn margin(w: &World<'_>, path: &[Point], rival: &opponent::Nominal) -> Option<f64> {
    let me = Body::player(w.me, w.form);
    let other = Body::player(w.other, w.other_raw["currentPowerupRaw"].as_i64()?);
    if !me.known || !other.known || rival.points.len() < 12 {
        return None;
    }
    let mut clearance = f64::INFINITY;
    for (i, (a, b)) in path.iter().zip(&rival.points).take(18).enumerate() {
        let (x, y) = me.center(a.state);
        let (xx, yy) = other.center(*b);
        let gap = (wrap(xx, x).abs() - me.hw - other.hw).max((yy - y).abs() - me.hh - other.hh);
        if i >= w.input_delay && gap < 0. {
            return None;
        }
        clearance = clearance.min(gap);
    }
    Some(clearance)
}

fn safe(score: &Assessment) -> bool {
    !score.immediate_danger
        && score.components["risk"]["pit_penalty"] == 0.
        && array(&score.components["risk"]["entities"])
            .iter()
            .all(|v| v["contact_frame"].is_null())
}

fn transfer(w: &World<'_>, base: &Candidate, opening: &Opening) -> Option<(Candidate, Assessment)> {
    let rival = opponent::forecast(w, 18);
    let dir = opening.across;
    let mut routes = Vec::new();
    for hold in [12, 24, 36] {
        for brake in [18, 24, 30, 36, 42, 48] {
            let masks: Vec<i64> = (0..w.horizon)
                .map(|t| {
                    let sign = if t < brake {
                        dir
                    } else if t < brake + 12 {
                        -dir
                    } else {
                        0
                    };
                    2048 | buttons(sign) | if t < hold { 2 } else { 0 }
                })
                .collect();
            let mut applied = w.pending_inputs.clone();
            applied.extend_from_slice(&masks);
            let (points, _) = self_forecast::forecast(w, &applied);
            if !points.get(w.input_delay).is_some_and(|p| p.launch) {
                continue;
            }
            let Some((time, cost)) = opening.landing(w, &points) else {
                continue;
            };
            let Some(space) = margin(w, &points, &rival) else {
                continue;
            };
            routes.push((
                cost + 0.15 * time as f64 - space.min(12.),
                masks,
                points[time].state.x,
            ));
        }
    }
    routes.sort_by(|x, y| x.0.total_cmp(&y.0));
    for (_, inputs, x) in routes.into_iter().take(2) {
        let mut p = base.clone();
        p.id = TASK.to_string();
        p.inputs = inputs;
        p.goal.id = TASK.to_string();
        p.goal.kind = GoalKind::Landing;
        p.goal.x = x;
        p.goal.depth = opening.floor;
        p.goal.vx = 0.;
        p.goal.vy = 0.;
        p.goal.waypoint = Some((x, opening.floor));
        p.goal.waypoint_jump = true;
        p.reason = if opening.floor == FLOOR {
            "Face the pursuing rival across the gap after landing on the far stair"
        } else {
            "Land beyond the open pit before a close rival can push us in"
        }
        .into();
        let score = evaluate(w, &p);
        if safe(&score) {
            return Some((p, score));
        }
    }
    None
}

pub(crate) fn choose(
    w: &World<'_>,
    base: &Candidate,
    original: &Assessment,
    prior: Option<&(i64, Candidate)>,
) -> Option<(Candidate, Assessment)> {
    if w.step != 6
        || w.input_delay != 2
        || !ordinary_state(w)
        || !flag(&w.other["found"])
        || flag(&w.other["dead"])
        || flag(&w.other["visual"]["starInvincible"])
        || flag(&w.me["visual"]["starInvincible"])
        || w.raw["transitioningRaw"] != 0
        || !matches!(w.other_raw["currentPowerupRaw"].as_i64(), Some(0..=2))
        || base.inputs.first()? & 1024 != 0
    {
        return None;
    }
    let mut opening = Opening::observed(w)?;
    if let Some((_, last)) = prior.filter(|(t, p)| *t + w.step as i64 == w.frame && p.id == TASK) {
        if w.motion.grounded {
            return None;
        }
        let mut next = last.clone();
        let len = next.inputs.len();
        if len <= w.step {
            return None;
        }
        next.inputs.drain(..w.step);
        next.inputs.resize(len, 2048);
        let score = evaluate(w, &next);
        opening.across = if wrap(next.goal.x, opening.middle) > 0. {
            1
        } else {
            -1
        };
        opening.landing(w, &score.points)?;
        return safe(&score).then_some((next, score));
    }
    if !w.motion.grounded
        || w.motion.depth != opening.floor
        || w.previous & 3 != 0
        || w.raw["damageCooldownRaw"] != 0
        || w.other_raw["updateLockedRaw"] != 0
        || matches!(base.goal.kind, GoalKind::Equipment | GoalKind::DroppedStar)
        || base.id.ends_with(":shaft_descent")
    {
        return None;
    }

    if opening.floor == FLOOR {
        if lead::risk(w, base, original, &opening) {
            return transfer(w, base, &opening);
        }
        {
            return None;
        }
    }
    if !opening.pressed(w, original) {
        return None;
    }
    transfer(w, base, &opening)
}
