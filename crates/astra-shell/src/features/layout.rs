//! Pure tiling geometry. No Win32, no state — easy to unit test.

use astra_core::Layout;

use crate::win32::Rect;

/// Split `area` into one rectangle per window, already inset by `gap`.
pub fn arrange(layout: Layout, area: Rect, count: usize, gap: i32) -> Vec<Rect> {
    if count == 0 {
        return Vec::new();
    }

    let cells = match layout {
        Layout::Floating => return Vec::new(),
        Layout::Monocle => vec![area; count],
        Layout::Columns => slice(area, count, true),
        Layout::Rows => slice(area, count, false),
        Layout::Stack => master_stack(area, count),
        Layout::Bsp => bsp(area, count),
        Layout::Grid => grid(area, count),
    };

    cells.into_iter().map(|cell| cell.inset(gap / 2)).collect()
}

/// Equal division along one axis.
fn slice(area: Rect, count: usize, vertical: bool) -> Vec<Rect> {
    (0..count)
        .map(|i| {
            let (start, size) = span(if vertical { area.width } else { area.height }, count, i);
            if vertical {
                Rect { x: area.x + start, width: size, ..area }
            } else {
                Rect { y: area.y + start, height: size, ..area }
            }
        })
        .collect()
}

/// Integer division that distributes the remainder instead of losing pixels.
fn span(total: i32, count: usize, index: usize) -> (i32, i32) {
    let count = count as i32;
    let index = index as i32;
    let base = total / count;
    let extra = total % count;
    let start = base * index + extra.min(index);
    let size = base + i32::from(index < extra);
    (start, size)
}

/// One master window on the left, the rest stacked on the right.
fn master_stack(area: Rect, count: usize) -> Vec<Rect> {
    if count == 1 {
        return vec![area];
    }
    let master_width = area.width / 2;
    let master = Rect { width: master_width, ..area };
    let rest = Rect { x: area.x + master_width, width: area.width - master_width, ..area };

    let mut cells = vec![master];
    cells.extend(slice(rest, count - 1, false));
    cells
}

/// Near-square grid: `ceil(sqrt(n))` columns, with the remainder spread over
/// the leading columns so no cell is more than one row taller than another.
fn grid(area: Rect, count: usize) -> Vec<Rect> {
    let columns = (count as f64).sqrt().ceil() as usize;
    let base_rows = count / columns;
    let extra = count % columns;

    let mut cells = Vec::with_capacity(count);
    for (index, column) in slice(area, columns, true).into_iter().enumerate() {
        let rows = base_rows + usize::from(index < extra);
        if rows > 0 {
            cells.extend(slice(column, rows, false));
        }
    }
    cells
}

/// Binary space partition: halve the remaining area, alternating axis, and
/// give each half to one window until only one is left.
fn bsp(area: Rect, count: usize) -> Vec<Rect> {
    let mut cells = Vec::with_capacity(count);
    let mut remaining = area;

    for index in 0..count {
        if index == count - 1 {
            cells.push(remaining);
            break;
        }
        // Split along the longer edge so cells stay close to square.
        let vertical = remaining.width >= remaining.height;
        let (taken, rest) = if vertical {
            let half = remaining.width / 2;
            (
                Rect { width: half, ..remaining },
                Rect { x: remaining.x + half, width: remaining.width - half, ..remaining },
            )
        } else {
            let half = remaining.height / 2;
            (
                Rect { height: half, ..remaining },
                Rect { y: remaining.y + half, height: remaining.height - half, ..remaining },
            )
        };
        cells.push(taken);
        remaining = rest;
    }

    cells
}

#[cfg(test)]
mod tests {
    use super::*;

    const AREA: Rect = Rect { x: 0, y: 0, width: 1000, height: 600 };

    #[test]
    fn columns_cover_the_area_exactly() {
        let cells = arrange(Layout::Columns, AREA, 3, 0);
        assert_eq!(cells.len(), 3);
        assert_eq!(cells.iter().map(|c| c.width).sum::<i32>(), AREA.width);
        assert_eq!(cells[0].x, 0);
        assert_eq!(cells[2].x + cells[2].width, AREA.width);
    }

    #[test]
    fn bsp_produces_one_cell_per_window() {
        for count in 1..8 {
            assert_eq!(arrange(Layout::Bsp, AREA, count, 0).len(), count);
        }
    }

    #[test]
    fn monocle_gives_every_window_the_full_area() {
        let cells = arrange(Layout::Monocle, AREA, 3, 0);
        assert!(cells.iter().all(|c| *c == AREA));
    }

    #[test]
    fn grid_covers_the_area_with_one_cell_each() {
        for count in 1..10 {
            let cells = arrange(Layout::Grid, AREA, count, 0);
            assert_eq!(cells.len(), count, "count {count}");
            let covered: i32 = cells.iter().map(|c| c.width * c.height).sum();
            assert_eq!(covered, AREA.width * AREA.height, "count {count}");
        }
    }

    #[test]
    fn floating_tiles_nothing() {
        assert!(arrange(Layout::Floating, AREA, 4, 0).is_empty());
    }
}
