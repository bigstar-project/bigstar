//! Clear the single raised block between the starting pipe and the first equipment row.
use crate::junior::observation::{buttons, solid, terrain_cell, wrap};
use crate::junior::{
    candidates, evaluation,
    self_forecast::spawn_pipe,
    types::{Assessment, Candidate, GoalKind, World},
};

mod box_loop;

#[derive(Default)]
pub(crate) struct State {
    used: bool,

    last_dead: Option<i64>,
    flight: Option<Flight>,

    loop_route: Option<box_loop::Route>,
}

struct Flight {
    start: i64,
    last: i64,
    direction: i64,
    box_id: String,
}

fn pipe_direction(w: &World<'_>, base: &Candidate, min_speed: f64) -> Option<i64> {
    let dx = wrap(base.goal.x, w.motion.x);
    let dir = dx.signum();
    if base.goal.kind != GoalKind::Box
        || w.previous & 2 != 0
        || !w.motion.grounded
        || !(72.0..=136.0).contains(&dx.abs())
        || !(min_speed..=1.75).contains(&(w.motion.vx * dir))
        || !spawn_pipe::registered(w)
            .iter()
            .any(|p| p.supports(w.motion.x, w.motion.depth, w.input_delay))
    {
        return None;
    }
    // A low solid obstacle interrupts horizontal travel. Check overhead and
    // landing-side terrain before committing a jump from the moving collider.
    let obstacle = (16..=38)
        .step_by(2)
        .map(f64::from)
        .find(|d| solid(terrain_cell(w.me, dir * d, -4.0)))?;
    if solid(terrain_cell(w.me, dir * obstacle, -21.0))
        || !(16..=48)
            .step_by(16)
            .any(|d| solid(terrain_cell(w.me, dir * (obstacle + f64::from(d)), 51.0)))
    {
        return None;
    }
    Some(dir as i64)
}

fn start(w: &World<'_>, base: &Candidate) -> Option<Flight> {
    Some(Flight {
        start: w.frame,
        last: w.frame,
        direction: pipe_direction(w, base, 0.45)?,
        box_id: base.goal.id.clone(),
    })
}

// Racing through an opponent toward a star they start much closer to
// can strand us between the pipes. Take the clear equipment lane instead.

impl State {
    pub(crate) fn recently_respawned(&self, frame: i64) -> bool {
        self.last_dead
            .is_some_and(|last| (0..=180).contains(&(frame - last)))
    }

    pub(crate) fn observe_death(&mut self, frame: i64) {
        *self = Self {
            last_dead: Some(frame),
            ..Self::default()
        };
    }

    pub(crate) fn choose(
        &mut self,
        w: &World<'_>,
        plans: &[Candidate],
        index: usize,
    ) -> Option<(Candidate, Assessment)> {
        let pending = self.flight.take();

        let ordinary = evaluation::ordinary_state(w);
        let may_start = w.frame <= 180;

        let (may_start, ordinary) = {
            let recent_death = self.recently_respawned(w.frame);
            // During the first controllable frames after the pipe, bit 0
            // persists for the remaining damage cooldown, including in flight.
            let respawn_motion = recent_death
                && w.raw["transitioningRaw"] == 0
                && w.raw["damageCooldownRaw"].as_i64().is_some_and(|v| v > 0)
                && w.raw["updateLockedRaw"] == 0
                && w.raw["damageStateRaw"] == 0
                && matches!(w.raw["physicsFlagRaw"].as_i64(), Some(1 | 3 | 129 | 131))
                && matches!(w.raw["actionFlagRaw"].as_i64(), Some(0 | 0x100000))
                && w.pending_inputs.len() == w.input_delay
                && w.input_delay < w.step;
            (may_start || recent_death, ordinary || respawn_motion)
        };

        let ordinary = ordinary
            || self
                .loop_route
                .as_ref()
                .is_some_and(|route| route.after_head_contact(w));
        if w.form != 0
            || w.stars != 0
            || !ordinary
            || w.raw["transitioningRaw"] != 0
            || candidates::nearby_opposing_shot(w)
        {
            {
                self.loop_route = None;
            }
            return None;
        }

        if self.loop_route.is_some() || (!self.used && may_start) {
            let base = &plans[index];

            let mut route = self
                .loop_route
                .take()
                .or_else(|| box_loop::Route::start(w, base))?;

            let after_respawn = self.last_dead.is_some();

            let (plan, score) = route.choose(w, base, after_respawn)?;
            self.used = true;
            self.loop_route = Some(route);
            return Some((plan, score));
        }
        let mut flight = match pending {
            Some(flight) if flight.last + 6 == w.frame => flight,
            None if !self.used && may_start => start(w, &plans[index])?,
            _ => return None,
        };
        let elapsed = w.frame - flight.start;
        let goal = plans.iter().find(|p| p.goal.id == flight.box_id)?;
        let remaining = wrap(goal.goal.x, w.motion.x) * flight.direction as f64;
        let landed = elapsed >= 12 && w.motion.grounded;
        let on_row = false;
        if (on_row && elapsed > 120) || (!on_row && (elapsed > 54 || landed || remaining < 28.0)) {
            return None;
        }
        let mut alternative = goal.clone();
        let held = if on_row {
            align_on_top(
                remaining,
                w.motion.vx * flight.direction as f64,
                flight.direction,
                w.input_delay,
            )
        } else {
            buttons(flight.direction) | 2048 | if elapsed < 30 { 2 } else { 0 }
        };
        alternative.inputs[..w.step].fill(held);
        alternative.id = format!("spawn_pipe_leap:{}", goal.goal.id);
        alternative.reason =
            "Jump over the low block from the starting pipe toward the equipment row".into();
        let assessment = evaluation::evaluate(w, &alternative);
        if assessment.immediate_danger {
            return None;
        }

        flight.last = w.frame;
        self.flight = Some(flight);
        self.used = true;
        Some((alternative, assessment))
    }
}

fn align_on_top(remaining: f64, speed: f64, direction: i64, delay: usize) -> i64 {
    if remaining.abs() < 6.5 && speed.abs() <= 0.55 {
        return 0;
    }
    let approaching = speed * remaining.signum();
    let brake_distance = approaching * (delay as f64 + 3.) + approaching.powi(2) / (2. * 0.18);
    if approaching > 0.55 && remaining.abs() <= brake_distance + 3. {
        return buttons(-speed.signum() as i64 * direction);
    }
    buttons(remaining.signum() as i64 * direction) | 2048
}
