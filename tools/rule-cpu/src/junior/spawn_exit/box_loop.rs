//! Take the lower path, pop the question block, then jump back over the free end.
use super::pipe_direction;
use crate::junior::observation::{array, buttons, flag, wrap};
use crate::junior::{
    evaluation,
    types::{Assessment, Candidate, Goal, World},
};

#[derive(Clone, Copy)]
enum Phase {
    Hop,
    Approach,
    Strike(i64),
    Turn,
    Catch,
}

pub(super) struct Route {
    goal: Goal,
    start: i64,
    last: i64,
    dir: i64,
    edge: f64,
    phase: Phase,
}

impl Route {
    pub(super) fn after_head_contact(&self, w: &World<'_>) -> bool {
        // Observed on the exact native frame where the head touches the
        // underside (collision bit 2). The motion flag can outlive contact.
        matches!(self.phase, Phase::Strike(_) | Phase::Turn | Phase::Catch)
            && matches!(
                w.raw["physicsFlagRaw"].as_i64(),
                Some(2048 | 2050 | 2176 | 2178)
            )
            && matches!(w.raw["actionFlagRaw"].as_i64(), Some(0 | 0x100000))
            && w.raw["damageStateRaw"] == 0
            && w.raw["updateLockedRaw"] == 0
            && !flag(&w.me["dead"])
            && w.pending_inputs.len() == w.input_delay
            && w.input_delay < w.step
    }

    pub(super) fn start(w: &World<'_>, base: &Candidate) -> Option<Self> {
        let dir = pipe_direction(w, base, 0.0)?;
        Self::from_box(w, base, dir)
    }

    fn from_box(w: &World<'_>, base: &Candidate, dir: i64) -> Option<Self> {
        let top = base.goal.depth - 8.;
        let outside = (0..=5)
            .map(|i| base.goal.x + (8. + 16. * f64::from(i)) * dir as f64)
            .find(|edge| !w.navigator.occupied(*edge + dir as f64, top + 6.))?;
        let landing = outside + 14. * dir as f64;
        if !w.navigator.occupied(landing, top + 68.)
            || [4., 26., 48.]
                .iter()
                .any(|dy| w.navigator.occupied(landing, top + dy))
        {
            return None;
        }
        Some(Self {
            goal: base.goal.clone(),
            start: w.frame,
            last: w.frame,
            dir,
            edge: outside,
            phase: Phase::Hop,
        })
    }

    pub(super) fn choose(
        &mut self,
        w: &World<'_>,
        base: &Candidate,
        after_respawn: bool,
    ) -> Option<(Candidate, Assessment)> {
        let elapsed = w.frame - self.start;
        if !(0..=250).contains(&elapsed)
            || (self.last != w.frame && self.last + w.step as i64 != w.frame)
        {
            return None;
        }
        let dir = self.dir as f64;
        let run = buttons(self.dir) | 2048;
        let back = buttons(-self.dir) | 2048;
        let top = self.goal.depth - 8.;
        let to_box = wrap(self.goal.x, w.motion.x) * dir;
        let beyond = wrap(w.motion.x, self.edge) * dir;
        let speed = w.motion.vx * dir;

        if matches!(self.phase, Phase::Hop) && elapsed >= 18 {
            self.phase = Phase::Approach;
        }
        if matches!(self.phase, Phase::Approach) {
            if to_box < -4. {
                return None;
            }
            // A small runner's head reaches the underside several frames after
            // the jump, including the queued controller inputs. Aim at that x.
            let projected = speed * (w.input_delay as f64 + 7.);
            if w.motion.grounded && w.motion.depth >= top + 46. && (to_box - projected).abs() <= 8.
            {
                self.phase = Phase::Strike(w.frame);
            }
        }
        if let Phase::Strike(hit) = self.phase {
            // At respawn a faster run under the row can carry the player a
            // tile beyond the point from which the return jump reaches its top.
            // Include the queued inputs and half a decision interval in the
            // projected braking distance before waiting for the edge.
            let braking_distance = speed.max(0.) * (w.input_delay as f64 + w.step as f64 / 2.)
                + speed.max(0.).powi(2) / (2. * 0.16);
            if w.frame - hit > 12
                && (beyond >= -12. || (after_respawn && beyond + braking_distance >= 14.))
            {
                self.phase = Phase::Turn;
            }
        }
        // Reversing on the floor brakes sooner than reversing in the air.
        // Jumping with outward speed ~2.4 overshoots the row by a full tile.
        if matches!(self.phase, Phase::Turn) && beyond >= 9. && speed <= 0.4 && w.motion.grounded {
            self.phase = Phase::Catch;
        }
        let (mask, name) = match self.phase {
            Phase::Hop => (run | 2, "short_hop"),
            Phase::Approach => {
                // Bleed horizontal acceleration on the way down. The runner
                // must land with room for the upward strike before the box.
                let coasting = !w.motion.grounded
                    && elapsed >= 36
                    && to_box < 80.
                    && w.motion.depth < top + 46.
                    && speed >= 1.65;
                let brake = coasting
                    && (42. ..=64.).contains(&to_box)
                    && w.motion.depth >= top - 3.
                    && speed > 1.7;
                (
                    if brake {
                        back
                    } else if coasting {
                        2048
                    } else {
                        run
                    },
                    "under_row",
                )
            }
            Phase::Strike(hit) => (run | if w.frame - hit < 12 { 2 } else { 0 }, "hit_and_run"),
            Phase::Turn => (
                if beyond >= 9. || speed > 0.6 {
                    back
                } else {
                    run
                },
                "outside_turn",
            ),
            Phase::Catch => {
                let item = array(&w.decision["observation"]["entities"])
                    .iter()
                    .find_map(|e| {
                        if e["objectId"].as_i64() != Some(31)
                            || e["itemKindRaw"].as_i64() != Some(0)
                            || e["entityUpdateStateRaw"].as_i64() == Some(2)
                        {
                            return None;
                        }
                        let x = e["pos"]["x"].as_f64()? / 4096.;
                        let y = -e["pos"]["y"].as_f64()? / 4096.;
                        (wrap(x, self.goal.x).abs() < 100. && (y - top).abs() < 40.).then_some(x)
                    })?;
                let to_item = wrap(item, w.motion.x);
                let steer = if w.motion.depth <= top + 2. {
                    buttons(to_item.signum() as i64) | 2048
                } else {
                    back
                };
                (steer | 2, "catch_on_row")
            }
        };
        let mut alt = base.clone();
        alt.goal = self.goal.clone();
        alt.id = format!("spawn_box_{name}:{}", self.goal.id);
        alt.reason = "Pass underneath a low box row and return to the emerging mushroom".into();
        alt.inputs[..w.step].fill(mask);
        let score = evaluation::evaluate(w, &alt);
        if score.immediate_danger {
            return None;
        }
        self.last = w.frame;
        Some((alt, score))
    }
}
