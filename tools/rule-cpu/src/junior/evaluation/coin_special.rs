//! On the grass course an eight-coin item follows its owner, fixes its x
//! when the display ends, and only then starts accelerating downwards.
//! The original policy adjusts only horizontal input. The landing experiment
//! also tests takeoffs and who will reach the column first.

pub(crate) mod landing;

pub(crate) mod placement;
use super::{evaluate, known_tile, ordinary_state, potential_pickup_frame, Body};
use crate::junior::types::{Assessment, Candidate, GoalKind, World};
use crate::junior::{
    observation::{array, buttons, wrap},
    physics::Point,
};
use serde_json::Value;

use super::coin_fall::{CoinFall as Special, GRAVITY};

impl Special {
    fn read(w: &World<'_>, e: &Value) -> Option<Self> {
        Self::read_for(w, e, w.player, 14)
    }

    fn read_for(w: &World<'_>, e: &Value, owner: usize, last: u64) -> Option<Self> {
        Self::for_item(w, e, owner, last, Self::special_key(e)?)
    }

    fn special_key(e: &Value) -> Option<u64> {
        match e["itemKindRaw"].as_i64()? {
            2 => Some(0x1081), // Starman
            4 => Some(0x1085), // Mega Mushroom
            _ => None,
        }
    }

    fn touch(&self, w: &World<'_>, body: Body, points: &[Point], inset: f64) -> Option<usize> {
        self.contact(w, body, points, inset, |_, _, _| false)
    }

    fn contact(
        &self,
        w: &World<'_>,
        body: Body,
        points: &[Point],
        inset: f64,
        mut contested: impl FnMut(usize, f64, f64) -> bool,
    ) -> Option<usize> {
        let first = self.anchor_in;

        let fixed = first == 0;
        let x = if fixed {
            self.x
        } else {
            points.get(first - 1)?.state.x
        };
        let mut y = self.depth;
        let mut speed = self.speed;
        for (i, p) in points.iter().take(first + 44).enumerate() {
            let frame = i + 1;
            if frame < first {
                continue;
            }
            if frame > first {
                speed += GRAVITY;
                y += speed;
            }
            // A bounce changes vx and the gravity model. Do not extrapolate
            // beyond the observed vertical phase or through scenery.
            if speed > 7. || known_tile(w, x, y)? || contested(i, x, y) {
                return None;
            }
            let (cx, cy) = body.center(p.state);
            // Object 31 normally uses (cx,cy,hw,hh)=(0,8,7,8).
            // Settings subtype 5 initializes a double-sized rectangle.
            // The original Mega catch at 4138 was 17.71px off-center.
            let (hw, hh) = if self.kind == 4 { (14., 16.) } else { (7., 8.) };
            if wrap(cx, x).abs() < body.hw + hw - inset && (cy - (y - hh)).abs() < body.hh + hh {
                return Some(frame);
            }
        }
        None
    }
}

fn on_solid_ground(w: &World<'_>, path: &[Point], hit: usize) -> bool {
    support_after(w, path, hit, |_, _, _| false)
}

fn support_after(
    w: &World<'_>,
    path: &[Point],
    hit: usize,
    returns: impl Fn(usize, f64, f64) -> bool,
) -> bool {
    path.get(hit - 1..).is_some_and(|tail| {
        tail.windows(w.step).enumerate().any(|(start, win)| {
            win.iter().enumerate().all(|(i, p)| {
                p.state.grounded
                    && [-4., 4.].iter().all(|dx| {
                        let (x, y) = (p.state.x + dx, p.state.depth + 1.);
                        known_tile(w, x, y) == Some(true) || returns(hit + start + i, x, y)
                    })
            })
        })
    })
}

pub(crate) fn catch(
    w: &World<'_>,
    base: &Candidate,
    old: &Assessment,
) -> Option<(Candidate, Assessment)> {
    let mut specials = array(&w.decision["observation"]["entities"])
        .iter()
        .filter_map(|e| Special::read(w, e));
    let item = specials.next()?;
    let body = Body::player(w.me, w.form);
    if specials.next().is_some()
        || w.step != 6
        || w.input_delay != 2
        || w.decision["observation"]["stage"]["id"] != 0
        || !ordinary_state(w)
        || !crate::junior::self_forecast::enabled(w)
        || w.raw["requestedPowerupRaw"] != w.form
        || !body.known
        || old.immediate_danger
        || base.inputs.first()? & (128 | 1024) != 0
        || item.touch(w, body, &old.points, 0.).is_some()
    {
        return None;
    }
    let star = matches!(
        base.goal.kind,
        GoalKind::NaturalStar | GoalKind::DroppedStar
    ) && potential_pickup_frame(w, &base.goal, &old.points).is_some();
    let mut best: Option<(f64, Candidate, Assessment)> = None;
    for dir in [-1, 0, 1] {
        let horizontal = if dir == 0 { 0 } else { buttons(dir) };
        if base.inputs[0] & 48 == horizontal {
            continue;
        }
        for hold in [6, 12, 18, 30, 48] {
            let mut p = base.clone();
            p.inputs.resize(w.horizon, *base.inputs.last()?);
            for m in p.inputs.iter_mut().take(hold) {
                *m = (*m & !48) | horizontal;
            }
            p.id = format!("catch_coin_special:{}:{dir}:{hold}", item.kind);
            let a = evaluate(w, &p);
            if a.immediate_danger
                || a.components["risk_penalty"].as_f64()? > 0.
                || a.components["unsupported_descent_penalty"].as_f64()? > 0.
                || a.components["unknown_terrain_fraction"].as_f64()? > 0.
            {
                continue;
            }
            let Some(hit) = item.touch(w, body, &a.points, 2.) else {
                continue;
            };
            if hit <= w.input_delay || !on_solid_ground(w, &a.points, hit) {
                continue;
            }
            let still_gets = star && potential_pickup_frame(w, &base.goal, &a.points).is_some();
            if star && !still_gets {
                continue;
            }
            let rank = a.score - (hit as f64) * 0.5 - (hold as f64) * 0.05;
            if best.as_ref().is_none_or(|(v, _, _)| rank > *v) {
                p.reason = format!(
                    "Intercept the falling coin item in {hit} frames with horizontal input"
                );
                p.inputs.truncate(w.step);
                best = Some((rank, p, a));
            }
        }
    }
    best.map(|(_, p, a)| (p, a))
}
