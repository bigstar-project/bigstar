//! Continue the observed walk of a green Koopa over an open ledge.
use crate::junior::{evaluation::known_tile, self_forecast::spawn_pipe, types::World};
use serde_json::Value;

pub(super) fn extend_fall(
    w: &World<'_>,
    e: &Value,
    mut path: Vec<(f64, f64)>,
    reason: &'static str,
    frames: usize,
) -> (Vec<(f64, f64)>, &'static str) {
    if !matches!(reason, "support_edge" | "unsupported_state")
        || e["state"] != 1
        || e["settings"] != 0
        || e["entityUpdateStateFound"] != 1
        || e["entityUpdateStateRaw"] != 0
        || e["koopaBehaviorFunctionRaw"] != 0x020dfc58
        || e["koopaBehaviorStepRaw"] != 1
        || e["koopaShellModeRaw"] != 0
        || !matches!(e["vel"]["x"].as_i64(), Some(-2048 | 2048))
    {
        return (path, reason);
    }
    let vx = e["vel"]["x"].as_f64().unwrap() / 4096.;
    let (Some(x), Some(y), Some(vy), Some(flags)) = (
        e["pos"]["x"].as_f64(),
        e["pos"]["y"].as_f64(),
        e["vel"]["y"].as_i64(),
        e["koopaCollisionRaw"].as_i64(),
    ) else {
        return (path, reason);
    };
    let rising = false;
    if (reason == "support_edge" && (vy != 0 || flags & 0x100 == 0))
        || (reason == "unsupported_state"
            && ((!(-16384..0).contains(&vy) && !rising) || flags & 0x100 != 0))
    {
        return (path, reason);
    }
    let (mut x, mut depth) = path.last().copied().unwrap_or((x / 4096., -y / 4096.));
    let mut down = -(vy as f64) / 4096.;
    let start = path.len();
    let pipes = spawn_pipe::registered(w);
    for frame in start + 1..=frames {
        let next_x = x + vx;
        down = (down + 0.1875).min(4.);
        let next_depth = depth + down;
        let front = next_x + vx.signum() * 6.;
        // Stop before a landing, wall or dynamic pipe. The walking actor's
        // turn and landing handlers need their own collision evidence.
        if (down < 0.
            && [-6., 0., 6.]
                .iter()
                .any(|dx| known_tile(w, next_x + dx, next_depth - 16.) != Some(false)))
            || [depth + 0.01, next_depth]
                .into_iter()
                .any(|y| known_tile(w, next_x, y) != Some(false))
            || [6., 9.]
                .into_iter()
                .any(|h| known_tile(w, front, next_depth - h) != Some(false))
            || pipes.iter().any(|p| {
                p.active(frame)
                    && p.overlap(next_x - 6., next_x + 6.)
                    && next_depth >= p.top
                    && next_depth - 16. <= p.bottom
            })
        {
            break;
        }
        x = next_x;
        depth = next_depth;
        path.push((x.rem_euclid(1024.), depth));
    }
    let reason = if path.len() > start {
        "walking_koopa_fall"
    } else {
        reason
    };
    (path, reason)
}
