//! A running player can cross a Mini Mushroom's path without losing Fire.
use super::{evaluate, geometry::Body, known_tile};
use crate::junior::types::{Assessment, Candidate, World};
use crate::junior::{
    observation::{array, wrap},
    physics::Point,
};
use serde_json::Value;

struct Rolling {
    x: f64,
    floor: f64,
    speed: f64,
    frames: usize,
}

impl Rolling {
    fn observed(w: &World<'_>, item: &Value) -> Option<Self> {
        if item["objectId"] != 31
            || item["itemKindRaw"] != 13
            || item["state"] != 1
            || item["itemBehaviorFunctionRaw"] != 0x020d3a30
            || item["itemBehaviorStepRaw"] != 1
            || item["itemRollingSuppressedRaw"] != 0
            || (item["vel"]["y"] != 0)
        {
            return None;
        }
        let vx = item["vel"]["x"].as_i64()?;
        let direction = item["itemDirectionRaw"].as_i64()?;
        if !matches!((vx, direction), (4096, 0) | (-4096, 1)) {
            return None;
        }
        let x = item["pos"]["x"].as_f64()? / 4096.;
        let floor = -item["pos"]["y"].as_f64()? / 4096.;
        let speed = vx.signum() as f64;
        if wrap(x, w.motion.x).abs() > 112. || (floor - w.motion.depth).abs() > 80. {
            return None;
        }
        // The flat fallback stops before edges and side walls. Match it only
        // to stationary vertical motion, even when a descent model rejects.
        let horizon = if !w.motion.grounded { 60 } else { 36 };
        let frames = (0..=horizon)
            .take_while(|i| {
                let center = x + speed * *i as f64;
                [-8., 0., 8.].into_iter().all(|offset| {
                    let column = center + offset;
                    known_tile(w, column, floor + 1.) == Some(true)
                        && [1., 8., 14.]
                            .into_iter()
                            .all(|h| known_tile(w, column, floor - h) == Some(false))
                })
            })
            .count()
            .saturating_sub(1);
        let frames = if item["vel"]["y"] == 0 { frames } else { 0 };

        (frames > w.input_delay).then_some(Self {
            x,
            floor,
            speed,
            frames,
        })
    }

    /// The pickup sensor is shifted one pixel to the right in either direction.
    fn at(&self, index: usize) -> (f64, f64, f64) {
        let depth = self.floor;

        (
            self.x + self.speed * (index + 1) as f64 + 1.,
            depth,
            self.speed,
        )
    }

    fn contact(&self, body: Body, points: &[Point]) -> Option<usize> {
        points
            .iter()
            .take(self.frames)
            .enumerate()
            .find_map(|(i, p)| {
                let (x, depth) = body.center(p.state);
                let (center, feet, _) = self.at(i);
                (wrap(x, center).abs() < body.hw + 6. && (depth - feet + 5.).abs() < body.hh + 5.)
                    .then_some(i + 1)
            })
    }

    fn passed(&self, w: &World<'_>, body: Body, points: &[Point]) -> bool {
        let approach = wrap(self.x + 1., body.center(w.motion).0).signum();
        points.iter().take(self.frames).enumerate().any(|(i, p)| {
            let (center, _, _) = self.at(i);
            wrap(body.center(p.state).0, center) * approach > body.hw + 7.
        })
    }

    fn separates_on_landing(
        &self,
        w: &World<'_>,
        body: Body,
        points: &[Point],
        meeting: usize,
    ) -> bool {
        // Staying on the near side is also a valid escape. Require a supported
        // landing and the gap to stay open through a further decision.
        points[..points.len().min(self.frames)]
            .windows(w.step)
            .enumerate()
            .skip(meeting)
            .any(|(start, window)| {
                window.iter().enumerate().all(|(i, p)| {
                    let (item_x, _, speed) = self.at(start + i);
                    let distance = wrap(body.center(p.state).0, item_x);
                    p.state.grounded
                        && distance.abs() >= body.hw + 7.
                        && (p.state.vx - speed) * distance.signum() >= 0.
                })
            })
    }

