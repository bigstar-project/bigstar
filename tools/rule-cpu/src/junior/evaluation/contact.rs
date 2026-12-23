//! Conditional events on the SAME nominal opponent prefix used by `risks`.
//! This module changes neither costs nor trajectories. In particular, a stomp
//! opportunity is not safety, a successful bounce, or acquisition of a star.
use super::{geometry::Body, opponent::Nominal};
use crate::junior::types::World;
use crate::junior::{observation::*, physics::Point};
use serde::Serialize;
use serde_json::Value;

const Q: f64 = 4096.0;
const WRAP_RAW: i64 = 1024 * 4096;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum EventKind {
    SelfStompPossible,
    OpponentStompPossible,
    HorizontalUnknown,
    GeometryBoundaryUnknown,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum Side {
    SelfPlayer,
    Opponent,
}

#[derive(Debug, Serialize)]
pub(super) struct ContactEvent {
    /// One-based future frame, INCLUDING the already pending input prefix.
    pub frame: usize,
    pub kind: EventKind,
    pub half_overlap_y_raw: i64,
    pub threshold_raw: Option<i64>,
    pub center_upper: Option<Side>,
    pub feet_upper: Option<Side>,
    /// Game coordinates: negative means descending.
    pub upper_vy_raw: Option<i64>,
    pub in_pending_input_prefix: bool,
}

#[derive(Debug, Serialize)]
pub(super) struct ContactAnalysis {
    pub model: &'static str,
    pub conditional: bool,
    pub score_changed: bool,
    pub center_model: &'static str,
    pub active_center_observed: bool,
    pub first_geometric_frame: Option<usize>,
    pub first_effective_event: Option<ContactEvent>,
    pub ascending_vertical_overlap_frames: usize,
    pub checked_frames: usize,
    pub requested_frames: usize,
    pub stop_reason: &'static str,
    pub opponent_prefix_reason: &'static str,
    /// The input trajectory has NO collision response. Its later supported
    /// endpoint cannot also be advertised as support AFTER this event.
    pub uninteracted_tail_valid_through: Option<usize>,
    pub limitations: [&'static str; 6],
}

/// Diagnose strictly overlapping rectangles at discrete physical prefix
/// points. The legacy swept 1px margin and reachability envelope stay in risks;
/// neither is evidence for a successful upper contact here.
pub(super) fn assess(
    world: &World<'_>,
    points: &[Point],
    body: Body,
    enemy: Body,
    nominal: &Nominal,
) -> ContactAnalysis {
    assess_path::<FORECAST_FRAMES>(world, points, body, enemy, nominal, false, 0)
}

pub(super) fn on_fire_recoil(
    world: &World<'_>,
    points: &[Point],
    body: Body,
    enemy: Body,
    nominal: &Nominal,
) -> ContactAnalysis {
    let after = { 0 };
    assess_path::<RECOIL_FRAMES>(world, points, body, enemy, nominal, true, after)
}

pub(crate) const FORECAST_FRAMES: usize = 24;

pub(super) const RECOIL_FRAMES: usize = FORECAST_FRAMES;

fn assess_path<const LIMIT: usize>(
    world: &World<'_>,
    points: &[Point],
    body: Body,
    enemy: Body,
    nominal: &Nominal,
    fire_recoil: bool,
    effective_after: usize,
) -> ContactAnalysis {
    let requested = points.len().min(LIMIT);
    let mut result = ContactAnalysis {
        model: "normal_contact_conditional_nominal_q12_v1",
        conditional: true,
        score_changed: false,
        center_model: "current_unrotated_nominal_offset_held_constant",
        active_center_observed: false,
        first_geometric_frame: None,
        first_effective_event: None,
        ascending_vertical_overlap_frames: 0,
        checked_frames: 0,
        requested_frames: requested,
        stop_reason: "no_effective_event_in_prefix",
        opponent_prefix_reason: nominal.reason,
        uninteracted_tail_valid_through: None,
        limitations: [
            "current_active_collider_center_and_rotation_unobserved",
            if fire_recoil && nominal.reason == "airborne_fire_recoil_above_flat_ground" {
                "opponent_stays_in_fire_recoil_and_the_measured_flat_landing_remains_clear"
            } else if fire_recoil {
                "opponent_remains_in_grounded_fire_recoil_until_contact"
            } else {
                "current_applied_opponent_input_held_constant_not_future_input"
            },
            "discrete_post_motion_points_not_collision_callback_subframe",
            "prior_contact_groups_and_some_callback_guards_unobserved",
            "other_actor_and_projectile_contacts_not_resolved_here",
            "no_bounce_drop_pickup_or_post_contact_support_prediction",
        ],
    };

    let short_guards: [Option<std::ops::RangeInclusive<usize>>; 2] = [None, None];
    let rejected = if !super::ordinary_state(world) {
        Some("unsupported_self_state")
    } else if !contact_state(
        world.me,
        world.raw,
        false,
        effective_after,
        short_guards[0].is_some(),
    ) || !contact_state(
        world.other,
        world.other_raw,
        fire_recoil,
        effective_after,
        short_guards[1].is_some(),
    ) {
        Some("unsupported_or_protected_player")
    } else if !observed_body(world.me, body) || !observed_body(world.other, enemy) {
        Some("missing_or_invalid_nominal_body")
    } else if special_or_missing_animation(world.raw)
        || special_or_missing_animation(world.other_raw)
    {
        Some("unsupported_or_unobserved_center_animation")
    } else if !fire_recoil && !observed_input_matches(world, nominal) {
        Some("missing_or_mismatched_current_ram_input")
    } else {
        None
    };
    if let Some(reason) = rejected {
        result.stop_reason = reason;
        return result;
    }
    let forms = [
        int(&world.raw["currentPowerupRaw"]),
        int(&world.other_raw["currentPowerupRaw"]),
    ];
    for (i, (point, other)) in points
        .iter()
        .zip(&nominal.points)
        .take(requested)
        .enumerate()
    {
        let frame = i + 1;
        let Some(me) = RectPoint::new(point.state.x, point.state.depth, point.state.vy, body)
        else {
            result.stop_reason = "invalid_self_point";
            return result;
        };
        let Some(them) = RectPoint::new(other.x, other.depth, other.vy, enemy) else {
            result.stop_reason = "invalid_opponent_point";
            return result;
        };
        result.checked_frames = frame;
        let dx = (me.x - them.x + WRAP_RAW / 2).rem_euclid(WRAP_RAW) - WRAP_RAW / 2;
        let overlap_y = me.hh + them.hh - (me.center_depth - them.center_depth).abs();
        if dx.abs() >= me.hw + them.hw || overlap_y <= 0 {
            continue;
        }
        result.first_geometric_frame.get_or_insert(frame);
        let on_guard = short_guards.iter().any(|window| {
            window
                .as_ref()
                .is_some_and(|window| window.contains(&frame))
        });
        if on_guard {
            continue;
        }
        if frame < effective_after.saturating_add(1) {
            continue;
        }
        // US checkRectRect[WrapCore] halves the positive Q12 penetration
        // with integer division. Callback compares this HALF, not full depth.
        let half = overlap_y / 2;
        let center_upper = upper(me.center_depth, them.center_depth);
        let feet_upper = upper(me.feet_depth, them.feet_depth);
        let threshold = center_upper.map(|side| {
            let form = forms[usize::from(side == Side::Opponent)];
            if form == 0 {
                4 * 4096
            } else {
                8 * 4096
            }
        });
        let upper_vy = feet_upper.map(|side| {
            if side == Side::SelfPlayer {
                me.vy
            } else {
                them.vy
            }
        });
        // A zero half-penetration loses its sign in the ROM; callback order
        // can select the other scale. Do not invent a successful side there.
        let kind = if half == 0 || center_upper.is_none() {
            EventKind::GeometryBoundaryUnknown
        } else if feet_upper.is_none() || half >= threshold.unwrap() {
            EventKind::HorizontalUnknown
        } else if upper_vy.unwrap() >= 0 {
            // An ascending upper actor returns from the vertical branch. A
            // later frame can still become a descending stomp opportunity.
            if !on_guard {
                result.ascending_vertical_overlap_frames += 1;
            }
            continue;
        } else if feet_upper == Some(Side::SelfPlayer) {
            EventKind::SelfStompPossible
        } else {
            EventKind::OpponentStompPossible
        };
        // At 1759 in the native paired jump the upper player's short guard
        // counted 1 -> 0 on the very update that stomped the lower player.
        // A lower player still protected, or a lateral collision at expiry,
        // has not been established by that observation.
        if on_guard {
            let attacker = match kind {
                EventKind::SelfStompPossible => 0,
                EventKind::OpponentStompPossible => 1,
                _ => continue,
            };
            if !short_guards[attacker]
                .as_ref()
                .is_some_and(|g| *g.end() == frame)
                || short_guards[1 - attacker]
                    .as_ref()
                    .is_some_and(|g| g.contains(&frame))
            {
                continue;
            }
        }
        result.first_effective_event = Some(ContactEvent {
            frame,
            kind,
            half_overlap_y_raw: half,
            threshold_raw: threshold,
            center_upper,
            feet_upper,
            upper_vy_raw: upper_vy,
            in_pending_input_prefix: frame <= world.input_delay,
        });
        result.uninteracted_tail_valid_through = Some(i);
        result.stop_reason = "first_conditional_response_or_unresolved_contact";
        return result;
    }
    if result.checked_frames < requested {
        result.stop_reason = "opponent_physics_prefix_exhausted";
    }
    result
}

fn zero(v: &Value) -> bool {
    v.as_i64() == Some(0) || v.as_bool() == Some(false)
}

fn contact_state(
    p: &Value,
    raw: &Value,
    fire_recoil: bool,
    effective_after: usize,
    short_clock_known: bool,
) -> bool {
    flag(&p["found"])
        && zero(&p["dead"])
        && zero(&p["visual"]["starInvincible"])
        && matches!(raw["currentPowerupRaw"].as_i64(), Some(0..=2))
        && raw["damageCooldownRaw"]
            .as_u64()
            .is_some_and(|n| n <= effective_after as u64)
        && ["damageStateRaw", "updateLockedRaw"]
            .iter()
            .all(|field| raw[*field].as_i64() == Some(0))
        && (raw["damageGuardFlagRaw"] == 0 || short_clock_known)
        && if fire_recoil {
            raw["physicsFlagRaw"] == 1024 && raw["behaviorFuncRaw"] == 0x021106d8
        } else {
            matches!(raw["physicsFlagRaw"].as_i64(), Some(0 | 2 | 128 | 130))
        }
        && matches!(raw["actionFlagRaw"].as_i64(), Some(0 | 0x100000))
}

fn special_or_missing_animation(raw: &Value) -> bool {
    !matches!(raw["animationIDRaw"].as_i64(), Some(n) if n >= 0 && !matches!(n, 74..=78 | 121))
}

fn observed_body(player: &Value, body: Body) -> bool {
    let h = &player["hitbox"];
    body.known
        && flag(&h["found"])
        && h["fixedPointShift"].as_i64() == Some(12)
        && ["centerOffsetX", "centerOffsetY"].iter().all(|key| {
            h[*key]
                .as_i64()
                .is_some_and(|v| (-131072..=131072).contains(&v))
        })
        && h["halfWidth"]
            .as_i64()
            .is_some_and(|v| (1..=65536).contains(&v))
        && h["halfHeight"]
            .as_i64()
            .is_some_and(|v| (1..=131072).contains(&v))
        && [body.cx, body.cy, body.hw, body.hh]
            .iter()
            .all(|v| v.is_finite())
}

fn observed_input_matches(world: &World<'_>, nominal: &Nominal) -> bool {
    let labels = &world.decision["observation"]["labels"];
    let p = &labels[if world.player == 0 {
        "player1"
    } else {
        "player0"
    }];
    p["valid"].as_i64() == Some(1)
        && p["source"].as_str() == Some("player")
        && nominal.held.is_some()
        && nominal.held == p["held"].as_i64()
}

fn upper(a: i64, b: i64) -> Option<Side> {
    match a.cmp(&b) {
        std::cmp::Ordering::Less => Some(Side::SelfPlayer),
        std::cmp::Ordering::Greater => Some(Side::Opponent),
        std::cmp::Ordering::Equal => None,
    }
}

struct RectPoint {
    x: i64,
    center_depth: i64,
    feet_depth: i64,
    vy: i64,
    hw: i64,
    hh: i64,
}

impl RectPoint {
    fn new(x: f64, depth: f64, vy: f64, body: Body) -> Option<Self> {
        fn raw(v: f64) -> Option<i64> {
            let q = (v * Q).round();
            (q.is_finite() && q >= i32::MIN as f64 && q <= i32::MAX as f64).then_some(q as i64)
        }
        Some(Self {
            x: raw(x)? + raw(body.cx)?,
            center_depth: raw(depth)? - raw(body.cy)?,
            feet_depth: raw(depth)?,
            vy: raw(vy)?,
            hw: raw(body.hw)?,
            hh: raw(body.hh)?,
        })
    }
}
