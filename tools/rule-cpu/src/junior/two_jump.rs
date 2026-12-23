//! Search for a higher takeoff when a nearby star is above a stalled player.
use crate::junior::{
    candidates, evaluation, self_forecast,
    types::{Assessment, Candidate, Goal, GoalKind, World},
};
use crate::junior::{
    observation::{buttons, delta, flag, wrap},
    physics::Motion,
};

#[derive(Default)]
pub(crate) struct State {
    watch: Option<Watch>,
    route: Option<Route>,

    next_runup: i64,
}

struct Watch {
    site: (f64, f64),
    x: f64,
    last: i64,
    retry: i64,
}

struct Route {
    site: (f64, f64),
    start: i64,
    masks: Vec<i64>,
    expected: Vec<Motion>,
    contact: usize,
    second: Option<usize>,
    shelf: bool,
}

fn search(w: &World<'_>, star: &Goal) -> Option<Route> {
    let mut best: Option<Route> = None;
    for direction in [-1, 1] {
        let outward = 2048 | buttons(direction);
        let inward = 2048 | buttons(-direction);
        for run in [24, 30, 36, 42, 48] {
            for turn in [6, 12, 18, 24] {
                let second = run + turn;
                let mut masks = vec![outward | 2; run];
                masks.extend(std::iter::repeat_n(inward, turn));
                masks.extend(std::iter::repeat_n(inward | 2, 84));
                let mut applied = w.pending_inputs.clone();
                applied.extend(&masks);
                let (points, _) = self_forecast::stair_forecast(w, &applied);
                let launch = w.pending_inputs.len() + second;
                let Some(support) = points.get(launch - 1) else {
                    continue;
                };
                if !support.state.grounded
                    || support.state.depth > w.motion.depth - 16.
                    || !points
                        .get(launch..)
                        .is_some_and(|p| p.iter().take(3).any(|s| s.launch))
                {
                    continue;
                }
                let Some(contact) = evaluation::potential_pickup_frame(w, star, &points) else {
                    continue;
                };
                if contact <= launch || best.as_ref().is_some_and(|b| b.contact <= contact) {
                    continue;
                }
                if points[..contact]
                    .iter()
                    .any(|p| p.state.depth > w.motion.depth + 4. || p.contact == Some("ceiling"))
                {
                    continue;
                }
                // A collectible can be reached on the way into the pit. Keep
                // a witnessed, solid landing in the proposed follow-through.
                let landing = points[contact - 1..].windows(w.step).any(|window| {
                    window.iter().all(|p| {
                        p.state.grounded
                            && p.state.depth <= 272.
                            && [-6., 6.]
                                .into_iter()
                                .all(|dx| w.navigator.occupied(p.state.x + dx, p.state.depth + 1.))
                    })
                });
                if !landing {
                    continue;
                }
                best = Some(Route {
                    site: (star.x, star.depth),
                    start: w.frame,
                    masks,
                    contact,
                    second: Some(second),
                    shelf: false,
                    expected: points.into_iter().map(|p| p.state).collect(),
                });
            }
        }
    }
    best
}

