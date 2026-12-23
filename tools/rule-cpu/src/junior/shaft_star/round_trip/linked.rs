//! Search for fresh jump presses at the next wall along the simulated path.
use super::{buttons, evaluation, flag, self_forecast, wrap, Route};
use crate::junior::physics::Point;
use crate::junior::types::{Candidate, Goal, GoalKind, World};

pub(super) fn escape(w: &World<'_>, plans: &[Candidate]) -> Option<Route> {
    // A rival above the bank can share the shaft's horizontal coordinate
    // while the descending player still has several wall contacts to make.
    if !matches!(
        w.raw["behaviorFuncRaw"].as_i64(),
        Some(0x021133cc | 0x021135b8)
    ) || w.motion.vy > 0.
        || !flag(&w.other["dead"])
            && wrap(w.other["pos"]["x"].as_f64()? / 4096., w.motion.x).abs() < 80.
    {
        return None;
    }
    let (left, right) = crate::junior::shaft_geometry::banks(w.navigator, w.motion.x)?;
    let center = (left + right) / 2.;
    let wall = match (
        flag(&w.me["contact"]["wallLeft"]),
        flag(&w.me["contact"]["wallRight"]),
    ) {
        (true, false) => -1,
        (false, true) => 1,
        (false, false) => 0,
        (true, true) => return None,
    };
    let pickup = plans.iter().map(|p| &p.goal).find(|g| {
        g.kind == GoalKind::NaturalStar
            && wrap(g.x, center).abs() < (right - left) / 2.
            && (g.depth - w.motion.depth).abs() < 32.
    });
    let mut search = Search {
        center,
        half_width: (right - left) / 2.,
        pickup,
        remaining: 28,
        lower_exit: None,
    };
    let held = *w.pending_inputs.last().unwrap_or(&w.previous);
    if wall == 0 {
        // Between the walls the next six-frame decision can already determine
        // whether there will still be time to turn, touch a wall and kick.
        // Require both actual sides at foot height before diverting the player.
        if [left - 1., right + 1.]
            .into_iter()
            .all(|x| evaluation::known_tile(w, x, w.motion.depth - 4.) == Some(true))
        {
            let near = if wrap(w.motion.x, center) < 0. { -1 } else { 1 };
            for side in [near, -near] {
                let mut approach = w.pending_inputs.clone();
                approach.resize(approach.len() + w.horizon, buttons(side));
                let path = self_forecast::forecast(w, &approach).0;
                if let Some(route) = search.at_next_wall(w, &approach, &path, 0, side) {
                    return Some(route);
                }
            }
        }
        return search.lower_exit;
    }
    let release = if held & 3 == 0 { 0 } else { w.step };
    for pause in [release, release + w.step, release + 2 * w.step] {
        let mut prefix = w.pending_inputs.clone();
        prefix.resize(prefix.len() + pause, buttons(wall));
        if let Some(route) = search.kick(w, prefix, -wall) {
            return Some(route);
        }
    }
    search.lower_exit
}

struct Search<'a> {
    center: f64,
    half_width: f64,
    pickup: Option<&'a Goal>,
    remaining: usize,
    lower_exit: Option<Route>,
}

impl Search<'_> {
    fn kick(&mut self, w: &World<'_>, mut applied: Vec<i64>, direction: i64) -> Option<Route> {
        let press = applied.len();
        // Bound work by simulated time and evaluations, independently of how many
        // walls were used. A later real observation can start a new search.
        if self.remaining == 0 || press >= 2 * w.horizon {
            return None;
        }
        self.remaining -= 1;
        let horizontal = buttons(direction);
        applied.resize(press + w.horizon, horizontal | 2);
        let path = self_forecast::forecast(w, &applied).0;
        let launch = press
            + path
                .get(press..)?
                .iter()
                .take(w.step)
                .position(|p| p.launch && !p.was_grounded)?;
        let pickup = self
            .pickup
            .and_then(|g| evaluation::potential_pickup_frame(w, g, &path));
        if self.pickup.is_none() || pickup.is_some() {
            let begin = launch.max(pickup.unwrap_or(0));
            if let Some(offset) = path[begin..]
                .windows(w.step)
                .position(|s| s.iter().all(|p| self.bank(w, p)))
            {
                let finish = begin + offset + w.step;
                let bank = path[finish - 1].state;
                let goal = self.pickup.cloned().unwrap_or_else(|| Goal {
                    id: "shaft_bank".into(),
                    kind: GoalKind::Landing,
                    x: bank.x,
                    depth: bank.depth,
                    vx: 0.,
                    vy: 0.,
                    value: 65.,
                    waypoint: None,
                    waypoint_jump: false,
                });
                let on_rim = wrap(bank.x, self.center).abs() <= self.half_width + 32.
                    && evaluation::known_tile(
                        w,
                        self.center + wrap(bank.x, self.center).signum() * (self.half_width + 8.),
                        bank.depth - 1.,
                    ) == Some(false);
                let route = Route {
                    goal,
                    start: w.frame,
                    last: w.frame,
                    stars: w.stars,
                    rival_stars: w.other_stars,
                    controls: applied[w.input_delay..finish].to_vec(),
                    path,
                };
                if on_rim {
                    return Some(route);
                }
                // Running past an entire staircase can bring the player back into
                // the opponent's lane. Keep that exit if no route lands on the lip.
                if self
                    .lower_exit
                    .as_ref()
                    .is_none_or(|r| r.controls.len() > route.controls.len())
                {
                    self.lower_exit = Some(route);
                }
                return None;
            }
        }
        self.at_next_wall(w, &applied, &path, launch + 1, direction)
    }

    fn at_next_wall(
        &mut self,
        w: &World<'_>,
        applied: &[i64],
        path: &[Point],
        begin: usize,
        direction: i64,
    ) -> Option<Route> {
        let next = begin
            + path.get(begin..)?.iter().position(|p| {
                p.contact == Some("falling_wall")
                    && wrap(p.state.x, self.center) * direction as f64 > 0.
            })?;
        let first =
            (next + 1).saturating_sub(w.input_delay).div_ceil(w.step) * w.step + w.input_delay;
        for press_again in [first, first + w.step, first + 2 * w.step] {
            let release = press_again.saturating_sub(w.step);
            // Pending input has already been submitted; preserve it even when
            // a wall can be reached before the next decision.
            if release < begin.max(w.input_delay) || release > applied.len() {
                continue;
            }
            let mut prefix = applied[..release].to_vec();
            prefix.resize(press_again, buttons(direction));
            if let Some(route) = self.kick(w, prefix, -direction) {
                return Some(route);
            }
        }
        None
    }

    fn bank(&self, w: &World<'_>, p: &Point) -> bool {
        let s = p.state;
        s.grounded
            && wrap(s.x, self.center).abs() >= self.half_width + 5.
            && [-5., 4.]
                .iter()
                .all(|offset| evaluation::known_tile(w, s.x + offset, s.depth + 1.) == Some(true))
    }
}
