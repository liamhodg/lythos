use super::Icon;
use super::geometry::{B, C, G, Glyph, K, N, O, P2, PU, Pen, R, W, Y, arc_pts, cubic_pts, rrect_pts, t, tf};

// ---------------------------------------------------------------------------------------------
// The icons
// ---------------------------------------------------------------------------------------------

pub(super) fn draw(p: &Pen<'_>, icon: Icon) {
    let _ = draw_clipboard_to_drawing(p, icon)
        || draw_insert_to_design(p, icon)
        || draw_motion_to_view(p, icon)
        || draw_arrange_to_media(p, icon)
        || draw_chrome_and_status(p, icon);
}

fn draw_clipboard_to_drawing(p: &Pen<'_>, icon: Icon) -> bool {
    use Icon as I;
    match icon {
        // ----- Clipboard & slides -----
        I::Paste => {
            p.rline(&[(10.5, 21.5), (3.5, 21.5), (3.5, 4.5), (17.0, 4.5), (17.0, 9.0)], 2.0, K);
            p.rect((7.0, 2.5, 13.5, 6.5), 1.2, Y, K);
            p.rect((10.5, 10.0, 21.0, 22.0), 1.2, t(B), B);
            p.seg((13.0, 14.0), (18.5, 14.0), B);
            p.seg((13.0, 18.0), (17.0, 18.0), B);
        }
        I::Cut => {
            p.seg((8.6, 14.6), (16.5, 2.5), K);
            p.seg((15.4, 14.6), (7.5, 2.5), K);
            p.circle((6.8, 17.6), 3.3, N, O);
            p.circle((17.2, 17.6), 3.3, N, O);
            p.dot((12.0, 9.4), 1.0, K);
        }
        I::Copy => {
            p.rline(&[(8.0, 16.0), (3.0, 16.0), (3.0, 2.5), (14.0, 2.5), (14.0, 7.0)], 1.5, K);
            p.rect((8.0, 7.5, 20.5, 21.5), 1.5, t(B), B);
            p.seg((11.0, 12.5), (17.5, 12.5), B);
            p.seg((11.0, 16.5), (16.0, 16.5), B);
        }
        I::FormatPainter => {
            p.rect((2.5, 3.0, 17.0, 9.0), 1.5, Y, K);
            p.rline(&[(17.0, 6.0), (20.5, 6.0), (20.5, 11.5), (11.0, 11.5), (11.0, 14.0)], 1.2, K);
            p.rect((9.0, 14.0, 13.0, 21.5), 1.0, K, K);
        }
        I::NewSlide => {
            p.frame(2.0, 4.0, 19.5, 16.5);
            p.seg((5.0, 8.0), (13.0, 8.0), B);
            p.seg((5.0, 12.0), (10.0, 12.0), K.a(0.5));
            p.badge((18.0, 17.5), 5.0, G, Glyph::Plus);
        }
        I::Layout => {
            p.frame(2.0, 3.5, 22.0, 20.5);
            p.rect((5.0, 6.5, 19.0, 9.0), 0.8, B, N);
            p.rect((5.0, 11.5, 11.0, 17.5), 0.8, t(G), G);
            p.rect((13.0, 11.5, 19.0, 17.5), 0.8, t(O), O);
        }
        I::ResetSlide => {
            p.frame(2.0, 3.5, 22.0, 20.5);
            p.arc_arrow((12.0, 12.0), 4.6, -20.0, -290.0, B);
        }
        I::Section => {
            p.rshape(&[(2.5, 2.5), (13.0, 2.5), (16.5, 5.75), (13.0, 9.0), (2.5, 9.0)], 0.6, PU, N);
            p.rline(&[(5.0, 9.0), (5.0, 16.0), (7.5, 16.0)], 1.0, K);
            p.rect((7.5, 12.0, 21.5, 20.5), 1.2, N, K);
            p.seg((10.0, 15.5), (16.0, 15.5), K.a(0.5));
        }
        I::DuplicateSlide => {
            p.rline(&[(6.5, 15.5), (2.5, 15.5), (2.5, 3.5), (16.5, 3.5), (16.5, 8.0)], 1.5, K);
            p.rect((6.5, 8.0, 21.5, 20.5), 1.5, t(B), B);
            p.seg((14.0, 11.5), (14.0, 17.0), B);
            p.seg((11.25, 14.25), (16.75, 14.25), B);
        }
        I::DeleteSlide => {
            p.frame(2.0, 4.0, 19.5, 16.5);
            p.seg((5.0, 8.0), (13.0, 8.0), B);
            p.seg((5.0, 12.0), (10.0, 12.0), K.a(0.5));
            p.badge((18.0, 17.5), 5.0, R, Glyph::Cross);
        }

        // ----- Font -----
        I::FontGrow => {
            p.letter_a(2.5, 4.0, 15.0, 20.5, K, 1.15);
            p.poly(&[(16.0, 10.5), (22.5, 10.5), (19.25, 5.0)], B, N);
        }
        I::FontShrink => {
            p.letter_a(3.0, 8.0, 13.5, 20.5, K, 1.0);
            p.poly(&[(16.0, 5.0), (22.5, 5.0), (19.25, 10.5)], B, N);
        }
        I::ClearFormatting => {
            p.letter_a(2.5, 3.0, 14.0, 17.5, K, 1.1);
            let m = |pts: &[P2]| tf((17.0, 16.5), -45.0, pts);
            p.poly(&m(&[(-5.5, -2.8), (0.0, -2.8), (0.0, 2.8), (-5.5, 2.8)]), R, R);
            p.poly(&m(&[(0.0, -2.8), (5.5, -2.8), (5.5, 2.8), (0.0, 2.8)]), N, K);
        }
        I::Bold => p.text_bold("B", (12.0, 12.0), 22.0, K),
        I::Italic => {
            p.seg_w((10.5, 4.0), (18.5, 4.0), K, 1.1);
            p.seg_w((5.5, 20.0), (13.5, 20.0), K, 1.1);
            p.seg_w((14.5, 4.0), (9.5, 20.0), K, 1.1);
        }
        I::Underline => {
            let mut pts = vec![(6.5, 3.0)];
            pts.extend(arc_pts((12.0, 11.5), 5.5, 5.5, 180.0, 0.0));
            pts.push((17.5, 3.0));
            p.line_w(&pts, K, 1.1);
            p.seg_w((4.5, 21.0), (19.5, 21.0), B, 1.2);
        }
        I::Strikethrough => {
            p.text("ab", (12.0, 11.0), 19.0, K);
            p.seg_w((2.5, 13.0), (21.5, 13.0), R, 1.1);
        }
        I::Superscript => {
            p.seg((3.0, 9.0), (13.0, 21.0), K);
            p.seg((13.0, 9.0), (3.0, 21.0), K);
            p.digit(2, 16.0, 2.5, 6.5, B);
        }
        I::Subscript => {
            p.seg((3.0, 3.5), (13.0, 15.5), K);
            p.seg((13.0, 3.5), (3.0, 15.5), K);
            p.digit(2, 16.0, 15.0, 6.5, B);
        }
        I::FontColor => {
            p.letter_a(4.5, 2.5, 19.5, 17.0, K, 1.1);
            p.rect((2.5, 19.5, 21.5, 22.5), 0.8, R, N);
        }

        // ----- Paragraph -----
        I::Bullets => {
            for y in [5.5, 12.0, 18.5] {
                p.dot((4.5, y), 1.8, B);
                p.seg((9.0, y), (21.0, y), K);
            }
        }
        I::Numbering => {
            for (i, y) in [5.5_f32, 12.0, 18.5].into_iter().enumerate() {
                p.digit(i as u8 + 1, 2.8, y - 2.6, 5.2, B);
                p.seg((9.5, y), (21.0, y), K);
            }
        }
        I::LineSpacing => {
            for y in [5.0, 12.0, 19.0] {
                p.seg((11.0, y), (21.0, y), K);
            }
            p.arrow2((5.0, 2.5), (5.0, 21.5), B);
        }
        I::AlignLeft | I::AlignCenter | I::AlignRight => {
            let rows: [(f32, f32); 4] = match icon {
                I::AlignLeft => [(3.0, 21.0), (3.0, 15.0), (3.0, 21.0), (3.0, 13.0)],
                I::AlignCenter => [(3.0, 21.0), (7.0, 17.0), (3.0, 21.0), (8.0, 16.0)],
                I::AlignRight => [(3.0, 21.0), (9.0, 21.0), (3.0, 21.0), (11.0, 21.0)],
                _ => [(3.0, 21.0), (3.0, 21.0), (3.0, 21.0), (3.0, 14.0)],
            };
            for ((a, b), y) in rows.into_iter().zip([4.5, 9.5, 14.5, 19.5]) {
                p.seg((a, y), (b, y), K);
            }
        }
        I::ConvertSmartArt => {
            for (y, x1) in [(4.0, 11.0), (8.0, 9.0), (12.0, 11.0)] {
                p.seg((2.5, y), (x1, y), K);
            }
            p.path_arrow(&[(14.0, 6.0), (19.0, 6.0), (19.0, 12.5)], B);
            p.rect((2.5, 15.5, 7.5, 21.5), 1.0, B, N);
            p.rect((9.5, 15.5, 14.5, 21.5), 1.0, O, N);
            p.rect((16.5, 15.5, 21.5, 21.5), 1.0, G, N);
        }

        // ----- Drawing -----
        I::Shapes => {
            p.rect((11.0, 2.5, 21.5, 13.0), 1.0, t(G), G);
            p.rshape(&[(15.25, 11.0), (21.5, 21.5), (9.0, 21.5)], 0.8, t(O), O);
            p.circle((8.0, 9.0), 5.5, t(B), B);
        }
        I::Arrange => {
            p.rect((2.5, 2.5, 11.5, 11.5), 1.0, N, K);
            p.rect((7.5, 7.5, 16.5, 16.5), 1.0, t(B), B);
            p.rect((12.5, 12.5, 21.5, 21.5), 1.0, B, B);
        }
        I::ShapeOutline => {
            p.tool(((4.5, 15.5), -45.0), (17.0, 2.4, 4.2), N, K, (0.0, N));
            p.rect((2.5, 19.5, 21.5, 22.5), 0.8, O, N);
        }

        _ => return false,
    }
    true
}

