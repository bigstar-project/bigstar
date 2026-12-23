//! Reach the top of the observed stock-flower platform by running before takeoff.

use crate::junior::types::World;

use crate::junior::observation::wrap;

pub(super) struct Route {
    start: i64,
    keys: Vec<i64>,
    position: Vec<(f64, f64)>,
}

impl Route {
    pub(super) fn from_approach(start: i64, keys: Vec<i64>, position: Vec<(f64, f64)>) -> Self {
        Self {
            start,
            keys,
            position,
        }
    }

    pub(super) fn next(&self, w: &World<'_>) -> Option<(i64, &'static str)> {
        let t = usize::try_from(w.frame - self.start).ok()?;
        let &(x, depth) = self.position.get(t)?;
        let &key = self.keys.get(t)?;
        if wrap(x, w.motion.x).abs() > 2. || (depth - w.motion.depth).abs() > 2. {
            return None;
        }
        Some((
            key,
            if key & 2 == 0 {
                "stock_ledge_run"
            } else {
                "stock_ledge_jump"
            },
        ))
    }
}
