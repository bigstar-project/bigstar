//! Only the part after the first bounce of an eight-coin award.
//! The descent from the roulette follows a different gravity law.
use super::{known_tile, wrap, Body, World};
use crate::junior::physics::{Motion, Point};
use serde_json::Value;

#[derive(Clone, Copy)]
pub(super) struct Bonus {
    pub(super) id: i64,
    pub(super) mega: bool,
    pub(super) owner: usize,
    pub(super) x: f64,
    pub(super) y: f64,
    pub(super) vx: f64,
    pub(super) down: f64,
}

impl Bonus {
    pub(super) fn read(e: &Value) -> Option<Self> {
        let (mega, behavior, settings) = match e["itemKindRaw"].as_i64()? {
            2 => (false, 0x020d38c0, 0x1081),
            4 => (true, 0x020d361c, 0x1085),
            _ => return None,
        };
        let key = e["settings"].as_u64()?;
        let owner = (key >> 16) as usize;
        if owner > 1
            || (key & 0xffff) != settings
            || e["objectId"] != 31
            || e["category"] != "item"
            || e["state"] != 1
            || e["itemBehaviorStepRaw"] != 1
            || e["itemBehaviorFunctionRaw"] != behavior
            || e["entityUpdateStateRaw"] != 0
            || !e["coinDisplayClock"].is_null()
            || !matches!(e["vel"]["x"].as_i64(), Some(-4096 | 4096))
        {
            return None;
        }
        let down = -e["vel"]["y"].as_f64()? / 4096.;
        if !(-4.0..=4.0).contains(&down) {
            return None;
        }
        Some(Self {
            id: e["actorGuid"].as_i64()?,
            mega,
            owner,
            x: e["pos"]["x"].as_f64()? / 4096.,
            y: -e["pos"]["y"].as_f64()? / 4096.,
            vx: e["vel"]["x"].as_f64()? / 4096.,
            down,
        })
    }

    /// A bouncing Mega turns at the floor. Distance to its issuer alone
    /// is a poor predictor. Compare *both* positions at the projected landing,
    /// including the path chosen by the player trying to intercept it.
    pub(super) fn advance(
        &mut self,
        w: &World<'_>,
        ours: Motion,
        theirs: Option<(f64, f64)>,
    ) -> Option<()> {
        self.x = (self.x + self.vx).rem_euclid(1024.);
        let side = if self.mega { 18. } else { 8. };
        if known_tile(
            w,
            self.x + side * self.vx,
            self.y - if self.mega { 5. } else { 7. },
        )? {
            self.vx = -self.vx;
        }
        let old = self.y;
        self.down = (self.down + 0.1875).min(4.);
        self.y += self.down;
        // A Starman can strike the underside of a used box, including
        // when it enters the column from a broken adjacent brick. The
        // measured rebound is downwards at 2px/f from 15px below the tile.

        if !self.mega && self.down < 0. && known_tile(w, self.x, self.y - 15.)? {
            self.y = ((self.y - 15.) / 16.).floor() * 16. + 31.;
            self.down = 2.;
            return Some(());
        }
        if self.down > 0. && known_tile(w, self.x, self.y)? {
            if known_tile(w, self.x, old - 0.001)? {
                return None;
            }
            self.y = (self.y / 16.).floor() * 16.;
            self.down = if self.mega { -2. } else { -4. };
            if self.mega {
                let mut dx = wrap(ours.x, self.x);
                if let Some((x, y)) = theirs {
                    let other = wrap(x, self.x);
                    if other.powi(2) + (y - self.y).powi(2)
                        < dx.powi(2) + (ours.depth - self.y).powi(2)
                    {
                        dx = other;
                    }
                }
                self.vx = if dx > 0. { -1. } else { 1. };
            }
        }
        Some(())
    }

    fn intersects(self, center: (f64, f64), body: Body, inset: f64) -> bool {
        let (hw, hh) = if self.mega { (14., 16.) } else { (7., 8.) };
        wrap(center.0, self.x).abs() < body.hw + hw - inset
            && (center.1 - (self.y - hh)).abs() < body.hh + hh - inset
    }
    pub(super) fn contact(
        mut self,
        w: &World<'_>,
        us: Body,
        rival: &Rival,
        points: &[Point],
        inset: f64,
    ) -> Option<usize> {
        for (i, p) in points.iter().enumerate().take(super::LOOKAHEAD) {
            let their_position = rival.at(i);
            self.advance(w, p.state, their_position)?;
            if let Some((x, y)) = their_position {
                let b = rival.body;
                if self.intersects((x + b.cx, y - b.cy), b, 0.) {
                    return None;
                }
            }
            if self.intersects(us.center(p.state), us, inset) {
                return Some(i + 1);
            }
        }
        None
    }
}

pub(super) struct Rival {
    body: Body,
    path: Vec<Motion>,
    initial: Option<(f64, f64, f64, f64)>,
}

impl Rival {
    pub(super) fn read(w: &World<'_>) -> Self {
        let player = w.other;
        let initial = if player["found"] == 1 && player["dead"] == 0 {
            let val = |v: &Value| v.as_f64().unwrap_or_default() / 4096.;
            Some((
                val(&player["pos"]["x"]),
                -val(&player["pos"]["y"]),
                val(&player["vel"]["x"]),
                -val(&player["vel"]["y"]),
            ))
        } else {
            None
        };
        Self {
            body: Body::player(
                player,
                w.other_raw["currentPowerupRaw"]
                    .as_i64()
                    .unwrap_or_default(),
            ),
            path: super::super::opponent::forecast(w, super::LOOKAHEAD).points,
            initial,
        }
    }
    fn at(&self, i: usize) -> Option<(f64, f64)> {
        let (x, y, vx, vy) = self.initial?;
        let t = (i + 1).min(24) as f64;
        Some(
            self.path
                .get(i)
                .map_or((x + vx * t, y + vy * t.min(6.)), |p| (p.x, p.depth)),
        )
    }
}