fn draw_insert_to_design(p: &Pen<'_>, icon: Icon) -> bool {
    use Icon as I;
    match icon {
        // ----- Insert -----
        I::Picture => p.picture(2.0, 4.0, 22.0, 20.0),
        I::Zoom => {
            p.rline(&[(10.5, 15.0), (2.0, 15.0), (2.0, 3.0), (18.0, 3.0), (18.0, 9.5)], 1.5, K);
            p.seg((5.0, 6.5), (11.0, 6.5), K.a(0.5));
            p.magnifier((14.5, 14.5), 4.5, t(B), B);
        }
        I::Link => {
            let link = |c: P2, col: C| {
                let local = rrect_pts(-5.5, -2.8, 5.5, 2.8, 2.8);
                p.shape(&tf(c, -45.0, &local), N, col);
            };
            link((8.5, 15.5), K);
            link((15.5, 8.5), B);
        }
        I::Comment => {
            p.bubble(2.5, 3.5, 21.5, 16.5, t(Y), K);
            p.seg((6.5, 8.0), (17.5, 8.0), K);
            p.seg((6.5, 12.0), (14.0, 12.0), K);
        }
        I::TextBox => {
            p.rect((3.5, 4.5, 20.5, 19.5), 0.5, N, K);
            for (x, y) in [(3.5, 4.5), (20.5, 4.5), (3.5, 19.5), (20.5, 19.5)] {
                p.rect((x - 1.5, y - 1.5, x + 1.5, y + 1.5), 0.3, B, N);
            }
            p.seg((7.5, 9.5), (16.5, 9.5), K);
            p.seg((7.5, 14.5), (13.5, 14.5), K);
        }
        I::WordArt => {
            p.text_rot("A", (13.5, 13.5), 22.0, PU, -10.0);
            p.text_rot("A", (11.5, 11.5), 22.0, O, -10.0);
            p.text_rot("A", (11.3, 11.5), 22.0, O, -10.0);
        }
        I::Equation => {
            p.line_w(&[(18.5, 6.5), (18.0, 4.0), (6.0, 4.0), (12.5, 12.0), (6.0, 20.0), (18.0, 20.0), (18.5, 17.5)], B, 1.15);
        }
        I::Symbol => p.text("Ω", (12.0, 12.0), 22.0, K),

        // ----- Draw tab -----
        I::InkToMath => {
            p.scribble(1.5, 2.0, 12.5, 11.0, K);
            p.line_w(&[(21.0, 11.0), (12.5, 11.0), (17.0, 16.25), (12.5, 21.5), (21.0, 21.5)], B, 1.1);
        }

        // ----- Design -----
        I::Fonts => {
            p.text("A", (8.0, 11.0), 20.0, K);
            p.text("g", (17.0, 10.0), 18.0, B);
        }

        _ => return false,
    }
    true
}

