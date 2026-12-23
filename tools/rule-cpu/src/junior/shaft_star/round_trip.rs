//! Walk off a shelf only when the same submitted sequence also reaches a bank.
use super::{clear_entry_window, walled_shaft};
use crate::junior::{
    candidates, evaluation, self_forecast,
    types::{Assessment, Candidate, Goal, GoalKind, World},
};
use crate::junior::{
    observation::{buttons, flag, wrap},
    physics::{Motion, Point},
};

mod guarded;

mod vacated;

#[derive(Default)]
pub(crate) struct State {
    route: Option<Route>,

    protected_start: Option<i64>,
}

struct Route {
    goal: Goal,
    start: i64,
    last: i64,
    stars: i64,
    rival_stars: i64,
    controls: Vec<i64>,
    path: Vec<Point>,
}

const ID: &str = "walk_off_and_kick_to_bank";

impl Route {
    fn label(&self) -> &'static str {
        ID
    }
}

mod linked;

impl State {
    pub(crate) fn choose(
        &mut self,
        w: &World<'_>,
        plans: &[Candidate],
        last: Option<&(i64, Candidate)>,
    ) -> Option<(Candidate, Assessment)> {
        let previous = self.route.take();

        let departure: Option<Route> = None;

        let chase = false;
        let upright_shell = w.form == 5 && w.me["visual"]["shellState"] == 0;
        if !(upright_shell || matches!(w.form, 0..=2))
            || w.raw["requestedPowerupRaw"].as_i64() != Some(w.form)
            || w.raw["transitioningRaw"] != 0
            || w.raw["controlStateRaw"] != 0
            || w.raw["damageStateRaw"] != 0
            || w.raw["updateLockedRaw"] != 0
            || w.step != 6
        {
            return None;
        }
        let nearby = candidates::nearby_opposing_shot(w);

        let during_power = false;

        let power_entry = false;
        let previous = previous.filter(|r| {
            last.is_some_and(|(f, p)| *f == r.last && p.id == r.label())
                && w.frame == r.last + w.step as i64
                && (w.other_stars == r.rival_stars || during_power)
                && (r.stars..=r.stars + 1).contains(&w.stars)
        });

        let mut route = if let Some(route) = previous {
            if nearby
                && !during_power
                && (self.protected_start != Some(route.start) || !guarded::may_continue(w))
            {
                return None;
            }
            let offset = usize::try_from(w.frame - route.start).ok()?;
            let expected = route.path.get(offset.checked_sub(1)?)?.state;
            // A new actor, a changed tile or a different applied input can invalidate
            // the route before the star. Verify the actual motion at each decision.

            if !same_motion(w.motion, expected)
                || (!flag(&w.other["dead"])
                    && wrap(w.other["pos"]["x"].as_f64()? / 4096., w.motion.x).abs() < 80.)
                || route.goal.kind == GoalKind::NaturalStar
                    && w.stars == route.stars
                    && !plans.iter().any(|p| {
                        p.goal.kind == GoalKind::NaturalStar
                            && p.goal.x == route.goal.x
                            && p.goal.depth == route.goal.depth
                    })
            {
                return None;
            }

            route
        } else if let Some(trip) = departure {
            trip
        } else if !w.motion.grounded {
            if nearby {
                return None;
            }

            {
                linked::escape(w, plans)?
            }
        } else {
            let goal = &plans
                .iter()
                .find(|p| p.goal.kind == GoalKind::NaturalStar)?
                .goal;

            let unguarded = false;

            let departing = vacated::departing(w, goal, plans);

            let covered = nearby && guarded::opening(w, goal, plans);

            let lower = false;
            if !power_entry
                && !covered
                && (nearby || !upright_shell && !unguarded && !chase && !departing && !lower)
            {
                return None;
            }
            let entry_clear = unguarded || clear_entry_window(w, plans, last);

            let ordinary_entry = power_entry || unguarded || upright_shell && entry_clear;
            let needs_lower = !ordinary_entry && !chase && !departing && !covered;
            if needs_lower && !lower {
                return None;
            }
            let dx = wrap(goal.x, w.motion.x);
            let dy = goal.depth - w.motion.depth;
            if !(16.0..=48.).contains(&dx.abs()) || dy <= 0. || !walled_shaft(w.me, dx, dy) {
                return None;
            }
            let direction = dx.signum() as i64;
            let select = || plan(w, goal, direction);

            let route = select()?;

            if covered && !power_entry {
                if !guarded::protected_through_kick(w, &route) {
                    return None;
                }
                self.protected_start = Some(w.frame);
            }

            if departing && !power_entry && !vacated::has_time(w, &route) {
                return None;
            }
            route
        };
        let offset = usize::try_from(w.frame - route.start).ok()?;
        let controls = route.controls.get(offset..)?;
        if controls.is_empty() {
            return None;
        }
        let mut candidate = Candidate {
            id: route.label().into(),
            goal: route.goal.clone(),
            inputs: controls.to_vec(),
            reason: if route.goal.kind == GoalKind::Box {
                "Cross the gap toward an open box before the shooter closes from above"
            } else if route.goal.kind == GoalKind::Landing {
                "Alternate walls until reaching forecast solid ground outside the shaft"
            } else {
                "Walk into the natural star and kick back onto forecast solid ground"
            }
            .into(),
        };

        if self.protected_start == Some(route.start) {
            candidate.reason = "Collect and start the wall kick while the current volley passes under hit protection".into();
        }

        let assessment = evaluation::evaluate(w, &candidate);
        if assessment.immediate_danger || !assessment.score.is_finite() {
            return None;
        }
        // State owns the validated suffix. Generic follow-through must never reuse it.
        candidate.inputs.truncate(w.step);
        route.last = w.frame;
        self.route = Some(route);
        Some((candidate, assessment))
    }
}

