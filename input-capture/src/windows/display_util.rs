use input_event::display::DisplayLayout;
use windows::Win32::Foundation::RECT;

use crate::{Position, normalize_cursor_in_layout};

fn is_within_dp_region(point: (i32, i32), display: &RECT) -> bool {
    [
        Position::Left,
        Position::Right,
        Position::Top,
        Position::Bottom,
    ]
    .iter()
    .all(|&pos| is_within_dp_boundary(point, display, pos))
}

fn is_within_dp_boundary(point: (i32, i32), display: &RECT, pos: Position) -> bool {
    let (x, y) = point;
    match pos {
        Position::Left => display.left <= x,
        Position::Right => display.right > x,
        Position::Top => display.top <= y,
        Position::Bottom => display.bottom > y,
    }
}

/// Whether `display` lies in the row (for left/right) or column (for
/// top/bottom) through `point`.
fn shares_cross_axis(point: (i32, i32), display: &RECT, pos: Position) -> bool {
    let (x, y) = point;
    match pos {
        Position::Left | Position::Right => display.top <= y && y < display.bottom,
        Position::Top | Position::Bottom => display.left <= x && x < display.right,
    }
}

fn in_display_region(point: (i32, i32), displays: &[RECT]) -> bool {
    displays.iter().any(|d| is_within_dp_region(point, d))
}

fn moved_across_boundary(
    prev_pos: (i32, i32),
    curr_pos: (i32, i32),
    displays: &[RECT],
    pos: Position,
) -> bool {
    /* Was on a display and is on none anymore, past the outermost display
     * of the row or column it came from. Only that row or column counts, so
     * each display's own outer edge is a barrier (as in `DisplayLayout`'s
     * exposed segments), not just the edge of the display that reaches
     * furthest out. */
    in_display_region(prev_pos, displays)
        && !in_display_region(curr_pos, displays)
        && !displays
            .iter()
            .filter(|d| shares_cross_axis(prev_pos, d, pos))
            .any(|d| is_within_dp_boundary(curr_pos, d, pos))
}

pub(crate) fn entered_barrier(
    prev_pos: (i32, i32),
    curr_pos: (i32, i32),
    displays: &[RECT],
) -> Option<Position> {
    [
        Position::Left,
        Position::Right,
        Position::Top,
        Position::Bottom,
    ]
    .into_iter()
    .find(|&pos| moved_across_boundary(prev_pos, curr_pos, displays, pos))
}

///
/// clamp point to display bounds
///
/// # Arguments
///
/// * `prev_point`: coordinates, the cursor was before entering, within bounds of a display
/// * `entry_point`: point to clamp
///
/// returns: (i32, i32), the corrected entry point
///
pub(crate) fn clamp_to_display_bounds(
    display_regions: &[RECT],
    prev_point: (i32, i32),
    point: (i32, i32),
) -> (i32, i32) {
    /* find display where movement came from */
    let display = display_regions
        .iter()
        .find(|&d| is_within_dp_region(prev_point, d))
        .unwrap();

    /* clamp to bounds (inclusive) */
    let (x, y) = point;
    let (min_x, max_x) = (display.left, display.right - 1);
    let (min_y, max_y) = (display.top, display.bottom - 1);
    (x.clamp(min_x, max_x), y.clamp(min_y, max_y))
}

/// `point` as a fraction of the box around all displays, which is what a
/// peer needs to place its cursor at the corresponding height or width.
pub(crate) fn normalize(displays: &[RECT], point: (i32, i32)) -> Option<(f32, f32)> {
    let layout = DisplayLayout::new(displays.iter().map(|d| {
        (
            d.left,
            d.top,
            d.right.saturating_sub(d.left).max(0) as u32,
            d.bottom.saturating_sub(d.top).max(0) as u32,
        )
    }));
    normalize_cursor_in_layout(&layout, point)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rect(left: i32, top: i32, right: i32, bottom: i32) -> RECT {
        RECT {
            left,
            top,
            right,
            bottom,
        }
    }

    /// A laptop screen with a narrower display above it, set back from the
    /// laptop screen's left edge and reaching past its right edge.
    fn stacked() -> [RECT; 2] {
        [rect(0, 0, 2560, 1600), rect(982, -1080, 2902, 0)]
    }

    #[test]
    fn every_display_has_its_own_left_edge() {
        let displays = stacked();
        assert_eq!(
            entered_barrier((3, 700), (-5, 702), &displays),
            Some(Position::Left)
        );
        assert_eq!(
            entered_barrier((985, -500), (970, -503), &displays),
            Some(Position::Left)
        );
    }

    #[test]
    fn every_display_has_its_own_right_edge() {
        let displays = stacked();
        assert_eq!(
            entered_barrier((2558, 700), (2570, 700), &displays),
            Some(Position::Right)
        );
        assert_eq!(
            entered_barrier((2900, -500), (2910, -500), &displays),
            Some(Position::Right)
        );
    }

    #[test]
    fn moving_between_displays_is_no_barrier() {
        let displays = stacked();
        assert_eq!(entered_barrier((985, -3), (960, 2), &displays), None);
        assert_eq!(entered_barrier((1500, -3), (1500, 4), &displays), None);
        assert_eq!(entered_barrier((1500, 4), (1490, -6), &displays), None);
        let side_by_side = [rect(0, 0, 1920, 1080), rect(1920, 0, 3840, 1080)];
        assert_eq!(
            entered_barrier((1925, 500), (1910, 500), &side_by_side),
            None
        );
    }

    #[test]
    fn exposed_top_edge_beside_the_upper_display() {
        let displays = stacked();
        assert_eq!(
            entered_barrier((400, 3), (398, -4), &displays),
            Some(Position::Top)
        );
    }

    #[test]
    fn crossing_point_is_measured_over_all_displays() {
        let displays = stacked();
        let (_, top) = normalize(&displays, (982, -1080)).unwrap();
        let (_, seam) = normalize(&displays, (0, 0)).unwrap();
        assert_eq!(top, 0.0);
        assert!((seam - 1080.0 / 2680.0).abs() < 1e-6);
        assert_eq!(normalize(&[], (0, 0)), None);
    }

    #[test]
    fn leaving_from_outside_every_display_is_ignored() {
        let displays = stacked();
        assert_eq!(entered_barrier((970, -500), (960, -500), &displays), None);
    }
}
