//! The taller standing body reaches the side of a walker sooner. On the
//! descent, changing horizontal speed can put the first overlap at the feet.
//! On the ground preserve the stride and postpone a jump if the next
//! decision will still work. Do not simulate player inputs after a stomp.
use super::{Body, Encounter, Rescue, Walker};
use crate::junior::{
    evaluation::{known_tile, ordinary_state},
    self_forecast,
    types::World,
};
use crate::junior::{observation::*, physics::Point};
use serde_json::Value;

const LOOK: usize = 20;

// A walker already in the air continues to move horizontally. Both species
// use 768/4096 px/f² in these short observed arcs. Stop before an unknown
// surface, turn or a second bounce. No attempt to predict the next shake.
fn airborne(w: &World<'_>, e: &Value) -> Option<Walker> {
    let mut vy = e["vel"]["y"].as_i64()? as f64 / 4096.;
    if vy == 0.
        || !(-4. ..=2.).contains(&vy)
        || e["vel"]["x"].as_i64()?.abs() != 2048
        || e["entityUpdateStateRaw"] != 0
        || e["npcCollidedGroupsRaw"] != 0
        || e["npcStompTriggerRaw"] != 0
        || e["npcStompSpecialRaw"] != 0
    {
        return None;
    }
    let side = match e["objectId"].as_i64()? {
        83 if e["goombaBehaviorFunctionRaw"] == 0x020e_1538 => 8.,
        94 if e["koopaShellModeRaw"] == 0 && e["koopaBehaviorFunctionRaw"] == 0x020d_fc58 => 6.,
        _ => return None,
    };
    let player = Body::player(w.me, w.form);
    let collider = Body::npc(e);
    if !player.known || !collider.known {
        return None;
    }
    let vx = num(&e["vel"]["x"]) / 4096.;
    let mut x = num(&e["pos"]["x"]) / 4096.;
    let mut y = -num(&e["pos"]["y"]) / 4096.;
    let mut positions = Vec::with_capacity(LOOK);
    for _ in 0..LOOK {
        x += vx;
        if known_tile(w, x + vx.signum() * side, y - 8.) != Some(false) {
            break;
        }
        vy = (vy - 0.1875).max(-4.);
        let floor = (y / 16.).ceil() * 16.;
        if vy > 0. && known_tile(w, x, y - vy - 16.) != Some(false) {
            break;
        }
        y -= vy;
        if y >= floor {
            match known_tile(w, x, floor + 1.) {
                Some(true) => {
                    y = floor;
                    vy = 0.;
                }
                Some(false) => {}
                None => break,
            }
        }
        positions.push((x, y));
    }
    Some(Walker {
        player,
        collider,
        positions,
        grace: e["npcStompGraceRaw"] == 4,
    })
}

fn actor<'a>(w: &World<'a>) -> Option<&'a Value> {
    let mut close = array(&w.decision["observation"]["entities"])
        .iter()
        .filter(|e| {
            if e["state"] != 1
                || !matches!(
                    e["category"].as_str(),
                    Some("enemy_goomba" | "enemy_koopa" | "player_fireball")
                )
            {
                return false;
            }
            let (dx, dy) = delta(&e["pos"], &w.me["pos"]);
            if e["category"] == "player_fireball" {
                return dx.abs() <= 88. && dy.abs() <= 96.;
            }
            // A walker already falling below the lowest floor cannot come
            // back up to our feet on this step. Keep moving shells in view.
            let below = -num(&e["pos"]["y"]) / 4096. > 292. && num(&e["vel"]["y"]) < 0.;
            !below && dy.abs() <= 96. && dx.abs() <= 88.
        });
    let e = close.next()?;
    (close.next().is_none() && e["npcStompGraceRaw"] == 4).then_some(e)
}

fn trace(w: &World<'_>, first: i64, next: i64) -> Vec<Point> {
    let mut seq = w.pending_inputs.clone();
    seq.resize(w.input_delay + w.step, first);
    seq.resize(LOOK, next);
    self_forecast::forecast(w, &seq).0
}

fn step(c: &Encounter, w: &World<'_>) -> bool {
    c.stomp
        && c.at <= 18
        && c.overlap <= 7.5
        && c.across >= 0.125
        && (!c.rising || c.at <= w.input_delay + w.step)
}

fn clear(w: &World<'_>, walker: &Walker, points: &[Point], dir: f64) -> bool {
    if points.len() != LOOK
        || walker.positions.len() != LOOK
        || points
            .iter()
            .any(|p| p.state.depth > 272. || p.contact.is_some_and(|v| v != "floor"))
    {
        return false;
    }
    let p = points[LOOK - 1].state;
    let (x, _) = walker.positions[LOOK - 1];
    // Require separation on the far side and a known floor for a short hop.
    wrap(p.x, x) * dir > walker.player.hw + walker.collider.hw + 2.
        && (0..=4).all(|j| known_tile(w, p.x + dir * j as f64 * 8., 273.) == Some(true))
}

