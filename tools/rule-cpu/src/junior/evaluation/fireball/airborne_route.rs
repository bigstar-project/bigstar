//! Steer an existing jump when a visible rival fireball could reach the carrier from behind.
use super::{forecast_to, phase_overlap, Body, Point, Position, Track, World};

use crate::junior::observation::{array, buttons, flag, wrap};
use crate::junior::types::{Assessment, Candidate};

const HORIZON: usize = 48;

pub(crate) mod rise;

pub(crate) mod under_blocks;

pub(super) fn flight(w: &World<'_>, e: &serde_json::Value, horizon: usize) -> Track {
    if let Some(track) = block_bounce::project(w, e, horizon) {
        return track;
    }
    forecast_to::<true>(e, horizon, &|key| observed_tile(w, key))
}

mod block_bounce;

fn observed_tile(w: &World<'_>, key: (i64, i64)) -> Option<i64> {
    let mask = w.navigator.mask(key)?;
    if mask == 0xd009 {
        // Watch the live state of the destructible stair in at least one camera.
        let visible = [w.me, w.other].iter().any(|p| {
            let x = p["pos"]["x"].as_f64().unwrap_or_default() / 4096.;
            let depth = -p["pos"]["y"].as_f64().unwrap_or_default() / 4096.;
            flag(&p["found"])
                && crate::junior::observation::terrain_cell(
                    p,
                    wrap(key.0 as f64 * 16. + 8., x),
                    key.1 as f64 * 16. + 8. - depth,
                ) == Some(mask)
        });
        if !visible {
            return None;
        }
    }
    Some(mask)
}

struct Flight {
    origin: Position,
    track: Track,
    chasing: bool,
}

fn flights(w: &World<'_>) -> Option<Vec<Flight>> {
    observed_flights(w, |e| Some(flight(w, e, HORIZON)), (256., 152.))
}

fn observed_flights(
    w: &World<'_>,
    mut predict: impl FnMut(&serde_json::Value) -> Option<Track>,
    range: (f64, f64),
) -> Option<Vec<Flight>> {
    let mut result = Vec::new();
    for e in array(&w.decision["observation"]["entities"]) {
        if e["category"] != "player_fireball" || e["state"] != 1 {
            continue;
        }
        if !flag(&e["ownerVerified"]) {
            return None;
        }
        if e["owner"].as_u64()? == w.player as u64 {
            continue;
        }
        let origin = (
            e["pos"]["x"].as_i64()? as f64 / 4096.,
            -(e["pos"]["y"].as_i64()? as f64) / 4096.,
        );
        let gap = wrap(w.motion.x, origin.0);
        let vx = e["vel"]["x"].as_i64()? as f64 / 4096.;
        if gap.abs() > range.0 || (origin.1 - w.motion.depth).abs() > range.1 {
            continue;
        }
        // A normal fireball already ahead of the player and travelling away
        // will keep separating while its horizontal speed exceeds running speed.
        if range.0 < 512.
            && gap * vx < 0.
            && gap.abs() > 20.
            && vx.abs() > w.motion.vx.abs().max(3.)
        {
            continue;
        }
        let track = predict(e)?;
        if track.reason == "unsupported_observed_state" {
            return None;
        }
        result.push(Flight {
            origin,
            track,
            chasing: gap * vx > 0. && w.motion.vx * vx > 0.,
        });
    }
    Some(result)
}

fn contact(
    w: &World<'_>,
    flight: &Flight,
    body: Body,
    points: &[Point],
    extra: f64,
) -> Option<usize> {
    let mut player = body.center(w.motion);
    let mut shot = flight.origin;
    for (i, (p, &ball)) in points.iter().zip(&flight.track.points).enumerate() {
        let next = body.center(p.state);
        if phase_overlap(
            [player, next],
            [shot, ball],
            (body.hw + 3. + extra, body.hh + 3. + extra),
        ) {
            return Some(i + 1);
        }
        player = next;
        shot = ball;
    }
    None
}

pub(in crate::junior::evaluation) struct ApproachShots {
    visible: Vec<Flight>,
}

impl ApproachShots {
    pub(in crate::junior::evaluation) fn observe(w: &World<'_>, frames: usize) -> Option<Self> {
        Self::with_tiles(w, frames, |_, key| observed_tile(w, key))
    }

    fn with_tiles(
        w: &World<'_>,
        frames: usize,
        read: impl Fn(usize, (i64, i64)) -> Option<i64>,
    ) -> Option<Self> {
        use crate::junior::evaluation::projectile_motion::{observed, project_with_tiles_at};
        let tracks = observed_flights(
            w,
            |e| {
                let (p, v) = observed(e)?;
                Some(project_with_tiles_at::<true>(p, v, frames, &read))
            },
            (512., 512.),
        )?;
        Some(Self { visible: tracks })
    }

    pub(in crate::junior::evaluation) fn clear_until(
        &self,
        w: &World<'_>,
        body: Body,
        points: &[Point],
    ) -> bool {
        self.clear_with_bound(w, body, points, false, false)
    }

