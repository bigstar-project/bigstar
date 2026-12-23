//! Finish one short, reachable star passage after several jumps from the same spot.
use crate::junior::observation::{buttons, flag, wrap};
use crate::junior::{
    candidates, evaluation,
    types::{Assessment, Candidate, Goal, GoalKind, World},
};

mod lower_takeoff;

#[derive(Default)]
pub(crate) struct State {
    watch: Option<Watch>,
    passage: Option<Passage>,

    lower_takeoff: Option<lower_takeoff::Approach>,
}

struct Watch {
    site: (f64, f64),
    stars: i64,
    anchor: f64,
    last: i64,
    grounded: bool,
    airborne: usize,
    returns: usize,
}

impl Watch {
    fn observe(&mut self, frame: i64, x: f64, grounded: bool, compare_landings: bool) {
        if (!compare_landings || grounded) && wrap(x, self.anchor).abs() > 14. {
            self.anchor = x;
            self.returns = 0;
            self.airborne = 0;
        }
        if grounded {
            if !self.grounded && self.airborne >= 3 {
                self.returns += 1;
            }
            self.airborne = 0;
        } else {
            self.airborne += 1;
        }
        self.grounded = grounded;
        self.last = frame;
    }
}

struct Passage {
    held: i64,
    until: i64,
}

fn advance(w: &World<'_>, star: &Goal, held: i64) -> (Candidate, Assessment) {
    let mode = if held & 3 == 0 { "run" } else { "run_jump" };
    let plan = Candidate {
        id: format!("near_star_{mode}:{}", star.id),
        reason: "Cross the nearby star after repeated landings at the same spot".into(),
        goal: star.clone(),
        inputs: vec![held; w.horizon],
    };
    let score = evaluation::evaluate(w, &plan);
    (plan, score)
}

impl State {
    pub(crate) fn choose(
        &mut self,
        w: &World<'_>,
        plans: &[Candidate],
        selected: &Candidate,
        score: &Assessment,
    ) -> Option<(Candidate, Assessment)> {
        let star = plans.iter().find(|p| p.goal.kind == GoalKind::NaturalStar);
        let other_far = w.other["pos"]["x"]
            .as_f64()
            .is_some_and(|x| wrap(x / 4096., w.motion.x).abs() >= 96.);
        if star.is_none()
            || !matches!(w.form, 0..=2 | 5)
            || flag(&w.me["dead"])
            || !flag(&w.other["found"])
            || (!flag(&w.other["dead"]) && !other_far)
            || w.raw["updateLockedRaw"] != 0
            || w.raw["damageStateRaw"] != 0
            || w.raw["transitioningRaw"] != 0
            || !matches!(w.raw["physicsFlagRaw"].as_i64(), Some(0 | 2 | 128 | 130))
            || candidates::nearby_opposing_shot(w)
        {
            *self = Self::default();
            return None;
        }
        let star = &star?.goal;
        let site = (star.x, star.depth);
        let dx = wrap(star.x, w.motion.x);
        let extended = dx.abs() > 64.;
        if dx.abs() > if extended { 96. } else { 64. } {
            *self = Self::default();
            return None;
        }
        if !self.watch.as_ref().is_some_and(|s| {
            s.last + w.step as i64 == w.frame && s.site == site && s.stars == w.stars
        }) {
            self.passage = None;

            {
                self.lower_takeoff = None;
            }
            self.watch = Some(Watch {
                site,
                stars: w.stars,
                anchor: w.motion.x,
                last: w.frame,
                grounded: w.motion.grounded,
                airborne: 0,
                returns: 0,
            });
        }
        let watch = self.watch.as_mut()?;
        watch.observe(w.frame, w.motion.x, w.motion.grounded, extended);

        if let Some(route) = self.lower_takeoff.take() {
            if let Some(action) = route.command(w, star) {
                self.lower_takeoff = Some(route);
                return Some(action);
            }
            return None;
        }
        if let Some(passage) = self.passage.take() {
            if w.frame < passage.until {
                let (plan, score) = advance(w, star, passage.held);
                if !score.immediate_danger {
                    self.passage = Some(passage);
                    return Some((plan, score));
                }
            }
            return None;
        }
        if !w.motion.grounded || w.previous & 3 != 0 {
            return None;
        }
        // A lower waypoint is a reason to search. Approach::find still has to
        // trace the fall, jump through the star and land again on solid ground.
        let seek_lower_floor = extended
            && selected.goal.id == star.id
            && !score.immediate_danger
            && score.components["target"]["potential_overlap_frame"].is_null()
            && star
                .waypoint
                .is_some_and(|(_, floor)| floor >= w.motion.depth + 16.);
        if watch.returns < 2 && !seek_lower_floor {
            return None;
        }

        if extended {
            let approach = lower_takeoff::Approach::find(w, star)?;
            let action = approach.command(w, star)?;
            watch.returns = 0;
            self.lower_takeoff = Some(approach);
            return Some(action);
        }
        // Demand an observed floor under the destination. Do not apply a
        // simple walk-through to a star suspended inside either open shaft.
        if dx.abs() < 4.
            || !(0..=6).any(|i| {
                w.navigator
                    .occupied(star.x, star.depth + f64::from(i * 16) + 2.)
            })
        {
            return None;
        }
        let run = 2048 | buttons(dx.signum() as i64);
        let (expected, held, plan, score) = [run, run | 2]
            .into_iter()
            .filter_map(|held| {
                let (plan, score) = advance(w, star, held);
                let overlap = score.components["target"]["potential_overlap_frame"].as_i64()?;
                (overlap > 0 && overlap <= 48 && !score.immediate_danger)
                    .then_some((overlap, held, plan, score))
            })
            .min_by_key(|(time, held, _, _)| (*time, *held))?;
        watch.returns = 0;
        self.passage = Some(Passage {
            held,
            until: w.frame + expected + w.step as i64,
        });
        Some((plan, score))
    }
}
