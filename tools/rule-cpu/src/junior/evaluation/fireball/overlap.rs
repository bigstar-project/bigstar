use super::Position;
pub(super) use crate::junior::evaluation::geometry::Body;
use crate::junior::observation::wrap;
pub(super) use crate::junior::physics::Point;

/// Clip the two independent within-frame phases by relative AABB overlap.
/// The polygon starts with four vertices and four half planes add at most four.
pub(super) fn phase_overlap(player: [Position; 2], ball: [Position; 2], radius: Position) -> bool {
    let dx = wrap(player[0].0, ball[0].0);
    let dy = player[0].1 - ball[0].1;
    let px = wrap(player[1].0, player[0].0);
    let py = player[1].1 - player[0].1;
    let bx = wrap(ball[1].0, ball[0].0);
    let by = ball[1].1 - ball[0].1;
    let mut polygon = [(0.0, 0.0); 8];
    polygon[..4].copy_from_slice(&[(0.0, 0.0), (1.0, 0.0), (1.0, 1.0), (0.0, 1.0)]);
    let mut count = 4;
    for (a, b, c) in [
        (px, -bx, radius.0 - dx),
        (-px, bx, radius.0 + dx),
        (py, -by, radius.1 - dy),
        (-py, by, radius.1 + dy),
    ] {
        let mut clipped = [(0.0, 0.0); 8];
        let mut next_count = 0;
        for i in 0..count {
            let current = polygon[i];
            let old = polygon[(i + count - 1) % count];
            let value = a * current.0 + b * current.1 - c;
            let old_value = a * old.0 + b * old.1 - c;
            if (value <= 0.0) != (old_value <= 0.0) {
                // An unexpected numerical polygon overflow stays conservative.
                if next_count == clipped.len() {
                    return true;
                }
                let t = old_value / (old_value - value);
                clipped[next_count] = (
                    old.0 + t * (current.0 - old.0),
                    old.1 + t * (current.1 - old.1),
                );
                next_count += 1;
            }
            if value <= 0.0 {
                if next_count == clipped.len() {
                    return true;
                }
                clipped[next_count] = current;
                next_count += 1;
            }
        }
        if next_count == 0 {
            return false;
        }
        polygon = clipped;
        count = next_count;
    }
    true
}
