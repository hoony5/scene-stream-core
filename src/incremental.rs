//! FS-51: bounded, non-authoritative semantic projections and delta feed.
use serde_json::{Map, Value, json};

const AXES: [&str; 6] = ["who", "when", "where", "what", "how", "why"];
const ALL: u8 = 63;
// Exact declared input dependencies. Keys are semantic projections, not real objects.
const PROJECTIONS: [(&str, u8); 4] = [
    ("location", 4),
    ("target", 12),
    ("query", 46),
    ("operation", 63),
];

#[derive(Default)]
pub struct Tracker {
    revision: u64,
    axes: [Value; 6],
    projected: [Value; 4],
    last_delta: Map<String, Value>,
    dirty: u8,
    recomputed: u8,
}

impl Tracker {
    fn projection(&self, mask: u8) -> Value {
        let mut key = Map::new();
        for (i, axis) in AXES.iter().enumerate() {
            if mask & (1 << i) != 0 {
                let value = &self.axes[i];
                if value.is_null() {
                    return Value::Null;
                }
                key.insert((*axis).into(), value.clone());
            }
        }
        Value::Object(key)
    }

    pub fn update(&mut self, input: &Value) {
        let mut dirty = 0;
        for (i, axis) in AXES.iter().enumerate() {
            if self.axes[i] != input[*axis] {
                dirty |= 1 << i;
            }
        }
        if dirty == 0 {
            return;
        }
        // Overflow would violate the reader contract; do not wrap.
        self.revision = self
            .revision
            .checked_add(1)
            .expect("judgment revision exhausted");
        self.last_delta.clear();
        self.dirty = dirty;
        self.recomputed = 0;
        for (i, axis) in AXES.iter().enumerate() {
            if dirty & (1 << i) != 0 {
                self.axes[i] = input[*axis].clone();
                self.last_delta.insert((*axis).into(), self.axes[i].clone());
            }
        }
        for (i, (name, mask)) in PROJECTIONS.iter().enumerate() {
            if dirty & mask == 0 {
                continue;
            }
            self.recomputed |= 1 << i;
            let value = self.projection(*mask);
            if value != self.projected[i] {
                self.last_delta.insert((*name).into(), value.clone());
                self.projected[i] = value;
            }
        }
    }

    pub fn clear(&mut self) {
        self.update(&Value::Null);
    }

    pub fn read(&self, after: u64) -> Result<Value, String> {
        if after > self.revision {
            return Err("future judgment revision".into());
        }
        if after == self.revision {
            return Ok(
                json!({"state":"judgment_delta","revision":self.revision,"dirty_mask":0,"recomputed_mask":0,"changes":{},"semantic_only":true}),
            );
        }
        if self.revision - after == 1 {
            return Ok(
                json!({"state":"judgment_delta","revision":self.revision,"dirty_mask":self.dirty,"recomputed_mask":self.recomputed,"changes":self.last_delta,"semantic_only":true}),
            );
        }
        let mut snapshot = Map::new();
        for (i, axis) in AXES.iter().enumerate() {
            snapshot.insert((*axis).into(), self.axes[i].clone());
        }
        for (i, (name, _)) in PROJECTIONS.iter().enumerate() {
            snapshot.insert((*name).into(), self.projected[i].clone());
        }
        Ok(
            json!({"state":"judgment_resync","revision":self.revision,"dirty_mask":ALL,"snapshot":snapshot,"semantic_only":true}),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn all_64_dirty_masks() {
        for bits in 0u8..64 {
            let mut t = Tracker::default();
            let base = json!({"who":"a","when":"b","where":"c","what":"d","how":"e","why":"f"});
            t.update(&base);
            let mut next = base.clone();
            for (i, key) in ["who", "when", "where", "what", "how", "why"]
                .iter()
                .enumerate()
            {
                if bits & (1 << i) != 0 {
                    next[*key] = json!("changed");
                }
            }
            t.update(&next);
            let d = t.read(1).unwrap();
            assert_eq!(d["dirty_mask"], bits);
            let expected = u8::from(bits & 4 != 0)
                + 2 * u8::from(bits & 12 != 0)
                + 4 * u8::from(bits & 46 != 0)
                + 8 * u8::from(bits != 0);
            assert_eq!(d["recomputed_mask"], expected);
        }
    }
    #[test]
    fn independent_axis_masks_and_resync() {
        let mut t = Tracker::default();
        let first = json!({"who":"person","when":"today","where":"browser","what":"youtube","how":"play","why":"news"});
        t.update(&first);
        let mut second = first.clone();
        second["when"] = json!("yesterday");
        t.update(&second);
        let d = t.read(1).unwrap();
        assert_eq!(d["dirty_mask"], 2);
        assert_eq!(d["recomputed_mask"], 12);
        assert_eq!(
            d["changes"]
                .as_object()
                .unwrap()
                .keys()
                .cloned()
                .collect::<Vec<_>>(),
            ["operation", "query", "when"]
        );
        t.update(&second);
        assert_eq!(t.read(2).unwrap()["changes"], json!({}));
        assert_eq!(t.read(0).unwrap()["state"], "judgment_resync");
        assert!(t.read(3).is_err());
        t.clear();
        assert_eq!(t.read(2).unwrap()["changes"]["query"], Value::Null);
        assert_eq!(t.read(3).unwrap()["changes"], json!({}));
    }
}
