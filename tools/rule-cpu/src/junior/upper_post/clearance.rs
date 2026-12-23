//! Time a shot over the lip of the shelf. A fireball shot one decision
//! earlier can vanish on the side of the very same row of bricks.
use super::*;
use crate::junior::evaluation::{projected_shot_interception, projectile_motion};
use serde_json::{json, Value};

fn oncoming(a: &Assessment) -> Option<(&Value, usize)> {
    let r = &a.components["risk"];
    let [e] = array(&r["entities"]) else {
        return None;
    };
    let at = e["contact_frame"].as_u64()? as usize;
    (r["pit_penalty"].as_f64()? == 0.
        && r["opponent"]["nominal_contact_frame"].is_null()
        && e["category"] == "enemy_goomba"
        && e["collider_observed"] == true)
        .then_some((e, at))
}

fn firing_point(w: &World<'_>, a: &Assessment, t: usize, dir: i64) -> Option<(f64, f64)> {
    let feet = if t == 1 {
        w.motion
    } else {
        a.points.get(t - 2)?.state
    };
    if feet.grounded || feet.facing != dir {
        return None;
    }
    // Measured in subpixels at the preceding player update. The new
    // projectile first moves on the update *after* it appears.
    let shift = if dir == 1 { 58028. } else { -52449. };
    let x = feet.x + shift / 4096.;
    let y = feet.depth - 37361. / 4096.;
    if ![-5., 4.].into_iter().all(|dx| {
        [0., -8.]
            .into_iter()
            .all(|dy| evaluation::known_tile(w, x + dx, y + dy) == Some(false))
    }) {
        return None;
    }
    Some((x, y))
}

// A fireball can bounce on the upper face of an intact brick. Keep
// side collisions, seams and all masks outside this row conservative.
fn mask(w: &World<'_>, k: (i64, i64)) -> Option<i64> {
    let tile = w.navigator.mask(k)?;
    Some(if k.1 == 9 && tile == 0x8011 { 1 } else { tile })
}

fn shot_hits(
    w: &World<'_>,
    enemy: &Value,
    a: &Assessment,
    release: usize,
    dir: i64,
    until: usize,
) -> Option<usize> {
    if release >= until {
        return None;
    }
    let pos = firing_point(w, a, release, dir)?;
    let flight = projectile_motion::project::<false>(
        pos,
        (dir as f64 * 3.625, -3.),
        until - release,
        &|k| mask(w, k),
    );
    let index = projected_shot_interception(w, enemy, &flight.points, release)?;
    Some(release + index + 1)
}

fn observed(w: &World<'_>, enemy: &Value, a: &Assessment, until: usize) -> Option<usize> {
    let clock = &w.raw["fireThrowClock"];
    if clock["speed"] == 4096 && clock["position"] == 16384 {
        let dir = match clock["releaseDirectionRaw"].as_i64()? {
            0 => 1,
            1 => -1,
            _ => return None,
        };
        if let Some(hit) = shot_hits(w, enemy, a, 1, dir, until) {
            return Some(hit);
        }
    }
    array(&w.decision["observation"]["entities"])
        .iter()
        .filter(|e| e["owner"].as_u64() == Some(w.player as u64))
        .filter_map(projectile_motion::observed)
        .filter_map(|(pos, vel)| {
            let flight = projectile_motion::project::<false>(pos, vel, until, &|k| mask(w, k));
            projected_shot_interception(w, enemy, &flight.points, 0).map(|i| i + 1)
        })
        .min()
}

fn guarded(
    mut p: Candidate,
    mut a: Assessment,
    hit: usize,
    contact: usize,
) -> Option<(Candidate, Assessment)> {
    // No credit for a simultaneous enemy collision or an unverified
    // last instant hit. Keep the unmodified threat in the debug record.
    if hit + 1 >= contact {
        return None;
    }
    p.reason = "Clear the walking Goomba on the shelf before landing".into();
    a.components["shelf_interception"] = json!({"fireball":hit,"would_touch":contact});
    Some((p, a))
}

pub(super) fn intercept(
    w: &World<'_>,
    p: Candidate,
    a: Assessment,
) -> Option<(Candidate, Assessment)> {
    if p.id != CLIMB || w.motion.grounded {
        return None;
    }
    let (danger, contact) = oncoming(&a)?;
    let enemies = array(&w.decision["observation"]["entities"]);
    let enemy = enemies
        .iter()
        .find(|e| e["category"] == "enemy_goomba" && e["actorGuid"] == danger["guid"])?;
    if enemy["entityUpdateStateRaw"] == 2 {
        return Some((p, a));
    }
    if enemy["entityUpdateStateRaw"] != 0
        || enemy["state"] != 1
        || enemy["pos"]["y"].as_f64()? != -LEVEL * 4096.
    {
        return None;
    }
    if let Some(at) = observed(w, enemy, &a, contact) {
        return guarded(p, a, at, contact);
    }
    if evaluation::own_projectiles(w).ok()? >= 2
        || !w.raw["fireThrowClock"].is_null()
        || w.input_delay != 2
    {
        return None;
    }
    let dir = w.motion.facing;
    if !matches!(dir, -1 | 1) || w.motion.vx * dir as f64 <= 0. {
        return None;
    }
    let release_y = if w.previous & RUN == 0 { 0 } else { w.step };
    let release = release_y + w.input_delay + 5;
    if release >= contact
        || p.inputs
            .get(..release_y + w.step)?
            .iter()
            .any(|k| k & 48 != buttons(dir))
    {
        return None;
    }
    let mut shot = p;
    for key in &mut shot.inputs[..release_y] {
        *key &= !RUN
    }
    for key in &mut shot.inputs[release_y..release_y + w.step] {
        *key |= RUN
    }
    let changed = evaluation::evaluate(w, &shot);
    let (new_danger, deadline) = oncoming(&changed)?;
    if new_danger["guid"] != enemy["actorGuid"] {
        return None;
    }
    arrival(w, Shelf::find(w)?, &shot.inputs)?;
    let at = shot_hits(w, enemy, &changed, release, dir, deadline)?;
    guarded(shot, changed, at, deadline)
}

pub(super) fn covers_step(
    w: &World<'_>,
    p: &Candidate,
    a: &Assessment,
    guid: i64,
    deadline: usize,
) -> Option<usize> {
    let enemy = array(&w.decision["observation"]["entities"])
        .iter()
        .find(|e| e["category"] == "enemy_goomba" && e["actorGuid"] == guid)?;
    if let Some(t) = observed(w, enemy, a, deadline).filter(|t| *t + 1 < deadline) {
        return Some(t);
    }
    if !w.raw["fireThrowClock"].is_null() || evaluation::own_projectiles(w).ok()? >= 2 {
        return None;
    }
    let press = if w.previous & RUN == 0 { 0 } else { w.step };
    let keys = p.inputs.get(..press + w.step)?;
    if keys
        .iter()
        .enumerate()
        .any(|(i, key)| key & 48 != buttons(-1) || (key & RUN != 0) != (i >= press))
    {
        return None;
    }
    let release = press + w.input_delay + 5;
    shot_hits(w, enemy, a, release, -1, deadline).filter(|hit| *hit + 1 < deadline)
}
