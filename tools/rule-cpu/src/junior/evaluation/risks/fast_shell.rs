//! A thrown Koopa shell can travel faster than the ordinary 2–3 px/f model.
//! Predict only the observed flat run and stop before any unverified bounce.
use crate::junior::types::World;
use serde_json::Value;

pub(super) struct Flight {
    pub positions: Vec<(f64, f64)>,
    pub reflected: bool,
}

pub(super) fn thrown(w: &World<'_>, e: &Value, frames: usize) -> Option<Flight> {
    let vx = e["vel"]["x"].as_i64()?;
    let vy = e["vel"]["y"].as_i64()?;
    if e["objectId"] != 94
        || e["state"] != 1
        || e["koopaBehaviorFunctionRaw"] != 0x020df9f8
        || e["koopaBehaviorStepRaw"] != 1
        || e["koopaShellModeRaw"] != 1
        || !(8192..=16384).contains(&vx.unsigned_abs())
    {
        return None;
    }
    let x = e["pos"]["x"].as_i64()? as f64 / 4096.;
    let y = -(e["pos"]["y"].as_i64()? as f64) / 4096.;
    let grounded = match (
        e["entityUpdateStateRaw"].as_i64()?,
        e["koopaCollisionRaw"].as_i64()?,
    ) {
        (7, 0) if (-16384..=0).contains(&vy) => false,
        (9, 256) if vy == -3328 && vx.unsigned_abs() != 16384 && y.rem_euclid(16.) == 0. => true,
        _ => return None,
    };
    let pipes = crate::junior::self_forecast::spawn_pipe::registered(w);
    Some(flight(
        (x, y),
        (vx as f64 / 4096., vy as f64 / 4096.),
        grounded,
        frames,
        |x, y| super::known_tile(w, x, y),
        |x, y, t| pipes.iter().any(|pipe| pipe.body_overlap(x, y, t)),
    ))
}

fn flight(
    (mut x, mut y): (f64, f64),
    (mut vx, mut vy): (f64, f64),
    mut grounded: bool,
    frames: usize,
    terrain: impl Fn(f64, f64) -> Option<bool>,
    on_pipe: impl Fn(f64, f64, usize) -> bool,
) -> Flight {
    let mut path = Vec::with_capacity(frames);
    let mut reflected = false;
    for t in 1..=frames {
        x += vx;
        if grounded {
            if terrain(x, y + 1.) != Some(true) {
                break;
            }
        } else {
            vy = (vy - 768. / 4096.).max(-4.);
            let to = y - vy;
            match terrain(x, to) {
                Some(false) => y = to,
                Some(true) => {
                    let top = (to / 16.).floor() * 16.;
                    if y > top || terrain(x, top - 1.) != Some(false) {
                        break;
                    }
                    grounded = true;
                    y = top;
                }
                None => break,
            }
        }
        // D502/D504: the side sensor triggers a turn first. Position
        // clipping can occur on that update but is not mandatory.
        let calibrated = false;
        let front = x + if calibrated && vx > 0. {
            6.
        } else {
            vx.signum() * 7.
        };
        if on_pipe(x, y, t) || (calibrated && on_pipe(front, y, t)) {
            break;
        }
        match [6., 9.].map(|h| terrain(front, y - h)) {
            [Some(false), Some(false)] => {}
            [Some(true), Some(true)] if calibrated && !reflected => {
                let wall = (front / 16.).floor() * 16.;
                let clamped = if vx > 0. {
                    x.min(wall - 5. - 1. / 4096.)
                } else {
                    x.max(wall + 16. + 6.)
                };
                if terrain(clamped, y + 1.) != Some(true) || terrain(clamped, y - 6.) != Some(false)
                {
                    break;
                }
                x = clamped;
                vx = -vx;
                reflected = true;
            }
            _ => break,
        }
        path.push((x.rem_euclid(1024.), y));
    }
    Flight {
        positions: path,
        reflected,
    }
}

pub(super) fn forecast(w: &World<'_>, e: &Value, frames: usize) -> Option<Vec<(f64, f64)>> {
    let vx = e["vel"]["x"].as_i64()?;
    if e["objectId"] != 94
        || e["state"] != 1
        || e["entityUpdateStateRaw"] != 9
        || e["koopaBehaviorFunctionRaw"] != 0x020df9f8
        || e["koopaBehaviorStepRaw"] != 1
        || e["koopaShellModeRaw"] != 1
        || e["koopaCollisionRaw"].as_i64()? & 0x100 == 0
        || e["vel"]["y"] != -3328
        || vx.unsigned_abs() != 16384
    {
        return None;
    }
    let x = e["pos"]["x"].as_i64()? as f64 / 4096.;
    let depth = -e["pos"]["y"].as_i64()? as f64 / 4096.;
    if depth.rem_euclid(16.) != 0. {
        return None;
    }
    let pipes = crate::junior::self_forecast::spawn_pipe::registered(w);
    Some(straight(
        x,
        depth,
        vx as f64 / 4096.,
        frames,
        |x, y| super::known_tile(w, x, y),
        |x, f| pipes.iter().any(|p| p.body_overlap(x, depth, f)),
    ))
}

fn straight(
    mut x: f64,
    y: f64,
    vx: f64,
    frames: usize,
    terrain: impl Fn(f64, f64) -> Option<bool>,
    on_pipe: impl Fn(f64, usize) -> bool,
) -> Vec<(f64, f64)> {
    let mut out = Vec::with_capacity(frames);
    for f in 1..=frames {
        let next = x + vx;
        let leading = next + vx.signum() * 6.;
        if terrain(next, y + 1.) != Some(true)
            || [6., 9.]
                .into_iter()
                .any(|height| terrain(leading, y - height) != Some(false))
            || on_pipe(next, f)
        {
            break;
        }
        x = next;
        out.push((x.rem_euclid(1024.), y));
    }
    out
}
