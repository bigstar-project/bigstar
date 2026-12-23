use crate::junior::{observation::*, physics::Motion};
use serde_json::{json, Value};

// US Player::hitboxMega. These limits validate the current measured extent;
// they do not predict future growth, rotation, or giant movement.
pub(super) const MEGA_HALF_WIDTH_RAW: i64 = 98304;
pub(super) const MEGA_HALF_HEIGHT_RAW: i64 = 215040;

#[derive(Clone, Copy)]
pub(super) struct Body {
    pub cx: f64,
    pub cy: f64,
    pub hw: f64,
    pub hh: f64,
    pub known: bool,
}

impl Body {
    pub fn player(p: &Value, form: i64) -> Self {
        let h = &p["hitbox"];
        let known = flag(&h["found"])
            && h["fixedPointShift"].as_i64() == Some(12)
            && (1..=65536).contains(&int(&h["halfWidth"]))
            && (1..=131072).contains(&int(&h["halfHeight"]));
        if known {
            Self {
                cx: num(&h["centerOffsetX"]) / 4096.0,
                cy: num(&h["centerOffsetY"]) / 4096.0,
                hw: num(&h["halfWidth"]) / 4096.0,
                hh: num(&h["halfHeight"]) / 4096.0,
                known,
            }
        } else {
            let hh = if form == 0 { 8.0 } else { 14.0 };
            Self {
                cx: 0.0,
                cy: hh,
                hw: 6.0,
                hh,
                known,
            }
        }
    }

    pub fn npc(e: &Value) -> Self {
        let known = flag(&e["npcContactFound"])
            && [
                "npcColliderCenterXRaw",
                "npcColliderCenterYRaw",
                "npcColliderHalfWidthRaw",
                "npcColliderHalfHeightRaw",
            ]
            .iter()
            .all(|k| e[*k].as_i64().is_some())
            && (1..=65536).contains(&int(&e["npcColliderHalfWidthRaw"]))
            && (1..=131072).contains(&int(&e["npcColliderHalfHeightRaw"]));
        if known {
            Self {
                cx: num(&e["npcColliderCenterXRaw"]) / 4096.0,
                cy: num(&e["npcColliderCenterYRaw"]) / 4096.0,
                hw: num(&e["npcColliderHalfWidthRaw"]) / 4096.0,
                hh: num(&e["npcColliderHalfHeightRaw"]) / 4096.0,
                known,
            }
        } else {
            let half = if text(&e["category"]) == "player_fireball" {
                4.0
            } else {
                8.0
            };
            Self {
                cx: 0.0,
                cy: half,
                hw: half,
                hh: half,
                known,
            }
        }
    }

    pub fn center(self, s: Motion) -> (f64, f64) {
        (s.x + self.cx, s.depth - self.cy)
    }
}

/// Only the opponent path uses this reader. In particular, accepting a giant's
/// current dimensions must not widen the self-motion or self-collision model.
pub(super) fn opponent_body(player: &Value, raw: &Value) -> (Body, Option<Value>) {
    let legacy = Body::player(player, int(&raw["currentPowerupRaw"]));
    if raw["currentPowerupRaw"].as_i64() != Some(3) {
        return (legacy, None);
    }
    let h = &player["hitbox"];
    let hw = h["halfWidth"].as_i64();
    let hh = h["halfHeight"].as_i64();
    let cx = h["centerOffsetX"].as_i64();
    let cy = h["centerOffsetY"].as_i64();
    let format_known = flag(&h["found"]) && h["fixedPointShift"].as_i64() == Some(12);
    let dimensions_valid = format_known
        && hw.is_some_and(|v| (1..=MEGA_HALF_WIDTH_RAW).contains(&v))
        && hh.is_some_and(|v| (1..=MEGA_HALF_HEIGHT_RAW).contains(&v));
    let center_bounded = format_known
        && [cx, cy].iter().all(|v| {
            v.is_some_and(|n| (-MEGA_HALF_HEIGHT_RAW..=MEGA_HALF_HEIGHT_RAW).contains(&n))
        });
    let mut body = legacy;
    if dimensions_valid {
        body.hw = hw.unwrap() as f64 / 4096.0;
        body.hh = hh.unwrap() as f64 / 4096.0;
        if center_bounded {
            body.cx = cx.unwrap() as f64 / 4096.0;
            body.cy = cy.unwrap() as f64 / 4096.0;
        }
    }
    if !center_bounded {
        // Do not let malformed offsets enter swept geometry, or discard valid
        // dimensions just because the current center is unobserved.
        body.cx = 0.0;
        body.cy = body.hh;
    }
    body.known = dimensions_valid && center_bounded;
    let animation = raw["animationIDRaw"].as_i64();
    let special_center = matches!(animation, Some(74..=78 | 121));
    let center_model = if !dimensions_valid {
        "legacy_nominal_extent_unvalidated"
    } else if !center_bounded {
        "unobserved_foot_anchor_fallback"
    } else if special_center {
        "unrotated_nominal_special_animation_active_center_unknown"
    } else if animation.is_none() {
        "unrotated_nominal_animation_unknown"
    } else {
        "observed_unrotated_nominal"
    };
    let rejection = if dimensions_valid {
        None
    } else if !format_known {
        Some("missing_or_unsupported_hitbox_format")
    } else {
        Some("missing_or_out_of_range_dimensions")
    };
    (
        body,
        Some(json!({
            "model":"current_mega_dimensions_only",
            "dimension_source":if dimensions_valid {"observed_current_q12"} else {"legacy_player_fallback_unvalidated"},
            "dimension_rejection":rejection,
            "observed_half_size_raw":[hw,hh],
            "observed_center_raw":[cx,cy],
            "used_half_size":[body.hw,body.hh],
            "used_nominal_center_offset":[body.cx,body.cy],
            "center_model":center_model,
            "active_center_observed":false,
            "animation":animation,
            "future_growth_or_rotation_predicted":false,
            "fallback_is_safety_proof":false,
            "dimensions_validated":dimensions_valid,
            "center_bounded":center_bounded
        })),
    )
}

fn interval(a: f64, b: f64, radius: f64) -> Option<(f64, f64)> {
    let speed = b - a;
    if speed.abs() < 1e-12 {
        return (a.abs() <= radius).then_some((0.0, 1.0));
    }
    let u = (-radius - a) / speed;
    let v = (radius - a) / speed;
    let lo = u.min(v).max(0.0);
    let hi = u.max(v).min(1.0);
    (lo <= hi).then_some((lo, hi))
}

/// Relative swept AABBs. Requiring overlap at the same fractional time avoids
/// the false contact produced by checking the two axis ranges independently.
pub(super) fn swept(player: [(f64, f64); 2], other: [(f64, f64); 2], radius: (f64, f64)) -> bool {
    let dx = wrap(player[0].0, other[0].0);
    let end_dx = dx + wrap(player[1].0, player[0].0) - wrap(other[1].0, other[0].0);
    let x = interval(dx, end_dx, radius.0);
    let y = interval(player[0].1 - other[0].1, player[1].1 - other[1].1, radius.1);
    matches!((x, y), (Some(x), Some(y)) if x.0.max(y.0) <= x.1.min(y.1))
}
