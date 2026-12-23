//! Physical contacts while the opponent is still in a measured recovery.
//! Stop at the animation bound, before future opponent inputs are needed.
use crate::junior::types::World;
use crate::junior::{
    observation::{flag, wrap},
    physics::Motion,
};
use serde_json::Value;

pub(super) struct LockedOpponent {
    x: f64,
    top: f64,
    width: f64,
    own_offset: f64,
    own_feet: f64,
    after_guard: usize,
    until: usize,
    side_floor: Option<f64>,
    // Motion relative to the initially observed x; x itself includes any
    // small displacement applied by the two-player contact callback.
    moving: Vec<Motion>,
}

pub(super) struct SideContact {
    pub push: f64,
    pub lift: Option<f64>,
    pub stop_next_update: bool,
}

pub(super) fn observed_side_stop(w: &World<'_>) -> bool {
    w.motion.grounded
        && w.motion.vx != 0.
        && w.raw["subActionFlagRaw"]
            .as_u64()
            .is_some_and(|v| v & 0x18000 == 0x18000)
        && w.raw["contactState"]["found"] == true
        && w.raw["contactState"]["targetHorizontalVelocityRaw"] == 0
}

impl LockedOpponent {
    pub(super) fn clears_on_ascent(&self, path: &[crate::junior::physics::Point]) -> bool {
        if self.side_floor.is_none() || !self.moving.is_empty() || self.after_guard != 0 {
            return false;
        }
        let mut grazed = false;
        for (i, p) in path.iter().take(24).enumerate() {
            let s = p.state;
            let dx = wrap(s.x + self.own_offset, self.x).abs();
            if dx > self.width + 1. {
                continue;
            }
            let depth = s.depth + self.own_feet - self.top;
            if depth < -1. {
                continue;
            }
            // The ordinary side callback needs at least 8 pixels of
            // penetration. The shallow top callback is for descending feet.
            // Check the actual post-integration position on every tick.
            if i >= self.until || s.grounded || s.vy <= 0. || depth >= 8. || p.contact.is_some() {
                return false;
            }
            grazed |= dx < self.width && depth > 0.;
        }
        grazed
    }

    pub fn observed(w: &World<'_>, frames: usize) -> Option<Self> {
        let r = w.other_raw;
        let side = r["behaviorFuncRaw"] == 0x021106d8;
        let upright_shell = side
            && r["currentPowerupRaw"] == 5
            && r["requestedPowerupRaw"] == 5
            && w.other["visual"]["shellState"] == 0
            && matches!(r["animationIDRaw"].as_i64(), Some(19 | 45));
        if (!side && r["behaviorFuncRaw"] != 0x021103b8)
            || r["physicsFlagRaw"].as_i64()? & 1024 == 0
            || !(matches!(r["currentPowerupRaw"].as_i64(), Some(0..=2)) || upright_shell)
            || !matches!(w.form, 0..=2)
        {
            return None;
        }
        let after_guard = usize::try_from(w.raw["damageCooldownRaw"].as_u64()?).ok()?;
        if after_guard > 0 && (after_guard >= frames) {
            return None;
        }
        for (player, raw) in [(w.me, w.raw), (w.other, r)] {
            if !flag(&player["found"])
                || flag(&player["dead"])
                || raw["updateLockedRaw"] != 0
                || raw["transitioningRaw"] != 0
                || player["visual"]["starInvincible"] != 0
                || raw["contactState"]["colliderRotationRaw"] != 0
                || !flag(&raw["contactState"]["found"])
            {
                return None;
            }
        }
        if r["damageCooldownRaw"] != 0 {
            return None;
        }
        let clip_frames = match (
            side,
            r["animationIDRaw"].as_i64()?,
            r["behaviorStepRaw"].as_i64()?,
        ) {
            (false, 19 | 45, 3) | (true, 19 | 45, 1..=3) => 30,
            (true, 59 | 60, 3) => 24,
            _ => return None,
        };
        let clock = &r[if side {
            "fireRecoilClock"
        } else {
            "knockbackClock"
        }];
        if clock["settings"].as_u64()? & 0x3fff_ffff != clip_frames * 4096 {
            return None;
        }
        let until = super::hit_animation_updates_left(clock)?.min(frames);
        let (own_x, own_y, ow, oh) = collider(w.me, w.raw)?;
        let (ox, oy, hw, hh) = collider(w.other, r)?;
        let floor = -w.other["pos"]["y"].as_i64()? as f64 / 4096.;
        let x = w.other["pos"]["x"].as_i64()? as f64 / 4096.;
        let vx = w.other["vel"]["x"].as_i64()?;
        // Grounded stomp recovery brakes by 0x140 before integrating x.
        // The last fraction of a pixel of reported speed has no displacement.
        let stops_next = false;
        let still = r["collisionFlagRaw"].as_i64()? & 0x8001 != 0
            && (vx == 0 || stops_next)
            && w.other["vel"]["y"] == -8192
            && r["contactState"]["targetHorizontalVelocityRaw"] == vx;
        if !side && !still {
            return None;
        }
        if side && wrap(w.motion.x, x).abs() > (ow + hw) + until as f64 * 9. {
            return None;
        }
        let moving = if still {
            Vec::new()
        } else {
            recovering_motion(w, x, floor, until)?
        };
        Some(Self {
            x: x + ox,
            top: floor - oy - hh,
            width: ow + hw,
            own_offset: own_x,
            own_feet: oh - own_y,
            after_guard,
            until,
            side_floor: side.then_some(floor),
            moving,
        })
    }

