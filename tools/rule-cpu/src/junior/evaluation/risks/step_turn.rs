//! On a destructible step, the ordinary grounded walker stops its forecast
//! at the side wall or first unsupported tile. Keep the measured pause and
//! continue the walk into a fall while the visible steps remain in place.
//! Used for the risk of contact only, never as proof an enemy blocks a shot.
use super::{actors, flag, num, terrain_cell, wrap, Tracks, Value, World};

fn visible(w: &World<'_>, x: f64, depth: f64) -> bool {
    [w.me, w.other].iter().any(|p| {
        flag(&p["found"])
            && terrain_cell(
                p,
                wrap(x, num(&p["pos"]["x"]) / 4096.),
                depth + num(&p["pos"]["y"]) / 4096.,
            ) == Some(0xd009)
    })
}

pub(super) fn paths(w: &World<'_>, e: &Value, n: usize) -> Option<Tracks> {
    let x = e["pos"]["x"].as_i64()? as f64 / 4096.;
    let y = -e["pos"]["y"].as_i64()? as f64 / 4096.;
    if w.decision["observation"]["stage"]["id"] != 0
        || e["objectId"] != 83
        || e["state"] != 1
        || e["vel"]["y"] != 0
        || y.rem_euclid(16.) != 0.
        || w.navigator
            .mask((((x / 16.).floor() as i64).rem_euclid(64), (y / 16.) as i64))
            != Some(0xd009)
        || e["entityUpdateStateFound"] != 1
        || e["entityUpdateStateRaw"] != 0
        || e["npcCollidedGroupsRaw"] != 0
        || e["npcStompTriggerRaw"] != 0
        || !flag(&e["npcContactFound"])
        || e["npcColliderHalfWidthRaw"] != 7 * 4096
        || e["npcColliderCenterYRaw"] != 8 * 4096
        || !visible(w, x, y + 1.)
    {
        return None;
    }
    let vx = e["vel"]["x"].as_i64()?;
    let turns: &[i64] = match (e["goombaBehaviorFunctionRaw"].as_i64()?, vx) {
        (0x020e1538, 2048 | -2048) => &[0],
        (0x020e1478, 0) => &[1, 2, 3, 4, 5],
        _ => return None,
    };
    let valid = std::cell::Cell::new(true);
    // Only extend within the currently observed stair and plain grass.
    let marked = std::cell::RefCell::new(std::collections::BTreeSet::new());
    let occupied = |px: f64, depth: f64| {
        let key = (
            ((px / 16.).floor() as i64).rem_euclid(64),
            (depth / 16.).floor() as i64,
        );
        match w.navigator.mask(key) {
            Some(0) => false,
            Some(1) => true,
            Some(0xd009) => {
                if marked.borrow_mut().insert(key) && !visible(w, px, depth) {
                    valid.set(false);
                }
                true
            }
            _ => {
                valid.set(false);
                false
            }
        }
    };
    let mut branches = Vec::with_capacity(turns.len());
    for &pause in turns {
        let (path, end) = actors::ground_goomba(x, y, vx as f64 / 4096., &occupied, n, pause);
        if !valid.get() || path.is_empty() {
            return None;
        }
        let mut track: Vec<_> = path.iter().map(|s| (s.x, s.depth)).collect();
        if end == "unsupported" {
            let last = path.last()?;
            if last.vx.abs() != 0.5 {
                return None;
            }
            let mut falling = e.clone();
            falling["pos"]["x"] = ((last.x * 4096.) as i64).into();
            falling["vel"]["x"] = ((last.vx * 4096.) as i64).into();
            falling["goombaBehaviorFunctionRaw"] = 0x020e1538.into();
            let (tail, why) = actors::short_goomba(&falling, &occupied, n - path.len());
            if !valid.get() || why != "horizon" {
                return None;
            }
            track.extend(tail.into_iter().map(|s| (s.x, s.depth)));
        }
        if track.len() != n {
            return None;
        }
        branches.push(track);
    }
    Some(branches)
}
