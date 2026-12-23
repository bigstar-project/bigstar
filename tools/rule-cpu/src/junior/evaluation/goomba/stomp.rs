use super::super::geometry::Body;
use crate::junior::types::World;
use crate::junior::{
    observation::*,
    physics::{Motion, Point},
};
use serde_json::Value;
use std::cell::Cell;

const LIMIT: usize = 42;

const REBOUND: &str = "walking_goomba_stomp";

pub(crate) struct StompSurface {
    tracks: Vec<Vec<(f64, f64)>>,
    enemy: Body,
    player: Body,
    guid: i64,
    protected: usize,
    initial_depth: f64,
    possible_shot_frame: Option<usize>,
}

impl StompSurface {
    pub fn detected(w: &World<'_>, points: &[Point]) -> Option<(i64, usize)> {
        let index = points.iter().position(|p| p.contact == Some(REBOUND))?;
        let before = index.checked_sub(1).map_or(w.motion, |i| points[i].state);
        let targets = Self::observed(w, index + 1);
        let target = targets
            .iter()
            .find(|e| e.crossed(index + 1, before, points[index].state))?;
        Some((target.guid, index + 1))
    }

    pub fn observed(w: &World<'_>, frames: usize) -> Vec<Self> {
        // The short jump out of the pipe can bounce off the first walker
        // roughly 50 frames later, cancelling the next takeoff under the box.
        let limit = { LIMIT };
        let horizon = frames.min(limit);
        if horizon == 0
            || !matches!(w.form, 0..=2)
            || w.me["visual"]["starInvincible"] != 0
            || w.raw["transitioningRaw"] != 0
            || w.raw["controlStateRaw"] != 0
            || w.raw["damageStateRaw"] != 0
        {
            return Vec::new();
        }
        let Some(protected) = w.raw["damageCooldownRaw"]
            .as_u64()
            .and_then(|n| usize::try_from(n).ok())
        else {
            return Vec::new();
        };
        if protected >= horizon {
            return Vec::new();
        }
        let player = Body::player(w.me, w.form);
        if !player.known {
            return Vec::new();
        }
        let entities = array(&w.decision["observation"]["entities"]);
        entities
            .iter()
            .filter(|e| e["objectId"] == 83)
            .filter_map(|e| Self::for_actor(w, e, entities, horizon, player, protected))
            .collect()
    }

    fn for_actor(
        w: &World<'_>,
        e: &Value,
        entities: &[Value],
        horizon: usize,
        player: Body,
        protected: usize,
    ) -> Option<Self> {
        let x = e["pos"]["x"].as_i64()? as f64 / 4096.;
        let y = e["pos"]["y"].as_i64()? as f64 / 4096.;
        // Max downward displacement and ordinary horizontal reach, plus the
        // two bodies and the enemy's walking speed. These only cull far actors.
        if !(0. ..=16. + 4. * horizon as f64).contains(&(-y - w.motion.depth))
            || wrap(x, w.motion.x).abs() > 16. + 4.5 * horizon as f64
        {
            return None;
        }
        if entities.iter().any(|e| {
            e["category"] == "player_fireball"
                && wrap(num(&e["pos"]["x"]) / 4096., x).abs() < 64.
                && (num(&e["pos"]["y"]) / 4096. - y).abs() < 32.
        }) || (flag(&w.other["found"])
            && !flag(&w.other["dead"])
            && wrap(num(&w.other["pos"]["x"]) / 4096., x).abs() < 20.
            && (num(&w.other["pos"]["y"]) / 4096. - y).abs() < 32.)
        {
            return None;
        }
        let enemy = Body::npc(e);
        if !enemy.known {
            return None;
        }
        let tracks = super::branches(w, e, horizon)
            .or_else(|| super::item_contact_branches(w, e, horizon))
            .or_else(|| walking_over_steps(w, e, horizon))?;
        Some(Self {
            tracks,
            enemy,
            player,
            guid: e["actorGuid"].as_i64()?,
            protected,
            initial_depth: -y,
            possible_shot_frame: None,
        })
    }

