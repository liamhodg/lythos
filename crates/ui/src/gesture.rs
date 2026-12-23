//! The geometry of dragging, resizing and snapping on the stage ("Moving and
//! resizing"). Everything here is pure: positions in stage pixels in, positions out, so the rules
//! can be tested without a window. The interface applies the results as live previews and commits
//! one command when the pointer is released.

use lythos_engine::Rect;

/// Snap range, in stage pixels.
pub const SNAP: f64 = 6.0;
/// A card's content margin from the stage edge that guides snap to.
pub const SAFE_MARGIN: f64 = 48.0;
/// How far past a card's edge a dragged flow block must go to leave the card.
pub const DETACH: f64 = 40.0;

/// A resize handle: the eight points around a selection.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Handle {
    TopLeft,
    Top,
    TopRight,
    Right,
    BottomRight,
    Bottom,
    BottomLeft,
    Left,
}

impl Handle {
    pub const ALL: [Handle; 8] =
        [Handle::TopLeft, Handle::Top, Handle::TopRight, Handle::Right, Handle::BottomRight, Handle::Bottom, Handle::BottomLeft, Handle::Left];

    pub fn is_corner(self) -> bool {
        matches!(self, Handle::TopLeft | Handle::TopRight | Handle::BottomRight | Handle::BottomLeft)
    }

    fn left(self) -> bool {
        matches!(self, Handle::TopLeft | Handle::BottomLeft | Handle::Left)
    }

    fn right(self) -> bool {
        matches!(self, Handle::TopRight | Handle::BottomRight | Handle::Right)
    }

    fn top(self) -> bool {
        matches!(self, Handle::TopLeft | Handle::Top | Handle::TopRight)
    }

    pub fn point(self, r: Rect) -> (f64, f64) {
        let x = if self.left() {
            r.x
        } else if self.right() {
            r.x + r.w
        } else {
            r.x + r.w / 2.0
        };
        let y = if self.top() {
            r.y
        } else if matches!(self, Handle::BottomLeft | Handle::Bottom | Handle::BottomRight) {
            r.y + r.h
        } else {
            r.y + r.h / 2.0
        };
        (x, y)
    }
}

/// Which handle, if any, is within `radius` of the point.
pub fn hit_handle(r: Rect, available: &[Handle], x: f64, y: f64, radius: f64) -> Option<Handle> {
    available.iter().copied().find(|h| {
        let (hx, hy) = h.point(r);
        (hx - x).abs() <= radius && (hy - y).abs() <= radius
    })
}

/// The handles a block shows: a flow block has left and right handles (its width) and
/// corners on text and pictures; top and bottom stay hidden. A free block has the same.
pub fn handles_for(corners: bool) -> Vec<Handle> {
    let mut v = vec![Handle::Left, Handle::Right];
    if corners {
        v.extend([Handle::TopLeft, Handle::TopRight, Handle::BottomLeft, Handle::BottomRight]);
    }
    v
}

/// The best snap for a moving span: its left edge, centre or right edge against candidate lines.
/// Returns the shift to apply and the line it lands on, or `None` when nothing is in range or
/// snapping is off (Ctrl or Cmd held).
pub fn snap_span(left: f64, right: f64, lines: &[f64], off: bool) -> Option<(f64, f64)> {
    if off {
        return None;
    }
    let centre = (left + right) / 2.0;
    let mut best: Option<(f64, f64)> = None;
    for &line in lines {
        for edge in [left, centre, right] {
            let d = line - edge;
            if d.abs() <= SNAP && best.is_none_or(|(b, _)| d.abs() < b.abs()) {
                best = Some((d, line));
            }
        }
    }
    best
}

/// Guide lines for one axis: the stage centre, the safe margins, the card's content edges and
/// centre, and the edges and centres of the other blocks.
pub fn guide_lines(stage_len: f64, card: Option<(f64, f64)>, others: &[(f64, f64)]) -> Vec<f64> {
    let mut v = vec![stage_len / 2.0, SAFE_MARGIN, stage_len - SAFE_MARGIN];
    if let Some((a, b)) = card {
        v.extend([a, (a + b) / 2.0, b]);
    }
    for &(a, b) in others {
        v.extend([a, (a + b) / 2.0, b]);
    }
    v
}

