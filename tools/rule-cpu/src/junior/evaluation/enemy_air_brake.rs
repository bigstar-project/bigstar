//! Use the horizontal stop of a ground pound over a verified landing surface.
//! The maneuver is only considered after the original route predicts a side hit.
use super::{geometry::Body, ordinary_state, pound_landing};
use crate::junior::observation::{array, flag, wrap};
use crate::junior::{self_forecast, types::World};
use serde_json::Value;

#[derive(Default)]
pub(crate) struct State {
    flight: Option<(i64, Landing)>,
}

#[derive(Clone, Copy)]
pub(crate) struct Landing {
    pub x: f64,
    pub plan: &'static str,
}

impl State {
    pub(crate) fn control(
        &mut self,
        w: &World<'_>,
        risk: &Value,
    ) -> Option<(i64, &'static str, Landing)> {
        if let Some((start, landing)) = self.flight.take() {
            let dt = w.frame - start;
            if w.form == 0
                && !flag(&w.me["dead"])
                && w.raw["controlStateRaw"] == 0
                && wrap(w.motion.x, landing.x).abs() <= 5.
            {
                // In the 1f captures the first new behavior appeared on frame 7.
                let pounding = w.raw["behaviorFuncRaw"] == 0x0211_1f78;
                if (dt == 6 && w.previous & 128 != 0) || (matches!(dt, 12 | 18) && pounding) {
                    self.flight = Some((start, landing));
                    return Some((0, "waiting_for_descent", landing));
                }
                if dt == 24 && pounding && w.raw["behaviorStepRaw"] == 3 {
                    return Some((64, "release_before_touchdown", landing));
                }
            }
        }
        let landing = stop_over_clear_floor(w, risk)?;
        self.flight = Some((w.frame, landing));
        Some((128, "stop_horizontal_motion", landing))
    }
}

fn stop_over_clear_floor(w: &World<'_>, risk: &Value) -> Option<Landing> {
    if w.form != 0
        || w.step != 6
        || w.input_delay != 2
        || w.motion.grounded
        || !ordinary_state(w)
        || w.raw["physicsFlagRaw"] != 2
        || w.raw["behaviorFuncRaw"] != 0x0211_35b8
        || w.raw["controlStateRaw"] != 0
        || w.raw["transitioningRaw"] != 0
        || w.raw["damageCooldownRaw"] != 0
        || w.raw["subActionFlagRaw"].as_u64()? & 1 != 0
        || w.previous & 128 != 0
        || w.motion.vx.abs() < 1.
        || flag(&w.me["visual"]["starInvincible"])
        || !flag(&w.other["found"])
        || (!flag(&w.other["dead"])
            && wrap(w.other["pos"]["x"].as_f64()? / 4096., w.motion.x).abs() < 128.)
    {
        return None;
    }
    let entries = risk["entities"].as_array()?;
    let threat = entries.iter().find(|r| {
        (r["category"] == "enemy_koopa")
            && r["contact_frame"]
                .as_u64()
                .is_some_and(|t| (10..=24).contains(&t))
            && r["possible_stomp_frame"].is_null()
            && r["trajectory_branches"] == 1
    })?;
    let id = threat["guid"].as_i64()?;
    let mut threats = array(&w.decision["observation"]["entities"])
        .iter()
        .filter(|e| {
            matches!(
                e["category"].as_str(),
                Some("enemy_goomba" | "enemy_koopa" | "player_fireball")
            ) && e["state"] == 1
                && e["pos"]["x"]
                    .as_f64()
                    .is_some_and(|x| wrap(x / 4096., w.motion.x).abs() <= 112.)
        });
    let enemy = threats.next()?;
    if enemy["actorGuid"] != id || threats.next().is_some() {
        return None;
    }

    let own = Body::player(w.me, w.form);
    let foe = Body::npc(enemy);
    if !own.known || !foe.known {
        return None;
    }
    let mut applied = w.pending_inputs.clone();
    applied.resize(6, 0);
    let (entry, _) = self_forecast::forecast(w, &applied);
    if entry.len() != 6
        || entry
            .iter()
            .any(|p| p.state.grounded || p.contact.is_some())
    {
        return None;
    }
    let stop = entry.last()?.state;
    let (track, plan) = match enemy["category"].as_str()? {
        "enemy_koopa"
            if stop.vy < 0.
                && enemy["koopaBehaviorFunctionRaw"] == 0x020d_fc58
                && enemy["koopaShellModeRaw"] == 0
                && enemy["npcCollidedGroupsRaw"] == 0
                && enemy["npcStompTriggerRaw"] == 0 =>
        {
            let (walker, reason) =
                crate::junior::actors::ground_koopa(enemy, &|x, y| w.navigator.occupied(x, y), 54);
            if reason != "horizon" {
                return None;
            }
            let path: Vec<_> = walker.into_iter().map(|p| (p.x, p.depth)).collect();
            (vec![path], "brake_before_walking_koopa")
        }
        _ => return None,
    };
    let [track] = track.as_slice() else {
        return None;
    };
    let floor = pound_landing::clear_floor(w, stop, [-5., 4.], 28., 26. ..=94.)?;

    let mut depth = stop.depth;
    let mut vy = 0.;
    let mut landed = 0;
    for t in 7..=54 {
        // Three native traces have the same 11 rising frames, five
        // stationary frames and four fast frames before UP takes effect.
        vy = match t {
            7..=17 => 1.,
            18..=22 => 0.,
            23..=26 => -6.,
            _ => (vy + 0.34375_f64).min(-4.),
        };
        depth = (depth - vy).min(floor);
        let (ex, ey) = track[t - 1];
        if wrap(stop.x + own.cx, ex + foe.cx).abs() <= own.hw + foe.hw + 2.
            && (depth - own.cy - (ey - foe.cy)).abs() <= own.hh + foe.hh + 2.
        {
            return None;
        }
        if depth == floor {
            landed += 1;
            if landed == 5 {
                return Some(Landing { x: stop.x, plan });
            }
        }
    }
    None
}
