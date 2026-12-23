//! Reconsider a grounded dash after a full forecast horizon with no real progress.
use crate::junior::observation::{buttons, flag, wrap};
use crate::junior::{
    candidates, evaluation,
    types::{Assessment, Candidate, Goal, GoalKind, World},
};

#[derive(Clone, Copy, PartialEq)]
struct Edge {
    start: (f64, f64),
    top: (f64, f64),
    star: (f64, f64),
}

impl Edge {
    fn blocked(w: &World<'_>, base: &Candidate) -> Option<Self> {
        let g = &base.goal;
        let target = g.waypoint?;
        let dx = wrap(target.0, w.motion.x);
        let dir = buttons(dx.signum() as i64);
        let contact = &w.me["contact"];
        if g.kind != GoalKind::NaturalStar
            || g.vx != 0.
            || g.vy != 0.
            || !(8. ..=64.).contains(&dx.abs())
            || !w.motion.grounded
            || w.motion.vx.abs() > 0.125
            || !flag(&contact["tileGround"])
            || !flag(&contact["pushWall"])
            || !flag(&contact[if dx < 0. { "wallLeft" } else { "wallRight" }])
            || w.previous & 51 != dir
            || base.inputs.first()? & 51 != dir
        {
            return None;
        }
        let wall_x = w.motion.x + if dx < 0. { -9. } else { 8. };
        let side = ((wall_x / 16.).floor() as i64).rem_euclid(64);
        let row = ((w.motion.depth - 4.) / 16.).floor() as i64;
        if w.navigator.mask((side, row)) != Some(0xd009) {
            return None;
        }
        // After a block is destroyed the graph may put the star and the
        // player at the same depth, with the remaining column in between.
        let top = if g.waypoint_jump && (16. ..=64.).contains(&(w.motion.depth - target.1)) {
            target
        } else if !g.waypoint_jump && target == (g.x, g.depth) && w.motion.depth == target.1 {
            let r = (0..4).map(|i| row - i).find(|&r| {
                w.navigator.mask((side, r)) == Some(0xd009)
                    && w.navigator.mask((side, r - 1)) == Some(0)
                    && w.navigator.mask((side, r - 2)) == Some(0)
            })?;
            (side as f64 * 16. + 8., r as f64 * 16.)
        } else {
            return None;
        };
        Some(Self {
            start: (w.motion.x, w.motion.depth),
            top,
            star: (g.x, g.depth),
        })
    }

    fn directed_progress(&self, x: f64) -> f64 {
        wrap(x, self.start.0) * wrap(self.top.0, self.start.0).signum()
    }

    fn approach(
        &self,
        w: &World<'_>,
        goal: &Goal,
        remaining_jump: usize,
        old: &Assessment,
    ) -> Option<(usize, Candidate, Assessment)> {
        let run = buttons(wrap(self.top.0, self.start.0).signum() as i64) | 2048;
        let mut plan = Candidate {
            id: format!("climb_star_waypoint:first_step:stalled:{}", goal.id),
            goal: goal.clone(),
            inputs: vec![run; w.horizon],
            reason: "Finish a verified upper landing after a grounded dash made no progress".into(),
        };
        plan.goal.waypoint = Some(self.top);
        plan.inputs[..remaining_jump.min(w.horizon)].fill(run | 2);
        let mut score = evaluation::evaluate(w, &plan);
        let land = score
            .points
            .windows(2)
            .position(|p| !p[0].state.grounded && p[1].state.grounded)?
            + 1;
        // The near foot touches before the centre crosses onto a tall step.
        // Count stable grounded steps only once the centre is over the block.
        let handoff = {
            land + score
                .points
                .get(land..land + w.step)?
                .iter()
                .take_while(|p| p.state.grounded && p.state.depth == self.top.1)
                .position(|p| self.directed_progress(p.state.x) >= 8.)?
        };
        let end = handoff + w.step;
        let stable = score.points.get(handoff..end)?;
        if !stable.iter().all(|p| {
            p.state.grounded
                && p.state.depth <= self.start.1 - 16.
                && self.directed_progress(p.state.x) >= 8.
                && w.navigator.occupied(p.state.x, p.state.depth + 1.)
        }) || score.points[..=land]
            .iter()
            .any(|p| p.contact == Some("ceiling"))
            || score.immediate_danger
            || old.points.len() < end
            || evaluation::risk_until_handoff(w, &score.points, end)
                > evaluation::risk_until_handoff(w, &old.points, end)
        {
            return None;
        }
        let landing = score.points[land].state;
        score.components["stalled_stair_landing"] = serde_json::json!({
            "after":land+1,"position":[landing.x,landing.depth],"root":self.start,
        });
        Some((land, plan, score))
    }
}

#[derive(Default)]
pub(super) struct State {
    pushing: Option<(Edge, i64, i64)>,
    climbing: Option<(Edge, i64, i64, i64)>,
}

impl State {
    pub(super) fn choose(
        &mut self,
        w: &World<'_>,
        plans: &[Candidate],
        base: &Candidate,
        old: &Assessment,
    ) -> Option<(Candidate, Assessment)> {
        let pushing = self.pushing.take();
        let climbing = self.climbing.take();
        let ready = evaluation::ordinary_state(w);

        let ready = ready
            || crate::junior::self_forecast::grounded_after_bump(w)
            || (climbing.is_some()
                && !w.motion.grounded
                && matches!(w.form, 1 | 2)
                && crate::junior::self_forecast::enabled(w));
        if w.step != 6 || !ready {
            return None;
        }
        // A stream of shots below a ledge must not reset the record of
        // standing still. Wait for a gap before actually taking off.
        let shot = candidates::nearby_opposing_shot(w);
        if shot && (!w.motion.grounded) {
            return None;
        }
        if let Some((edge, jump_end, expires, last)) = climbing {
            if !w.motion.grounded && w.frame == last + w.step as i64 && w.frame < expires {
                let goal = &plans
                    .iter()
                    .find(|c| {
                        c.goal.kind == GoalKind::NaturalStar
                            && (c.goal.x, c.goal.depth) == edge.star
                    })?
                    .goal;
                if old.tactical_score > 0 && w.other_stars > 0 && base.goal.kind == GoalKind::Attack
                {
                    return None;
                }
                let (_, plan, score) =
                    edge.approach(w, goal, (jump_end - w.frame).max(0) as usize, old)?;
                self.climbing = Some((edge, jump_end, expires, w.frame));
                return Some((plan, score));
            }
        }
        let edge = Edge::blocked(w, base)?;
        let since = pushing
            .filter(|(old, _, last)| *old == edge && *last + w.step as i64 == w.frame)
            .map_or(w.frame, |(_, since, _)| since);
        self.pushing = Some((edge, since, w.frame));
        if shot || w.frame - since < w.horizon as i64 || w.pending_inputs.iter().any(|k| k & 3 != 0)
        {
            return None;
        }
        let (land, hold, plan, score) = [w.step, 3 * w.step, 5 * w.step]
            .into_iter()
            .filter_map(|hold| {
                let (land, plan, score) = edge.approach(w, &base.goal, hold, old)?;
                Some((land, hold, plan, score))
            })
            .min_by_key(|(land, hold, _, _)| (*land, *hold))?;
        self.climbing = Some((
            edge,
            w.frame + hold as i64,
            w.frame + (land + w.step) as i64,
            w.frame,
        ));
        self.pushing = None;
        Some((plan, score))
    }
}
