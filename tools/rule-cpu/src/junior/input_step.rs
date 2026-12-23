//! Each decision may reserve one change at a known offset, without seeing
//! another observation. Only the three most recent *submissions* are needed
//! for the current two-frame input delay.
use serde_json::Value;

pub(crate) const SPAN: i64 = 6;

#[derive(Default)]
pub(crate) struct History {
    last: Option<i64>,
    buttons: [i64; 3],
}

impl History {
    pub fn observe(&mut self, frame: i64, previous: i64) {
        if self.last != Some(frame - 1) {
            self.buttons = [previous; 3];
        } else {
            self.buttons.rotate_left(1);
            self.buttons[2] = previous;
        }
        self.last = Some(frame);
    }

    pub fn changed(&self, d: &Value, player: usize) -> Option<Value> {
        if self.buttons == [self.buttons[2]; 3] || d["time"]["inputDelay"] != 2 {
            return None;
        }
        let mut input = d.clone();
        input["plannerInputTail"][if player == 0 { "0" } else { "1" }] =
            serde_json::json!(self.buttons);
        Some(input)
    }
}

pub(crate) fn tail(d: &Value, player: usize, submitted: i64) -> Option<[i64; 3]> {
    let data = d
        .get("plannerInputTail")?
        .get(if player == 0 { "0" } else { "1" })?
        .as_array()?;
    let [a, b, c] = data.as_slice() else {
        return None;
    };
    let keys = [a.as_i64()?, b.as_i64()?, c.as_i64()?];
    (keys[2] == submitted && keys.iter().all(|m| (0..=4095).contains(m))).then_some(keys)
}

pub(crate) fn command_edge(prefix: &[i64]) -> Result<Option<[i64; 2]>, ()> {
    let Some(i) = prefix.iter().position(|key| *key != prefix[0]) else {
        return Ok(None);
    };
    if prefix[i..].iter().any(|key| *key != prefix[i]) {
        return Err(());
    }
    Ok(Some([i as i64, prefix[i]]))
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Edge {
    pub offset: i64,
    pub mask: i64,
}

impl Edge {
    pub fn from_trace(trace: &Value, first: i64) -> Result<Option<Self>, String> {
        let Some(value) = trace.get("step_edge") else {
            return Ok(None);
        };
        let [offset, mask]: [i64; 2] =
            serde_json::from_value(value.clone()).map_err(|_| "Malformed scheduled input")?;
        if !(1..SPAN).contains(&offset)
            || !(0..=4095).contains(&mask)
            || mask == first
            || mask & 48 == 48
            || mask & 192 == 192
            || trace["repress_run_after_first_frame"] == true
        {
            return Err("Invalid scheduled input".into());
        }
        Ok(Some(Self { offset, mask }))
    }
    pub fn at(self, frame: i64, next: i64) -> Option<i64> {
        (frame >= next - SPAN + self.offset && frame < next).then_some(self.mask)
    }
}
