//! Arithmetic of the window: the section of a video, zones, and how the screens lie.

use super::*;

/// Seconds of the shortest part of a video that can be chosen.
const LEAST_SECTION: f64 = 1.0;

/// Seconds the timeline shows at least: single pictures are far enough apart then.
const LEAST_VIEW: f64 = 1.0;

/// Pixels between the screens when all are shown.
const BETWEEN: f32 = 8.0;

pub(super) const MIN_ZONE: f32 = 0.02;

/// What of the section is moved.
#[derive(Clone, Copy, PartialEq)]
pub(super) enum Cut {
    Start,
    End,
    Both,
}

/// The section after one of its ends, or all of it, was moved to a time. An end that
/// meets the other one pushes the section along.
pub(super) fn cut(what: Cut, time: f64, (from, to): (f64, f64), length: f64) -> (f64, f64) {
    let (long, least) = (to - from, LEAST_SECTION.min(length));
    let last = length - least;
    let time = (time * 10.0).round() / 10.0;
    match what {
        Cut::Both => {
            let from = time.clamp(0.0, (length - long).max(0.0));
            (from, from + long)
        }
        Cut::Start => {
            let from = time.clamp(0.0, last);
            let to = if from > to - least {
                (from + long).min(length)
            } else {
                to.min(from + MOST_SECTION)
            };
            (from, to)
        }
        Cut::End => {
            let to = time.clamp(least, length);
            let from = if to < from + least {
                (to - long).max(0.0)
            } else {
                from.max(to - MOST_SECTION)
            };
            (from, to)
        }
    }
}

/// The part of a video the timeline shows, start and length, after the wheel turned at a
/// time in it: that time stays where it is.
pub(super) fn closer((from, long): (f64, f64), by: f64, at: f64, length: f64) -> (f64, f64) {
    let new = (long / by).clamp(LEAST_VIEW.min(length), length);
    let from = at - (at - from) / long * new;
    (from.clamp(0.0, length - new), new)
}

/// What a press at a place holds of a zone: in each direction -1 for the left or
/// upper side, 1 for the other one, 0 for between them. All in shares of the
/// preview. A zone over the whole preview is not held, or the picture could not be
/// moved any more.
pub(super) fn hold(frame: &Frame, reach: (f32, f32), x: f32, y: f32) -> Option<[i32; 2]> {
    let (right, below) = (frame.x + frame.w, frame.y + frame.h);
    if frame.x <= 0.0 && frame.y <= 0.0 && right >= 1.0 && below >= 1.0 {
        return None;
    }
    let side = |from: f32, to: f32, reach: f32, at: f32| {
        // Also a small zone has a middle.
        let inner = reach.min((to - from) / 4.0);
        if at < from - reach || at > to + reach {
            None
        } else if at < from + inner {
            Some(-1)
        } else {
            Some(i32::from(at > to - inner))
        }
    };
    Some([
        side(frame.x, right, reach.0, x)?,
        side(frame.y, below, reach.1, y)?,
    ])
}

/// Start and length of a zone in one direction after a side of it, or all of it,
/// was moved.
pub(super) fn drag(from: f32, length: f32, side: i32, by: f32) -> (f32, f32) {
    let to = from + length;
    match side {
        -1 => {
            let from = (from + by).clamp(0.0, (to - MIN_ZONE).max(0.0));
            (from, to - from)
        }
        1 => (
            from,
            (length + by).clamp(MIN_ZONE, (1.0 - from).max(MIN_ZONE)),
        ),
        _ => ((from + by).clamp(0.0, (1.0 - length).max(0.0)), length),
    }
}