fn draw_motion_to_view(p: &Pen<'_>, icon: Icon) -> bool {
    use Icon as I;
    match icon {
        // ----- Transitions / animations -----
        I::AddAnimation => {
            p.star((10.5, 11.0), 9.0, Y, N);
            p.badge((18.5, 18.5), 4.8, G, Glyph::Plus);
        }

        // ----- Slide show -----
        I::PlayFromStart => {
            p.frame(2.0, 4.0, 22.0, 20.0);
            p.rect((7.0, 8.0, 9.2, 16.0), 0.5, G, N);
            p.rshape(&[(11.0, 8.0), (17.5, 12.0), (11.0, 16.0)], 0.6, G, N);
        }
        I::PlayFromCurrent => {
            p.frame(2.0, 4.0, 22.0, 20.0);
            p.rshape(&[(9.5, 8.0), (16.0, 12.0), (9.5, 16.0)], 0.6, G, N);
        }
        I::PresenterView => {
            p.monitor(2.0, 3.0, 22.0, 16.5);
            p.rect((4.5, 5.5, 13.0, 12.0), 0.6, t(B), B);
            p.seg_w((15.0, 6.5), (19.5, 6.5), K, 0.8);
            p.seg_w((15.0, 9.5), (19.5, 9.5), K, 0.8);
            p.seg_w((15.0, 12.5), (18.0, 12.5), K, 0.8);
        }

        // ----- Review -----

        // ----- View -----
        I::ViewNormal => {
            p.rect((2.0, 3.5, 22.0, 20.5), 1.5, N, K);
            p.seg((8.0, 3.5), (8.0, 20.5), K);
            for y in [6.0, 10.5, 15.0] {
                p.rect((3.9, y, 6.2, y + 2.6), 0.3, K.a(0.55), N);
            }
            p.rect((10.0, 6.0, 20.0, 15.0), 0.6, t(B), B);
            p.seg_w((10.0, 18.0), (17.0, 18.0), K.a(0.5), 0.8);
        }
        I::ViewSorter => {
            for (i, (x0, x1)) in [(2.5, 11.0), (13.0, 21.5)].into_iter().enumerate() {
                for (j, (y0, y1)) in [(4.0, 10.5), (13.5, 20.0)].into_iter().enumerate() {
                    if i == 0 && j == 0 {
                        p.rect((x0, y0, x1, y1), 0.8, t(B), B);
                    } else {
                        p.rect((x0, y0, x1, y1), 0.8, N, K);
                    }
                }
            }
        }
        I::Guides => {
            p.rect((3.0, 3.0, 21.0, 21.0), 1.2, N, K);
            p.dashed(&[(12.0, 1.5), (12.0, 22.5)], B, 2.2, 1.6);
            p.dashed(&[(1.5, 12.0), (22.5, 12.0)], B, 2.2, 1.6);
        }
        I::Notes => {
            p.rect((4.0, 4.0, 20.0, 21.5), 1.5, t(Y), K);
            for x in [8.0, 12.0, 16.0] {
                p.seg((x, 2.3), (x, 5.8), K);
            }
            p.seg_w((7.5, 10.5), (16.5, 10.5), K, 0.85);
            p.seg_w((7.5, 14.0), (16.5, 14.0), K, 0.85);
            p.seg_w((7.5, 17.5), (13.5, 17.5), K, 0.85);
        }
        I::ZoomGlass => p.magnifier((10.0, 10.0), 7.0, t(B), K),
        I::FitToWindow => {
            for (cx, cy, sx, sy) in [(2.5, 2.5, 1.0, 1.0), (21.5, 2.5, -1.0, 1.0), (2.5, 21.5, 1.0, -1.0), (21.5, 21.5, -1.0, -1.0)] {
                p.rline(&[(cx, cy + 5.0 * sy), (cx, cy), (cx + 5.0 * sx, cy)], 0.8, K);
            }
            p.rect((7.0, 8.0, 17.0, 16.0), 1.0, t(B), B);
        }
        I::Macros => {
            p.page(3.0, 2.0, 17.0, 21.0, N, K);
            p.line(&[(8.5, 9.0), (6.0, 11.5), (8.5, 14.0)], B);
            p.line(&[(11.5, 9.0), (14.0, 11.5), (11.5, 14.0)], B);
            p.gear_badge((17.5, 17.5), 5.2, O);
        }

        _ => return false,
    }
    true
}

