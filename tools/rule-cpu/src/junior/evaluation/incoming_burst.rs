//! Decide whether this is the last safe ground input before a close fire hit.
//! Inputs for the next two updates are already committed. Keep the horizontal
//! command and require a clear jump for either release at the next decision.
use super::{geometry::Body, opponent, ordinary_state, projectile_motion};
use crate::junior::{
    observation::*,
    physics::{Motion, Point},
};
use crate::junior::{self_forecast, types::World};
use serde::Serialize;

const LOOK: usize = 16;
const LAST: usize = 9;

#[derive(Default, Debug, Serialize)]
pub struct Check {
    visible: Option<usize>,
    incoming: Option<usize>,
    release: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    delayed_hit: Option<usize>,
    pub jump: bool,
}

struct Launch {
    at: usize,
    paths: Vec<Vec<(f64, f64)>>,
}

impl Launch {
    fn from(w: &World<'_>, rival: &[Motion]) -> Option<Self> {
        let (at, x, y, vx) = projectile_motion::scheduled::airborne_release(w, rival)?;
        if w.other_raw["damageStateRaw"] != 0
            || w.other_raw["transitioningRaw"] != 0
            || w.other_raw["requestedPowerupRaw"] != 2
            || !(0. ..=52.).contains(&(wrap(w.motion.x, x) * vx.signum()))
            || (y - w.motion.depth).abs() > 64.
        {
            return None;
        }
        if array(&w.decision["observation"]["entities"])
            .iter()
            .filter(|e| {
                e["category"] == "player_fireball"
                    && e["state"] == 1
                    && (e["ownerVerified"] != 1 || e["owner"] == 1 - w.player)
            })
            .count()
            >= 2
        {
            return None;
        }
        // Early throws after growing to Fire can originate much lower.
        let heights: &[f64] = match w.other_raw["previousPowerupRaw"].as_i64() {
            Some(1) => &[37361.],
            Some(4) | None => &[37361., 30130., 24701., 19279., 13855., 13490.],
            _ => &[37361., 30130., 24701., 19279., 13855.],
        };
        let mut paths = Vec::new();
        for &h in heights {
            let origin = (x, y - h / 4096.);
            let path = projectile_motion::project::<true>(origin, (vx, -3.), LOOK - at, &|key| {
                w.navigator.mask(key)
            });
            if path.points.len() < LAST - at {
                return None;
            }
            paths.push(path.points);
        }
        Some(Self { at, paths })
    }
    fn hit(&self, body: Body, pts: &[Point], all: bool) -> Option<usize> {
        // At t + at the shot exists but cannot hurt. Player state at that
        // instant is tested against the shot's first update at t + at + 1.
        (self.at + 1..=LOOK).find(|&t| {
            let Some(p) = pts.get(t - 2) else {
                return false;
            };
            let (x, y) = body.center(p.state);
            let test = |path: &Vec<(f64, f64)>| {
                path.get(t - self.at - 1).is_some_and(|&(sx, sy)| {
                    let pad = if all { 0. } else { 1. };
                    wrap(sx, x).abs() < body.hw + 3. + pad && (sy - y).abs() < body.hh + 3. + pad
                })
            };
            if all {
                self.paths.iter().all(test)
            } else {
                self.paths.iter().any(test)
            }
        })
    }
}

fn held_path(w: &World<'_>, held: i64, delay: usize, jump_frames: usize) -> Vec<Point> {
    let mut future = [held; LOOK];
    future[..2].copy_from_slice(&w.pending_inputs);
    for mask in &mut future[2 + delay..2 + delay + jump_frames] {
        *mask |= 2;
    }
    self_forecast::forecast(w, &future).0
}

fn shot_hit(path: &[Point]) -> Option<usize> {
    path.iter()
        .position(|p| p.contact == Some("incoming_fire_hit"))
        .map(|i| i + 1)
}

pub(crate) fn check(w: &World<'_>, held: i64) -> Option<Check> {
    with_gap(w, held, 6)
}

