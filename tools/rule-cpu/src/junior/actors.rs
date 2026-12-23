pub use crate::actors::{
    emerging, ground_goomba, ground_koopa, short_goomba, FallingEnemyPoint, ItemPoint,
};
use serde_json::Value;

/// A confirmed flower after its horizontal-follow phase has ended. Native
/// captures distinguish zero-velocity display motion from the actual fall;
/// never extrapolate the former as a stationary pickup.
pub fn falling_flower(
    e: &Value,
    occupied: &impl Fn(f64, f64) -> bool,
    frames: usize,
) -> Option<Vec<ItemPoint>> {
    if e["objectId"].as_i64() != Some(31)
        || !(e["settings"].as_i64() == Some(0x11089))
        || e["itemKindRaw"].as_i64() != Some(1)
        || e["itemBehaviorFunctionRaw"].as_i64() != Some(0x020d3e88)
        || e["itemBehaviorStepRaw"].as_i64() != Some(1)
        || e["vel"]["x"].as_i64() != Some(0)
    {
        return None;
    }
    let x = e["pos"]["x"].as_i64()? as f64 / 4096.0;
    let mut depth = -e["pos"]["y"].as_i64()? as f64 / 4096.0;
    let mut vy = e["vel"]["y"].as_i64()? as f64 / 4096.0;
    if !(-6.5625..0.0).contains(&vy) || !(0.0..288.0).contains(&depth) {
        return None;
    }
    let mut points = vec![];
    for frame in 1..=frames.min(32) {
        vy -= 0.15625;
        let next_depth = depth - vy;
        if vy < -6.71875 || next_depth > 288.0 {
            break;
        }
        let mut floor = (depth / 16.0).ceil() * 16.0;
        let mut landed = false;
        while floor <= next_depth {
            if occupied(x, floor + 0.01) {
                depth = floor;
                vy = 0.0;
                landed = true;
                break;
            }
            floor += 16.0;
        }
        if !landed {
            depth = next_depth;
        }
        points.push(ItemPoint {
            frame,
            x: x.rem_euclid(1024.0),
            depth,
            vx: 0.0,
            vy,
            collectable: true,
            phase: if landed { "landed" } else { "falling" },
        });
        if landed {
            break;
        }
    }
    Some(points)
}