    fn clear_with_bound(
        &self,
        w: &World<'_>,
        body: Body,
        points: &[Point],
        height: bool,
        over_obstacle: bool,
    ) -> bool {
        self.visible.iter().all(|f| {
            if contact(w, f, body, points, 1.).is_some() {
                return false;
            }
            // An incomplete vertical track cannot certify a close passage.
            // The horizontal speed of a surviving ordinary fireball is fixed.
            let Some(first) = f.track.points.first() else {
                return false;
            };
            let vx = wrap(first.0, f.origin.0);
            points
                .iter()
                .enumerate()
                .skip(f.track.points.len())
                .all(|(i, p)| {
                    let shot_x = f.origin.0 + vx * (i + 1) as f64;
                    if wrap(shot_x, p.state.x + body.cx).abs() > body.hw + vx.abs() + 7. {
                        return true;
                    }
                    // The exact trajectory stops at the wall. Do not assume
                    // the shot vanished. For a short crossing bound its rise
                    // by the full bounce speed from its last known position.
                    let age = i + 1 - f.track.points.len();
                    // On a rising jump a possible impact with a block below
                    // does not remove the projectile. Keep projecting at the
                    // full bounce velocity even if the block is destructible.
                    let block = over_obstacle && f.track.reason == "mutable_or_nonflat_terrain";
                    if !height
                        || age > 12
                        || !(block
                            || matches!(
                                f.track.reason,
                                "side_or_ceiling_contact" | "nonflat_contact"
                            ))
                    {
                        return false;
                    }
                    let last = f.track.points.last().unwrap().1;
                    // At launch a ball inside terrain can snap to the top of
                    // its cell (observed rise 6.879px although vy is capped
                    // at 4). Leave a full extra tile on these crossings.
                    let snap = if over_obstacle { 16. } else { 0. };
                    let a = body.center(points[i - 1].state).1;
                    let b = body.center(p.state).1;
                    last - snap - 4. * age as f64 > a.max(b) + body.hh + 8.
                })
        })
    }
}

pub(crate) fn choose(
    w: &World<'_>,
    base: &Candidate,
    old: &Assessment,
) -> Option<(Candidate, Assessment)> {
    if w.step != 6
        || w.stars == 0
        || w.motion.grounded
        || w.motion.vx.abs() < 0.5
        || !super::super::ordinary_state(w)
        || flag(&w.me["visual"]["starInvincible"])
        || w.raw["transitioningRaw"] != 0
        || w.raw["controlStateRaw"] != 0
        || w.raw["currentPowerupRaw"] != w.raw["requestedPowerupRaw"]
        || base.inputs.first()? & (128 | 1024) != 0
    {
        return None;
    }
    let guard = w.raw["damageCooldownRaw"].as_u64()? as usize;
    if guard >= HORIZON {
        return None;
    }
    let body = Body::player(w.me, w.form);
    if !body.known || body.cx != 0. || !(0. ..=16.).contains(&body.cy) {
        return None;
    }
    let flights = flights(w)?;
    let hit = flights
        .iter()
        .filter(|f| f.chasing)
        .filter_map(|f| contact(w, f, body, &old.points, 0.))
        .filter(|&t| t > w.input_delay && t >= guard)
        .min()?;
    let through = hit + w.step;
    if through > HORIZON || flights.iter().any(|f| f.track.points.len() < through) {
        return None;
    }

    if let Some(choice) = block_bounce::shorter_arc(w, base, old, &flights, body, through) {
        return Some(choice);
    }
    let dir = w.motion.vx.signum() as i64;
    let mut best: Option<(Candidate, Assessment)> = None;
    for steer in [dir, -dir, 0] {
        let direction = buttons(steer);
        if base.inputs[0] & 48 == direction {
            continue;
        }
        let mut plan = base.clone();
        for held in plan
            .inputs
            .iter_mut()
            .take(through.saturating_sub(w.input_delay))
        {
            *held = (*held & !48) | direction;
        }
        let score = super::super::evaluate(w, &plan);
        if score.points.len() < through
            || score.components["risk"]["pit_penalty"].as_f64()?
                > old.components["risk"]["pit_penalty"].as_f64()?
            || score.components["unsupported_descent_penalty"].as_f64()?
                > old.components["unsupported_descent_penalty"].as_f64()?
            || score.components["unknown_terrain_fraction"].as_f64()?
                > old.components["unknown_terrain_fraction"].as_f64()?
            || score.components["risk"]["opponent"]["penalty"].as_f64()?
                > old.components["risk"]["opponent"]["penalty"].as_f64()?
            || score.components["risk"]["entities"]
                .as_array()?
                .iter()
                .any(|e| e["category"] != "player_fireball")
            || flights.iter().any(|f| {
                // A faster fireball can still catch the runner just after the
                // original threat window. Check the planned exit while both
                // trajectories are known, including the next landing.
                let end = { through };
                contact(w, f, body, &score.points[..end], 1.).is_some()
            })
        {
            continue;
        }
        if best.as_ref().is_none_or(|(_, old)| score.score > old.score) {
            plan.id = format!("{}:steer_past_visible_fire", base.id);
            plan.reason =
                "Use horizontal control during the current jump to clear an observed incoming shot"
                    .into();
            best = Some((plan, score));
        }
    }
    best
}
