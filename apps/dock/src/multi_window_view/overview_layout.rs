use super::{DockEdge, MultiWindowLayout, OVERVIEW_CAPTION, RECT};

impl MultiWindowLayout {
    /// Use monitor-local coordinates, leaving the edge nearest the Dock free.
    pub(super) fn expose(screen: RECT, edge: DockEdge, scale: f32, count: usize) -> Self {
        let width = (screen.right - screen.left).max(1);
        let height = (screen.bottom - screen.top).max(1);
        let gap = ((16.0 * scale).round() as i32).min(width.min(height) / 16);
        let dock = ((80.0 * scale).round() as i32)
            .max(height / 10)
            .min(width.min(height) / 5);
        let top_margin = (height * 44 / 1000).max(gap);
        let left = gap + if edge == DockEdge::Left { dock } else { 0 };
        let usable_w = (width - 2 * gap - if edge == DockEdge::Bottom { 0 } else { dock }).max(1);
        let usable_h =
            (height - top_margin - if edge == DockEdge::Bottom { dock } else { gap }).max(1);
        // The caption itself separates the rows.
        let row_gap = (height / 32 - (OVERVIEW_CAPTION * scale).round() as i32).max(1);
        let caption = (OVERVIEW_CAPTION * scale).round() as i32;
        // Maximize the preview area, not the number of columns. In particular,
        // three standard windows fit better in two rows on a laptop display.
        let grid = |n: usize| {
            let mut best = (1, n, 1, 1);
            let mut score = 0;
            // Keep the centered third window even when DPI rounding would
            // otherwise favor three narrow columns. Ultrawide screens can
            // accommodate a single row without that trade-off.
            let max_cols = if n == 3 && width <= 2 * height { 2 } else { n };
            for cols in 1..=max_cols {
                let rows = n.div_ceil(cols);
                let w = ((usable_w - gap * (cols as i32 - 1)) / cols as i32).max(1);
                let h = ((usable_h - row_gap * (rows as i32 - 1)) / rows as i32).max(1);
                let preview = (h - caption).max(1);
                let card_w = w.min((preview as f32 * 1.55).round() as i32);
                let card_h = h.min((card_w as f32 / 1.55).round() as i32 + caption);
                let area = i64::from(card_w) * i64::from((card_h - caption).max(1));
                if area > score {
                    score = area;
                    best = (cols, rows, card_w, card_h);
                }
            }
            best
        };
        let per_page = (1..=12)
            .rev()
            .find(|&n| {
                let (_, _, w, h) = grid(n);
                w as f32 >= 140.0 * scale && h as f32 >= (OVERVIEW_CAPTION + 48.0) * scale
            })
            .unwrap_or(1);
        let shown = count.min(per_page);
        let (cols, rows, w, h) = grid(shown.max(1));
        let top = top_margin + (usable_h - (h + row_gap) * rows as i32 + row_gap) / 2;
        // Give the space between windows a share of the spare width instead
        // of concentrating all of it at the two outer edges.
        let col_gap = if cols > 1 {
            ((usable_w - w * cols as i32) / cols as i32)
                .max(gap)
                .min(usable_w / 10)
        } else {
            0
        };
        let cards = (0..shown)
            .map(|i| {
                let row = i / cols;
                let in_row = (shown - row * cols).min(cols) as i32;
                let x = left
                    + (usable_w - (w + col_gap) * in_row + col_gap) / 2
                    + (i % cols) as i32 * (w + col_gap);
                let y = top + row as i32 * (h + row_gap);
                RECT {
                    left: x,
                    top: y,
                    right: x + w,
                    bottom: y + h,
                }
            })
            .collect();
        Self {
            screen,
            bounds: screen,
            cards,
            per_page,
            edge,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn three_windows_form_a_centered_triangle_above_the_dock() {
        for (width, height, scale) in [
            (1200, 780, 1.0),
            (1920, 1080, 1.0),
            (2560, 1600, 1.5),
            (2880, 1920, 2.0),
        ] {
            let screen = RECT {
                left: -width,
                top: 0,
                right: 0,
                bottom: height,
            };
            let layout = MultiWindowLayout::expose(screen, DockEdge::Bottom, scale, 3);
            let [a, b, c] = layout.cards[..] else {
                panic!("expected three windows")
            };
            assert_eq!(a.top, b.top);
            assert!(a.right < b.left && a.bottom < c.top);
            assert!((width / 16..=width / 10).contains(&(b.left - a.right)));
            assert!((height / 25..=height / 18).contains(&a.top));
            assert!((c.left + c.right - width).abs() <= 1);
            assert!(c.bottom <= height - (80.0 * scale) as i32);
        }
    }
}