fn draw_arrange_to_media(p: &Pen<'_>, icon: Icon) -> bool {
    use Icon as I;
    match icon {
        // ----- Arrange -----
        I::SendBackward => {
            p.layer(10.0, 15.5, 8.0, 4.0, B, B);
            p.layer(10.0, 8.5, 8.0, 4.0, N, K);
            p.arrow((21.0, 11.0), (21.0, 21.0), K);
        }
        I::Group => {
            p.dashed(&[(2.5, 2.5), (21.5, 2.5), (21.5, 21.5), (2.5, 21.5), (2.5, 2.5)], B, 2.0, 1.6);
            p.rect((5.5, 5.5, 13.0, 13.0), 0.8, t(G), G);
            p.circle((15.5, 15.5), 4.3, t(O), O);
        }
        I::SelectionPane => {
            p.rect((3.0, 2.5, 21.0, 21.5), 1.5, N, K);
            p.rect((4.6, 4.6, 19.4, 9.4), 0.8, t(B), N);
            for (y, c) in [(7.0, B), (12.0, O), (17.0, G)] {
                p.rect((6.0, y - 1.3, 8.6, y + 1.3), 0.4, c, N);
                p.seg_w((10.5, y), (17.5, y), K, 0.85);
            }
        }
        I::Rotate => {
            p.rect((9.0, 9.0, 15.0, 15.0), 0.8, t(B), B);
            p.arc_arrow((12.0, 12.0), 8.5, -70.0, 220.0, K);
        }

        // ----- Picture -----
        I::ChangePicture => {
            p.picture(2.0, 3.0, 18.0, 15.5);
            let c = (17.5, 17.5);
            if p.dis {
                p.circle(c, 5.0, N, G);
            } else {
                p.circle(c, 5.0, G, N);
            }
            let wc = if p.dis { K } else { W };
            p.arc_arrow(c, 2.8, 200.0, 330.0, wc);
            p.arc_arrow(c, 2.8, 20.0, 150.0, wc);
        }

        // ----- Table -----

        // ----- Chart -----

        // ----- Media -----
        I::Play => p.rshape(&[(6.5, 4.0), (19.5, 12.0), (6.5, 20.0)], 1.0, G, N),
        I::Pause => {
            p.rect((6.0, 4.5, 10.0, 19.5), 1.0, K, N);
            p.rect((14.0, 4.5, 18.0, 19.5), 1.0, K, N);
        }
        I::Bookmark => {
            p.rshape(&[(6.0, 2.5), (18.0, 2.5), (18.0, 21.5), (12.0, 16.5), (6.0, 21.5)], 0.8, R, N);
        }

        _ => return false,
    }
    true
}