/// A moved rectangle: `delta` applied, an axis locked when `shift` is held, then snapped.
/// Returns the new rectangle and the guide lines it snapped to (x then y).
pub struct Moved {
    pub rect: Rect,
    pub guide_x: Option<f64>,
    pub guide_y: Option<f64>,
}

pub fn move_rect(orig: Rect, dx: f64, dy: f64, shift: bool, xs: &[f64], ys: &[f64], no_snap: bool) -> Moved {
    let (mut dx, mut dy) = (dx, dy);
    if shift {
        if dx.abs() >= dy.abs() {
            dy = 0.0;
        } else {
            dx = 0.0;
        }
    }
    let mut r = Rect { x: orig.x + dx, y: orig.y + dy, ..orig };
    let (mut gx, mut gy) = (None, None);
    if (dx != 0.0 || !shift)
        && let Some((d, line)) = snap_span(r.x, r.x + r.w, xs, no_snap)
    {
        r.x += d;
        gx = Some(line);
    }
    if (dy != 0.0 || !shift)
        && let Some((d, line)) = snap_span(r.y, r.y + r.h, ys, no_snap)
    {
        r.y += d;
        gy = Some(line);
    }
    Moved { rect: r, guide_x: gx, guide_y: gy }
}

/// A resized rectangle: the handle dragged by (`dx`, `dy`). A corner keeps the aspect ratio when
/// `keep_aspect`. Widths stay at least `min_w` (40 stage pixels).
pub fn resize_rect(h: Handle, orig: Rect, dx: f64, dy: f64, keep_aspect: bool, min_w: f64) -> Rect {
    let mut r = orig;
    if h.left() {
        let w = (orig.w - dx).max(min_w);
        r.x = orig.x + (orig.w - w);
        r.w = w;
    } else if h.right() {
        r.w = (orig.w + dx).max(min_w);
    }
    if h.is_corner() {
        if keep_aspect && orig.w > 0.0 {
            let k = r.w / orig.w;
            r.h = orig.h * k;
            if h.top() {
                r.y = orig.y + (orig.h - r.h);
            }
        } else {
            let hh = if h.top() { (orig.h - dy).max(8.0) } else { (orig.h + dy).max(8.0) };
            if h.top() {
                r.y = orig.y + (orig.h - hh);
            }
            r.h = hh;
        }
    }
    r
}

/// Where a dragged flow block drops: the index it should end at, among the card's blocks. `rects`
/// holds every block of the card as `(index, rect)`; `dragged` is the one being moved.
pub fn insertion_index(rects: &[(usize, Rect)], dragged: usize, y: f64) -> usize {
    let mut others: Vec<&(usize, Rect)> = rects.iter().filter(|(i, _)| *i != dragged).collect();
    others.sort_by_key(|(i, _)| *i);
    // The slot is the number of other blocks whose middle is above the pointer.
    let slot = others.iter().filter(|(_, r)| r.y + r.h / 2.0 < y).count();
    // Block indices of the others, with the dragged one removed, are 0..n-1; the slot is an index in that list.
    let n_before = slot;
    // Convert to an index in the original numbering after removal and reinsertion: it is simply `slot`.
    n_before.min(others.len())
}

/// The y of the insertion line to draw for `index` (the dropped position), in stage pixels.
pub fn insertion_line_y(rects: &[(usize, Rect)], dragged: usize, index: usize) -> Option<f64> {
    let mut others: Vec<&(usize, Rect)> = rects.iter().filter(|(i, _)| *i != dragged).collect();
    others.sort_by_key(|(i, _)| *i);
    if others.is_empty() {
        return None;
    }
    Some(if index == 0 {
        others[0].1.y - 4.0
    } else {
        let r = others[(index - 1).min(others.len() - 1)].1;
        r.y + r.h + 4.0
    })
}

/// Has a dragged flow block left its card? More than [`DETACH`] stage pixels past an edge.
pub fn detached(card: Rect, x: f64, y: f64) -> bool {
    x < card.x - DETACH || x > card.x + card.w + DETACH || y < card.y - DETACH || y > card.y + card.h + DETACH
}

/// A rectangle as a percentage placement on a `w` × `h` stage: `(x%, y%, w%)`.
/// Kept inside what a placement may be (see `block.place`), so a drag that goes too far stops at
/// the limit rather than being refused when the button is let go.
pub fn to_box_percent(r: Rect, w: f64, h: f64) -> (f64, f64, f64) {
    (clamp_pct(r.x / w * 100.0, -50.0, 150.0), clamp_pct(r.y / h * 100.0, -50.0, 150.0), clamp_pct(r.w / w * 100.0, 2.5, 100.0))
}