    /// Only rely on a future rebound while the projected shot cannot already
    /// have removed its support. This does not award a hit or reduce combat risk.
    pub(crate) fn check_own_release(
        &mut self,
        frame: usize,
        player: Motion,
        side: i64,
        mask: &impl Fn((i64, i64)) -> Option<i64>,
    ) {
        use crate::junior::evaluation::projectile_motion::project;
        if (self.enemy.cx, self.enemy.cy, self.enemy.hw, self.enemy.hh) != (0., 8., 7., 8.) {
            return;
        }
        let [walker] = self.tracks.as_slice() else {
            return;
        };
        let Some(remaining) = walker.get(frame - 1..) else {
            return;
        };
        let Some(&(wx, wy)) = remaining.first() else {
            return;
        };
        let offset = match side {
            1 => 58028.,
            -1 => -52449.,
            _ => return,
        };
        let x = player.x + offset / 4096.;
        let ahead = wrap(wx, x) * side as f64;
        if !(-12. ..=12. + 4.5 * remaining.len() as f64).contains(&ahead)
            || (wy - player.depth).abs() > 20. + 4.5 * remaining.len() as f64
        {
            return;
        }
        let hit = |height: f64| {
            let origin = (x, player.depth - height / 4096.);
            let track = project::<true>(
                origin,
                (side as f64 * 3.625, -3.),
                remaining.len() - 1,
                mask,
            );
            if track.points.is_empty() && track.reason != "horizon" {
                return None;
            }
            std::iter::once(origin)
                .chain(track.points)
                .zip(remaining)
                .position(|((x, y), &(wx, wy))| {
                    wrap(x, wx + self.enemy.cx).abs() < self.enemy.hw + 3.
                        && (y - (wy - self.enemy.cy)).abs() < self.enemy.hh + 3.
                })
        };
        let Some(mut t) = hit(37361.) else { return };
        if !player.grounded {
            // A second muzzle height was measured on an airborne release.
            // Require both tracks to reach the walker before assuming no bounce.
            let Some(other) = hit(30130.) else { return };
            t = t.max(other);
        }
        self.possible_shot_frame = Some(frame + t);
    }

    pub fn crossed(&self, frame: usize, before: Motion, after: Motion) -> bool {
        if frame <= self.protected
            || self.possible_shot_frame.is_some_and(|t| t < frame)
            || before.grounded
            || after.grounded
            || after.depth <= before.depth
        {
            return false;
        }
        let (sx, sy) = self.player.center(after);
        let bottom = sy + self.player.hh;
        let previous_bottom = self.player.center(before).1 + self.player.hh;
        // Every physically possible turn-pause duration must place the collider
        // under our feet on this frame. An edge touch alone does not count.
        !self.tracks.is_empty()
            && self.tracks.iter().all(|track| {
                track.get(frame - 1).is_some_and(|&(x, depth)| {
                    let top = depth - self.enemy.cy - self.enemy.hh;
                    let prior_depth = if frame == 1 {
                        self.initial_depth
                    } else {
                        track[frame - 2].1
                    };
                    let prior_top = prior_depth - self.enemy.cy - self.enemy.hh;
                    previous_bottom <= prior_top
                        && bottom > top
                        && wrap(sx, x + self.enemy.cx).abs() < self.player.hw + self.enemy.hw
                })
            })
    }
}

/// Walk off a rectangular ledge under gravity, or walk along an observed
/// block row. Stop at a side wall where the native walking action can change.
fn walking_over_steps(w: &World<'_>, e: &Value, frames: usize) -> Option<Vec<Vec<(f64, f64)>>> {
    if !matches!(e["npcCollidedGroupsRaw"].as_i64(), Some(0 | 64))
        || e["npcPlayerContactXRaw"] != 0
        || e["npcPlayerContactYRaw"] != 0
        || e["npcStompTriggerRaw"] != 0
    {
        return None;
    }
    let known = Cell::new(true);
    let occupied = |x: f64, y: f64| {
        let tile = ((x / 16.).floor() as i64, (y / 16.).floor() as i64);
        let mask = w.navigator.mask((tile.0.rem_euclid(64), tile.1));
        match mask.map(|v| v & !2) {
            Some(0 | 1 | 129) => solid(mask),
            Some(0x8005 | 0x8009 | 0x8011 | 0x9005 | 0xd009) => {
                // Another player close enough to hit the block from below
                // could change its support before the walking enemy arrives.
                let other = &w.other["pos"];
                if flag(&w.other["found"])
                    && !flag(&w.other["dead"])
                    && -num(&other["y"]) / 4096. > tile.1 as f64 * 16.
                    && wrap(num(&other["x"]) / 4096., x).abs() <= 16. + 4. * frames as f64
                {
                    known.set(false);
                }
                true
            }
            _ => {
                known.set(false);
                false
            }
        }
    };
    let (points, _) = crate::junior::actors::short_goomba(e, &occupied, frames);
    (known.get() && !points.is_empty())
        .then(|| vec![points.into_iter().map(|p| (p.x, p.depth)).collect()])
}