fn runup_route(
    w: &World<'_>,
    star: &Goal,
    runups: &[usize],
    flights: &[usize],
    settle: &[usize],
) -> Option<Route> {
    let direction = wrap(star.x, w.motion.x).signum() as i64;
    let out = 2048 | buttons(direction);
    let back = 2048 | buttons(-direction);
    let mut best: Option<Route> = None;
    for &runup in runups {
        for &flight in flights {
            let mut first = vec![out; runup];
            first.extend(std::iter::repeat_n(out | 2, flight));
            first.extend(std::iter::repeat_n(back, 78));
            let mut applied = w.pending_inputs.clone();
            applied.extend(&first);
            let (points, _) = self_forecast::stair_forecast(w, &applied);
            let Some(index) = points
                .iter()
                .enumerate()
                .skip(w.input_delay + runup + flight)
                .find_map(|(i, p)| {
                    (p.state.grounded
                        && p.state.depth <= w.motion.depth - 16.
                        && wrap(star.x, p.state.x) * (direction as f64) < 0.)
                        .then_some(i)
                })
            else {
                continue;
            };
            let landed = (index + 1).saturating_sub(w.input_delay).div_ceil(w.step) * w.step;
            for &settling in settle {
                let second = landed + settling;
                if second > first.len() {
                    continue;
                }
                let mut returning = first[..second].to_vec();
                returning.extend(std::iter::repeat_n(back | 2, 114));
                applied.truncate(w.input_delay);
                applied.extend(&returning);
                let (points, _) = self_forecast::stair_forecast(w, &applied);
                let launch = second + w.input_delay;
                if !points.get(launch).is_some_and(|p| p.launch) {
                    continue;
                }
                let Some(contact) = evaluation::potential_pickup_frame(w, star, &points) else {
                    continue;
                };
                if contact <= launch || best.as_ref().is_some_and(|old| old.contact <= contact) {
                    continue;
                }
                let safe_landing = points[contact - 1..].iter().any(|p| {
                    p.state.grounded
                        && p.state.depth <= w.motion.depth
                        && [-2., 0., 1.]
                            .into_iter()
                            .all(|x| w.navigator.occupied(p.state.x + x, p.state.depth + 1.))
                });
                if safe_landing {
                    best = Some(Route {
                        site: (star.x, star.depth),
                        start: w.frame,
                        masks: returning,
                        expected: points.into_iter().map(|p| p.state).collect(),
                        contact,
                        second: Some(second),
                        shelf: false,
                    });
                }
            }
        }
    }
    best
}

fn approach_runups(w: &World<'_>, star: &Goal) -> Vec<usize> {
    let dx = wrap(star.x, w.motion.x);
    let dir = dx.signum() as i64;
    let mut first = w.pending_inputs.clone();
    first.extend(std::iter::repeat_n(2048 | buttons(dir), 72));
    let (points, _) = self_forecast::stair_forecast(w, &first);
    let mut runups = Vec::new();
    for distance in [48., 72., 96.] {
        let at = (0..=72)
            .step_by(w.step)
            .filter_map(|i| {
                let m = match (w.input_delay + i).checked_sub(1) {
                    Some(index) => points.get(index)?.state,
                    None => w.motion,
                };
                (m.grounded && m.depth == w.motion.depth)
                    .then_some((i, (wrap(star.x, m.x) * dx.signum() - distance).abs()))
            })
            .min_by(|a, b| a.1.total_cmp(&b.1));
        if let Some((at, error)) = at {
            if error <= 12. && !runups.contains(&at) {
                runups.push(at);
            }
        }
    }
    runups
}

// An overhang blocks a direct ascent, but the far bank has a low step
// followed by a higher step. Dropping from the return jump must also be safe.

fn stepped_bank(w: &World<'_>, star: &Goal) -> bool {
    let dx = wrap(star.x, w.motion.x);
    if !(5. ..=224.).contains(&dx.abs()) || !(96. ..=128.).contains(&(w.motion.depth - star.depth))
    {
        return false;
    }
    let solid = |along: f64, depth: f64| w.navigator.occupied(star.x + dx.signum() * along, depth);
    let floor = w.motion.depth;
    solid(-24., star.depth - 8.)
        && !solid(8., star.depth - 8.)
        && !solid(-8., floor - 8.)
        && solid(8., floor - 8.)
        && !solid(8., floor - 24.)
        && solid(24., floor - 24.)
}

fn reversal_route(w: &World<'_>, star: &Goal) -> Option<Route> {
    let mut runs = approach_runups(w, star);
    // A player already underneath the shelf, or skidding away from it,
    // cannot necessarily reach any of the nominal launch distances.
    let dx = wrap(star.x, w.motion.x);
    if dx.abs() < 96. {
        runs.extend([0, w.step, 2 * w.step, 3 * w.step]);
    } else if let Some(&t) = runs.iter().min() {
        runs.extend([t.saturating_sub(w.step), t.saturating_sub(2 * w.step)]);
    } else if w.motion.vx * dx < 0. {
        runs.extend([72, 78, 84, 90]);
    }
    runs.sort_unstable();
    runs.dedup();
    let route = runup_route(w, star, &runs, &[30, 36, 42, 48], &[0, 6, 12])?;
    (!landing_contested(w, &route)).then_some(route)
}

