//! The US ID267 Collider, never a rasterized approximation of the pipe sprite.
//! Growth and unknown states are excluded. Countdown expiry is applied per frame.
use crate::junior::observation::{array, int};
use crate::junior::types::World;

#[derive(Clone, Copy, Debug)]
pub(crate) struct Pipe {
    pub left: f64,
    pub right: f64,
    pub top: f64,
    pub bottom: f64,
    pub remaining: usize,
}

#[derive(Clone, Copy)]
pub(super) enum CornerContact {
    Toe(f64),
    Side(i64, f64),
}

impl Pipe {
    pub fn active(self, frame: usize) -> bool {
        frame < self.remaining
    }

    pub fn overlap(self, left: f64, right: f64) -> bool {
        // The stage wraps horizontally at 1024px; preserve continuous bounds.
        let center = (left + right) * 0.5;
        let shift = ((center - (self.left + self.right) * 0.5) / 1024.0).round() * 1024.0;
        right >= self.left + shift && left <= self.right + shift
    }

    pub fn supports(self, x: f64, depth: f64, frame: usize) -> bool {
        self.active(frame) && depth == self.top && self.overlap(x - 5.0, x + 4.0)
    }

    pub fn body_overlap(self, x: f64, depth: f64, frame: usize) -> bool {
        self.active(frame) && depth > self.top && depth < self.bottom && self.overlap(x, x)
    }

    pub(super) fn descending_corner(
        self,
        x: f64,
        depth: f64,
        next_x: f64,
        next_depth: f64,
        frame: usize,
    ) -> Option<CornerContact> {
        if !self.active(frame)
            || depth <= self.top
            || depth > self.top + 4.
            || next_depth <= depth
            || self.overlap(x - 5., x + 4.)
        {
            return None;
        }
        if self.overlap(next_x - 5., next_x + 4.) {
            return Some(CornerContact::Toe(self.top));
        }
        if next_depth <= self.top + 4. {
            return None;
        }
        let wrap = crate::junior::observation::wrap;
        for (side, face) in [(1, self.left - 8.), (-1, self.right + 9.)] {
            let inside = wrap(next_x, face) * side as f64;
            if inside > 0. && inside <= 8. {
                return Some(CornerContact::Side(side, next_x + wrap(face, next_x)));
            }
        }
        None
    }

    pub(super) fn slide_face(
        self,
        x: f64,
        depth: f64,
        side: i64,
        heights: [f64; 2],
        frame: usize,
    ) -> bool {
        let edge = if side > 0 {
            self.left - 8.
        } else {
            self.right + 9.
        };
        self.active(frame)
            && crate::junior::observation::wrap(x, edge) == 0.
            && heights
                .iter()
                .all(|h| depth - h > self.top && depth - h < self.bottom)
    }

    pub(super) fn side_limit(
        self,
        x: f64,
        next_x: f64,
        depth: f64,
        side: i64,
        heights: [f64; 2],
        frame: usize,
    ) -> Option<f64> {
        if side == 0
            || !self.active(frame)
            || !heights
                .iter()
                .any(|h| depth - h > self.top && depth - h < self.bottom)
        {
            return None;
        }
        // The collider stores its rightmost occupied pixel (width minus one).
        // The raw origins observed at a side hit are left-8 and right+9.
        let limit = if side > 0 {
            self.left - 8.
        } else {
            self.right + 9.
        };
        let limit = x + crate::junior::observation::wrap(limit, x);
        let dir = side as f64;
        ((x - limit) * dir <= 0. && (next_x - limit) * dir >= 0.).then_some(limit)
    }
}

pub(crate) fn observed(_world: &World<'_>) -> Vec<Pipe> {
    Vec::new()
}
pub(super) fn for_movement(world: &World<'_>) -> Vec<Pipe> {
    registered(world)
}
pub(crate) fn registered(world: &World<'_>) -> Vec<Pipe> {
    array(&world.decision["observation"]["entities"])
        .iter()
        .filter_map(|entity| {
            let c = &entity["spawnPipeCollider"];
            let state = entity["state"].as_i64()?;
            let last_frame = state == 257
                && c["behavior"].as_i64() == Some(0x02120e40)
                && c["step"].as_i64() == Some(1)
                && c["timer"].as_i64() == Some(0);
            if int(&entity["objectId"]) != 267
                || !(state == 1 || last_frame)
                || int(&c["revision"]) != 1
                || int(&c["fixedPointShift"]) != 12
                || int(&c["registered"]) != 1
                || int(&c["height"]) != 0x30000
            {
                return None;
            }
            let [left, top, right, bottom] = ["left", "top", "right", "bottom"]
                .map(|key| c[key].as_i64())
                .map(|v| v.map(|n| n as f64 / 4096.0));
            let (left, top, right, bottom) = (left?, -top?, right?, -bottom?);
            if right - left != 31.0 || bottom - top != 48.0 {
                return None;
            }
            let remaining = match c["behavior"].as_i64()? {
                // Once waiting ends, ROM starts a 180f deletion countdown.
                0x02120f64 => 180,
                0x02120e40 if c["step"].as_i64() == Some(1) => {
                    let timer = c["timer"].as_i64()?;
                    if !last_frame && !(1..=180).contains(&timer) {
                        return None;
                    }
                    // On the native update that decrements 1 to 0, the player
                    // still collides. Removal precedes the following player step.
                    timer as usize + usize::from(true)
                }
                _ => return None,
            };
            Some(Pipe {
                left,
                right,
                top,
                bottom,
                remaining,
            })
        })
        .collect()
}
