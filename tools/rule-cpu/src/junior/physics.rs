pub use crate::physics::{
    ground_turn_step, ground_velocity, horizontal_run_step, horizontal_walk_step, vertical_step,
    ForecastOptions, Motion, Point,
};
pub const fn floor_sensor_offsets(mini: bool) -> [f64; 3] {
    if mini {
        [-2., 0., 1.]
    } else {
        [-5., 0., 4.]
    }
}

/// Predict a high-speed reversal. Stop at a skid transition outside the measured range.
pub fn forecast_edge_skid(
    mut s: Motion,
    mut previous: i64,
    inputs: &[i64],
    occupied: &impl Fn(f64, f64) -> bool,
    options: ForecastOptions,
) -> (Vec<Point>, &'static str) {
    let mut points = Vec::with_capacity(inputs.len());
    let mut skid_direction = None;
    let side_width = 8.;
    let side_heights = if options.height == 16. {
        [4., 11.]
    } else {
        [4., 19.]
    };
    let feet = floor_sensor_offsets(false);
    let head_probes = [-2., 0., 1.];
    for &held in inputs {
        let direction = i64::from(held & 16 != 0) - i64::from(held & 32 != 0);
        let jump = held & 3 != 0;
        let was_grounded = s.grounded;
        let launch = s.grounded && jump && previous & 3 == 0;
        if launch {
            skid_direction = None;
            s.vy = if s.vx.abs() < 1.0 {
                3.65625
            } else if s.vx.abs() < 1.5 {
                3.78125
            } else {
                3.90625
            };
            s.grounded = false;
        }
        if s.grounded {
            let enter_skid = direction != 0
                && direction != s.facing
                && s.vx * (direction as f64) < 0.0
                && s.vx.abs() >= 2.5
                && held & 2048 != 0;
            if let Some(wanted) = skid_direction {
                if direction != wanted || s.vx.abs() <= 0.09375 {
                    return (points, "skid_transition_unverified");
                }
                s.vx = (s.vx.abs() - 0.09375).copysign(s.vx);
                s.facing = wanted;
                s.turn_remaining = 0;
            } else if enter_skid {
                s.vx = (s.vx.abs() - 0.09375).copysign(s.vx);
                skid_direction = Some(direction);
                s.turn_remaining = 0;
                // Native high-speed entry retains its old facing for one frame.
            } else {
                (s.vx, s.facing, s.turn_remaining) = ground_turn_step(
                    s.vx,
                    direction,
                    held & 2048 != 0,
                    s.facing,
                    s.turn_remaining,
                );
            }
        } else {
            s.vx = if direction != 0 && held & 2048 != 0 {
                horizontal_run_step(s.vx, direction)
            } else {
                horizontal_walk_step(s.vx, direction)
            };
            if direction != 0 {
                s.facing = direction;
                s.turn_remaining = 0;
            }
        }
        let mut nx = s.x + s.vx;
        let side = if s.vx > 0.0 { 1.0 } else { -1.0 };
        let mut contact = None;
        if s.vx != 0.0
            && side_heights
                .iter()
                .any(|h| occupied(nx + side * side_width, s.depth - h))
        {
            if !s.grounded {
                return (points, "wall");
            }
            let boundary = ((nx + side * side_width) / 16.0).floor() * 16.0;
            nx = if side > 0.0 {
                boundary - side_width
            } else {
                boundary + 16. + side_width
            };
            s.vx = 0.0;
            contact = Some("ground_wall");
        }
        s.x = nx;
        if s.grounded {
            if feet.iter().any(|f| occupied(s.x + f, s.depth + 1.0)) {
                s.vy = -2.0;
            } else {
                s.grounded = false;
                // Ground locomotion clears vertical speed after movement. Its
                // first unsupported step still begins at the old floor vy=-2.
                s.depth += 2. + 0.34375;
                s.vy = 0.0;
                s.edge_remaining = 4;
                contact = Some("edge");
            }
        } else {
            let mut nd;
            if s.edge_remaining != 0 {
                let fall = 0.34375;
                nd = s.depth + fall;
                s.vy = if s.edge_remaining >= 3 { 0.0 } else { -fall };
                s.edge_remaining -= 1;
            } else {
                s.vy = vertical_step(s.vy, jump);
                nd = s.depth - s.vy;
            }
            if s.vy > 0.0 {
                let mut y = ((s.depth - options.height) / 16.0).floor() * 16.0;
                let end = ((nd - options.height) / 16.0).ceil() * 16.0;
                while contact != Some("ceiling") && y >= end {
                    if head_probes.iter().any(|f| occupied(s.x + f, y - 0.01)) {
                        nd = y + options.height;
                        s.vy = 0.0;
                        contact = Some("ceiling");
                        break;
                    }
                    y -= 16.0;
                }
            } else {
                let mut y = (s.depth / 16.0).ceil() * 16.0;
                let end = (nd / 16.0).floor() * 16.0;
                while y <= end {
                    if feet.iter().any(|f| occupied(s.x + f, y + 0.01)) {
                        nd = y;
                        s.vy = -2.0;
                        s.grounded = true;
                        contact = Some("floor");
                        if options.counter_landing_turn
                            && direction != 0
                            && s.vx * (direction as f64) < 0.0
                        {
                            s.facing = -direction;
                            s.turn_remaining = 0;
                        }
                        break;
                    }
                    y += 16.0;
                }
            }
            s.depth = nd;
        }
        points.push(Point {
            state: s,
            contact,
            launch,
            was_grounded,
        });
        previous = held;
        if s.depth > 352.0 {
            return (points, "deep");
        }
    }
    (points, "horizon")
}

// Native low-speed turns with velocity already
// aligned to the new input use the opposite deceleration order. Callers must
// still exclude shot edges, damage and unknown animation/turn phases.
pub fn calibrated_ground_turn_step(
    v: f64,
    direction: i64,
    run: bool,
    facing: i64,
    turn: i64,
) -> (f64, i64, i64) {
    let aligned = v * direction as f64 > 0.0;
    if direction != 0 && direction != facing {
        let deceleration = if aligned { 0.078125 } else { 0.03515625 };
        return ((v.abs() - deceleration).max(0.0).copysign(v), direction, 2);
    }
    if turn != 0 {
        let deceleration = if aligned { 0.03515625 } else { 0.078125 };
        return (
            (v.abs() - deceleration).max(0.0).copysign(v),
            facing,
            turn - 1,
        );
    }
    ground_turn_step(v, direction, run, facing, turn)
}