fn active_rival(w: &World<'_>) -> bool {
    matches!(w.other_raw["currentPowerupRaw"].as_i64(), Some(0..=2))
        && w.other["visual"]["starInvincible"] == 0
        && w.other_raw["physicsFlagRaw"]
            .as_u64()
            .is_some_and(|f| f & 32 == 0)
        && !flag(&w.other["dead"])
}

// A pursuer behind us on the same floor does not block the run to the
// stairs. Re-evaluate each step. Do not grant this exception on the return
// jump, when the player reverses into the pursuer's path.

fn room_before_retreat(w: &World<'_>, star: &Goal, route: &Route) -> bool {
    if !active_rival(w) || delta(&w.other["pos"], &w.me["pos"]).0.abs() < 224. {
        return false;
    }
    let Some(x) = w.other["pos"]["x"].as_f64() else {
        return false;
    };
    let gap = wrap(star.x, x / 4096.).abs();
    // With one left, take a contested finish from outside immediate range.
    // Otherwise insist on a head start even if the rival runs straight at
    // the star at the ordinary full sprint speed from the current position.
    gap >= 160. && (w.stars == 9 || gap > 3. * route.contact as f64 + 64.)
}

fn near_finish(w: &World<'_>, route: Option<&Route>) -> bool {
    w.stars == 9
        && active_rival(w)
        && route.is_some_and(|r| {
            let elapsed = w.frame - r.start;
            let remaining = r.contact as i64 - elapsed;
            r.second.is_some_and(|second| elapsed >= second as i64) && (1..=24).contains(&remaining)
        })
}

// The run-up needs the far side as a second launch platform. An armed
// opponent already covering it can threaten a carried star before our return.

fn landing_contested(w: &World<'_>, route: &Route) -> bool {
    let Some(landing) = route
        .second
        .and_then(|i| route.expected.get(i + w.input_delay - 1))
    else {
        return true;
    };
    opponent_covers(w, landing)
}

fn opponent_covers(w: &World<'_>, landing: &Motion) -> bool {
    if w.stars == 0 || flag(&w.other["dead"]) || w.other_raw["currentPowerupRaw"] != 2 {
        return false;
    }
    let x = crate::junior::observation::num(&w.other["pos"]["x"]) / 4096.;
    let depth = -crate::junior::observation::num(&w.other["pos"]["y"]) / 4096.;
    wrap(landing.x, x).abs() <= 48. && (landing.depth - depth).abs() <= 48.
}

impl Route {
    fn command(&self, w: &World<'_>, star: &Goal) -> Option<(Candidate, Assessment)> {
        let t = usize::try_from(w.frame - self.start).ok()?;
        if t >= self.contact + w.step || self.site != (star.x, star.depth) {
            return None;
        }
        if t > 0 {
            let expected = self.expected.get(t - 1)?;
            if self.shelf
                && (wrap(expected.x, w.motion.x).abs() > 3.
                    || (expected.depth - w.motion.depth).abs() > 4.
                    || (expected.vx - w.motion.vx).abs() > 0.375
                    || expected.grounded != w.motion.grounded)
            {
                return None;
            }
            if wrap(expected.x, w.motion.x).abs() > 16.
                || (expected.depth - w.motion.depth).abs() > 18.
            {
                return None;
            }
        }
        let mut inputs = self.masks.get(t..)?.to_vec();
        let last = *inputs.last()?;
        inputs.resize(w.horizon, last);
        let (name, reason) = match self.second {
            None if self.shelf => (
                "raised_shelf_crossing",
                "Reach the star via a supported crossing of the upper row",
            ),
            None => (
                "single_jump_runup",
                "Dash to the takeoff for one supported jump through the star",
            ),
            Some(second) => (
                if t < second {
                    "two_jump_climb"
                } else {
                    "two_jump_return"
                },
                "Use an elevated landing for a second jump toward the star",
            ),
        };
        let plan = Candidate {
            id: format!("{name}:{}", star.id),
            reason: reason.into(),
            goal: star.clone(),
            inputs,
        };
        let score = evaluation::evaluate(w, &plan);

        (!score.immediate_danger && score.score.is_finite()).then_some((plan, score))
    }
}

