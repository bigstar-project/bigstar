//! Stay on the bank when a jump toward a descending shooter exposes our back to the shaft.
use super::banks;
use crate::junior::observation::{buttons, flag, wrap};
use crate::junior::{
    evaluation,
    types::{Assessment, Candidate, World},
};

pub(super) fn choose(w: &World<'_>, base: &Candidate) -> Option<(Candidate, Assessment)> {
    if !w.motion.grounded
        || base.inputs[0] & 2 == 0
        || !evaluation::ordinary_state(w)
        || w.raw["transitioningRaw"] != 0
        || w.raw["damageCooldownRaw"] != 0
        || !flag(&w.other["found"])
        || flag(&w.other["dead"])
        || w.other_raw["currentPowerupRaw"] != 2
        || w.other["vel"]["y"].as_i64()? >= 0
    {
        return None;
    }
    let shot_dir = w.other_raw["facing"].as_i64()?;
    if !matches!(shot_dir, -1 | 1) || base.inputs[0] & 48 != buttons(-shot_dir) {
        return None;
    }
    let dir = shot_dir as f64;
    let x = w.other["pos"]["x"].as_f64()? / 4096.;
    let height = w.motion.depth + w.other["pos"]["y"].as_f64()? / 4096.;
    if !(24. ..=96.).contains(&(wrap(w.motion.x, x) * dir)) || !(24. ..=80.).contains(&height) {
        return None;
    }
    let (left, right) =
        (0..=2).find_map(|i| banks(w.navigator, w.motion.x + dir * f64::from(i) * 16.))?;
    let lip = if shot_dir > 0 { left } else { right };
    let distance = wrap(lip, w.motion.x) * dir;
    if !(0. ..=24.).contains(&distance) {
        return None;
    }

    let key = base.inputs[0] & !3;
    let mut run = base.clone();
    run.inputs.iter_mut().take(12).for_each(|mask| *mask = key);
    run.id = format!("run_inland_under_shooter:{}", base.goal.id);
    run.reason = "Stay below the firing line and build distance from the shaft".into();
    let score = evaluation::evaluate(w, &run);
    let n = w.input_delay + 12;
    if score.immediate_danger
        || score.points.len() < n
        || !score.points[..n]
            .iter()
            .all(|p| p.state.grounded && w.navigator.occupied(p.state.x, p.state.depth + 1.))
        || (wrap(lip, score.points[n - 1].state.x) * dir) < distance + 6.
        || score.components["risk"]["opponent"]["conditional_contact"]["first_effective_event"]
            .is_object()
    {
        return None;
    }
    if score.components["risk"]["entities"]
        .as_array()?
        .iter()
        .any(|e| {
            e["category"] != "player_fireball"
                || e["reachability_frame"]
                    .as_u64()
                    .is_some_and(|f| f <= n as u64)
        })
    {
        return None;
    }
    Some((run, score))
}
