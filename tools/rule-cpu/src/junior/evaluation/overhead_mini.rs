//! Preserve Fire when the eight-coin Mini stops following directly overhead.
use super::{evaluate, geometry::Body, potential_pickup_frame};
use crate::junior::observation::{array, wrap};
use crate::junior::types::{Assessment, Candidate, GoalKind, World};

mod landing;

mod momentum;

#[derive(Default)]
pub(crate) struct State {
    previous_frame: Option<i64>,
    hovering: Vec<u64>,
    item: Option<Following>,

    escape: Option<momentum::Carry>,
}

struct Following {
    guid: u64,
    first: i64,
    observed_start: bool,
    x: f64,
    moved: bool,
    depth: f64,
}

impl State {
    pub(crate) fn choose(
        &mut self,
        w: &World<'_>,
        base: &Candidate,
        old: &Assessment,
    ) -> Option<(Candidate, Assessment)> {
        let continuous = self
            .previous_frame
            .replace(w.frame)
            .is_some_and(|f| w.frame - f == w.step as i64);
        if !continuous {
            self.item = None;

            {
                self.escape = None;
            }
        }
        let previous_hovering = std::mem::take(&mut self.hovering);
        let mut seen = None;
        for e in array(&w.decision["observation"]["entities"])
            .iter()
            .filter(|e| {
                e["objectId"] == 31
                    && e["itemKindRaw"] == 13
                    && e["state"] == 1
                    && e["itemBehaviorFunctionRaw"] == 0x020d3e88
                    && e["itemBehaviorStepRaw"] == 1
                    && e["vel"]["x"] == 0
                    && e["vel"]["y"] == 0
            })
        {
            if let Some(guid) = e["actorGuid"].as_u64() {
                self.hovering.push(guid);
                if e["pos"]["x"]
                    .as_f64()
                    .is_some_and(|x| wrap(x / 4096., w.motion.x).abs() <= 1.)
                    && (seen.is_none() || self.item.as_ref().is_some_and(|s| s.guid == guid))
                {
                    seen = Some(e);
                }
            }
        }

        if let Some(run) = self.escape.take() {
            if let Some((next, plan, score)) = run.resume(w, base, old) {
                self.escape = next;
                return Some((plan, score));
            }
        }
        let Some(e) = seen else {
            self.item = None;
            return None;
        };
        let guid = e["actorGuid"].as_u64()?;
        let depth = -e["pos"]["y"].as_f64()? / 4096.;
        if self
            .item
            .as_ref()
            .is_none_or(|s| s.guid != guid || (s.depth - depth).abs() > 1.)
        {
            self.item = Some(Following {
                guid,
                first: w.frame,
                observed_start: continuous && !previous_hovering.contains(&guid),
                x: w.motion.x,
                moved: false,
                depth,
            });
        }
        let track = self.item.as_mut()?;
        track.moved |= wrap(w.motion.x, track.x).abs() >= 8.;

        if let Some(choice) = landing::shorten(w, e, base, old) {
            return Some(choice);
        }

        if let Some((run, plan, score)) = momentum::from_display(w, e, base, old) {
            self.escape = Some(run);
            return Some((plan, score));
        }

        if let Some((run, plan, score)) = momentum::start(w, track, e, base, old) {
            self.escape = run;
            return Some((plan, score));
        }
        if !track.observed_start
            || !track.moved
            || w.form != 2
            || w.raw["requestedPowerupRaw"] != 2
            || w.raw["damageStateRaw"] != 0
            || w.raw["updateLockedRaw"] != 0
            || w.raw["controlStateRaw"] != 0
            || w.motion.grounded
            || w.motion.vy <= 0.
            || w.previous & 3 == 0
            || base.inputs.first()? & 3 == 0
        {
            return None;
        }
        // 73 observed drops started moving after 65 still frames. The item
        // can first appear anywhere between two consecutive decisions.
        let latest = 65 - (w.frame - track.first);
        if !(1..=30).contains(&latest) {
            return None;
        }
        let lo = (latest - w.step as i64 + 1).max(1) as usize;
        let hi = latest as usize;
        let body = Body::player(w.me, w.form);
        if !body.known {
            return None;
        }
        let window = old.points.get(lo - 1..hi)?;
        let overlaps = window.iter().any(|p| {
            let (_, cy) = body.center(p.state);
            cy - body.hh < depth && cy + body.hh > depth - 10.
        });
        if !overlaps {
            return None;
        }
        let mut candidate = base.clone();
        for held in candidate.inputs.iter_mut().take(hi + w.step) {
            *held &= !3;
        }
        candidate.id = "release_jump_under_mini".into();
        candidate.reason =
            "Shorten the jump after accounting for the falling eight-coin Mini".into();
        let score = evaluate(w, &candidate);
        if score.immediate_danger
            || score.components["risk_penalty"].as_f64()?
                > old.components["risk_penalty"].as_f64()?
        {
            return None;
        }
        if !score
            .points
            .get(lo - 1..hi)?
            .iter()
            .all(|p| body.center(p.state).1 - body.hh >= depth + 1.)
        {
            return None;
        }
        if matches!(
            base.goal.kind,
            GoalKind::NaturalStar | GoalKind::DroppedStar
        ) && potential_pickup_frame(w, &base.goal, &old.points).is_some()
            && potential_pickup_frame(w, &base.goal, &score.points).is_none()
        {
            return None;
        }
        Some((candidate, score))
    }
}