    pub fn can_rebound_again(&self) -> bool {
        // A second contact from above leaves the grounded stomp victim's
        // existing clip running. Its original clock still bounds the forecast.
        false
    }

    pub fn penetration(&self, frame: usize, before: Motion, after: Motion) -> Option<f64> {
        if frame <= self.after_guard
            || frame > self.until
            || before.grounded
            || after.grounded
            || after.vy >= 0.
        {
            return None;
        }
        let (x, top) = if self.moving.is_empty() {
            (self.x, self.top)
        } else {
            let p = self.moving.get(frame - 1)?;
            if !p.grounded {
                return None;
            }
            (self.x + p.x, self.top + p.depth - self.side_floor?)
        };
        if wrap(after.x + self.own_offset, x).abs() >= self.width
            || self.side_floor.is_none() && before.depth + self.own_feet > top
        {
            return None;
        }
        // 0210AFFC compares half the vertical penetration against four
        // pixels at normal scale. This includes lateral entry below the top
        // while descending. The subsequent vertical warp uses that half.
        let raw = ((after.depth + self.own_feet - top) * 4096.) as i64;
        (raw >= 2 && raw / 2 < 4 * 4096).then_some((raw / 2) as f64 / 4096.)
    }

    pub fn ascending_side_rebound(&self, frame: usize, s: Motion) -> Option<f64> {
        let floor = self.side_floor?;
        if frame <= self.after_guard
            || frame > self.until
            || !self.moving.is_empty()
            || s.grounded
            || s.vy <= 0.
        {
            return None;
        }
        let foot = s.depth + self.own_feet;
        if foot > floor || foot - self.top < 8. {
            return None;
        }
        let gap = wrap(s.x + self.own_offset, self.x);
        let overlap = self.width - gap.abs();
        let closing = -gap.signum() * s.vx;
        (overlap > 0. && overlap <= 1. && closing > 1.5 && closing < 3.875)
            .then_some(gap.signum() * 2.5)
    }

