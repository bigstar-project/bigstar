//! An existing lead can make distance dominate every other objective.
//! Learn from two situations actually observed over three seconds:
//! separation without pursuit, or repeated reversals against an unarmed
//! opponent who is also confined to the same few tiles. In either case
//! retain every dodge, but stop paying extra for retreat while it is safe.
use super::*;
use crate::junior::observation::array;

#[derive(Clone, Copy)]
struct Sample {
    x: f64,
    rival: f64,
    gap: f64,
    to_star: f64,
    target: Option<bool>,
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum Break {
    Far,
    Facing,
}

#[derive(Clone, Copy, PartialEq)]
struct Situation {
    site: (f64, f64),
    scores: (i64, i64),
    forms: (i64, i64),
}

#[derive(Default)]
pub(super) struct Watch {
    last: Option<(Situation, i64)>,
    history: VecDeque<Sample>,
    active: Option<Break>,
}

fn span(values: impl Iterator<Item = f64>, origin: f64) -> f64 {
    let (lo, hi) = values
        .map(|x| wrap(x, origin))
        .fold((0f64, 0f64), |(lo, hi), x| (lo.min(x), hi.max(x)));
    hi - lo
}

impl Watch {
    fn detect(&self, here: Sample, unarmed: bool) -> Option<Break> {
        if self.history.len() < SAMPLES {
            return None;
        }
        let last = &self.history;
        let mut turn = None;
        let mut changes = 0;
        let mut retreats = 0;
        for target in last.iter().filter_map(|p| p.target) {
            changes += usize::from(turn.is_some_and(|old| old != target));
            retreats += usize::from(target);
            turn = Some(target);
        }
        if retreats >= 20
            && last.iter().all(|p| p.gap >= 224.)
            && last.front()?.to_star - here.to_star <= 48.
        {
            return Some(Break::Far);
        }
        if unarmed
            && last.iter().all(|p| p.gap >= 96.)
            && changes >= 6
            && span(last.iter().map(|p| p.x), here.x) <= 32.
            && span(last.iter().map(|p| p.rival), here.rival) <= 48.
        {
            return Some(Break::Facing);
        }
        None
    }

    fn observe(&mut self, situation: Situation, frame: i64, now: Sample) -> bool {
        if self.last != Some((situation, frame - 6)) {
            self.history.clear();
            self.active = None;
        }
        self.last = Some((situation, frame));
        let unarmed = matches!(situation.forms.1, 0 | 1);
        let limit = if unarmed { 72. } else { 224. };
        if now.gap < limit {
            self.active = None;
            self.history.clear();
            return false;
        }
        if self.history.len() == SAMPLES {
            self.history.pop_front();
        }
        self.history.push_back(now);
        self.active = self.active.or_else(|| self.detect(now, unarmed));
        self.active.is_some()
    }

    fn sample(
        w: &World<'_>,
        plans: &[Candidate],
        goal: Option<&str>,
    ) -> Option<(Situation, Sample)> {
        let site = plans
            .iter()
            .find(|p| p.goal.kind == GoalKind::NaturalStar)?;
        let rival_form = w.other_raw["currentPowerupRaw"].as_i64()?;
        if w.step != 6
            || w.stars <= w.other_stars
            || !matches!(w.form, 0..=2)
            || !matches!(rival_form, 0..=2 | 4 | 5)
            || w.other_raw["requestedPowerupRaw"] != rival_form
            || w.raw["requestedPowerupRaw"] != w.form
            || !flag(&w.other["found"])
            || w.raw["damageStateRaw"] != 0
            || w.raw["transitioningRaw"] != 0
            || [w.me, w.other].iter().any(|p| {
                flag(&p["dead"])
                    || flag(&p["visual"]["starInvincible"])
                    || flag(&p["visual"]["mega"])
            })
            || (rival_form == 5 && w.other["visual"]["shellState"] != 0)
            || candidates::nearby_opposing_shot(w)
            || plans.iter().any(|p| p.goal.kind == GoalKind::DroppedStar)
            || array(&w.decision["observation"]["entities"])
                .iter()
                .any(|e| {
                    e["state"] == 1
                        && (e["category"] == "dropped_star_item"
                            || !e["coinDisplayClock"].is_null())
                })
        {
            return None;
        }
        let star = &site.goal;
        let rival = w.other["pos"]["x"].as_f64()? / 4096.;
        let x = w.motion.x;
        let target = match goal {
            Some("retreat") => Some(true),
            Some("natural_star") => Some(false),
            _ => None,
        };
        Some((
            Situation {
                site: (star.x, star.depth),
                scores: (w.stars, w.other_stars),
                forms: (w.form, rival_form),
            },
            Sample {
                x,
                rival,
                gap: wrap(x, rival).abs(),
                to_star: wrap(star.x, x).abs(),
                target,
            },
        ))
    }

    pub(super) fn adjust(&mut self, w: &World<'_>, plans: &mut [Candidate], goal: Option<&str>) {
        let Some((situation, now)) = Self::sample(w, plans, goal) else {
            *self = Self::default();
            return;
        };
        if self.observe(situation, w.frame, now) {
            for plan in plans
                .iter_mut()
                .filter(|p| p.goal.kind == GoalKind::Retreat)
            {
                plan.goal.value = plan.goal.value.min(candidates::EVEN_SCORE_RETREAT_VALUE);
            }
        }
    }
}
