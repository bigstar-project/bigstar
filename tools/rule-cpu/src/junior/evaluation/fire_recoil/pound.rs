//! A ground pound can knock out several stars while the victim of a scoring
//! fireball is still sliding. Check the startup, both bodies and the live clock.
use super::{animation_updates_left, grounded_path, FIRE_RECOIL};
use crate::junior::observation::{flag, wrap};
use crate::junior::{
    evaluation::{geometry::Body, ordinary_state, pound_landing, risks},
    self_forecast::spawn_pipe,
    types::World,
};

use crate::junior::physics::{Motion, Point};

/// Only the observed vulnerable prefix is usable. In particular a stopped
/// clock in the air may extend it, but we don't rely on that extension.
struct Target {
    body: Body,
    enemy: Body,
    guard: usize,
    path: Vec<Motion>,
}
impl Target {
    fn observed(w: &World<'_>, lead: usize) -> Option<Self> {
        if w.form != 2
            || w.other_stars < 2
            || w.other_raw["behaviorFuncRaw"] != FIRE_RECOIL
            || w.other_raw["physicsFlagRaw"] != 1024
            || w.other_raw["damageCooldownRaw"] != 0
            || w.other_raw["damageGuardFlagRaw"] != 0
            || flag(&w.other["contact"]["colliderGround"])
            || flag(&w.other["dead"])
            || flag(&w.other["visual"]["starInvincible"])
            || w.step != 6
            || w.input_delay != 2
            || w.previous & 128 != 0
            || w.raw["subActionFlagRaw"].as_u64()? & 1 != 0
            || !ordinary_state(w)
        {
            return None;
        }
        let (ox, depth) = crate::junior::candidates::position(w.other)?;
        if wrap(ox, w.motion.x).abs() > 48. + 3. * lead as f64
            || !(16. - 4. * lead as f64..=104.).contains(&(depth - w.motion.depth))
        {
            return None;
        }
        let remaining = animation_updates_left(&w.other_raw["fireRecoilClock"])?;
        let guard = w.raw["damageCooldownRaw"].as_u64()? as usize;
        let horizon = remaining.checked_sub(1)?.min(48 + lead);
        if horizon < 23 + lead.min(w.step) || guard >= horizon {
            return None;
        }
        let body = Body::player(w.me, w.form);
        let enemy = Body::player(w.other, w.other_raw["currentPowerupRaw"].as_i64()?);
        if !body.known || !enemy.known {
            return None;
        }
        let path = if flag(&w.other["contact"]["tileGround"]) {
            grounded_path(w, horizon)?.points
        } else {
            {
                crate::junior::self_forecast::recoiling_rival(w, horizon)?
            }
        };
        Some(Self {
            body,
            enemy,
            guard,
            path,
        })
    }

    fn hit(&self, w: &World<'_>, path: &[Point], lead: usize) -> Option<usize> {
        let Self {
            body,
            enemy,
            guard,
            path: rival,
        } = self;
        let pipes = spawn_pipe::observed(w);
        let mut previous_bottom = w.motion.depth - body.cy + body.hh;
        for (idx, (p, r)) in path.iter().zip(rival).enumerate() {
            let f = idx + 1;
            let own = p.state;
            if pipes.iter().any(|pipe| {
                pipe.active(f)
                    && pipe.overlap(own.x - body.hw, own.x + body.hw)
                    && own.depth > pipe.top
                    && own.depth - body.cy - body.hh < pipe.bottom
            }) {
                return None;
            }
            let head = r.depth - enemy.cy - enemy.hh;
            // The active descent has the same horizontal span and foot offset.
            let bottom = own.depth - body.cy + body.hh;
            let aligned = wrap(own.x + body.cx, r.x + enemy.cx).abs() < body.hw + enemy.hw;
            if aligned && bottom > head {
                if f < 23 + lead || f <= *guard || previous_bottom > head || own.grounded {
                    return None;
                }
                let risk = risks::assess(w, &path[..f], *body, true, w.input_delay + w.step);
                return (risk.detail["pit_penalty"] == 0.
                    && risk.detail["entities"].as_array()?.is_empty())
                .then_some(f);
            }
            previous_bottom = bottom;
        }
        None
    }
}

pub(crate) fn intercept(w: &World<'_>) -> Option<usize> {
    if w.motion.grounded || w.raw["behaviorFuncRaw"] != 0x0211_35b8 {
        return None;
    }
    let target = Target::observed(w, 0)?;
    let path = pound_landing::descent(w, target.body, 48, 8. ..=96.)?;
    target.hit(w, &path, 0)
}

#[derive(Debug, serde::Serialize)]
pub(crate) struct Setup {
    pub held: i64,
    pub lead: usize,
    pub at: usize,
}

pub(crate) fn line_up(w: &World<'_>, normal: i64) -> Option<Setup> {
    if w.other_raw["behaviorFuncRaw"] != FIRE_RECOIL
        || w.other_stars < 2
        || !crate::junior::self_forecast::enabled(w)
        || !matches!(
            w.raw["behaviorFuncRaw"].as_i64(),
            Some(0x0211_35b8 | 0x0211_5aac | 0x0211_4978)
        )
        || w.motion.grounded && w.previous & 2 != 0
    {
        return None;
    }
    let target = Target::observed(w, 12)?;
    // A fresh dash edge could start another throw and lock out Down.
    let dash = w.previous & normal & 2048;
    let mut best = None;
    for lead in [6, 12] {
        if target.path.len() < lead + 23 {
            continue;
        }
        for buttons in [0, 16, 32, 2, 18, 34] {
            if w.motion.grounded && buttons & 2 == 0
                || !w.motion.grounded && buttons & 2 != 0 && w.previous & 2 == 0
            {
                continue;
            }
            let held = dash | buttons;
            let Some(path) = pound_landing::after_steering(w, target.body, held, lead) else {
                continue;
            };
            let stop = path[lead - 1].state;
            // At the proposed Down decision we must also satisfy the normal
            // geometry gate. Don't start a chase which cannot be finished.
            let rival = target.path[lead - 1];
            if wrap(stop.x, rival.x).abs() > 48.
                || !(16. ..=104.).contains(&(rival.depth - stop.depth))
            {
                continue;
            }
            let Some(at) = target.hit(w, &path, lead) else {
                continue;
            };
            let miss = wrap(
                path[at - 1].state.x + target.body.cx,
                target.path[at - 1].x + target.enemy.cx,
            )
            .abs();
            // Retain even a narrower line if the original command is
            // compatible with a strike. Don't break a successful approach.
            if held == normal {
                return None;
            }
            let score = (
                at,
                (miss * 16.).round() as u32,
                (held ^ normal).count_ones(),
            );
            if best.as_ref().is_none_or(|(rank, _)| score < *rank) {
                best = Some((score, Setup { held, lead, at }));
            }
        }
        if best.is_some() {
            break;
        }
    }
    best.map(|(_, x)| x)
}
