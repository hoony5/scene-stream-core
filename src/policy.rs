//! SS-01: Independent visual and semantic change density; neither may discard semantic events.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Density {
    changed: u64,
    total: u64,
}
impl Density {
    pub fn new(changed: u64, total: u64) -> Option<Self> {
        (changed <= total).then_some(Self { changed, total })
    }
    pub fn changed(self) -> u64 {
        self.changed
    }
    pub fn total(self) -> u64 {
        self.total
    }
    pub fn basis_points(self) -> u16 {
        if self.total == 0 {
            0
        } else {
            ((self.changed as u128 * 10_000) / self.total as u128) as u16
        }
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Strategy {
    Idle,
    Sparse,
    Dense,
    Structural,
}
#[derive(Clone, Copy, Debug)]
pub struct Policy {
    pub dense_at_bps: u16,
    pub sparse_at_bps: u16,
}
impl Default for Policy {
    fn default() -> Self {
        Self {
            dense_at_bps: 5000,
            sparse_at_bps: 3000,
        }
    }
}
impl Policy {
    pub fn choose(self, density: Density, previous: Strategy, structural: bool) -> Strategy {
        if structural {
            return Strategy::Structural;
        }
        if density.changed == 0 {
            return Strategy::Idle;
        }
        let cutoff = if previous == Strategy::Dense {
            self.sparse_at_bps
        } else {
            self.dense_at_bps
        };
        if density.basis_points() >= cutoff {
            Strategy::Dense
        } else {
            Strategy::Sparse
        }
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Generation {
    Hot,
    Warm,
    Cold,
    Stable,
}
/// SS-02: Lazy aging. No global sweeps, no loss of events; change resets age.
pub fn generation(age_ms: u64) -> Generation {
    match age_ms {
        0..=249 => Generation::Hot,
        250..=1999 => Generation::Warm,
        2000..=29999 => Generation::Cold,
        _ => Generation::Stable,
    }
}
#[derive(Clone, Copy, Debug)]
pub struct Rect {
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
}
/// Union area of clipped compositor damage rectangles. Damage is an upper bound,
/// not necessarily the number of pixels with unequal colors. Overlaps counted once.
pub fn damage_density(width: u32, height: u32, rects: &[Rect]) -> Density {
    let total = u64::from(width) * u64::from(height);
    let mut clipped = Vec::with_capacity(rects.len());
    let mut xs = Vec::with_capacity(rects.len().saturating_mul(2));
    for r in rects {
        let x0 = i64::from(r.x).clamp(0, i64::from(width));
        let x1 = (i64::from(r.x) + i64::from(r.width)).clamp(0, i64::from(width));
        let y0 = i64::from(r.y).clamp(0, i64::from(height));
        let y1 = (i64::from(r.y) + i64::from(r.height)).clamp(0, i64::from(height));
        if x0 < x1 && y0 < y1 {
            clipped.push((x0, x1, y0, y1));
            xs.extend([x0, x1]);
        }
    }
    xs.sort_unstable();
    xs.dedup();
    let mut area = 0u64;
    let mut ys = Vec::with_capacity(clipped.len());
    for pair in xs.windows(2) {
        ys.clear();
        ys.extend(
            clipped
                .iter()
                .filter(|r| r.0 < pair[1] && r.1 > pair[0])
                .map(|r| (r.2, r.3)),
        );
        ys.sort_unstable();
        let mut end = 0;
        let mut union = 0;
        for &(a, b) in &ys {
            if b > end {
                union += b - a.max(end);
                end = b;
            }
        }
        area += (pair[1] - pair[0]) as u64 * union as u64;
    }
    Density {
        changed: area,
        total,
    }
}
/// Optional second-stage exact color comparison inside compositor damage.
/// Input is tightly packed BGRA8, no row padding. `None` scans the full frame.
/// Any RGB channel difference strictly above tolerance counts. Alpha ignored.
/// With an incomplete damage list the result is only a lower bound.
pub fn pixel_density_bgra(
    width: u32,
    height: u32,
    before: &[u8],
    after: &[u8],
    damage: Option<&[Rect]>,
    tolerance: u8,
) -> Option<Density> {
    let total = u64::from(width) * u64::from(height);
    let len = usize::try_from(total.checked_mul(4)?).ok()?;
    if before.len() != len || after.len() != len {
        return None;
    }
    let w = width as usize;
    let mut changed = 0u64;
    let mut compare = |row: usize, start: usize, end: usize| {
        let a = (row * w + start) * 4;
        let b = (row * w + end) * 4;
        changed += before[a..b]
            .as_chunks::<4>()
            .0
            .iter()
            .zip(after[a..b].as_chunks::<4>().0.iter())
            .filter(|(p, q)| (0..3).any(|c| p[c].abs_diff(q[c]) > tolerance))
            .count() as u64;
    };
    if width == 0 || height == 0 {
        return Density::new(0, total);
    }
    match damage {
        None => {
            for y in 0..height as usize {
                compare(y, 0, w);
            }
        }
        Some(rects) => {
            let mut intervals = Vec::with_capacity(rects.len());
            for y in 0..i64::from(height) {
                intervals.clear();
                for r in rects {
                    if y >= i64::from(r.y) && y < i64::from(r.y) + i64::from(r.height) {
                        let a = i64::from(r.x).clamp(0, i64::from(width)) as usize;
                        let b = (i64::from(r.x) + i64::from(r.width)).clamp(0, i64::from(width))
                            as usize;
                        if a < b {
                            intervals.push((a, b));
                        }
                    }
                }
                intervals.sort_unstable();
                let mut end = 0;
                for &(a, b) in &intervals {
                    if b > end {
                        compare(y as usize, a.max(end), b);
                        end = b;
                    }
                }
            }
        }
    }
    Density::new(changed, total)
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn pixel_threshold_and_damage_are_distinct() {
        let a = [0; 16];
        let mut b = a;
        b[0] = 3;
        b[4] = 20;
        b[7] = 255;
        b[8] = 40;
        b[15] = 255;
        let rect = [
            Rect {
                x: 0,
                y: 0,
                width: 2,
                height: 1,
            },
            Rect {
                x: 1,
                y: 0,
                width: 1,
                height: 1,
            },
        ];
        assert_eq!(damage_density(2, 2, &rect).changed(), 2);
        assert_eq!(
            pixel_density_bgra(2, 2, &a, &b, Some(&rect), 5)
                .unwrap()
                .changed(),
            1
        );
        assert_eq!(
            pixel_density_bgra(2, 2, &a, &b, None, 5).unwrap().changed(),
            2
        );
        assert_eq!(
            pixel_density_bgra(2, 2, &a, &b, None, 0).unwrap().changed(),
            3
        );
        assert!(pixel_density_bgra(2, 2, &a[..8], &b, None, 0).is_none());
    }
    #[test]
    fn overlapping_and_clipped() {
        let rects = [
            Rect {
                x: -5,
                y: 0,
                width: 10,
                height: 10,
            },
            Rect {
                x: 0,
                y: 0,
                width: 10,
                height: 5,
            },
        ];
        assert_eq!(damage_density(10, 10, &rects).changed(), 75);
        assert_eq!(damage_density(10, 10, &rects).basis_points(), 7500);
        assert_eq!(damage_density(0, 10, &rects).basis_points(), 0);
    }
    #[test]
    fn density_and_hysteresis() {
        let p = Policy::default();
        let d = |n| Density::new(n, 100).unwrap();
        assert_eq!(p.choose(d(40), Strategy::Sparse, false), Strategy::Sparse);
        assert_eq!(p.choose(d(40), Strategy::Dense, false), Strategy::Dense);
        assert_eq!(p.choose(d(29), Strategy::Dense, false), Strategy::Sparse);
        assert_eq!(p.choose(d(0), Strategy::Sparse, true), Strategy::Structural);
        assert_eq!(p.choose(d(0), Strategy::Sparse, false), Strategy::Idle);
        assert!(Density::new(101, 100).is_none());
    }
    #[test]
    fn aging_boundaries() {
        assert_eq!(generation(249), Generation::Hot);
        assert_eq!(generation(250), Generation::Warm);
        assert_eq!(generation(2000), Generation::Cold);
        assert_eq!(generation(30000), Generation::Stable);
    }
    #[test]
    fn union_matches_independent_pixel_mask() {
        let mut seed = 17u64;
        for _ in 0..256 {
            let rects: Vec<_> = (0..12)
                .map(|_| {
                    let mut field = || {
                        seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1);
                        (seed >> 32) % 24
                    };
                    Rect {
                        x: field() as i32 - 8,
                        y: field() as i32 - 8,
                        width: field() as u32,
                        height: field() as u32,
                    }
                })
                .collect();
            let expected = (0..16)
                .flat_map(|y| (0..16).map(move |x| (x, y)))
                .filter(|&(x, y)| {
                    rects.iter().any(|r| {
                        x >= r.x
                            && y >= r.y
                            && i64::from(x) < i64::from(r.x) + i64::from(r.width)
                            && i64::from(y) < i64::from(r.y) + i64::from(r.height)
                    })
                })
                .count();
            assert_eq!(damage_density(16, 16, &rects).changed(), expected as u64);
        }
    }
}