fn with_gap(w: &World<'_>, held: i64, gap: usize) -> Option<Check> {
    if w.step != 6
        || w.input_delay != 2
        || w.pending_inputs.len() != 2
        || w.stars < 1
        || !w.motion.grounded
        || held & !(2048 | 48) != 0
        || held & 48 == 48
        || w.previous & (3 | 128) != 0
        || !ordinary_state(w)
        || w.raw["controlStateRaw"] != 0
        || w.raw["damageCooldownRaw"] != 0
        || w.raw["damageGuardTimerRaw"] != 0
        || w.raw["transitioningRaw"] != 0
        || w.raw["requestedPowerupRaw"] != w.form
        || flag(&w.me["visual"]["starInvincible"])
        || !self_forecast::enabled(w)
    {
        return None;
    }
    let pending = !w.other_raw["fireThrowClock"].is_null();
    let entities = array(&w.decision["observation"]["entities"]);
    let visible = entities.iter().any(|e| {
        e["category"] == "player_fireball"
            && e["owner"] == 1 - w.player
            && e["state"] == 1
            && wrap(num(&e["pos"]["x"]) / 4096., w.motion.x).abs() <= 96.
    });
    if !pending && !visible {
        return None;
    }
    let body = Body::player(w.me, w.form);
    if !body.known {
        return None;
    }
    let other = opponent::forecast(w, LOOK);
    let release = if pending {
        Launch::from(w, &other.points)
    } else {
        None
    };
    if release.is_none() && !visible {
        return None;
    }
    let keep = held_path(w, held, 0, 0);
    let mut result = Check {
        visible: shot_hit(&keep),
        incoming: release
            .as_ref()
            .and_then(|shot| shot.hit(body, &keep, true)),
        release: release.as_ref().map(|s| s.at),
        delayed_hit: None,
        jump: false,
    };
    let hit = result.visible.into_iter().chain(result.incoming).min();
    // When the throw is already visible, a ball arriving a decision later
    // can still be too high to clear if we start the jump at that decision.
    let latest = if gap == w.step { LAST + w.step } else { LAST };
    let Some(at) = hit.filter(|t| (4..=latest).contains(t)) else {
        return Some(result);
    };
    // When checking halfway, some hits can still be avoided at the next
    // regular decision. Intervene only if delaying the jump predicts a hit.
    if at >= gap + 4 {
        let later = held_path(w, held, gap, LOOK - 2 - gap);
        result.delayed_hit = shot_hit(&later)
            .into_iter()
            .chain(
                release
                    .as_ref()
                    .and_then(|shot| shot.hit(body, &later, true)),
            )
            .min();
        if result.delayed_hit.is_none_or(|t| t > latest) {
            return Some(result);
        }
    }
    if !visible && result.incoming != Some(at) {
        return Some(result);
    }
    let rival = Body::player(w.other, int(&w.other_raw["currentPowerupRaw"]));
    if entities.iter().any(|e| {
        if e["state"] != 1
            || !matches!(e["category"].as_str(), Some("enemy_goomba" | "enemy_koopa"))
        {
            return false;
        }
        let (dx, dy) = delta(&e["pos"], &w.me["pos"]);
        dx.abs() < 64. && dy.abs() < 64.
    }) {
        return Some(result);
    }
    result.jump = [gap, LOOK - 2].into_iter().all(|how_long| {
        let route = held_path(w, held, 0, how_long);
        if route.len() != LOOK
            || !route[2].launch
            || shot_hit(&route).is_some()
            || route[..at].iter().any(|p| p.contact == Some("ceiling"))
            || release
                .as_ref()
                .is_some_and(|s| s.hit(body, &route, false).is_some())
        {
            return false;
        }
        // Reject a jump that moves under the shooter's descending feet.
        !route.iter().zip(&other.points).any(|(p, q)| {
            let (x, y) = body.center(p.state);
            let (ox, oy) = rival.center(*q);
            q.vy < 0.
                && !q.grounded
                && y > oy
                && y - oy < body.hh + rival.hh
                && wrap(ox, x).abs() < body.hw + rival.hw
        })
    });
    Some(result)
}
