use super::Box2;

#[derive(Default)]
pub struct Layout {
    pub cells: Vec<Box2>,
    pub height: i32,
    pub span: i32,
    pub tiles: bool,
}
impl Layout {
    // Only keep rectangles. Aspect ratios survive thumbnail eviction in App.
    pub fn arrange(&mut self, span: i32, tiles: bool, order: &[usize], ratios: &[f32]) {
        if span == self.span && tiles == self.tiles {
            return;
        }
        self.span = span;
        self.tiles = tiles;
        self.cells.clear();
        self.height = 0;
        if span <= 0 || order.is_empty() {
            return;
        }
        if !tiles {
            let cols = ((span + 12) / 192).max(2);
            let step = (span + 12) / cols;
            let w = step - 12;
            let h = w * 3 / 4;
            for i in 0..order.len() as i32 {
                self.cells
                    .push(Box2(i % cols * step, i / cols * (h + 46), w, h));
            }
            self.height = self.cells.last().unwrap().1 + h + 46;
            return;
        }
        const GAP: i32 = 4;
        let target = (span as f32 / 3.8).clamp(165., 290.);
        let mut first = 0;
        while first < order.len() {
            let mut end = first;
            let mut total = 0.;
            let ratio = |i: usize| ratios[order[i]].clamp(0.28, 4.);
            while end < order.len() {
                let next = total + ratio(end);
                let usable = (span - (end - first) as i32 * GAP) as f32;
                let proposed = usable / next;
                if end > first
                    && proposed < target
                    && (usable + GAP as f32) / total - target < target - proposed
                {
                    break;
                }
                total = next;
                end += 1;
                if proposed <= target {
                    break;
                }
            }
            let room = span - (end - first - 1) as i32 * GAP;
            let mut height = room as f32 / total;
            if end == order.len() && height > target * 1.22 {
                height = target
            }
            let h = height.round().max(1.) as i32;
            let mut sum = 0.;
            let mut x = 0;
            for i in first..end {
                sum += ratio(i);
                let right = (sum * height).round() as i32 + (i - first) as i32 * GAP;
                self.cells.push(Box2(x, self.height, right - x, h));
                x = right + GAP;
            }
            first = end;
            self.height += h + GAP;
        }
    }
    pub fn first(&self, scroll: i32) -> usize {
        let extra = if self.tiles { 0 } else { 30 };
        self.cells.partition_point(|b| b.1 + b.3 + extra < scroll)
    }
}
#[test]
fn tiles_justify_mixed_media_and_keep_short_last_rows() {
    let ratios = [0.75, 0.75, 0.75, 0.75, 0.75, 1.5, 1.3, 1.8, 0.5, 0.75, 0.75];
    let mut layout = Layout::default();
    let list = (0..ratios.len()).collect::<Vec<_>>();
    for span in [480, 855, 1350, 2400] {
        layout.arrange(span, true, &list, &ratios);
        assert_eq!(layout.cells.len(), ratios.len());
        for (i, &Box2(x, y, w, h)) in layout.cells.iter().enumerate() {
            assert!(x + w <= span && w > 0 && h > 0);
            assert!((w as f32 / h as f32 - ratios[i]).abs() < 0.02);
            if let Some(next) = layout.cells.get(i + 1) {
                if next.1 == y {
                    assert_eq!(x + w + 4, next.0)
                } else {
                    assert_eq!(x + w, span);
                    assert_eq!(next.1, y + h + 4)
                }
            }
        }
    }
    layout.arrange(1200, true, &[0], &ratios);
    assert!(layout.cells[0].2 < 300);
}
