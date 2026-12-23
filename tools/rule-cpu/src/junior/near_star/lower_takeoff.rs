//! Leave a repeatedly visited platform when the floor below offers a jump through the star.
use super::*;
use crate::junior::physics::{Motion, Point};
use crate::junior::self_forecast;

pub(super) struct Approach {
    start: i64,

    held: i64,
    expected: Vec<Motion>,
}

fn on_floor(w: &World<'_>, p: &Point) -> bool {
    p.state.grounded
        && [-5., 0., 5.]
            .into_iter()
            .all(|offset| w.navigator.occupied(p.state.x + offset, p.state.depth + 1.))
}

impl Approach {
    pub(super) fn find(w: &World<'_>, star: &Goal) -> Option<Self> {
        if star.vx != 0.
            || star.vy != 0.
            || (star.depth - w.motion.depth).abs() > 16.
            || !matches!(
                self_forecast::model(w),
                "ordinary_rising_side_v1" | "ordinary_with_wall_contact_timers"
            )
        {
            return None;
        }
        let dir = wrap(star.x, w.motion.x).signum() as i64;
        let dash = 2048 | buttons(dir);
        let mut applied = w.pending_inputs.clone();
        applied.resize(w.horizon, dash);
        let (walk, _) = self_forecast::forecast(w, &applied);
        let edge = walk.iter().position(|p| !p.state.grounded)?;
        let landing = edge + walk[edge..].iter().position(|p| on_floor(w, p))?;
        let lower = &walk[landing].state;
        if lower.depth < w.motion.depth + 16.
            || walk[..=landing]
                .iter()
                .any(|p| p.contact == Some("ceiling"))
            || wrap(star.x, lower.x).abs() >= wrap(star.x, w.motion.x).abs()
        {
            return None;
        }
        // The lower ground must actually give us a viable takeoff. Preserve
        // the queued input and round the button press to a submission frame.
        let jump =
            (landing + 1).saturating_sub(w.input_delay).div_ceil(w.step) * w.step + w.input_delay;
        if jump > applied.len() {
            return None;
        }
        // Inertia can carry the player past the star even when turning on the
        // takeoff frame. Also try braking in the final decisions of the fall.
        let steering = [
            (dir, 0),
            (0, 0),
            (-dir, 0),
            (-dir, w.step),
            (-dir, 2 * w.step),
            (-dir, 3 * w.step),
            (-dir, 4 * w.step),
            (-dir, 5 * w.step),
        ];

        let count = { 5 };
        for &(direction, brake) in &steering[..count] {
            let mut inputs = applied[..jump.saturating_sub(brake).max(w.input_delay)].to_vec();
            let side = 2048 | buttons(direction);
            inputs.resize(jump, side);
            inputs.resize(jump + 30, side | 2);
            inputs.resize(jump + 84, side);
            let (path, _) = self_forecast::forecast(w, &inputs);
            if !path.get(jump).is_some_and(|p| p.launch) {
                continue;
            }
            let Some(touch) = evaluation::potential_pickup_frame(w, star, &path) else {
                continue;
            };

            if evaluation::rival_can_contest_lower_takeoff(w, star, touch) {
                continue;
            }
            if touch <= jump
                || path[jump..touch]
                    .iter()
                    .any(|p| p.contact == Some("ceiling"))
            {
                continue;
            }
            let Some(_landing_after_touch) = path[touch..]
                .windows(w.step)
                .position(|span| span.iter().all(|p| on_floor(w, p)))
            else {
                continue;
            };
            // Commit only through the walk off the ledge, while both feet
            // clear its lip. Leave the jump timing to the next live decisions.

            let clear = edge
                + walk[edge..=landing].iter().position(|p| {
                    [0., -7. * dir as f64]
                        .into_iter()
                        .all(|dx| !w.navigator.occupied(p.state.x + dx, w.motion.depth + 1.))
                        && p.state.depth >= w.motion.depth + 8.
                })?;

            return Some(Self {
                start: w.frame,
                held: dash,
                expected: walk[..=clear].iter().map(|p| p.state).collect(),
            });
        }

        None
    }

    pub(super) fn command(&self, w: &World<'_>, star: &Goal) -> Option<(Candidate, Assessment)> {
        let elapsed = usize::try_from(w.frame - self.start).ok()?;
        if elapsed >= self.expected.len() {
            return None;
        }
        if elapsed > 0 {
            let expected = self.expected[elapsed - 1];
            if wrap(expected.x, w.motion.x).abs() > 2.
                || (expected.depth - w.motion.depth).abs() > 2.
            {
                return None;
            }
        }

        let (plan, score) = {
            let (mut plan, score) = advance(w, star, self.held);
            plan.id = format!("approach_lower_takeoff:{}", star.id);
            plan.reason =
                "Leave the platform for a reachable lower takeoff through the star".into();
            (plan, score)
        };
        if score.immediate_danger
            || score.components["risk"]["entities"]
                .as_array()?
                .iter()
                .any(|e| e["penalty"].as_f64().unwrap_or(1.) > 0.)
        {
            return None;
        }
        Some((plan, score))
    }
}
