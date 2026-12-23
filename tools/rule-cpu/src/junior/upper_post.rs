//! Win a shooting position between star races. A connected shelf is valuable
//! when a player on the floor cannot immediately knock it from underneath.
//! The route and the shot are different decisions. The separate overwatch
//! experiment also considers a single contested star in the stair gap.
use crate::junior::observation::{array, buttons, flag, wrap};
use crate::junior::{
    evaluation, self_forecast,
    types::{Assessment, Candidate, GoalKind, World},
};

mod clearance;

mod lane;

const CLIMB: &str = "reach_high_firing_position";
const HOLD: &str = "line_up_from_high_ground";
const RUN: i64 = 2048;

// The eight-tile elevation is specific to Grass. Find the usable interval
// from the current collision map, not the original positions of the bricks.
const LEVEL: f64 = 144.;
#[derive(Clone, Copy, Debug)]
struct Shelf {
    left: f64,
    right: f64,
}

impl Shelf {
    fn find(w: &World<'_>) -> Option<Self> {
        Self::scan(w, 104.)
    }
    fn scan(w: &World<'_>, approach: f64) -> Option<Self> {
        let origin = (w.motion.x / 16.).floor() as i64;
        let mut first = None;
        for tile in origin - 14..=origin + 14 {
            let x = tile as f64 * 16.;
            let clear = evaluation::known_tile(w, x + 8., LEVEL + 1.) == Some(true)
                && [-2., -18., 17., 33., 49., 65., 81., 97.]
                    .into_iter()
                    .all(|dy| evaluation::known_tile(w, x + 8., LEVEL + dy) == Some(false));
            if clear {
                first.get_or_insert(x);
            } else if let Some(left) = first.take() {
                if x - left >= 64. && (left - approach..=x + approach).contains(&w.motion.x) {
                    return Some(Self { left, right: x });
                }
            }
        }
        None
    }
    fn inside(self, x: f64) -> bool {
        (self.left + 5. ..=self.right - 5.).contains(&x)
    }
    fn side(self, x: f64) -> i64 {
        if x < self.left {
            1
        } else if x > self.right {
            -1
        } else {
            0
        }
    }
    fn aim(self, dir: i64) -> f64 {
        if dir < 0 {
            self.left + 18.
        } else {
            self.right - 18.
        }
    }
}

fn propose(w: &World<'_>, plan: &Candidate, id: &str, x: f64, inputs: Vec<i64>) -> Candidate {
    let mut p = plan.clone();
    p.id = id.into();
    p.goal.kind = GoalKind::Landing;
    p.goal.id = id.into();
    p.goal.x = x;
    p.goal.depth = LEVEL;
    p.goal.vx = 0.;
    p.goal.vy = 0.;
    p.goal.waypoint = Some((x, LEVEL));
    p.goal.waypoint_jump = id == CLIMB;
    p.reason = if id == CLIMB {
        "Land with both feet on a connected high shelf"
    } else {
        "Fire toward the lower rival without running off the shelf"
    }
    .into();
    p.inputs = inputs;
    p.inputs.resize(w.horizon, RUN);
    p
}

fn admissible(w: &World<'_>, p: Candidate) -> Option<(Candidate, Assessment)> {
    let score = evaluation::evaluate(w, &p);

    if evaluation::falling_blue_shell::touches_post_shell(w, &score.points) {
        return None;
    }
    let risk = &score.components["risk"];
    let opponent = &risk["opponent"];
    if !opponent["nominal_contact_frame"].is_null() || risk["pit_penalty"].as_f64()? > 0. {
        return None;
    }
    if !score.immediate_danger
        && array(&risk["entities"])
            .iter()
            .all(|e| e["contact_frame"].is_null())
    {
        return Some((p, score));
    }
    clearance::intercept(w, p, score)
}

// Check one complete, stable decision on the shelf. Touching a side wall or
// brushing the lip on our way down doesn't count as a route.
fn arrival(w: &World<'_>, s: Shelf, keys: &[i64]) -> Option<(usize, f64, f64)> {
    let mut applied = w.pending_inputs.clone();
    applied.extend_from_slice(keys);
    let (path, _) = self_forecast::forecast(w, &applied);
    let mut streak = 0;
    for (idx, pt) in path.iter().enumerate() {
        if pt.contact == Some("ceiling") {
            return None;
        }
        if pt.state.grounded && (pt.state.depth - LEVEL).abs() < 1. && s.inside(pt.state.x) {
            streak += 1;
            if streak == w.step {
                return Some((idx + 1, pt.state.x, pt.state.vx));
            }
        } else {
            streak = 0
        }
    }
    None
}

fn climb(w: &World<'_>, base: &Candidate, s: Shelf, aim: f64) -> Option<Candidate> {
    search(w, base, s, aim, &[0, 6, 12, 18])
}

