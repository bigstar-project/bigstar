//! Prospective contacts on a visible upper row, beyond the short combat
//! horizon. Only used to reject a voluntary climb, never to clear a danger
//! detected by the normal evaluator.
use super::{
    geometry::{swept, Body},
    known_tile,
};
use crate::junior::types::World;
use crate::junior::{actors, observation::array, physics::Point};

struct Walk {
    id: i64,
    start: (f64, f64),
    bounds: Body,
    future: Vec<actors::FallingEnemyPoint>,
}

pub(crate) struct Watch {
    start: (f64, f64),
    player: Body,
    walks: Vec<Walk>,
}

impl Watch {
    pub(crate) fn on_row(w: &World<'_>, level: f64, frames: usize) -> Option<Self> {
        let player = Body::player(w.me, w.form);
        if !player.known {
            return None;
        }
        let mut walks = Vec::new();
        for actor in array(&w.decision["observation"]["entities"]) {
            if actor["category"] != "enemy_goomba"
                || actor["state"] != 1
                || actor["entityUpdateStateRaw"] == 2
                || actor["pos"]["y"].as_f64()? != -4096. * level
                || actor["goombaBehaviorFunctionRaw"] == 0x020e13d0
            {
                continue;
            }
            let bounds = Body::npc(actor);
            let x = actor["pos"]["x"].as_f64()? / 4096.;
            let (future, _) =
                actors::short_goomba(actor, &|x, y| known_tile(w, x, y) == Some(true), frames);
            if !bounds.known || future.is_empty() {
                return None;
            }
            walks.push(Walk {
                id: actor["actorGuid"].as_i64()?,
                start: (x + bounds.cx, level - bounds.cy),
                bounds,
                future,
            });
        }
        Some(Self {
            start: player.center(w.motion),
            player,
            walks,
        })
    }

    /// A bounce will change the scheduled landing too. Avoid depending on a
    /// predicted absence of contact until we can observe a new trajectory.
    pub(crate) fn obstructed(&self, path: &[Point]) -> bool {
        self.walks
            .iter()
            .any(|walk| self.first_contact(walk, path).is_some() || walk.future.len() < path.len())
    }

    // Multiple walkers, truncated motion or an uncertain hit cannot justify
    // assuming that the way across the platform is clear.

    pub(crate) fn obstacle(&self, path: &[Point]) -> Option<(i64, usize)> {
        let [walk] = self.walks.as_slice() else {
            return None;
        };
        if walk.future.len() < path.len() {
            return None;
        }
        Some((walk.id, self.first_contact(walk, path)?))
    }

    fn first_contact(&self, walk: &Walk, path: &[Point]) -> Option<usize> {
        let b = walk.bounds;
        let radius = (self.player.hw + b.hw + 1., self.player.hh + b.hh + 1.);
        let mut old_me = self.start;
        let mut old_npc = walk.start;
        for (idx, (p, npc)) in path.iter().zip(&walk.future).enumerate() {
            let me = self.player.center(p.state);
            let next = (npc.x + b.cx, npc.depth - b.cy);
            if swept([old_me, me], [old_npc, next], radius) {
                return Some(idx + 1);
            }
            old_me = me;
            old_npc = next;
        }
        None
    }
}
