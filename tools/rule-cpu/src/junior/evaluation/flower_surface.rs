//! Visible or confirmed destination of a rising Fire Flower, in stage pixels.
use serde_json::Value;

pub(crate) fn flower_top(entity: &Value, emerging: bool) -> Option<f64> {
    if entity["objectId"] != 31
        || entity["itemKindRaw"] != 1
        || entity["state"] != 1
        || entity["vel"]["x"] != 0
    {
        return None;
    }
    let depth = -entity["pos"]["y"].as_f64()? / 4096.;
    if entity["itemBehaviorFunctionRaw"] == 0x020d3cbc
        && entity["itemBehaviorStepRaw"] == 1
        && entity["vel"]["y"] == 0
    {
        return Some(depth);
    }
    if emerging
        && entity["itemBehaviorFunctionRaw"] == 0x020d438c
        && entity["itemBehaviorStepRaw"] == 0
        && entity["vel"]["y"] == 1280
    {
        // The ROM reports the final signed fixed-point y as an unsigned word.
        let raw = u32::try_from(entity["itemEmergenceTargetYRaw"].as_i64()?).ok()?;
        let surface = -(raw as i32 as f64) / 4096.;
        if (0. ..=16.).contains(&(depth - surface)) {
            return Some(surface);
        }
    }
    None
}
