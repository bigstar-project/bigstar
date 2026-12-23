//! While the rival has Starman or Mega, a plan may still be useful to
//! reach a star, but approaching the rival by itself is no longer a payoff.
//! Price the time it would take a chasing rival to close the gap.
use crate::junior::candidates::position;
use crate::junior::observation::{flag, wrap};
use crate::junior::types::{Assessment, Candidate, GoalKind, World};

struct Pursuer {
    x: f64,
    vx: f64,
    width: f64,
    shield: usize,
}

impl Pursuer {
    fn observed(w: &World<'_>) -> Option<Self> {
        let mega = w.other_raw["currentPowerupRaw"] == 3 && flag(&w.other["visual"]["mega"]);
        if (!mega && w.other_raw["physicsFlagRaw"].as_u64()? & 32 == 0)
            || !flag(&w.other["found"])
            || flag(&w.other["dead"])
            || w.raw["physicsFlagRaw"].as_u64()? & 32 != 0
            || w.form == 3
            || flag(&w.me["dead"])
            || w.decision["observation"]["stage"]["id"] != 0
            || w.step != 6
        {
            return None;
        }
        let x = position(w.other)?.0;
        let vx = w.other["vel"]["x"].as_f64()? / 4096.;
        let shield = w.raw["damageCooldownRaw"].as_u64()? as usize;
        if vx.abs() > 5. || shield >= 60 || wrap(x, w.motion.x).abs() > 320. {
            return None;
        }
        Some(Self {
            x,
            vx,
            width: if mega { 30. } else { 12. },
            shield,
        })
    }

    // The first few frames use the observed velocity. Over longer periods
    // the rival can turn and run. This is a conservative positioning cost;
    // the separate 2D collision forecast still checks actual trajectories.
    fn shortage(&self, x: f64, t: usize) -> f64 {
        if t <= self.shield {
            return 0.;
        }
        let coast = t.min(12) as f64;
        let gap = (wrap(x, self.x + self.vx * coast).abs() - self.width).max(0.);
        let head_start = gap / 3. - (t as f64 - coast);
        (30. - head_start).clamp(0., 60.)
    }
}

pub(super) fn cost(w: &World<'_>, plan: &Candidate, a: &Assessment) -> Option<f64> {
    let rival = Pursuer::observed(w)?;
    let positive_attack = if plan.goal.kind == GoalKind::Attack {
        a.components["target_utility"].as_f64()?.max(0.)
    } else {
        0.
    };
    let mut peak: f64 = 0.;
    let mut total = 0.;
    for t in [12, 24, 36, 48, 60] {
        let Some(point) = a.points.get(t - 1).or_else(|| a.points.last()) else {
            continue;
        };
        let risk = rival.shortage(point.state.x, t);
        peak = peak.max(risk);
        total += risk;
    }
    let value = positive_attack + peak * 0.5 + total / 10.;
    (value > 0.).then_some(value)
}
