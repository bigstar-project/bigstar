//! Choose the near shaft star from the pipe when the rival starts farther away.
use crate::junior::observation::{buttons, flag, wrap};
use crate::junior::{
    candidates, evaluation,
    self_forecast::spawn_pipe,
    shaft_star,
    types::{Assessment, Candidate, Goal, GoalKind, World},
};

#[derive(Default)]
pub(crate) struct State {
    seen: bool,
    route: Option<Route>,
}

struct Route {
    goal: Goal,
    direction: i64,
    edge: f64,
    last: i64,
    launch: Option<i64>,
    upper: bool,
    stair_jump: Option<i64>,
}

fn start(w: &World<'_>, g: &Goal) -> Option<Route> {
    if w.frame > 120 || w.raw["transitioningRaw"] == 0 || !flag(&w.other["found"]) {
        return None;
    }
    let dx = wrap(g.x, w.motion.x);
    let ox = w.other["pos"]["x"].as_f64()? / 4096.;
    if !(128. ..=180.).contains(&dx.abs()) || wrap(g.x, ox).abs() - dx.abs() < 54. {
        return None;
    }
    let pipe = spawn_pipe::registered(w)
        .into_iter()
        .find(|p| p.overlap(w.motion.x, w.motion.x))?;
    let lip = if dx > 0. { pipe.right } else { pipe.left };
    let height = g.depth - pipe.top;
    let upper = (-74. ..=-54.).contains(&height);
    let shaft_depth = if upper { pipe.top + 48. } else { g.depth };
    if (!upper && !(36. ..=64.).contains(&height))
        || ![-54., -22., 8.].into_iter().all(|dy| {
            [-24_f64, -8., 8., 24.].into_iter().all(|offset| {
                w.navigator.occupied(g.x + offset, shaft_depth + dy) == (offset.abs() > 16.)
            })
        })
    {
        return None;
    }
    Some(Route {
        goal: g.clone(),
        direction: dx.signum() as i64,
        edge: lip,
        last: w.frame,
        launch: None,
        upper,
        stair_jump: None,
    })
}

impl State {
    pub(crate) fn choose(
        &mut self,
        w: &World<'_>,
        plans: &[Candidate],
    ) -> Option<(Candidate, Assessment)> {
        let old = self.route.take();
        if w.frame > 360
            || w.stars != 0
            || w.form != 0
            || flag(&w.me["dead"])
            || w.raw["damageStateRaw"] != 0
            || candidates::nearby_opposing_shot(w)
        {
            return None;
        }
        let base = plans
            .iter()
            .find(|p| p.goal.kind == GoalKind::NaturalStar)?;
        let mut route = match old {
            Some(r) if r.last + w.step as i64 == w.frame && r.goal.id == base.goal.id => r,
            None if !self.seen => start(w, &base.goal)?,
            _ => return None,
        };
        let dir = route.direction as f64;
        let dist = wrap(route.goal.x, w.motion.x) * dir;
        if dist < -14. || route.launch.is_some_and(|f| w.frame - f > 120) {
            return None;
        }
        if !route.upper && route.launch.is_some() && dist <= 48. {
            if let Some((mut p, s)) = shaft_star::descent(w, plans) {
                route.last = w.frame;
                self.route = Some(route);
                p.id = format!("opening_{}", p.id);
                return Some((p, s));
            }
        }
        if route.launch.is_none() && w.raw["transitioningRaw"] == 0 {
            let edge_dist = wrap(route.edge, w.motion.x) * dir;
            if w.motion.grounded && (-3. ..=4.5).contains(&edge_dist) && w.motion.vx * dir >= 1. {
                route.launch = Some(w.frame);
            } else if edge_dist < -4. {
                return None;
            }
        }
        if route.upper
            && route.launch.is_some()
            && route.stair_jump.is_none()
            && w.motion.grounded
            && (18. ..=48.).contains(&dist)
            && (38. ..=58.).contains(&(w.motion.depth - route.goal.depth))
            && w.previous & 2 == 0
        {
            route.stair_jump = Some(w.frame);
        }
        let jumping = route.launch.is_some_and(|f| w.frame - f < 24)
            || route.stair_jump.is_some_and(|f| w.frame - f < 24);
        let mut alt = base.clone();
        alt.inputs[..w.step].fill(buttons(route.direction) | 2048 | if jumping { 2 } else { 0 });
        alt.id = format!(
            "spawn_shaft_{}:{}",
            if jumping { "jump" } else { "approach" },
            base.goal.id
        );
        alt.reason =
            "Cross from the actual starting pipe to a closer wall-lined natural star".into();
        let score = evaluation::evaluate(w, &alt);
        if score.immediate_danger {
            return None;
        }
        self.seen = true;
        route.last = w.frame;
        self.route = Some(route);
        Some((alt, score))
    }
}