fn clamp_pct(v: f64, lo: f64, hi: f64) -> f64 {
    if v.is_nan() { lo.max(0.0).min(hi) } else { v.clamp(lo, hi) }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn r(x: f64, y: f64, w: f64, h: f64) -> Rect {
        Rect { x, y, w, h }
    }

    #[test]
    fn spans_snap_edge_centre_or_edge_to_the_nearest_line_in_range() {
        // The left edge is 4 px from a line at 100.
        assert_eq!(snap_span(96.0, 196.0, &[100.0], false), Some((4.0, 100.0)));
        // The centre (146) is 3 px from 143, nearer than the left edge's 47 px from anything.
        assert_eq!(snap_span(96.0, 196.0, &[143.0], false), Some((-3.0, 143.0)));
        assert_eq!(snap_span(96.0, 196.0, &[190.0], false), Some((-6.0, 190.0)), "the right edge is 6 px past the line");
        // 7 px is out of range.
        assert_eq!(snap_span(0.0, 100.0, &[107.0], false), None);
        // Holding Ctrl or Cmd turns snapping off.
        assert_eq!(snap_span(96.0, 196.0, &[100.0], true), None);
    }

    #[test]
    fn the_closest_candidate_wins() {
        let (d, line) = snap_span(96.0, 196.0, &[100.0, 98.0], false).unwrap();
        assert_eq!((d, line), (2.0, 98.0));
    }

    #[test]
    fn guide_lines_include_the_centre_margins_card_and_other_blocks() {
        let g = guide_lines(1600.0, Some((90.0, 662.0)), &[(100.0, 300.0)]);
        for want in [800.0, 48.0, 1552.0, 90.0, 376.0, 662.0, 100.0, 200.0, 300.0] {
            assert!(g.contains(&want), "{want} in {g:?}");
        }
    }

    #[test]
    fn moving_applies_the_delta_then_snaps_each_axis_on_its_own() {
        let m = move_rect(r(90.0, 150.0, 200.0, 50.0), 7.0, 100.0, false, &[100.0], &[300.0], false);
        // x: 97 -> snaps to 100; y: 250 -> its bottom (300) is exactly on the line.
        assert_eq!((m.rect.x, m.rect.y), (100.0, 250.0));
        assert_eq!((m.guide_x, m.guide_y), (Some(100.0), Some(300.0)));
    }

    #[test]
    fn shift_locks_the_move_to_the_axis_dragged_further() {
        let m = move_rect(r(90.0, 150.0, 200.0, 50.0), 40.0, 9.0, true, &[], &[], true);
        assert_eq!((m.rect.x, m.rect.y), (130.0, 150.0));
        let m = move_rect(r(90.0, 150.0, 200.0, 50.0), 5.0, -60.0, true, &[], &[], true);
        assert_eq!((m.rect.x, m.rect.y), (90.0, 90.0));
        assert_eq!((m.guide_x, m.guide_y), (None, None));
    }

    #[test]
    fn moving_with_snapping_off_is_exact() {
        let m = move_rect(r(90.0, 150.0, 200.0, 50.0), 7.0, 3.0, false, &[100.0], &[150.0], true);
        assert_eq!((m.rect.x, m.rect.y), (97.0, 153.0));
    }

    #[test]
    fn side_handles_change_the_width_and_keep_the_far_edge_fixed() {
        let o = r(100.0, 100.0, 300.0, 80.0);
        assert_eq!(resize_rect(Handle::Right, o, 50.0, 99.0, false, 40.0), r(100.0, 100.0, 350.0, 80.0));
        assert_eq!(resize_rect(Handle::Left, o, 50.0, 99.0, false, 40.0), r(150.0, 100.0, 250.0, 80.0));
        // Never narrower than 40 px, and the far edge stays put.
        let n = resize_rect(Handle::Left, o, 1000.0, 0.0, false, 40.0);
        assert_eq!((n.w, n.x + n.w), (40.0, 400.0));
        let n = resize_rect(Handle::Right, o, -1000.0, 0.0, false, 40.0);
        assert_eq!((n.x, n.w), (100.0, 40.0));
    }

    #[test]
    fn corners_keep_the_aspect_ratio_when_asked_and_scale_from_the_opposite_corner() {
        let o = r(100.0, 100.0, 200.0, 100.0);
        let n = resize_rect(Handle::BottomRight, o, 100.0, 7.0, true, 40.0);
        assert_eq!((n.x, n.y, n.w, n.h), (100.0, 100.0, 300.0, 150.0));
        let n = resize_rect(Handle::TopLeft, o, -100.0, 0.0, true, 40.0);
        assert_eq!((n.w, n.h), (300.0, 150.0));
        assert_eq!((n.x + n.w, n.y + n.h), (300.0, 200.0), "the bottom-right corner stays fixed");
        let free = resize_rect(Handle::BottomRight, o, 10.0, 30.0, false, 40.0);
        assert_eq!((free.w, free.h), (210.0, 130.0));
    }

    #[test]
    fn handles_are_found_by_distance_and_corners_are_optional() {
        let o = r(100.0, 100.0, 200.0, 100.0);
        let all = handles_for(true);
        assert_eq!(all.len(), 6, "left, right and four corners; top and bottom stay hidden");
        assert!(!handles_for(false).iter().any(|h| h.is_corner()));
        assert_eq!(hit_handle(o, &all, 302.0, 150.0, 8.0), Some(Handle::Right));
        assert_eq!(hit_handle(o, &all, 100.0, 100.0, 8.0), Some(Handle::TopLeft));
        assert_eq!(hit_handle(o, &all, 200.0, 100.0, 8.0), None, "the top handle is hidden");
        assert_eq!(hit_handle(o, &all, 250.0, 150.0, 8.0), None);
        assert_eq!(Handle::BottomLeft.point(o), (100.0, 200.0));
    }

    #[test]
    fn a_dragged_flow_block_drops_into_the_slot_nearest_the_pointer() {
        let blocks =
            [(0, r(90.0, 90.0, 100.0, 40.0)), (1, r(90.0, 150.0, 500.0, 90.0)), (2, r(90.0, 260.0, 500.0, 60.0)), (3, r(90.0, 340.0, 500.0, 80.0))];
        // Dragging block 3 up above block 2: the pointer is above block 2's middle (290).
        assert_eq!(insertion_index(&blocks, 3, 270.0), 2);
        assert_eq!(insertion_index(&blocks, 3, 100.0), 0, "above everything");
        assert_eq!(insertion_index(&blocks, 3, 500.0), 3, "below everything: stays last");
        // Dragging block 0 down past block 1's middle (195) but not block 2's (290).
        assert_eq!(insertion_index(&blocks, 0, 230.0), 1);
        let y = insertion_line_y(&blocks, 3, 2).unwrap();
        assert_eq!(y, 240.0 + 4.0, "the line sits just below the block it follows");
        assert_eq!(insertion_line_y(&blocks, 3, 0).unwrap(), 86.0);
        assert!(insertion_line_y(&[(0, r(0.0, 0.0, 1.0, 1.0))], 0, 0).is_none());
    }

    #[test]
    fn a_block_leaves_its_card_only_well_past_the_edge() {
        let card = r(56.0, 63.0, 640.0, 584.0);
        assert!(!detached(card, 300.0, 300.0));
        assert!(!detached(card, 736.0, 300.0), "exactly 40 px past is still inside");
        assert!(detached(card, 737.0, 300.0));
        assert!(detached(card, 300.0, 20.0));
    }

    #[test]
    fn placements_are_stored_as_percentages_of_the_stage() {
        let (x, y, w) = to_box_percent(r(90.0, 150.0, 572.0, 97.0), 1600.0, 900.0);
        assert_eq!((format!("{x:.2}"), format!("{y:.2}"), format!("{w:.2}")), ("5.62".to_string(), "16.67".to_string(), "35.75".to_string()));
    }

    #[test]
    fn a_drag_past_the_limits_stops_at_them() {
        let (x, y, w) = to_box_percent(r(9000.0, -9000.0, 99999.0, 10.0), 1600.0, 900.0);
        assert_eq!((x, y, w), (150.0, -50.0, 100.0));
        let (_, _, w) = to_box_percent(r(0.0, 0.0, 1.0, 10.0), 1600.0, 900.0);
        assert_eq!(w, 2.5);
        assert_eq!(to_box_percent(r(f64::NAN, 0.0, f64::NAN, 1.0), 1600.0, 900.0).0, 0.0);
    }
}