fn draw_chrome_and_status(p: &Pen<'_>, icon: Icon) -> bool {
    use Icon as I;
    match icon {
        // ----- Window chrome -----
        I::Home => {
            p.rect((10.0, 14.5, 14.0, 21.0), 0.8, B, N);
            p.line(&[(2.5, 11.5), (12.0, 3.0), (21.5, 11.5)], K);
            p.rline(&[(5.0, 9.5), (5.0, 21.0), (19.0, 21.0), (19.0, 9.5)], 1.2, K);
        }
        I::Save => {
            p.rshape(&[(3.0, 3.0), (17.5, 3.0), (21.0, 6.5), (21.0, 21.0), (3.0, 21.0)], 1.5, t(B), B);
            p.rect((7.0, 3.0, 15.0, 8.5), 0.6, N, B);
            p.seg((12.5, 4.5), (12.5, 7.0), B);
            p.rect((6.5, 13.0, 17.5, 21.0), 0.8, N, B);
        }
        I::Undo | I::Redo => {
            let mut pts = vec![(6.0, 8.5), (14.0, 8.5)];
            pts.extend(arc_pts((14.0, 14.0), 5.5, 5.5, -90.0, 90.0));
            pts.push((8.5, 19.5));
            let hs = p.head_size();
            let pts: Vec<P2> = if icon == I::Undo { pts } else { pts.into_iter().map(|(x, y)| (24.0 - x, y)).collect() };
            p.line(&pts, K);
            if icon == I::Undo {
                p.head((3.0, 8.5), 180.0, hs, K);
            } else {
                p.head((21.0, 8.5), 0.0, hs, K);
            }
        }
        I::Search => p.magnifier((10.0, 10.0), 6.5, N, K),
        I::Folder => {
            p.rshape(&[(2.5, 4.5), (9.0, 4.5), (11.0, 7.0), (21.5, 7.0), (21.5, 19.5), (2.5, 19.5)], 1.2, t(Y), K);
            p.rshape(&[(2.5, 10.0), (21.5, 10.0), (21.5, 19.5), (2.5, 19.5)], 1.2, Y.a(0.6), K);
        }
        // Selection pane toggles: monochrome outlines in the ink colour.
        I::Lock => {
            let mut sh = vec![(7.5, 10.5), (7.5, 8.0)];
            sh.extend(arc_pts((12.0, 8.0), 4.5, 4.5, 180.0, 360.0));
            sh.push((16.5, 10.5));
            p.line(&sh, K);
            p.rect((4.5, 10.5, 19.5, 21.5), 1.8, N, K);
            p.seg((12.0, 14.5), (12.0, 17.5), K);
        }
        I::Close => {
            p.seg_w((5.5, 5.5), (18.5, 18.5), K, 1.1);
            p.seg_w((18.5, 5.5), (5.5, 18.5), K, 1.1);
        }
        I::Check => p.line_w(&[(4.0, 12.5), (9.5, 18.0), (20.0, 6.5)], G, 1.3),
        I::Plus => {
            p.seg((12.0, 4.5), (12.0, 19.5), K);
            p.seg((4.5, 12.0), (19.5, 12.0), K);
        }
        I::Sparkle => {
            p.sparkle((10.5, 13.0), 9.0, PU);
            p.sparkle((19.0, 5.0), 3.8, Y);
        }
        I::Palette => {
            let mut pts = arc_pts((12.0, 12.0), 9.8, 9.5, 70.0, 380.0);
            pts.extend(cubic_pts((21.2, 15.25), (19.0, 15.0), (14.5, 14.0), (15.5, 21.0), 10));
            p.shape(&pts, N, K);
            p.dot((7.5, 9.5), 1.7, R);
            p.dot((11.5, 6.3), 1.7, Y);
            p.dot((16.3, 7.8), 1.7, G);
            p.dot((7.2, 14.8), 1.7, B);
        }
        I::Expand => {
            p.line(&[(7.0, 8.0), (12.0, 3.0), (17.0, 8.0)], K);
            p.line(&[(7.0, 16.0), (12.0, 21.0), (17.0, 16.0)], K);
            p.seg_w((5.0, 12.0), (19.0, 12.0), K.a(0.5), 0.8);
        }
        I::Pin => {
            let m = |pts: &[P2]| tf((12.0, 12.0), 35.0, pts);
            p.line(&m(&[(0.0, 2.0), (0.0, 10.5)]), K);
            p.rshape(&m(&[(-6.0, 0.0), (6.0, 0.0), (6.0, 2.5), (-6.0, 2.5)]), 0.6, R, N);
            p.poly(&m(&[(-3.0, -7.0), (3.0, -7.0), (3.6, 0.0), (-3.6, 0.0)]), R, N);
            p.rshape(&m(&[(-4.2, -10.0), (4.2, -10.0), (4.2, -7.0), (-4.2, -7.0)]), 0.6, R, N);
        }

        // ----- File tab (Backstage) navigation: outlines in the ink colour -----

        // ----- Status bar (monochrome) -----
        I::ZoomIn | I::ZoomOut => {
            p.magnifier((10.0, 10.0), 7.0, N, K);
            p.seg((7.0, 10.0), (13.0, 10.0), K);
            if icon == I::ZoomIn {
                p.seg((10.0, 7.0), (10.0, 13.0), K);
            }
        }
        _ => return false,
    }
    true
}
