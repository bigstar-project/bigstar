//! Flight of a normal player fireball on observed tiles.
use crate::junior::observation::{num, solid};

pub(crate) mod scheduled;

type Position = (f64, f64);

const MUTABLE_OR_NONFLAT: i64 = 4 | 8 | 16 | 32 | 512 | 4096 | 8192 | 16384;

pub(crate) struct Track {
    pub(crate) points: Vec<Position>,
    pub(crate) reason: &'static str,
}

pub(crate) fn observed(e: &serde_json::Value) -> Option<(Position, Position)> {
    let owner = e["owner"].as_i64();
    if e["category"].as_str() != Some("player_fireball")
        || !matches!(owner, Some(0 | 1))
        || e["kind"].as_i64() != owner
        || e["ownerVerified"].as_i64() != Some(1)
        || e["state"].as_i64() != Some(1)
        || e["flags"].as_i64() != Some(0)
        || !matches!(e["vel"]["x"].as_i64(), Some(-14848 | 14848))
        || !e["vel"]["y"]
            .as_i64()
            .is_some_and(|v| (-16384..=16384).contains(&v))
        || e["pos"]["x"].as_i64().is_none()
        || e["pos"]["y"].as_i64().is_none()
    {
        return None;
    }
    Some((
        (num(&e["pos"]["x"]) / 4096., -num(&e["pos"]["y"]) / 4096.),
        (num(&e["vel"]["x"]) / 4096., num(&e["vel"]["y"]) / 4096.),
    ))
}

fn tile(mask: &impl Fn((i64, i64)) -> Option<i64>, x: f64, depth: f64) -> Option<i64> {
    mask((
        ((x / 16.0).floor() as i64).rem_euclid(64),
        (depth / 16.0).floor() as i64,
    ))
}

fn clear_hull(
    mask: &impl Fn((i64, i64)) -> Option<i64>,
    a: Position,
    b: Position,
) -> Result<(), &'static str> {
    // updateSideSensorPoint subtracts one whole pixel as well as the configured
    // four-pixel offset on the left. The terrain pass precedes actor collisions.
    if b.0 < a.0
        && ((b.0 - 5.) / 16.).floor() != ((b.0 - 4.) / 16.).floor()
        && matches!(
            tile(mask, b.0 - 5., b.1 - 4.),
            Some(1 | 0x81 | 0x8009 | 0xd009)
        )
    {
        return Err("side_or_ceiling_contact");
    }
    // The remaining sweep also covers the top sensor eight pixels above the ball.
    for x in
        ((a.0.min(b.0) - 4.0) / 16.0).floor() as i64..=((a.0.max(b.0) + 4.0) / 16.0).floor() as i64
    {
        for y in ((a.1.min(b.1) - 8.0) / 16.0).floor() as i64
            ..=((a.1.max(b.1) - 1.0 / 4096.0) / 16.0).floor() as i64
        {
            let value = mask((x.rem_euclid(64), y)).ok_or("unknown_terrain")?;
            if value & MUTABLE_OR_NONFLAT != 0 {
                return Err("mutable_or_nonflat_terrain");
            }
            if solid(Some(value)) {
                return Err("side_or_ceiling_contact");
            }
        }
    }
    Ok(())
}

/// At the upper corner of a visible grass stair, the ROM's side point is 4px
/// above the fireball's origin. The rectangular sweep includes space below it.
fn stair_lip(
    mask: &impl Fn((i64, i64)) -> Option<i64>,
    old: Position,
    next: Position,
    vx: f64,
    vy: f64,
) -> Option<(f64, f64)> {
    const STAIR: i64 = 0xd009;
    let (x, depth) = old;
    let (nx, ny) = next;
    let top = (ny / 16.).floor() * 16.;
    if vy >= 0. || (depth - top).abs() > 4. {
        return None;
    }
    let side = nx + 4. * vx.signum();
    for xx in [x - 4., x + 4., nx - 4., nx + 4.] {
        if tile(mask, xx, top - 1.) != Some(0) || !matches!(tile(mask, xx, top), Some(0 | STAIR)) {
            return None;
        }
    }
    match tile(mask, nx, top)? {
        STAIR if depth <= top || (x / 16.).floor() != (nx / 16.).floor() => Some((top, 4.)),
        // The rear edge can leave the stair's column while the centre falls
        // below its top. The bounding sweep crosses the corner, but neither
        // the bottom point nor the new leading side point touches the stair.
        0 if depth <= top
            && ny > top
            && tile(mask, x - 4. * vx.signum(), top) == Some(STAIR)
            && [nx - 4., nx, nx + 4., nx + if vx < 0. { -5. } else { 4. }]
                .iter()
                .all(|&px| tile(mask, px, top) == Some(0)) =>
        {
            Some((ny, (vy - 0.4375).max(-4.)))
        }
        0 if tile(mask, side, top) == Some(STAIR) && ny - 4. < top => {
            Some((ny, (vy - 0.4375).max(-4.)))
        }
        _ => None,
    }
}

pub(crate) fn project<const STAIR_LIPS: bool>(
    position: Position,
    velocity: Position,
    frames: usize,
    mask: &impl Fn((i64, i64)) -> Option<i64>,
) -> Track {
    project_bounded::<STAIR_LIPS>(position, velocity, frames.min(48), mask)
}

// Some running approaches remain within the same visible stretch longer than
// the ordinary shot evaluator's 48 updates. Stop at the same unknown geometry.
pub(crate) fn project_bounded<const STAIR_LIPS: bool>(
    position: Position,
    velocity: Position,
    frames: usize,
    mask: &impl Fn((i64, i64)) -> Option<i64>,
) -> Track {
    project_with_tiles_at::<STAIR_LIPS>(position, velocity, frames, &|_, key| mask(key))
}

pub(crate) fn project_with_tiles_at<const STAIR_LIPS: bool>(
    (mut x, mut depth): Position,
    (vx, mut vy): Position,
    frames: usize,
    mask_at: &impl Fn(usize, (i64, i64)) -> Option<i64>,
) -> Track {
    let frames = frames.min(144);
    let mut points = Vec::with_capacity(frames);
    for step in 1..=frames {
        let mask = &|key| mask_at(step, key);
        let nx = x + vx;
        let mut ny = depth - vy;
        let mut nvy = (vy - 0.4375).max(-4.0);
        let next = (|| {
            let value = tile(mask, nx, ny).ok_or("unknown_terrain")?;
            if value & MUTABLE_OR_NONFLAT != 0 {
                return Err("mutable_or_nonflat_terrain");
            }
            if solid(Some(value)) {
                let floor = (ny / 16.0).floor() * 16.0;
                let above = tile(mask, nx, floor - 1.0 / 4096.0).ok_or("unknown_terrain")?;
                if above & MUTABLE_OR_NONFLAT != 0 {
                    return Err("mutable_or_nonflat_terrain");
                }
                if vy >= 0.0 || depth > floor || solid(Some(above)) {
                    return Err("nonflat_contact");
                }
                ny = floor;
                nvy = 4.0;
            }
            clear_hull(mask, (x, depth), (nx, ny))
        })();
        if let Err(reason) = next {
            if STAIR_LIPS && reason == "mutable_or_nonflat_terrain" {
                let Some(next) = stair_lip(mask, (x, depth), (nx, depth - vy), vx, vy) else {
                    return Track { points, reason };
                };
                (ny, nvy) = next;
            } else {
                return Track { points, reason };
            }
        }
        points.push((nx, ny));
        (x, depth, vy) = (nx, ny, nvy);
    }
    Track {
        points,
        reason: "horizon",
    }
}
