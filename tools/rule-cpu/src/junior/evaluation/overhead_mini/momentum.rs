use super::{Assessment, Body, Candidate, Following, GoalKind, World};
use crate::junior::evaluation::{
    evaluate, known_tile, ordinary_state, potential_pickup_frame, risk_until_handoff,
};
use crate::junior::{
    observation::{array, buttons, wrap},
    physics::Point,
};
use serde_json::Value;

pub(super) struct Carry {
    guid: u64,
    dir: i64,
    end: i64,
    expected: (f64, f64),
    scoreline: (i64, i64),
}

fn free_to_run(w: &World<'_>) -> bool {
    ordinary_state(w)
        && w.form == 2
        && w.raw["requestedPowerupRaw"] == 2
        && w.raw["controlStateRaw"] == 0
}

fn unsafe_handoff(
    w: &World<'_>,
    base: &Candidate,
    old: &Assessment,
    new: &Assessment,
    duration: usize,
) -> bool {
    let handoff = duration + w.input_delay;
    new.immediate_danger
        || new.points.len() < handoff
        || risk_until_handoff(w, &new.points, handoff) > risk_until_handoff(w, &old.points, handoff)
        || (matches!(
            base.goal.kind,
            GoalKind::NaturalStar | GoalKind::DroppedStar
        ) && potential_pickup_frame(w, &base.goal, &old.points).is_some_and(|f| f <= handoff)
            && potential_pickup_frame(w, &base.goal, &new.points).is_none_or(|f| f > handoff))
}

fn running(w: &World<'_>, base: &Candidate, dir: i64, duration: usize) -> (Candidate, Assessment) {
    let mut plan = base.clone();
    plan.id = format!("carry_past_coin_mini:{dir}");
    plan.reason = "Keep horizontal speed until clear of the coin Mini's drop column".into();
    plan.inputs.resize(
        plan.inputs.len().max(duration),
        *plan.inputs.last().unwrap_or(&0),
    );
    plan.inputs[..duration].fill(buttons(dir) | 2048);
    let score = evaluate(w, &plan);
    (plan, score)
}

impl Carry {
    pub(super) fn resume(
        mut self,
        w: &World<'_>,
        base: &Candidate,
        old: &Assessment,
    ) -> Option<(Option<Self>, Candidate, Assessment)> {
        let remaining = usize::try_from(self.end - w.frame).ok()?;
        if remaining == 0
            || !free_to_run(w)
            || (w.stars, w.other_stars) != self.scoreline
            || wrap(w.motion.x, self.expected.0).abs() > 2.
            || (w.motion.depth - self.expected.1).abs() > 3.
            || !array(&w.decision["observation"]["entities"])
                .iter()
                .any(|e| {
                    e["actorGuid"] == self.guid
                        && e["objectId"] == 31
                        && e["itemKindRaw"] == 13
                        && e["state"] == 1
                        && e["itemBehaviorFunctionRaw"] == 0x020d3e88
                })
        {
            return None;
        }
        let (plan, score) = running(w, base, self.dir, remaining);
        if unsafe_handoff(w, base, old, &score, remaining) {
            return None;
        }
        let state = score.points.get(w.step - 1)?.state;
        self.expected = (state.x, state.depth);
        Some(((remaining > w.step).then_some(self), plan, score))
    }
}

/// The Mini last follows the player's x on the frame before the first
/// downward movement. Check its native pickup rect until floor contact.
pub(super) fn touches(
    w: &World<'_>,
    path: &[Point],
    body: Body,
    mut depth: f64,
    first_down: usize,
    padding: f64,
) -> Option<bool> {
    let x = if first_down == 1 {
        w.motion.x
    } else {
        path.get(first_down - 2)?.state.x
    };
    let mut vy = 0.;
    for p in path.iter().skip(first_down - 1) {
        vy += 640. / 4096.;
        if vy > 6.5 {
            return None;
        }
        depth += vy;
        let (px, py) = body.center(p.state);
        if wrap(px, x + 1.).abs() < body.hw + 6. + padding
            && (py - (depth - 5.)).abs() < body.hh + 5. + padding
        {
            return Some(true);
        }
        if known_tile(w, x, depth)? {
            return Some(false);
        }
    }
    None
}

