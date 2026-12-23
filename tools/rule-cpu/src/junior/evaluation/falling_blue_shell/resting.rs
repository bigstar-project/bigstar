use super::*;

pub(super) mod descent;

struct RestingShell {
    guid: u64,
    x: f64,
    depth: f64,
}

impl RestingShell {
    fn observe(w: &World<'_>, item: &Value) -> Option<Self> {
        Self::within(w, item, 72.)
    }

    fn within(w: &World<'_>, item: &Value, vertical: f64) -> Option<Self> {
        if item["objectId"] != 31
            || item["itemKindRaw"] != 8
            || !matches!(item["settings"].as_i64(), Some(0x108b | 0x1108b))
            || item["state"] != 1
            || item["entityUpdateStateRaw"] != 0
            || item["itemBehaviorFunctionRaw"] != 0x020d3cbc
            || item["itemBehaviorStepRaw"] != 1
            || item["vel"]["x"] != 0
            || item["vel"]["y"] != 0
        {
            return None;
        }
        let x = item["pos"]["x"].as_f64()? / 4096.;
        let depth = -item["pos"]["y"].as_f64()? / 4096.;
        let guid = item["actorGuid"].as_u64()?;
        (wrap(x, w.motion.x).abs() <= 96.
            && (depth - w.motion.depth).abs() <= vertical
            && known_tile(w, x, depth + 1.) == Some(true)
            && known_tile(w, x, depth - 1.) == Some(false))
        .then_some(Self { guid, x, depth })
    }

    fn touches(&self, body: Body, point: &Point, margin: f64) -> bool {
        // The ordinary object31 rectangle provides a potential pickup region.
        // Actual acquisition is checked separately in the native game.
        touches_blue_shell(body, point.state, self.x, self.depth, margin)
    }

    fn lands_beyond(&self, body: Body, dir: f64, score: &Assessment) -> bool {
        score
            .points
            .iter()
            .any(|p| p.state.grounded && wrap(p.state.x, self.x) * dir > body.hw + 9.)
    }
}

pub(crate) fn touches_post_shell(w: &World<'_>, path: &[Point]) -> bool {
    let body = Body::player(w.me, w.form);
    array(&w.decision["observation"]["entities"])
        .iter()
        .filter_map(|e| RestingShell::within(w, e, 144.))
        .any(|s| path.iter().any(|p| s.touches(body, p, 1.)))
}

fn safe_route(
    w: &World<'_>,
    goal: &crate::junior::types::Goal,
    old: &Assessment,
    score: &Assessment,
    body: Body,
    shells: &[RestingShell],
) -> bool {
    let keep_pickup = matches!(goal.kind, GoalKind::NaturalStar | GoalKind::DroppedStar)
        && potential_pickup_frame(w, goal, &old.points).is_some();
    !score.immediate_danger
        && score.components["risk_penalty"]
            .as_f64()
            .zip(old.components["risk_penalty"].as_f64())
            .is_some_and(|(new, base)| new <= base)
        && (!keep_pickup || potential_pickup_frame(w, goal, &score.points).is_some())
        && !shells
            .iter()
            .any(|s| score.points.iter().any(|p| s.touches(body, p, 1.)))
}

fn nearby(w: &World<'_>) -> Vec<RestingShell> {
    array(&w.decision["observation"]["entities"])
        .iter()
        .filter_map(|e| RestingShell::observe(w, e))
        .collect()
}

pub(crate) fn obstructs_spare_flower(w: &World<'_>, flower: &Value) -> bool {
    if w.form != 2
        || w.raw["requestedPowerupRaw"] != 2
        || flower["objectId"] != 31
        || flower["itemKindRaw"] != 1
        || flower["state"] != 1
        || flower["itemBehaviorFunctionRaw"] != 0x020d3cbc
        || flower["itemBehaviorStepRaw"] != 1
        || flower["entityUpdateStateRaw"] != 0
        || flower["vel"]["x"] != 0
        || flower["vel"]["y"] != 0
    {
        return false;
    }
    let (Some(x), Some(y)) = (flower["pos"]["x"].as_f64(), flower["pos"]["y"].as_f64()) else {
        return false;
    };
    let flower_x = x / 4096.;
    let dir = wrap(flower_x, w.motion.x).signum();
    // Both items are resting at the same foot height. The shell is approached
    // first and its observed center overlaps the flower's approach corridor.
    nearby(w).iter().any(|shell| {
        (shell.depth + y / 4096.).abs() <= 1.
            && (0. ..=7.).contains(&(wrap(flower_x, shell.x) * dir))
            && wrap(shell.x, w.motion.x) * dir > 0.
    })
}

pub(crate) fn resume(
    w: &World<'_>,
    base: &Candidate,
    old: &Assessment,
    previous: &(i64, Candidate),
) -> Option<(Candidate, Assessment)> {
    let id = previous.1.id.trim_start_matches("continue:");

    let guid = id
        .strip_prefix("clear_resting_shell:")?
        .parse::<u64>()
        .ok()?;
    if w.frame - previous.0 != w.step as i64 || previous.1.inputs.len() < 2 * w.step {
        return None;
    }
    let body = fire_body(w)?;
    let shells = nearby(w);
    let shell = shells.iter().find(|s| s.guid == guid)?;
    let dir = match previous.1.inputs[0] & 48 {
        16 => 1.,
        32 => -1.,
        _ => return None,
    };
    if w.motion.grounded && wrap(w.motion.x, shell.x) * dir > body.hw + 9. {
        return None;
    }
    // Keep the originally evaluated horizontal route through the crossing.
    // A moving retreat waypoint can reverse sides on the very next decision.
    let mut plan = base.clone();
    plan.id = id.to_owned();
    plan.inputs = previous.1.inputs[w.step..].to_vec();
    plan.reason = "Finish crossing the same visible shell on the newly checked route".into();
    let score = evaluate(w, &plan);
    (shell.lands_beyond(body, dir, &score) && safe_route(w, &plan.goal, old, &score, body, &shells))
        .then_some((plan, score))
}

pub(super) fn cross(
    w: &World<'_>,
    base: &Candidate,
    old: &Assessment,
    body: Body,
) -> Option<(Candidate, Assessment)> {
    let held = *base.inputs.first()?;
    let dir = match held & 48 {
        16 => 1.,
        32 => -1.,
        _ => return None,
    };
    if held & !(3 | 48 | 2048) != 0
        || w.motion.vx * dir <= 0.
        || (!w.motion.grounded && (w.previous & 3 == 0 || w.motion.vy <= 0.))
    {
        return None;
    }
    let shells = nearby(w);
    let shell = shells.iter().find(|s| {
        wrap(s.x, w.motion.x) * dir >= 0.
            && old.points.iter().take(24).any(|p| s.touches(body, p, 0.))
    })?;
    for hold in [w.step, w.step * 2, w.step * 3, w.step * 4] {
        let mut plan = base.clone();
        for m in plan.inputs.iter_mut().take(hold) {
            *m |= 2;
        }
        if plan.inputs == base.inputs {
            continue;
        }
        plan.id = format!("clear_resting_shell:{}", shell.guid);
        plan.reason =
            "Cross the visible shell and land beyond its pickup area while retaining Fire".into();
        let score = evaluate(w, &plan);
        if !shell.lands_beyond(body, dir, &score)
            || !safe_route(w, &plan.goal, old, &score, body, &shells)
        {
            continue;
        }
        return Some((plan, score));
    }

    None
}