fn search(
    w: &World<'_>,
    base: &Candidate,
    s: Shelf,
    aim: f64,
    launches: &[usize],
) -> Option<Candidate> {
    let dir = s.side(w.motion.x);
    if dir == 0 || w.previous & 3 != 0 || (w.motion.depth - LEVEL - 64.).abs() > 1. {
        return None;
    }
    let mut best = None;
    let mut cost = f64::INFINITY;
    for &launch in launches {
        let offset = launch.saturating_sub(18);
        for steer in [24, 30, 36, 42, 48, 54, 60].map(|tick| tick + offset) {
            if launch >= steer {
                continue;
            }
            let inputs: Vec<_> = (0..w.horizon)
                .map(|f| {
                    let horizontal = if f < steer {
                        dir
                    } else if f < steer + 12 {
                        -dir
                    } else {
                        0
                    };
                    RUN | buttons(horizontal)
                        | if (launch..launch + 36).contains(&f) {
                            2
                        } else {
                            0
                        }
                })
                .collect();
            let Some((time, x, vx)) = arrival(w, s, &inputs) else {
                continue;
            };
            let rank = time as f64 + (x - aim).abs() * 0.12 + vx.abs() * 1.5;
            if rank < cost {
                cost = rank;
                best = Some(propose(w, base, CLIMB, x, inputs));
            }
        }
    }
    best
}

fn fire(w: &World<'_>, base: &Candidate, s: Shelf, dir: i64) -> Option<Candidate> {
    let target = s.aim(dir);
    let in_flight = evaluation::own_projectiles(w).ok()?;
    let ready = in_flight < 2 && w.raw["fireThrowClock"].is_null();
    // Turning and pressing Y on the same update can send the ball in
    // the old direction. Keep Y released until the turn is visible.
    let press = if ready && (w.previous & RUN != 0 || w.motion.facing != dir) {
        0
    } else {
        RUN
    };
    let mut cost = f64::INFINITY;
    let mut best = None;
    for steering in [0, dir, -dir] {
        for len in [6, 12, 18] {
            let mut applied = w.pending_inputs.clone();
            let inputs: Vec<_> = (0..30)
                .map(|i| {
                    let motion = if i < len { buttons(steering) } else { 0 };
                    motion | if i < 6 { press } else { RUN }
                })
                .collect();
            applied.extend_from_slice(&inputs);
            let (points, _) = self_forecast::forecast(w, &applied);
            if points.len() != applied.len()
                || points.iter().any(|p| {
                    !p.state.grounded
                        || (p.state.depth - LEVEL).abs() > 1.
                        || p.state.x < s.left + 2.
                        || p.state.x > s.right - 2.
                })
            {
                continue;
            }
            let end = points.last()?.state;
            let away = points[w.step + w.input_delay - 1].state.facing != dir;
            let rank = (end.x - target).abs() + end.vx.abs() * 5. + if away { 12. } else { 0. };
            if rank < cost {
                cost = rank;
                best = Some(propose(w, base, HOLD, target, inputs));
            }
        }
    }
    best
}

pub(crate) fn choose_for_score(
    w: &World<'_>,
    base: &Candidate,
    active: Option<&(i64, Candidate)>,
) -> Option<(Candidate, Assessment)> {
    lane::route(w, base, active)
}

fn choose(
    w: &World<'_>,
    base: &Candidate,
    active: Option<&(i64, Candidate)>,
) -> Option<(Candidate, Assessment)> {
    let skip_spare = false;
    if w.step != 6
        || w.form != 2
        || !evaluation::ordinary_state(w)
        || !flag(&w.other["found"])
        || flag(&w.other["dead"])
        || flag(&w.me["visual"]["starInvincible"])
        || flag(&w.other["visual"]["starInvincible"])
        || w.other_raw["currentPowerupRaw"] != 2
        || matches!(
            base.goal.kind,
            GoalKind::NaturalStar | GoalKind::DroppedStar
        )
        || (base.goal.kind == GoalKind::Equipment && !skip_spare)
        || (base.goal.kind == GoalKind::Box && w.raw["inventoryPowerupRaw"] != 2)
    {
        return None;
    }
    let prior = active.filter(|(t, p)| p.id == CLIMB && *t + 6 == w.frame);

    let approach = false;
    if prior.is_none()
        && !approach
        && (!w.motion.grounded
            || ((w.motion.depth - LEVEL).abs() > 1. && (w.motion.depth - LEVEL - 64.).abs() > 1.))
    {
        return None;
    }
    let obs = &w.decision["observation"];
    if flag(&obs["targets"]["bigStarActor"]["found"])
        || array(&obs["entities"])
            .iter()
            .any(|e| e["category"] == "dropped_star_item" && e["state"] == 1)
    {
        return None;
    }
    let s = Shelf::find(w)?;
    let gap = wrap(w.other["pos"]["x"].as_f64()? / 4096., w.motion.x);
    let depth = -w.other["pos"]["y"].as_f64()? / 4096.;
    if depth < LEVEL + 40. && gap.abs() < 122. {
        return None;
    }
    let dir = if gap >= 0. { 1 } else { -1 };

    // When we need their stars, don't replace the ordinary pursuit with
    // stationary volleys from the far side of the map. Check both ends of
    // the shelf across the wrap. A nearby rival can still dodge the shot.

    let plan = if w.motion.grounded && (w.motion.depth - LEVEL).abs() < 1. && s.inside(w.motion.x) {
        fire(w, base, s, dir)?
    } else if let Some((_, p)) = prior {
        let tail = p.inputs.get(w.step..)?.to_vec();
        let (_, x, _) = arrival(w, s, &tail)?;
        propose(w, base, CLIMB, x, tail)
    } else {
        if gap.abs() < 64. || !w.motion.grounded {
            return None;
        }
        climb(w, base, s, s.aim(dir))?
    };
    admissible(w, plan)
}
