//! Detect failure to travel, not how many times a particular jump was used.
//! This also catches a controller that alternates targets without jumping.
//! A re-route is allowed only toward a visible distant star with a verified
//! intervening landing. Never accelerate a wearable shell into its slide.
use super::{candidates, crossing, evaluation, self_forecast};
use crate::junior::observation::{buttons, delta, flag, wrap};
use crate::junior::types::{Assessment, Candidate, Goal, GoalKind, World};

pub(super) const ROUTE: &str = "leave_repeated_approach";
const SPAN: f64 = 64.;
const WATCH: i64 = 360;
const SHORT: usize = 90;

#[derive(Default)]
pub(super) struct State {
    track: Option<Track>,
}

struct Track {
    site: (f64, f64),
    scores: [i64; 2],
    form: i64,
    first: i64,
    last: i64,
    x: f64,
    low: f64,
    high: f64,
    turns: u16,
    direction: i64,
    try_at: i64,
}

impl State {
    fn observe(&mut self, w: &World<'_>, g: &Goal) -> bool {
        let scores = [w.stars, w.other_stars];
        let site = (g.x, g.depth);
        let dir = w.previous & 48;
        if let Some(m) = &mut self.track {
            let offset = wrap(w.motion.x, m.x);
            if m.last + 6 == w.frame
                && m.scores == scores
                && m.form == w.form
                && m.site == site
                && m.high.max(offset) - m.low.min(offset) <= SPAN
            {
                m.low = m.low.min(offset);
                m.high = m.high.max(offset);
                m.last = w.frame;
                if dir == 16 || dir == 32 {
                    if m.direction == dir ^ 48 {
                        m.turns = m.turns.saturating_add(1);
                    }
                    m.direction = dir;
                }
                return w.frame >= m.try_at && (m.turns >= 4 || w.frame - m.first >= 600);
            }
        }
        self.track = Some(Track {
            site,
            scores,
            form: w.form,
            first: w.frame,
            last: w.frame,
            x: w.motion.x,
            low: 0.,
            high: 0.,
            turns: 0,
            direction: dir,
            try_at: w.frame + WATCH,
        });
        false
    }

    pub(super) fn choose(
        &mut self,
        w: &World<'_>,
        plans: &[Candidate],
        i: usize,
        active: Option<&(i64, Candidate)>,
    ) -> Option<(Candidate, Assessment)> {
        let current = plans.get(i)?;
        let star = plans.iter().find(|p| p.goal.kind == GoalKind::NaturalStar);
        let Some(star) = star else {
            self.track = None;
            return None;
        };
        let g = &star.goal;
        let dx = wrap(g.x, w.motion.x);
        let step = active.filter(|(t, p)| {
            let owned = p.id == ROUTE;

            owned && *t + 6 == w.frame
        });
        if w.step != 6
            || w.input_delay != 2
            || w.decision["observation"]["stage"]["id"] != 0
            || !matches!(w.form, 0..=2 | 5)
            || flag(&w.me["dead"])
            || w.raw["controlStateRaw"] != 0
            || w.raw["damageStateRaw"] != 0
            || w.raw["transitioningRaw"] != 0
            || !flag(&w.other["found"])
            || flag(&w.me["visual"]["starInvincible"])
            || flag(&w.other["visual"]["starInvincible"])
            || flag(&w.other["visual"]["mega"])
            || plans.iter().any(|p| p.goal.kind == GoalKind::DroppedStar)
            || (step.is_none() && dx.abs() < 112.)
        {
            self.track = None;
            return None;
        }
        let ready = self.observe(w, g);

        let early = false;

        if step.is_none() && (!ready && !early || !w.motion.grounded || w.previous & 3 != 0) {
            return None;
        }
        if !self_forecast::enabled(w)
            || (w.form != 5 && !evaluation::ordinary_state(w))
            || w.pending_inputs.len() != 2
            || current.inputs.first()? & (128 | 1024) != 0
            || candidates::nearby_opposing_shot(w)
            || w.raw["damageCooldownRaw"] != 0
        {
            return None;
        }
        if !flag(&w.other["dead"]) {
            let (x, y) = delta(&w.other["pos"], &w.me["pos"]);
            // The rival can be close in x and still isolated on a high shelf.
            if (x.abs() < 112. && w.other_raw["currentPowerupRaw"] == 2)
                || (x.abs() < 52. && y.abs() < 72.)
            {
                return None;
            }
        }
        if let Some((_, old)) = step {
            if old.goal.id != g.id
                || old.inputs.len() <= w.step
                || old.inputs[w.step - 1] != w.previous
            {
                return None;
            }
            let mut rest = old.clone();
            rest.inputs.drain(..w.step);
            return crossing::evaluate(w, rest);
        }

        // If a proposed line cannot be certified, try at another phase of
        // the loop. Do not run a full search every six updates.
        self.track.as_mut()?.try_at = w.frame + 42;
        let first = if w.form != 5 {
            crossing::search(w, g, ROUTE)
        } else {
            None
        };
        let (mut plan, score) = first.or_else(|| open_lane(w, g, dx))?;
        plan.id = ROUTE.into();
        self.track = None;
        Some((plan, score))
    }
}

