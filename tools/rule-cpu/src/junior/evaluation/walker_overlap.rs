//! Resolve the first overlap, including shallow lateral contact. The usual
//! ground-crossing test misses these when we approach from beside a block.
use super::{geometry::Body, goomba};
use crate::junior::{actors, observation::*};
use crate::junior::{self_forecast, types::World};
use serde_json::Value;

mod carrier;

pub(crate) struct Rescue {
    pub held: i64,
    pub at: usize,
    pub overlap: f64,
    pub guid: i64,
}

struct Encounter {
    at: usize,
    overlap: f64,
    across: f64,
    rising: bool,
    ceiling: bool,
    stomp: bool,
}

struct Walker {
    positions: Vec<(f64, f64)>,
    collider: Body,
    player: Body,
    grace: bool,
}

impl Walker {
    fn new(w: &World<'_>, e: &Value, n: usize) -> Option<Self> {
        let player = Body::player(w.me, w.form);
        let collider = Body::npc(e);
        if !player.known
            || !collider.known
            || e["npcStompTriggerRaw"] != 0
            || e["npcStompSpecialRaw"] != 0
            || e["entityUpdateStateRaw"] != 0
            || e["npcCollidedGroupsRaw"] != 0
            || e["vel"]["y"] != 0
            || e["vel"]["x"].as_i64()?.abs() != 2048
        {
            return None;
        }
        let positions = match e["objectId"].as_i64()? {
            83 => {
                let mut tracks = goomba::branches(w, e, n)?;
                if tracks.len() != 1 {
                    return None;
                }
                tracks.pop()?
            }
            94 if e["koopaShellModeRaw"] == 0 && e["koopaBehaviorFunctionRaw"] == 0x020d_fc58 => {
                let (points, _) = actors::ground_koopa(e, &|x, y| w.navigator.occupied(x, y), n);
                points.into_iter().map(|p| (p.x, p.depth)).collect()
            }
            _ => return None,
        };
        Some(Self {
            player,
            collider,
            positions,
            grace: e["npcStompGraceRaw"] == 4,
        })
    }
    fn encounter(&self, w: &World<'_>, held: i64) -> Option<Encounter> {
        let mut inputs = w.pending_inputs.clone();
        inputs.resize(self.positions.len(), held);
        let (points, _) = self_forecast::forecast(w, &inputs);
        self.contact(w, &points)
    }

    fn contact(
        &self,
        w: &World<'_>,
        points: &[crate::junior::physics::Point],
    ) -> Option<Encounter> {
        let mut ceiling = false;
        for (i, (p, &(x, y))) in points.iter().zip(&self.positions).enumerate() {
            ceiling |= p.contact == Some("ceiling");
            if p.contact
                .is_some_and(|s| s != "ceiling" && s != "floor" && s != "walking_goomba_stomp")
            {
                return None;
            }
            let (px, py) = self.player.center(p.state);
            let ex = x + self.collider.cx;
            let ey = y - self.collider.cy;
            let across = self.player.hw + self.collider.hw - wrap(px, ex).abs();
            let height = self.player.hh + self.collider.hh;
            if across <= 0. || (py - ey).abs() >= height {
                continue;
            }
            let rising = p.state.vy > 0. && p.contact != Some("walking_goomba_stomp");
            let overlap = height + py - ey;
            // US StageEntity::canPlayerStomp, regular player and trigger 0.
            // The signed Y in the collider is half the vertical penetration.
            // Check before rounding; a deep or grounded contact is not a stomp.
            // For the rising exception only extrapolate the observed grace
            // through the immediate action, never through a future takeoff.
            let limit = if rising && !(self.grace && i < w.input_delay + w.step) {
                2.
            } else {
                8.
            };
            let stomp = !p.state.grounded && py < ey && overlap < limit;
            return Some(Encounter {
                at: i + 1,
                overlap,
                across,
                rising,
                ceiling,
                stomp,
            });
        }
        None
    }
}

pub(crate) fn rescue(w: &World<'_>, held: i64) -> Option<Rescue> {
    if matches!(w.form, 1 | 2) {
        return carrier::choose(w, held);
    }
    if w.form != 0
        || w.input_delay != 2
        || w.step != 6
        || w.pending_inputs.len() != 2
        || held & !(2048 | 48 | 3) != 0
        || w.raw["damageCooldownRaw"] != 0
        || w.raw["transitioningRaw"] != 0
        || flag(&w.me["dead"])
        || flag(&w.me["visual"]["starInvincible"])
        || !self_forecast::enabled(w)
        || (!flag(&w.other["dead"]) && delta(&w.other["pos"], &w.me["pos"]).0.abs() < 84.)
    {
        return None;
    }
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
            dx.abs() <= 100. && dy.abs() <= 96.
        });
    let e = close.next()?;
    if close.next().is_some() {
        return None;
    }
    let (dx, _) = delta(&e["pos"], &w.me["pos"]);
    let reach = if w.motion.grounded { 8 } else { 30 };
    if dx.abs() > 12. + 4.5 * reach as f64 {
        return None;
    }
    let walker = Walker::new(w, e, reach)?;
    let bad = walker.encounter(w, held)?;
    if bad.at <= w.input_delay || bad.stomp {
        return None;
    }
    let forward = buttons(dx.signum() as i64) | 2048;
    let choices = if w.motion.grounded {
        if w.previous & 3 != 0 || held & 3 != 0 {
            return None;
        }
        [held | 2, forward | 2, (forward ^ 48) | 2]
    } else {
        if !bad.ceiling && bad.at > 18 {
            return None;
        }
        [forward | (held & 2), forward, (forward ^ 48) | (held & 2)]
    };
    for mask in choices {
        if mask == held {
            continue;
        }
        let Some(good) = walker.encounter(w, mask) else {
            continue;
        };
        if good.at > 18
            || !good.stomp
            || good.overlap > 7.5
            || good.across < 0.125
            || (good.rising && good.at > w.input_delay + w.step)
        {
            continue;
        }
        return Some(Rescue {
            held: mask,
            at: good.at,
            overlap: good.overlap,
            guid: e["actorGuid"].as_i64()?,
        });
    }
    None
}
