//! A visible player's shot updates its anonymous 3px collider before the
//! player's own movement update (US 020E30D8 and 020E3198).
use crate::junior::{evaluation::projectile_motion, types::World};
use crate::junior::{
    observation::{array, wrap},
    physics::Motion,
};

type Position = (f64, f64);
type Collider = (f64, f64, f64, f64);

pub(super) struct IncomingFire {
    body: Collider,
    flights: Vec<(i64, Vec<Position>)>,
}

impl IncomingFire {
    pub fn observed(w: &World<'_>, frames: usize) -> Option<Self> {
        Self::with_enemy_bounds::<true>(w, frames)
    }

    // Tests can measure the other possible outcome when a walking enemy
    // might intercept the shot. Terrain and player collider checks still apply.
    pub(super) fn with_enemy_bounds<const STOP_AT_ENEMIES: bool>(
        w: &World<'_>,
        frames: usize,
    ) -> Option<Self> {
        let raw = w.raw;
        if !(matches!(w.form, 0..=2) || super::upright_shell(w))
            || !matches!(
                raw["behaviorFuncRaw"].as_i64(),
                Some(0x02115aac | 0x02114978 | 0x021135b8 | 0x02110dc0)
            )
            || raw["damageCooldownRaw"] != 0
            || raw["damageStateRaw"] != 0
            || raw["controlStateRaw"] != 0
            || raw["transitioningRaw"] != 0
            || raw["requestedPowerupRaw"] != w.form
            || w.me["visual"]["starInvincible"] != 0
            || raw["contactState"]["colliderRotationRaw"] != 0
            || raw["contactState"]["found"] != true
        {
            return None;
        }
        let body = super::locked_opponent::collider(w.me, raw)?;
        let entities = array(&w.decision["observation"]["entities"]);
        let horizon = frames.min(48);
        let mut flights = Vec::new();
        for shot in entities {
            if shot["category"] != "player_fireball"
                || shot["owner"].as_u64() != Some((1 - w.player) as u64)
            {
                continue;
            }
            let Some((origin, velocity)) = projectile_motion::observed(shot) else {
                continue;
            };
            if wrap(origin.0, w.motion.x + body.0).abs() > 12. + 8. * horizon as f64 {
                continue;
            }
            let mut track = projectile_motion::project::<true>(origin, velocity, horizon, &|key| {
                w.navigator.mask(key)
            });
            Self::clip_at_enemies::<STOP_AT_ENEMIES>(w, &mut track.points, 0)?;
            if !track.points.is_empty() {
                flights.push((velocity.0.signum() as i64, track.points));
            }
        }

        let has_path = !flights.is_empty();

        has_path.then_some(Self { body, flights })
    }

    fn clip_at_enemies<const STOP_AT_ENEMIES: bool>(
        w: &World<'_>,
        flight: &mut Vec<Position>,
        updates_before_track: usize,
    ) -> Option<()> {
        let entities = array(&w.decision["observation"]["entities"]);
        // A live enemy can consume a shot before it gets to the player.
        // The reachable area is a cheap first test. The comparison
        // policy also projects actual walking and shell motion.
        for e in entities.iter().filter(|e| {
            STOP_AT_ENEMIES
                && matches!(e["category"].as_str(), Some("enemy_goomba" | "enemy_koopa"))
        }) {
            if e["entityUpdateStateFound"] == 1 && e["entityUpdateStateRaw"] == 2 {
                continue;
            }
            let x = e["pos"]["x"].as_i64()? as f64 / 4096.;
            let y = -(e["pos"]["y"].as_i64()? as f64) / 4096.;
            let speed = if e["category"] == "enemy_goomba"
                && e["goombaBehaviorFunctionRaw"] == 0x020e1538
                && matches!(e["vel"]["x"].as_i64(), Some(-2048 | 2048))
            {
                0.5
            } else {
                8.
            };
            let first_reach = flight.iter().enumerate().position(|(i, p)| {
                let t = (updates_before_track + i + 1) as f64;
                wrap(x, p.0).abs() <= 16. + t * speed && (y - 12. - p.1).abs() <= 18. + t * 6.
            });

            if let Some(i) = first_reach {
                flight.truncate(i);
            }
        }
        Some(())
    }

    pub fn impact(&self, index: usize, before: Motion) -> Option<i64> {
        let (cx, cy, hw, hh) = self.body;
        self.flights.iter().find_map(|(side, points)| {
            let &(x, y) = points.get(index)?;
            (wrap(x, before.x + cx).abs() < hw + 3. && (y - before.depth + cy).abs() < hh + 3.)
                .then_some(*side)
        })
    }
}