    /// The side callback runs after both bodies have moved. Before either
    /// side can be displaced, the US handler subtracts half a pixel from
    /// half of the overlap. The low-speed branch arms a bump only above
    /// 0x1800 of closing speed (02109BF4..02109D90, mirrored at 02109FD4).
    pub fn side_contact(
        &mut self,
        frame: usize,
        s: Motion,
        clearance: impl Fn(f64, f64) -> bool,
    ) -> Option<SideContact> {
        if frame <= self.after_guard || frame > self.until || !s.grounded || s.vy != -2. {
            return None;
        }
        let floor = self.side_floor?;
        let (x, vx) = if self.moving.is_empty() {
            if floor != s.depth {
                return None;
            }
            (self.x, 0.)
        } else {
            let p = self.moving.get(frame - 1)?;
            if !p.grounded || p.depth != s.depth {
                return None;
            }
            (self.x + p.x, p.vx)
        };
        let gap = wrap(s.x + self.own_offset, x);
        let overlap = ((self.width - gap.abs()) * 4096.) as i64;
        if gap == 0. || overlap <= 0 {
            return None;
        }
        let away = gap.signum();
        let closing = -away * (s.vx - vx);
        if closing >= 3.875 {
            return None;
        }
        let push = away * (overlap / 2 - 2048).max(0) as f64 / 4096.;
        if push != 0. && !(clearance(s.x + push, s.depth) && clearance(x - push, s.depth)) {
            return None;
        }
        self.x -= push;
        Some(SideContact {
            push,
            lift: (closing > 1.5).then_some(away * 1.5),
            // 02109E20..02109E94 writes +B4, not the completed update's
            // displacement. Pushing against a stationary body at low speed
            // therefore restarts acceleration on the following update.
            stop_next_update: vx == 0. && closing > 0. && closing <= 1.5,
        })
    }
}

pub(super) fn struck_rival(w: &World<'_>, until: usize) -> Option<Vec<Motion>> {
    let (x, depth) = crate::junior::candidates::position(w.other)?;
    let mut path = recovering_motion(w, x, depth, until)?;
    for pt in &mut path {
        pt.x += x;
    }
    Some(path)
}

fn recovering_motion(w: &World<'_>, x: f64, depth: f64, until: usize) -> Option<Vec<Motion>> {
    let raw = w.other_raw;
    let me = w.other;
    let form = raw["currentPowerupRaw"].as_i64()?;
    let motion = Motion {
        x,
        depth,
        vx: me["vel"]["x"].as_i64()? as f64 / 4096.,
        vy: me["vel"]["y"].as_i64()? as f64 / 4096.,
        facing: raw["facing"].as_i64()?,
        grounded: raw["collisionFlagRaw"].as_i64()? & 0x8001 != 0
            && raw["actionFlagRaw"].as_i64()? & 4 == 0,
        turn_remaining: 0,
        edge_remaining: 0,
    };
    let other = World {
        player: 1 - w.player,
        me,
        raw,
        motion,
        form,
        other: w.me,
        other_raw: w.raw,
        stars: w.other_stars,
        other_stars: w.stars,
        previous: 0,
        pending_inputs: vec![0; w.input_delay],
        ..*w
    };
    // During this prefix the bump handler ignores movement inputs. The same
    // ordinary integrator is used from either seat. Its recovery branch
    // excludes further opponent forecasts, and stops at uncertain geometry.
    let hit = super::hit_recovery::HitRecovery::observed_body(&other, form == 5)?;
    let (path, _) = super::forecast_ordinary_on_surfaces(
        &other,
        &vec![0; until],
        crate::junior::physics::ForecastOptions {
            height: if form == 0 { 16. } else { 27. },
            counter_landing_turn: true,
        },
        &super::spawn_pipe::for_movement(&other),
        &super::returning_block::observed(&other),
        super::ContactStart {
            recoil: Some(hit),
            air_wall: super::air_wall::AirWall::observed(&other),
        },
        |_, tile| tile,
    );
    if path.is_empty() {
        return None;
    }
    Some(
        path.into_iter()
            .map(|p| Motion {
                x: p.state.x - x,
                ..p.state
            })
            .collect(),
    )
}

pub(super) fn collider(p: &Value, raw: &Value) -> Option<(f64, f64, f64, f64)> {
    let h = &p["hitbox"];
    let a = &raw["contactState"];
    if !flag(&h["found"]) || h["fixedPointShift"] != 12 || a["fixedPointShift"] != 12 {
        return None;
    }
    let hx = h["halfWidth"].as_i64()?;
    let hy = h["halfHeight"].as_i64()?;
    if !(1..=65536).contains(&hx) || !(1..=131072).contains(&hy) {
        return None;
    }
    Some((
        a["activeCenterOffsetXRaw"].as_i64()? as f64 / 4096.,
        a["activeCenterOffsetYRaw"].as_i64()? as f64 / 4096.,
        hx as f64 / 4096.,
        hy as f64 / 4096.,
    ))
}
