//! Stop rewarding distant retreat after observing a repeated retreat/star cycle.
use crate::junior::observation::{flag, wrap};
use crate::junior::{
    candidates,
    types::{Candidate, GoalKind, World},
};
use std::collections::VecDeque;

const SAMPLES: usize = 31;

mod return_to_race;

// Repeatedly retreating while behind can strand both walking shells on
// separate floors. Re-evaluate contact and landing risks for every proposed
// advance. Give retreat back immediately if either shell is rolling or the
// upper rival is close enough to contest the approach.

#[derive(Default)]
pub(crate) struct State {
    race: return_to_race::Watch,

    context: Option<(f64, f64, i64, i64)>,
    last: Option<i64>,
    history: VecDeque<(f64, bool)>,
    leaving: bool,
}

impl State {
    fn record(&mut self, x: f64, retreat: bool) -> bool {
        if self.history.len() == SAMPLES {
            self.history.pop_front();
        }
        self.history.push_back((x, retreat));
        if self.history.len() < SAMPLES {
            return false;
        }
        let mut lo = 0.0_f64;
        let mut hi = 0.0_f64;
        let mut switches = 0;
        let mut previous = self.history[0].1;
        for &(position, task) in &self.history {
            let dx = wrap(position, x);
            lo = lo.min(dx);
            hi = hi.max(dx);
            switches += usize::from(task != previous);
            previous = task;
        }
        hi - lo <= 48. && switches >= 4
    }

    pub(crate) fn filter(
        &mut self,
        w: &World<'_>,
        plans: &mut Vec<Candidate>,
        previous_goal: Option<&str>,
    ) {
        self.race.adjust(w, plans, previous_goal);
        let star = plans.iter().find(|p| p.goal.kind == GoalKind::NaturalStar);
        let rival_x = w.other["pos"]["x"].as_f64().map(|v| v / 4096.);
        let context = star.map(|p| (p.goal.x, p.goal.depth, w.stars, w.other_stars));
        let leading = matches!(w.form, 0..=2)
            && w.stars - w.other_stars >= 3
            && rival_x.is_some_and(|x| wrap(x, w.motion.x).abs() >= 224.);

        let may_leave = leading;

        let may_watch = may_leave;
        if w.step != 6
            || !may_watch
            || w.raw["damageStateRaw"] != 0
            || flag(&w.me["dead"])
            || !flag(&w.other["found"])
            || flag(&w.other["dead"])
            || flag(&w.other["visual"]["starInvincible"])
            || flag(&w.other["visual"]["mega"])
            || (w.other_raw["currentPowerupRaw"] == 5 && w.other["visual"]["shellState"] != 0)
            || context.is_none_or(|(x, _, _, _)| wrap(x, w.motion.x).abs() < 160.)
            || candidates::nearby_opposing_shot(w)
            || plans.iter().any(|p| p.goal.kind == GoalKind::DroppedStar)
        {
            self.context = None;
            self.last = None;
            self.history.clear();
            self.leaving = false;
            return;
        }
        if self.context != context || self.last != Some(w.frame - 6) {
            self.history.clear();
            self.leaving = false;
        }
        self.context = context;
        self.last = Some(w.frame);
        if !self.leaving {
            let retreat = match previous_goal {
                Some("retreat") => true,
                Some("natural_star") => false,
                _ => {
                    self.history.clear();
                    return;
                }
            };
            self.leaving = self.record(w.motion.x, retreat);
        }
        if self.leaving && may_leave {
            // The usual simulator still evaluates jumps, pickups, contact and pits.
            plans.retain(|p| p.goal.kind != GoalKind::Retreat);
        }
    }
}
