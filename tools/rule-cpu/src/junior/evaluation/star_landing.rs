//! Brake before collecting a high natural star when a returning brick obstructs the lower exit.
use super::{geometry::Body, known_tile, ordinary_state, pickup, trailing_shot};
use crate::junior::types::{Assessment, Candidate, GoalKind, World};
use crate::junior::{
    navigation::GrassNavigator,
    observation::{buttons, flag, terrain_cell, wrap},
    physics::Point,
};
use std::sync::LazyLock;

// The live navigator includes broken tiles. Consult the original map only for
// ordinary brick cells observed to reappear after a natural star is taken.
static GRASS: LazyLock<GrassNavigator> = LazyLock::new(GrassNavigator::default);

fn returning_side(w: &World<'_>, points: &[Point], after: usize) -> Option<usize> {
    for (i, p) in points.iter().enumerate().skip(after) {
        let s = p.state;
        let x = s.x + if s.vx > 0. { 8. } else { -9. };
        for h in [4., if w.form == 0 { 11. } else { 19. }] {
            let y = s.depth - h;
            let key = (
                ((x / 16.).floor() as i64).rem_euclid(64),
                (y / 16.).floor() as i64,
            );
            if GRASS.mask(key) == Some(0x8011)
                && w.navigator.mask(key) == Some(0)
                && terrain_cell(w.me, wrap(x, w.motion.x), y - w.motion.depth) == Some(0)
            {
                return Some(i + 1);
            }
        }
    }
    None
}

fn pickup_frame(w: &World<'_>, plan: &Candidate, body: Body, points: &[Point]) -> Option<usize> {
    let g = &plan.goal;
    let s = pickup::shape(w, g);
    if s.source != pickup::NATURAL_STAR_RECT {
        return None;
    }
    let inside = |p: &Point| {
        let (x, y) = body.center(p.state);
        wrap(x, g.x + s.cx).abs() < body.hw + s.hw && (y - g.depth + s.cy).abs() < body.hh + s.hh
    };
    points
        .windows(2)
        .position(|v| inside(&v[0]) && inside(&v[1]))
        .map(|i| i + 1)
}

fn on_block(w: &World<'_>, plan: &Candidate, p: &Point) -> bool {
    let s = p.state;
    s.grounded
        && wrap(s.x, plan.goal.x).abs() <= 36.
        && (s.depth - plan.goal.depth).abs() <= 24.
        && known_tile(w, s.x, s.depth + 1.) == Some(true)
}

pub(crate) fn choose(
    w: &World<'_>,
    base: &Candidate,
    old: &Assessment,
) -> Option<(Candidate, Assessment)> {
    if w.step != 6
        || w.stars >= 9
        || w.motion.grounded
        || w.motion.vx.abs() < 1.
        || !ordinary_state(w)
        || flag(&w.me["visual"]["starInvincible"])
        || w.raw["transitioningRaw"] != 0
        || base.goal.kind != GoalKind::NaturalStar
        || base.goal.vx != 0.
        || base.goal.vy != 0.
        || !flag(&w.decision["observation"]["targets"]["bigStarActor"]["found"])
        || *base.inputs.first()? & !(48 | 3 | 2048) != 0
        || !flag(&w.other["found"])
        || flag(&w.other["dead"])
    {
        return None;
    }
    let dir = w.motion.vx.signum();
    if !(0. ..=108.).contains(&(dir * wrap(base.goal.x, w.motion.x))) || !trailing_shot(w, dir) {
        return None;
    }
    let body = Body::player(w.me, w.form);
    if !body.known {
        return None;
    }
    let old_pickup = pickup_frame(w, base, body, &old.points)?;
    let wall = returning_side(w, &old.points, old_pickup)?;
    if wall > 54
        || !old.points[..wall]
            .iter()
            .skip(old_pickup)
            .any(|p| p.state.depth >= base.goal.depth + 24.)
    {
        return None;
    }
    let rival_x = w.other["pos"]["x"].as_i64()? as f64 / 4096.;
    let rival_speed = (w.other["vel"]["x"].as_i64()? as f64 / 4096.).abs().max(3.);
    let mut best: Option<(usize, Candidate, Assessment)> = None;
    for ticks in [2, 3, 4, 5] {
        for cut_jump in [false, true] {
            let mut plan = base.clone();
            for (i, key) in plan.inputs.iter_mut().enumerate().take(wall) {
                *key &= !48;
                if i < ticks * w.step {
                    *key |= buttons(-(dir as i64));
                }
                if cut_jump {
                    *key &= !3;
                }
            }
            if plan.inputs[0] == base.inputs[0] {
                continue;
            }
            let mut score = super::evaluate(w, &plan);
            let Some(pick) = pickup_frame(w, &plan, body, &score.points) else {
                continue;
            };
            if pick > old_pickup + 2 * w.step
                || wrap(rival_x, base.goal.x).abs() <= 32. + rival_speed * pick as f64
            {
                continue;
            }
            let Some(settled) = score
                .points
                .windows(w.step + 1)
                .enumerate()
                .skip(pick - 1)
                .find(|(_, span)| span.iter().all(|p| on_block(w, base, p)))
                .map(|(i, _)| i + w.step + 1)
            else {
                continue;
            };
            if returning_side(w, &score.points[..settled], pick).is_some()
                || score.components["risk"]["pit_penalty"].as_f64()?
                    > old.components["risk"]["pit_penalty"].as_f64()?
                || score.components["risk"]["opponent"]["penalty"].as_f64()?
                    > old.components["risk"]["opponent"]["penalty"].as_f64()?
                || score.components["risk"]["entities"]
                    .as_array()?
                    .iter()
                    .any(|e| e["category"] != "player_fireball")
                || best
                    .as_ref()
                    .is_some_and(|(earliest, _, _)| *earliest <= pick)
            {
                continue;
            }
            plan.id = format!("{}:brake_for_star_platform", base.id);
            plan.reason =
                "Collect the same natural star with room to land above the trailing shot".into();
            score.components["star_landing"] = serde_json::json!({"old_pickup":old_pickup,"brick_after_pickup":wall,"pickup":pick,"supported_through":settled});
            best = Some((pick, plan, score));
        }
    }
    best.map(|(_, plan, score)| (plan, score))
}