    // A ceiling can end the safe prediction before the whole crossing is
    // known. Admit one decision only if the player's feet actually clear the
    // item at the threatened meeting time and reach its horizontal footprint.
    fn over_item(&self, w: &World<'_>, body: Body, score: &Assessment, meeting: usize) -> bool {
        if meeting > 2 * w.step
            || score.points.len() < meeting.max(w.input_delay + w.step)
            || !matches!(
                score.forecast_reason.as_str(),
                "wall_geometry_unverified" | "wall_ceiling_unverified"
            )
        {
            return false;
        }
        score
            .points
            .iter()
            .enumerate()
            .take(self.frames)
            .skip(meeting - 1)
            .any(|(i, p)| {
                let (x, y) = body.center(p.state);
                let (center, feet, _) = self.at(i);
                wrap(x, center).abs() < body.hw + 6. && y + body.hh <= feet - 18.
            })
    }
}

pub(crate) fn choose(
    w: &World<'_>,
    current: &Candidate,
    original: &Assessment,
) -> Option<(Candidate, Assessment)> {
    let air_steering = !w.motion.grounded && super::ordinary_state(w);
    let preserve_super = false;
    if !(w.form == 2 || preserve_super)
        || w.raw["requestedPowerupRaw"] != w.form
        || w.raw["controlStateRaw"] != 0
        || w.raw["damageStateRaw"] != 0
        || w.raw["updateLockedRaw"] != 0
        || (!air_steering && current.inputs.first()? & 48 == 0)
    {
        return None;
    }
    let body = Body::player(w.me, w.form);
    if !body.known {
        return None;
    }
    let tracks: Vec<_> = array(&w.decision["observation"]["entities"])
        .iter()
        .filter_map(|e| Rolling::observed(w, e))
        .collect();
    let (item, meeting) = tracks
        .iter()
        .filter_map(|item| {
            let t = item.contact(body, &original.points)?;
            (t > w.input_delay && (t <= 24 || air_steering)).then_some((item, t))
        })
        .min_by_key(|(_, t)| *t)?;
    let prior_risk = original.components["risk_penalty"].as_f64()?;
    let mut best: Option<(Candidate, Assessment)> = None;
    let mut consider = |mut plan: Candidate, label: String, reason: &str| {
        if plan.inputs[..w.step] == current.inputs[..w.step] {
            return;
        }
        plan.id = label;
        plan.reason = reason.into();
        let result = evaluate(w, &plan);

        let separated = air_steering && item.separates_on_landing(w, body, &result.points, meeting);

        if result.immediate_danger
            || !result.components["risk_penalty"]
                .as_f64()
                .is_some_and(|r| r <= prior_risk)
            || !(separated
                || item.passed(w, body, &result.points)
                || item.over_item(w, body, &result, meeting))
            || tracks
                .iter()
                .any(|e| e.contact(body, &result.points).is_some())
        {
            return;
        }

        if air_steering
            && matches!(
                current.goal.kind,
                crate::junior::types::GoalKind::NaturalStar
                    | crate::junior::types::GoalKind::DroppedStar
            )
            && super::potential_pickup_frame(w, &current.goal, &original.points).is_some_and(
                |old| {
                    super::potential_pickup_frame(w, &current.goal, &result.points)
                        .is_none_or(|new| new > old + w.step)
                },
            )
        {
            return;
        }
        if best.as_ref().is_none_or(|(_, s)| result.score > s.score) {
            best = Some((plan, result));
        }
    };
    for hold in [18, 30] {
        let mut plan = current.clone();
        for mask in plan.inputs.iter_mut().take(hold) {
            *mask |= 2;
        }
        consider(
            plan,
            format!("jump_rolling_mini:{hold}"),
            "Keep moving past a rolling Mini Mushroom without losing the current form",
        );
    }

    if air_steering {
        for horizontal in [0, 16, 32] {
            for hold in [2 * w.step, 4 * w.step, 5 * w.step] {
                let mut plan = current.clone();
                for mask in plan.inputs.iter_mut().take(hold) {
                    // Release jump and adjust lateral momentum before landing.
                    *mask = (*mask & !(48 | 3)) | horizontal;
                }
                consider(
                    plan,
                    format!("steer_rolling_mini:{horizontal}:{hold}"),
                    "Adjust the landing while the Mini Mushroom rolls past",
                );
            }
        }
    }

    best
}