pub(super) fn choose(w: &World<'_>, held: i64) -> Option<Rescue> {
    if w.stars < 1
        || w.input_delay != 2
        || w.step != 6
        || w.pending_inputs.len() != 2
        || held & !(2048 | 48 | 3) != 0
        || w.raw["damageCooldownRaw"] != 0
        || w.raw["transitioningRaw"] != 0
        || flag(&w.me["visual"]["starInvincible"])
        || !ordinary_state(w)
        || !self_forecast::enabled(w)
        || (!flag(&w.other["dead"]) && delta(&w.other["pos"], &w.me["pos"]).0.abs() < 90.)
    {
        return None;
    }
    let e = actor(w)?;
    let (dx, _) = delta(&e["pos"], &w.me["pos"]);
    let dir = dx.signum();
    let dash = 2048 | buttons(dir as i64);

    if let Some(option) = before_braking(w, e, held, dash, dir) {
        return Some(option);
    }
    let walker = if e["vel"]["y"] == 0 {
        Walker::new(w, e, LOOK)?
    } else {
        airborne(w, e)?
    };
    let bad = walker.encounter(w, held)?;
    if bad.stomp || bad.at <= w.input_delay {
        return None;
    }
    let guid = e["actorGuid"].as_i64()?;
    if !w.motion.grounded {
        // Try to reach the target earlier while falling. Keep the jump edge
        // and the run button unchanged. In particular, don't start a shot.
        if w.motion.vy > 0. || held & 48 == dash & 48 || w.previous & 2048 != held & 2048 {
            return None;
        }
        let input = (held & !48) | (dash & 48);
        let good = walker.encounter(w, input)?;
        if !step(&good, w) || good.at >= bad.at {
            return None;
        }
        return Some(Rescue {
            held: input,
            at: good.at,
            overlap: good.overlap,
            guid,
        });
    }
    if w.previous & 3 != 0 || bad.at > w.input_delay + 2 * w.step {
        return None;
    }
    // On a last-chance takeoff, keep the chosen horizontal input if
    // possible. Braking for a few frames may yield a shallower overlap.
    if bad.at <= w.input_delay + w.step {
        for direction in [held & 48, 0, dash & 48, (dash ^ 48) & 48] {
            let input = (held & 2048) | direction | 2;
            if input == held {
                continue;
            }
            let Some(c) = walker.encounter(w, input) else {
                continue;
            };
            if c.at <= w.input_delay + w.step && step(&c, w) {
                return Some(Rescue {
                    held: input,
                    at: c.at,
                    overlap: c.overlap,
                    guid,
                });
            }
        }
    }
    if held != dash || w.motion.vx * dir < 0.5 {
        return None;
    }
    let jump = held | 2;
    if bad.at > w.input_delay + w.step {
        let later = trace(w, held, jump);
        // Commit early only if a late takeoff would actually hit the side.
        if walker.contact(w, &later).is_none_or(|c| c.stomp) {
            return None;
        }
    }
    let path = trace(w, jump, held);
    if let Some(c) = walker.contact(w, &path) {
        if step(&c, w) {
            return Some(Rescue {
                held: jump,
                at: c.at,
                overlap: c.overlap,
                guid,
            });
        }
    } else if clear(w, &walker, &path, dir) {
        return Some(Rescue {
            held: jump,
            at: bad.at,
            overlap: 0.,
            guid,
        });
    }
    None
}

// On a fast descent, braking for a box early can turn a clean stomp into
// a ground-level collision outside the usual one-action rescue horizon.
// Only take over if braking for one more decision also loses the margin.

fn before_braking(w: &World<'_>, e: &Value, held: i64, dash: i64, dir: f64) -> Option<Rescue> {
    if w.motion.grounded
        || w.motion.vy >= 0.
        || w.motion.vx * dir <= 0.
        || held & 48 != (dash ^ 48) & 48
        || w.previous & 2048 != held & 2048
        || e["vel"]["y"] != 0
    {
        return None;
    }
    let walker = Walker::new(w, e, LOOK + 2 * w.step)?;
    let bad = walker.encounter(w, held)?;
    if bad.stomp || bad.at <= LOOK || bad.ceiling {
        return None;
    }
    let input = held ^ 48;
    let fast = walker.encounter(w, input)?;
    let safe =
        |p: &Encounter| p.stomp && !p.rising && !p.ceiling && p.overlap <= 7.5 && p.across >= 0.125;
    if !safe(&fast) || fast.at >= bad.at || fast.at > 18 + w.step {
        return None;
    }
    let mut inputs = w.pending_inputs.clone();
    inputs.resize(w.input_delay + w.step, held);
    inputs.resize(walker.positions.len(), input);
    let path = self_forecast::forecast(w, &inputs).0;
    if walker.contact(w, &path).is_none_or(|c| safe(&c)) {
        return None;
    }
    Some(Rescue {
        held: input,
        at: fast.at,
        overlap: fast.overlap,
        guid: e["actorGuid"].as_i64()?,
    })
}