pub(super) fn start(
    w: &World<'_>,
    track: &Following,
    e: &Value,
    base: &Candidate,
    old: &Assessment,
) -> Option<(Option<Carry>, Candidate, Assessment)> {
    if !free_to_run(w)
        || !track.observed_start
        || !track.moved
        || !matches!(e["settings"].as_i64(), Some(0x1099 | 0x11099))
        || e["entityUpdateStateRaw"] != 0
        || w.motion.vx.abs() < 1.
        || base.inputs.first()? & 3 != 0
    {
        return None;
    }
    let latest = usize::try_from(65 - (w.frame - track.first)).ok()?;
    if latest == 0 || latest > 2 * w.step {
        return None;
    }
    let dir = w.motion.vx.signum() as i64;
    if base.inputs[0] & 48 != buttons(-dir) {
        return None;
    }
    let body = Body::player(w.me, w.form);
    if !body.known {
        return None;
    }
    let earliest = latest.saturating_sub(w.step - 1).max(1);
    let phases = earliest..=latest;
    if !phases
        .clone()
        .any(|f| touches(w, &old.points, body, track.depth, f, 0.) == Some(true))
    {
        return None;
    }
    let duration = 3 * w.step;
    let (plan, score) = running(w, base, dir, duration);
    if unsafe_handoff(w, base, old, &score, duration)
        || !phases
            .into_iter()
            .all(|f| touches(w, &score.points, body, track.depth, f, 1.) == Some(false))
    {
        return None;
    }
    let next = score.points.get(w.step - 1)?.state;
    let carry = Carry {
        guid: track.guid,
        dir,
        end: w.frame + duration as i64,
        expected: (next.x, next.depth),
        scoreline: (w.stars, w.other_stars),
    };
    Some((Some(carry), plan, score))
}

pub(super) fn from_display(
    w: &World<'_>,
    item: &Value,
    base: &Candidate,
    old: &Assessment,
) -> Option<(Carry, Candidate, Assessment)> {
    let clock = &item["coinDisplayClock"];
    if !free_to_run(w)
        || !matches!(item["settings"].as_i64(), Some(0x1099 | 0x11099))
        || item["entityUpdateStateRaw"] != 0
        || clock["phase"] != 0
        || clock["anchorModeRaw"] != 0
        || clock["playerIndexRaw"].as_u64() != Some(w.player as u64)
    {
        return None;
    }
    let first_down = usize::try_from(clock["remaining"].as_u64()?)
        .ok()?
        .checked_add(2)?;
    let duration = w.horizon.checked_sub(w.input_delay)? / w.step * w.step;
    let depth = -item["pos"]["y"].as_f64()? / 4096.;
    let body = Body::player(w.me, w.form);
    if !body.known
        || first_down > duration
        || touches(w, &old.points, body, depth, first_down, 0.) != Some(true)
    {
        return None;
    }
    let mut best: Option<(Carry, Candidate, Assessment)> = None;
    for dir in [-1, 1] {
        let (mut plan, mut score) = running(w, base, dir, duration);
        let anchor = score.points.get(first_down - 2)?.state;
        let (center_x, center_y) = body.center(anchor);
        let overlaps_at_activation = wrap(center_x, anchor.x + 1.).abs() < body.hw + 7.
            && (center_y - (depth - 5.)).abs() < body.hh + 6.;
        if unsafe_handoff(w, base, old, &score, duration)
            || overlaps_at_activation
            || touches(w, &score.points, body, depth, first_down, 1.) != Some(false)
            || score.components["unsupported_descent_penalty"].as_f64()?
                > old.components["unsupported_descent_penalty"].as_f64()?
            || best
                .as_ref()
                .is_some_and(|(_, _, current)| score.score <= current.score)
        {
            continue;
        }
        let next = score.points.get(w.step - 1)?.state;
        let guid = item["actorGuid"].as_u64()?;
        plan.reason = "Clear the observed coin Mini's column through its descent".into();
        score.components["coin_mini_display"] = serde_json::json!({
            "guid": guid, "first_down": first_down, "run": duration, "direction": dir
        });
        best = Some((
            Carry {
                guid,
                dir,
                end: w.frame + duration as i64,
                expected: (next.x, next.depth),
                scoreline: (w.stars, w.other_stars),
            },
            plan,
            score,
        ));
    }
    best
}
