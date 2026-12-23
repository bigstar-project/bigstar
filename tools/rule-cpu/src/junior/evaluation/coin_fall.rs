//! Eight-coin awards share a timer, a vertical acceleration and the
//! switch from following one player to a fixed horizontal coordinate.
//! The caller checks which kind it wants and supplies its settings word.
use crate::junior::observation::wrap;
use crate::junior::types::World;
use serde_json::Value;

pub(super) const GRAVITY: f64 = 640. / 4096.;

pub(super) struct CoinFall {
    pub(super) kind: i64,
    pub(super) depth: f64,
    pub(super) x: f64,
    pub(super) speed: f64,
    // Zero means x has already been fixed.
    pub(super) anchor_in: usize,
}

impl CoinFall {
    pub(super) fn for_item(
        w: &World<'_>,
        e: &Value,
        owner: usize,
        last: u64,
        key: u64,
    ) -> Option<Self> {
        Self::parse(w, e, owner, last, key, false)
    }

    fn parse(
        w: &World<'_>,
        e: &Value,
        owner: usize,
        last: u64,
        key: u64,
        projecting: bool,
    ) -> Option<Self> {
        let clock = &e["coinDisplayClock"];
        let kind = e["itemKindRaw"].as_i64()?;
        if e["objectId"] != 31
            || e["state"] != 1
            || e["entityUpdateStateRaw"] != 0
            || e["itemBehaviorFunctionRaw"] != 0x020d3e88
            || e["itemBehaviorStepRaw"] != 1
            || e["vel"]["x"] != 0
            || e["settings"].as_u64()? != key + ((owner as u64) << 16)
            || clock["anchorModeRaw"] != 0
            || clock["playerIndexRaw"].as_u64()? != owner as u64
        {
            return None;
        }
        let x = e["pos"]["x"].as_f64()? / 4096.;
        let depth = -e["pos"]["y"].as_f64()? / 4096.;
        let speed = -e["vel"]["y"].as_f64()? / 4096.;
        let remaining = clock["remaining"].as_u64()?;
        let (x, anchor_in) = match clock["phase"].as_u64()? {
            0 if owner == w.player
                && remaining <= last
                && speed == 0.
                && wrap(x, w.motion.x).abs() < 1. =>
            {
                (x, remaining as usize + 1)
            }

            1 if !projecting && remaining == 0 && (0. ..=7.).contains(&speed) => (x, 0),
            _ => return None,
        };
        Some(Self {
            kind,
            depth,
            x,
            speed,
            anchor_in,
        })
    }
}