fn same_motion(actual: Motion, expected: Motion) -> bool {
    wrap(actual.x, expected.x) == 0.
        && actual.depth == expected.depth
        && actual.vx == expected.vx
        && actual.vy == expected.vy
        && actual.grounded == expected.grounded
        && actual.facing == expected.facing
}

fn plan(w: &World<'_>, goal: &Goal, side: i64) -> Option<Route> {
    plan_with(w, goal, buttons(side), buttons(-side) | 2, |w, applied| {
        self_forecast::forecast(w, applied).0
    })
}

fn plan_with(
    w: &World<'_>,
    goal: &Goal,
    walk: i64,
    kick: i64,
    forecast: impl Fn(&World<'_>, &[i64]) -> Vec<Point>,
) -> Option<Route> {
    let mut approach = w.pending_inputs.clone();
    approach.resize(w.horizon, walk);
    let path = forecast(w, &approach);
    let contact = evaluation::potential_pickup_frame(w, goal, &path)?;
    let change = contact.saturating_sub(w.input_delay) / w.step * w.step;
    let mut best: Option<Route> = None;
    for duration in [change.saturating_sub(w.step), change, change + w.step] {
        let mut applied = w.pending_inputs.clone();
        applied.resize(w.input_delay + duration, walk);
        applied.resize(applied.len() + w.horizon, kick);
        let path = forecast(w, &applied);
        let Some(route) = verified_return(w, goal, applied, path) else {
            continue;
        };
        if best
            .as_ref()
            .is_none_or(|r| route.controls.len() < r.controls.len())
        {
            best = Some(route);
        }
    }
    best
}

fn verified_return(
    w: &World<'_>,
    goal: &Goal,
    applied: Vec<i64>,
    path: Vec<Point>,
) -> Option<Route> {
    let touch = evaluation::potential_pickup_frame(w, goal, &path)?;
    let settle = path[touch..].windows(w.step).position(|window| {
        window.iter().all(|p| {
            let s = p.state;
            s.grounded
                && s.depth <= w.motion.depth
                && wrap(s.x, goal.x).abs() >= 16.
                && [-5., 4.]
                    .into_iter()
                    .all(|foot| evaluation::known_tile(w, s.x + foot, s.depth + 1.) == Some(true))
        })
    })?;
    let finish = touch + settle + w.step;
    Some(Route {
        goal: goal.clone(),
        start: w.frame,
        last: w.frame,
        stars: w.stars,
        rival_stars: w.other_stars,
        controls: applied[w.input_delay..finish].to_vec(),
        path,
    })
}