/// Where each screen lies in a room of this size: left, top, width, height.
pub(super) fn arrangement(
    places: &[(i32, i32)],
    screens: &[(usize, usize)],
    room: (f32, f32),
) -> Vec<[f32; 4]> {
    let all = places.iter().zip(screens);
    let all: Vec<[f32; 4]> = all
        .map(|(p, s)| [p.0 as f32, p.1 as f32, s.0 as f32, s.1 as f32])
        .collect();
    let least = |i: usize| all.iter().map(|b| b[i]).fold(f32::MAX, f32::min);
    let most = |i: usize| all.iter().map(|b| b[i] + b[i + 2]).fold(f32::MIN, f32::max);
    let (left, top) = (least(0), least(1));
    let (w, h) = (most(0) - left, most(1) - top);
    let scale = (room.0 / w).min(room.1 / h);
    let (x, y) = ((room.0 - w * scale) / 2.0, (room.1 - h * scale) / 2.0);
    all.iter()
        .map(|b| {
            [
                x + (b[0] - left) * scale + BETWEEN / 2.0,
                y + (b[1] - top) * scale + BETWEEN / 2.0,
                (b[2] * scale - BETWEEN).max(1.0),
                (b[3] * scale - BETWEEN).max(1.0),
            ]
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_section_stays_in_the_video() {
        let of = |what, time| cut(what, time, (10.0, 70.0), 100.0);
        assert_eq!(of(Cut::Start, 20.04), (20.0, 70.0));
        assert_eq!(of(Cut::Start, -5.0), (0.0, 70.0));
        assert_eq!(of(Cut::Start, 80.0), (80.0, 100.0));
        assert_eq!(of(Cut::Start, 500.0), (99.0, 100.0));
        assert_eq!(of(Cut::End, 500.0), (10.0, 100.0));
        assert_eq!(of(Cut::End, 5.0), (0.0, 5.0));
        assert_eq!(of(Cut::Both, 90.0), (40.0, 100.0));
        // At most an hour, also of a film.
        let long = cut(Cut::End, 7000.0, (0.0, 60.0), 7200.0);
        assert_eq!(long, (3400.0, 7000.0));
        assert_eq!(cut(Cut::Start, 3.0, (0.0, 0.5), 0.5), (0.0, 0.5));
    }

    #[test]
    fn the_wheel_keeps_the_time_below_the_pointer() {
        let near = closer((0.0, 100.0), 4.0, 40.0, 100.0);
        assert_eq!(near, (30.0, 25.0));
        assert_eq!(closer(near, 0.25, 40.0, 100.0), (0.0, 100.0));
        // At an end, and never closer than a second or than a shorter video.
        assert_eq!(closer((0.0, 100.0), 1e6, 100.0, 100.0), (99.0, 1.0));
        assert_eq!(closer((0.0, 0.5), 9.0, 0.1, 0.5), (0.0, 0.5));
    }

    #[test]
    fn screens_lie_as_on_the_desktop() {
        let two = arrangement(
            &[(0, 0), (-1080, -200)],
            &[(1920, 1080), (1080, 1920)],
            (600.0, 384.0),
        );
        // The second one is upright and on the left.
        assert_eq!(two[0], [220.0, 44.0, 376.0, 208.0]);
        assert_eq!(two[1], [4.0, 4.0, 208.0, 376.0]);
    }

    #[test]
    fn a_zone_is_moved_by_its_middle_and_sized_by_its_sides() {
        let frame = |x, y, w, h| Frame { x, y, w, h };
        let zone = frame(0.2, 0.2, 0.4, 0.4);
        let at = |x, y| hold(&zone, (0.02, 0.02), x, y);
        assert_eq!(at(0.4, 0.4), Some([0, 0]));
        assert_eq!(at(0.19, 0.4), Some([-1, 0]));
        assert_eq!(at(0.61, 0.59), Some([1, 1]));
        assert_eq!(at(0.4, 0.1), None);
        // A tiny one can still be moved, one over everything leaves the picture free.
        let tiny = frame(0.5, 0.5, 0.02, 0.02);
        assert_eq!(hold(&tiny, (0.02, 0.02), 0.51, 0.51), Some([0, 0]));
        let whole = frame(-0.5, 0.0, 2.0, 1.0);
        assert_eq!(hold(&whole, (0.02, 0.02), 0.5, 0.5), None);

        let near = |a: (f32, f32), b: (f32, f32)| (a.0 - b.0).abs() + (a.1 - b.1).abs() < 1e-5;
        assert!(near(drag(0.2, 0.4, 0, 0.1), (0.3, 0.4)));
        assert!(near(drag(0.2, 0.4, 0, 0.9), (0.6, 0.4)));
        assert!(near(drag(0.2, 0.4, -1, 0.1), (0.3, 0.3)));
        assert!(near(drag(0.2, 0.4, -1, 0.9), (0.6 - MIN_ZONE, MIN_ZONE)));
        assert!(near(drag(0.2, 0.4, 1, 0.9), (0.2, 0.8)));
        assert!(near(drag(0.2, 0.4, 1, -0.9), (0.2, MIN_ZONE)));
    }
}