impl State {
    pub(crate) fn choose(
        &mut self,
        w: &World<'_>,
        plans: &[Candidate],
        best: usize,
        _selected: &Assessment,
    ) -> Option<(Candidate, Assessment)> {
        let star = plans.iter().find(|p| p.goal.kind == GoalKind::NaturalStar);
        let mini = false;
        let ordinary_shelf = false;
        let near_shot = candidates::nearby_opposing_shot(w);

        let spacing = if !near_shot && near_finish(w, self.route.as_ref()) {
            48.
        } else {
            96.
        };

        let blocked =
            !flag(&w.other["dead"]) && delta(&w.other["pos"], &w.me["pos"]).0.abs() < spacing;

        if star.is_none()
            || !(mini || ordinary_shelf || (matches!(w.form, 0..=2)))
            || w.raw["controlStateRaw"] != 0
            || w.raw["damageStateRaw"] != 0
            || w.raw["updateLockedRaw"] != 0
            || !flag(&w.other["found"])
            || blocked
            || (near_shot)
        {
            *self = Self::default();
            return None;
        }
        let star = &star?.goal;
        let site = (star.x, star.depth);
        if self
            .watch
            .as_ref()
            .is_none_or(|v| v.site != site || v.last + w.step as i64 != w.frame)
        {
            self.route = None;

            self.watch = Some(Watch {
                site,
                x: w.motion.x,
                last: w.frame,
                retry: w.frame + 120,
            });
        }
        let watch = self.watch.as_mut()?;
        watch.last = w.frame;

        let allow_runup = true;
        if let Some(route) = self.route.take() {
            if near_shot && route.second.is_some() {
                return None;
            }
            if let Some(action) = route.command(w, star) {
                self.route = Some(route);
                return Some(action);
            }
            if !route.shelf {
                return None;
            }
        }

        let approach = stepped_bank(w, star);

        if !mini
            && allow_runup
            && w.frame >= self.next_runup
            && w.motion.grounded
            && evaluation::ordinary_state(w)
            && (plans[best].goal.kind == GoalKind::NaturalStar
                || (plans[best].goal.kind == GoalKind::Retreat))
            && approach
            && !plans.iter().any(|p| {
                p.goal.kind == GoalKind::DroppedStar && wrap(p.goal.x, w.motion.x).abs() < 64.
            })
        {
            self.next_runup = w.frame + 48;

            let direct: Option<Route> = None;
            if let Some(route) = direct.or_else(|| {
                if near_shot {
                    None
                } else {
                    {
                        reversal_route(w, star)
                    }
                }
            }) {
                if plans[best].goal.kind == GoalKind::Retreat
                    && !room_before_retreat(w, star, &route)
                {
                    self.next_runup = w.frame + 2 * w.step as i64;
                    return None;
                }
                let action = route.command(w, star)?;
                self.route = Some(route);
                return Some(action);
            }
        }
        if near_shot || (!mini) {
            return None;
        }
        if wrap(watch.x, w.motion.x).abs() > 24. {
            watch.x = w.motion.x;
            watch.retry = w.frame + 120;
        }
        if w.frame < watch.retry
            || !w.motion.grounded
            || w.previous & 3 != 0
            || (!mini && plans[best].goal.kind != GoalKind::NaturalStar)
            || wrap(star.x, w.motion.x).abs() > 96.
            || !(48. ..=128.).contains(&(w.motion.depth - star.depth))
        {
            return None;
        }
        watch.retry = w.frame + 120;
        let route = search(w, star)?;
        let action = route.command(w, star)?;
        self.route = Some(route);
        Some(action)
    }
}