// An upper bound on both axes can intersect a player standing over a
// different lane long before the two can actually meet. Keep nominal
// contact and every independently scored hazard. Only relax delayed
// overlap on an intervention route; the underlying score stays intact.
pub(super) fn distant_reach(w: &World<'_>, plan: &Candidate, s: &Assessment) -> bool {
    let r = &s.components["risk"]["opponent"];
    if plan.id != ROUTE
        || !r["nominal_contact_frame"].is_null()
        || !r["reachability_frame"].as_u64().is_some_and(|t| t >= 14)
        || !r["penalty"]
            .as_f64()
            .is_some_and(|v| v <= 12. && Some(v) == s.components["risk_penalty"].as_f64())
    {
        return false;
    }
    let (dx, dy) = delta(&w.other["pos"], &w.me["pos"]);
    let dir = wrap(plan.goal.x, w.motion.x).signum();
    // At the edge of the reach envelope a single small turn by the other
    // player can make an otherwise identical landing alternate safe/unsafe.
    // Only relax the soft future-contact estimate on these stalled routes.

    // A losing, upright shell can otherwise alternate between walking
    // forward and backing away from an unarmed opponent for the entire
    // match. Check all of the committed input plus 3f before another
    // command; a future approach can be reevaluated before committing.

    matches!(w.other_raw["currentPowerupRaw"].as_i64(), Some(0 | 1 | 5))
        && (w.other_raw["currentPowerupRaw"] != 5 || w.other["visual"]["shellState"] == 0)
        && flag(&w.other["contact"]["ground"])
        && w.other["vel"]["x"]
            .as_i64()
            .is_some_and(|v| v.abs() <= 4096)
        && dx * dir <= -56.
        && dy >= 48.
        && s.points
            .iter()
            .take(w.input_delay + w.step + 3)
            .enumerate()
            .all(|(t, p)| {
                let past = dir * (wrap(p.state.x, w.motion.x) - dx);
                past >= 20. + 4. * (t + 1) as f64 && past >= dx.abs() - 8.
            })
}

/// On a long open stretch, leaving the local loop is already useful. The
/// endpoint must be on solid ground with a runout, not a wall or the air.
fn open_lane(w: &World<'_>, g: &Goal, dx: f64) -> Option<(Candidate, Assessment)> {
    let dir = dx.signum();
    let walk = buttons(dir as i64);
    let speed = if w.form == 5 { walk } else { walk | 2048 };
    let mut best = vec![];
    // A bare directional input is a deliberate option even if a normal
    // approach is usually faster with run held.
    for back in [0, 12] {
        for (delay, hold) in [
            (0, 0),
            (0, 18),
            (0, 30),
            (12, 18),
            (12, 30),
            (24, 30),
            (36, 30),
            (48, 30),
        ] {
            if back != 0 && hold == 0 {
                continue;
            }
            let mut masks = vec![speed; SHORT];
            masks[..back].fill(speed ^ 48);
            masks[back + delay..back + delay + hold].fill(speed | 2);
            let mut applied = w.pending_inputs.clone();
            applied.extend_from_slice(&masks);
            let (path, _) = self_forecast::forecast(w, &applied);
            if hold != 0 && !path.get(2 + back + delay).is_some_and(|p| p.launch) {
                continue;
            }
            for n in (30..=SHORT).step_by(6) {
                let Some(points) = path.get(..n + 2) else {
                    break;
                };
                let last = points[n + 1].state;
                let progress = dir * wrap(last.x, w.motion.x);
                if progress < 50.
                    || progress > dx.abs() - 12.
                    || last.vx * dir < 0.5
                    || !points[n - 4..].iter().all(|p| p.state.grounded)
                    || ![-6., 6., 14.].into_iter().all(|d| {
                        evaluation::known_tile(w, last.x + dir * d, last.depth + 1.) == Some(true)
                    })
                {
                    continue;
                }
                let land = points[n - 2].state;

                let rank = (progress + 0.65 * (w.motion.depth - last.depth) - 0.45 * n as f64)
                    .round() as i32;
                best.push((rank, masks[..n].to_vec(), (land.x, land.depth)));
                break;
            }
        }
    }
    best.sort_by_key(|v| std::cmp::Reverse(v.0));
    best.into_iter().take(4).find_map(|(_, inputs, end)| {
        let mut goal = g.clone();
        goal.waypoint = Some(end);
        goal.waypoint_jump = false;
        crossing::evaluate(
            w,
            Candidate {
                id: ROUTE.into(),
                goal,
                inputs,
                reason: "Leave a repeated approach along a known surface".into(),
            },
        )
    })
}