pub(crate) struct Landing {
    start: i64,
    before: i64,
    form: i64,
    plan: Candidate,
    expected: Vec<Point>,
    through: usize,
}

impl Landing {
    pub(crate) fn new(w: &World<'_>, plan: &Candidate, score: &Assessment) -> Option<Self> {
        let through = score.components["star_landing"]["supported_through"].as_u64()? as usize;
        Some(Self {
            start: w.frame,
            before: w.stars,
            form: w.form,
            plan: plan.clone(),
            expected: score.points.get(..through)?.to_vec(),
            through,
        })
    }

    pub(crate) fn next(
        &self,
        w: &World<'_>,
        current: &Assessment,
    ) -> Option<(Candidate, Assessment)> {
        let elapsed = usize::try_from(w.frame - self.start).ok()?;
        if elapsed == 0
            || !elapsed.is_multiple_of(w.step)
            || elapsed >= self.through
            || elapsed >= self.plan.inputs.len()
            || !ordinary_state(w)
            || w.form != self.form
            || w.raw["transitioningRaw"] != 0
            || w.raw["controlStateRaw"] != 0
            || !(self.before..=self.before + 1).contains(&w.stars)
        {
            return None;
        }
        let expected = self.expected[elapsed - 1].state;
        if wrap(expected.x, w.motion.x).abs() > 2.
            || (expected.depth - w.motion.depth).abs() > 2.
            || expected.grounded != w.motion.grounded
        {
            return None;
        }
        let star = &w.decision["observation"]["targets"]["bigStarActor"];
        if w.stars == self.before {
            if !flag(&star["found"])
                || wrap(star["pos"]["x"].as_i64()? as f64 / 4096., self.plan.goal.x).abs() > 0.01
                || (-(star["pos"]["y"].as_i64()? as f64) / 4096. - self.plan.goal.depth).abs()
                    > 0.01
            {
                return None;
            }
        } else if flag(&star["found"]) {
            return None;
        }
        if !flag(&w.other["dead"])
            && wrap(w.motion.x, w.other["pos"]["x"].as_i64()? as f64 / 4096.).abs() < 48.
        {
            return None;
        }
        let mut plan = self.plan.clone();
        plan.inputs.drain(..elapsed);
        let mut score = super::evaluate(w, &plan);
        let through = (self.through - elapsed).min(w.input_delay + 2 * w.step);
        if score.points.len() < through
            || super::risk_until_handoff(w, &score.points, through)
                > super::risk_until_handoff(w, &current.points, through)
        {
            return None;
        }
        score.components["braking_to_landing"] =
            serde_json::json!({"elapsed":elapsed, "planned_through":self.through});
        Some((plan, score))
    }
}
