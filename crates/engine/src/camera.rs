//! Three.js coordinates are right-handed, with +Y up and +Z toward the viewer.

use lythos_model::CamKey;

pub type Vec3 = [f64; 3];

#[derive(Clone, Copy, Debug, PartialEq, serde::Deserialize)]
pub struct Sphere {
    pub c: Vec3,
    pub r: f64,
}

impl Sphere {
    pub(crate) fn valid(&self) -> bool {
        self.r >= 0.0 && self.r.is_finite() && self.c.iter().all(|v| v.is_finite())
    }
}

fn sub(a: Vec3, b: Vec3) -> Vec3 {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}
fn add(a: Vec3, b: Vec3) -> Vec3 {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2]]
}
fn scale(a: Vec3, k: f64) -> Vec3 {
    [a[0] * k, a[1] * k, a[2] * k]
}
fn dot(a: Vec3, b: Vec3) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}
fn cross(a: Vec3, b: Vec3) -> Vec3 {
    [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]]
}
fn len(a: Vec3) -> f64 {
    dot(a, a).sqrt()
}
fn norm(a: Vec3) -> Vec3 {
    let l = len(a);
    if l < 1e-12 { [0.0, 0.0, -1.0] } else { scale(a, 1.0 / l) }
}

/// Degrees of yaw or pitch rotated per stage pixel during an orbit drag.
pub const ORBIT_DEG_PER_PX: f64 = 0.3;
pub const MIN_DISTANCE: f64 = 2.0;
pub const MAX_DISTANCE: f64 = 3500.0;
/// Default vertical field of view in degrees (matching `studio.js`).
pub const DEFAULT_FOV: f64 = 38.0;
pub const DEFAULT_FRAME_DIR: Vec3 = [0.22, 0.42, 0.88];

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FramingOptions {
    /// Vertical field of view in degrees (default [`DEFAULT_FOV`]).
    pub fov_deg: f64,
    /// Viewport width-to-height aspect ratio (e.g. `16.0 / 9.0`).
    pub aspect: f64,
    /// Horizontal screen-space offset of the subject (`-0.5..=0.5`; `0.2` clears a left card).
    pub shift: f64,
    /// Multiplicative distance padding (`1.0` fits tightly; `1.1` leaves clean margins).
    pub margin: f64,
    /// Direction vector from the subject center toward the camera (normalized internally).
    pub dir: Vec3,
    /// Fractional distance closed over the push-in (`0.0` holds still; `0.12` pushes in 12%).
    pub push: f64,
}

impl Default for FramingOptions {
    fn default() -> Self {
        Self {
            fov_deg: DEFAULT_FOV,
            aspect: 16.0 / 9.0,
            shift: 0.2,
            margin: 1.1,
            dir: DEFAULT_FRAME_DIR,
            push: 0.12,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Framing {
    /// Starting camera position at `t = 0`.
    pub start: Vec3,
    /// Ending camera position after applying `push`.
    pub end: Vec3,
    /// World-space look-at target (midpoint of the measured subject bounds).
    pub target: Vec3,
    /// Bounding radius of the measured subject relative to `target`.
    pub radius: f64,
}

/// Fit two camera keys to world-space `(centre, radius)` spheres projected along `opts.dir`.
/// Returns `None` for empty input, invalid geometry or a non-finite result.
pub fn fit_camera(spheres: &[Sphere], opts: FramingOptions) -> Option<Framing> {
    if spheres.is_empty()
        || !(opts.fov_deg.is_finite() && opts.fov_deg > 0.0 && opts.fov_deg < 180.0)
        || !(opts.aspect.is_finite() && opts.aspect > 0.0)
        || !(opts.margin.is_finite() && opts.margin > 0.0)
        || !opts.shift.is_finite()
        || !(opts.push.is_finite() && opts.push < 1.0)
    {
        return None;
    }
    let (mut lo, mut hi) = ([f64::MAX; 3], [f64::MIN; 3]);
    for sphere @ Sphere { c, r } in spheres {
        if !sphere.valid() {
            return None;
        }
        for i in 0..3 {
            lo[i] = lo[i].min(c[i] - r);
            hi[i] = hi[i].max(c[i] + r);
        }
    }
    let target = [(lo[0] + hi[0]) / 2.0, (lo[1] + hi[1]) / 2.0, (lo[2] + hi[2]) / 2.0];
    let dir_len = len(opts.dir);
    if target.iter().any(|v| !v.is_finite()) || !dir_len.is_finite() || dir_len < 1e-9 {
        return None;
    }
    let d = scale(opts.dir, 1.0 / dir_len);
    let rx_raw = [d[2], 0.0, -d[0]];
    let rlen = len(rx_raw);
    let right = if rlen > 1e-6 { scale(rx_raw, 1.0 / rlen) } else { [1.0, 0.0, 0.0] };
    let up_ax = cross(d, right);
    let (mut across, mut up, mut front, mut radius) = (0.0_f64, 0.0_f64, 0.0_f64, 0.0_f64);
    for Sphere { c, r } in spheres {
        let rel = sub(*c, target);
        across = across.max(dot(rel, right).abs() + *r);
        up = up.max(dot(rel, up_ax).abs() + *r);
        front = front.max(dot(rel, d));
        radius = radius.max(len(rel) + *r);
    }
    let tv = (opts.fov_deg.to_radians() / 2.0).tan();
    let th = tv * opts.aspect;
    // The subject sits at `0.5 + shift` of the width, leaving `2 * (0.5 - |shift|)` usable span.
    let room = (0.5 - opts.shift.abs()).max(0.12) * 2.0;
    let dist = ((across / (th * room)).max(up / (tv * 0.9)) + front) * opts.margin;
    let at = |k: f64| add(target, scale(d, dist * k));
    let (start, end) = (at(1.0), at(1.0 - opts.push));
    if !dist.is_finite() || !radius.is_finite() || start.iter().chain(end.iter()).any(|v| !v.is_finite()) {
        return None;
    }
    Some(Framing { start, end, target, radius })
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Cam {
    pub pos: Vec3,
    pub target: Vec3,
}

impl Cam {
    pub fn distance(&self) -> f64 {
        len(sub(self.pos, self.target))
    }

    /// Yaw and pitch around the target at constant distance: 0.3 degrees per pixel, pitch kept
    /// between -5 and 89 degrees, position y never below 0.2. Dragging right turns the scene
    /// with the pointer (the camera goes left); dragging down looks from higher up.
    pub fn orbit(&self, dx: f64, dy: f64) -> Cam {
        let d = sub(self.pos, self.target);
        let r = len(d).max(1e-9);
        let pitch = (d[1] / r).clamp(-1.0, 1.0).asin().to_degrees();
        let yaw = d[0].atan2(d[2]).to_degrees();
        let yaw = yaw - dx * ORBIT_DEG_PER_PX;
        let pitch = (pitch + dy * ORBIT_DEG_PER_PX).clamp(-5.0, 89.0);
        let (yr, pr) = (yaw.to_radians(), pitch.to_radians());
        let off = [r * pr.cos() * yr.sin(), r * pr.sin(), r * pr.cos() * yr.cos()];
        let mut pos = add(self.target, off);
        if pos[1] < 0.2 {
            pos[1] = 0.2;
        }
        Cam { pos, target: self.target }
    }

    pub fn pan(&self, dx: f64, dy: f64, fov: f64) -> Cam {
        let fwd = norm(sub(self.target, self.pos));
        let right = norm(cross(fwd, [0.0, 1.0, 0.0]));
        let up = cross(right, fwd);
        let unit = self.distance() * (fov.to_radians() / 2.0).tan() * 2.0 / 900.0;
        // Dragging right moves the scene right: the camera goes left.
        let shift = add(scale(right, -dx * unit), scale(up, dy * unit));
        Cam { pos: add(self.pos, shift), target: add(self.target, shift) }
    }

    /// Distance multiplied by `1.0015 ^ delta`, between 2 and 3500.
    pub fn dolly(&self, delta: f64) -> Cam {
        let d = (self.distance() * 1.0015f64.powf(delta)).clamp(MIN_DISTANCE, MAX_DISTANCE);
        let dir = norm(sub(self.pos, self.target));
        Cam { pos: add(self.target, scale(dir, d)), target: self.target }
    }

    pub fn along(&self, axis: char) -> Cam {
        let d = self.distance();
        let dir = match axis {
            'x' => [1.0, 0.0, 0.0],
            'y' => [0.0, 1.0, 0.0],
            _ => [0.0, 0.0, 1.0],
        };
        let mut pos = add(self.target, scale(dir, d));
        if pos[1] < 0.2 {
            pos[1] = 0.2;
        }
        Cam { pos, target: self.target }
    }

    pub fn frame(&self, spheres: &[Sphere], fov: f64) -> Option<Cam> {
        let (c, r) = union(spheres)?;
        let dir = norm(sub(self.target, self.pos));
        let back = r / (fov.to_radians() / 2.0).sin() * 1.1;
        Some(Cam { pos: sub(c, scale(dir, back.clamp(MIN_DISTANCE, MAX_DISTANCE))), target: c })
    }
}

fn union(spheres: &[Sphere]) -> Option<(Vec3, f64)> {
    let (&Sphere { mut c, mut r }, rest) = spheres.split_first()?;
    for Sphere { c: c2, r: r2 } in rest {
        let d = len(sub(*c2, c));
        if d + r2 <= r {
            continue;
        }
        if d + r <= *r2 {
            c = *c2;
            r = *r2;
            continue;
        }
        let nr = (d + r + r2) / 2.0;
        let k = (nr - r) / d;
        c = add(c, scale(sub(*c2, c), k));
        r = nr;
    }
    Some((c, r))
}

fn smooth(x: f64) -> f64 {
    x * x * (3.0 - 2.0 * x)
}

/// What keys say at shot time `t`: the first key holds before it, keys interpolate with the ease
/// of the later key between, and after the last key the position drifts.
pub fn eval(keys: &[CamKey], drift: Vec3, t: f64) -> Option<Cam> {
    let first = keys.first()?;
    let last = keys.last()?;
    if t <= first.t {
        return Some(Cam { pos: first.pos, target: first.target });
    }
    if t >= last.t {
        return Some(Cam { pos: add(last.pos, scale(drift, t - last.t)), target: last.target });
    }
    let i = keys.iter().position(|k| k.t >= t)?;
    let (a, b) = (&keys[i - 1], &keys[i]);
    let mut x = (t - a.t) / (b.t - a.t);
    if b.ease.as_deref() != Some("linear") {
        x = smooth(x);
    }
    let mix = |p: Vec3, q: Vec3| add(p, scale(sub(q, p), x));
    Some(Cam { pos: mix(a.pos, b.pos), target: mix(a.target, b.target) })
}

pub fn nearest_key(keys: &[CamKey], playhead: f64) -> Option<usize> {
    keys.iter()
        .enumerate()
        .min_by(|(_, a), (_, b)| (a.t - playhead).abs().total_cmp(&(b.t - playhead).abs()))
        .map(|(i, _)| i)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cam() -> Cam {
        Cam { pos: [0.0, 10.0, 40.0], target: [0.0, 0.0, 0.0] }
    }

    #[test]
    fn orbit_keeps_the_distance_and_clamps_the_pitch() {
        let c = cam();
        let o = c.orbit(100.0, 0.0);
        assert!((o.distance() - c.distance()).abs() < 1e-9);
        assert!((o.pos[0] - c.pos[0]).abs() > 1.0, "yaw moved it sideways");
        assert!((o.pos[1] - c.pos[1]).abs() < 1e-9, "yaw alone keeps the height");
        let up = c.orbit(0.0, 10_000.0);
        assert!((up.pos[1] / up.distance()).asin().to_degrees() <= 89.0 + 1e-6);
        let down = c.orbit(0.0, -10_000.0);
        assert!(down.pos[1] >= 0.2);
        let yaw = o.pos[0].atan2(o.pos[2]).to_degrees();
        assert!((yaw.abs() - 30.0).abs() < 1e-6, "{yaw}");
    }

    #[test]
    fn pan_moves_position_and_target_together_by_the_stated_scale() {
        let c = cam();
        let p = c.pan(900.0, 0.0, 38.0);
        let moved = len(sub(p.pos, c.pos));
        let expect = c.distance() * (19f64.to_radians()).tan() * 2.0;
        assert!((moved - expect).abs() < 1e-6, "{moved} vs {expect}");
        assert_eq!(sub(p.pos, c.pos), sub(p.target, c.target));
    }

    #[test]
    fn dolly_scales_the_distance_within_limits() {
        let c = cam();
        let d = c.dolly(100.0);
        assert!((d.distance() / c.distance() - 1.0015f64.powf(100.0)).abs() < 1e-9);
        assert!((c.dolly(-1e6).distance() - MIN_DISTANCE).abs() < 1e-9);
        assert!((c.dolly(1e6).distance() - MAX_DISTANCE).abs() < 1e-9);
    }

    #[test]
    fn frame_subject_centres_the_union_and_backs_away() {
        let c = cam();
        let f = c
            .frame(&[Sphere { c: [-10.0, 0.0, 0.0], r: 5.0 }, Sphere { c: [10.0, 0.0, 0.0], r: 5.0 }], 38.0)
            .expect("framed");
        assert_eq!(f.target, [0.0, 0.0, 0.0]);
        let r = 15.0;
        let want = r / (19f64.to_radians()).sin() * 1.1;
        assert!((f.distance() - want).abs() < 1e-6);
        assert!(c.frame(&[], 38.0).is_none());
    }

    #[test]
    fn keys_interpolate_hold_and_drift() {
        let keys = vec![
            CamKey::default(),
            CamKey { t: 2.0, pos: [10.0, 0.0, 0.0], ease: Some("linear".into()), ..Default::default() },
        ];
        assert_eq!(eval(&keys, [1.0, 0.0, 0.0], -1.0).map(|c| c.pos[0]), Some(0.0));
        assert_eq!(eval(&keys, [1.0, 0.0, 0.0], 1.0).map(|c| c.pos[0]), Some(5.0), "linear into the later key");
        assert_eq!(eval(&keys, [1.0, 0.0, 0.0], 4.0).map(|c| c.pos[0]), Some(12.0), "drift after the last key");
        let smooth_keys = vec![keys[0].clone(), CamKey { ease: None, ..keys[1].clone() }];
        assert!((eval(&smooth_keys, [0.0; 3], 0.5).map(|c| c.pos[0]).unwrap_or(0.0) - 1.5625).abs() < 1e-9);
        assert_eq!(nearest_key(&keys, 1.9), Some(1));
        assert_eq!(nearest_key(&keys, 0.04), Some(0));
    }

    #[test]
    fn a_wide_plate_is_framed_to_fit_beside_the_card() {
        let opts = FramingOptions { margin: 1.15, dir: [0.0, 0.0, 1.0], ..FramingOptions::default() };
        let f = fit_camera(&[Sphere { c: [904.0, 11.0, -1.4], r: 24.0 }], opts).expect("framed");
        assert_eq!(f.target[0], 904.0);
        assert!(f.start[2] > f.end[2] && f.end[2] > 0.0, "the push-in comes closer: {f:?}");
        assert!(f.radius > 20.0);

        let top = fit_camera(
            &[Sphere { c: [-10.0, 0.0, 0.0], r: 2.0 }, Sphere { c: [10.0, 0.0, 0.0], r: 2.0 }],
            FramingOptions { dir: [0.0, 1.0, 0.0], push: 0.0, ..opts },
        )
        .expect("top-down multi-sphere framing");
        assert_eq!(top.target, [0.0, 0.0, 0.0]);
        assert_eq!(top.start, top.end);
        assert!(top.start[1] > 0.0 && top.radius >= 12.0 - 1e-9);

        assert!(fit_camera(&[], opts).is_none());
        assert!(fit_camera(&[Sphere { c: [0.0; 3], r: 1.0 }], FramingOptions { dir: [0.0; 3], ..opts }).is_none());
        assert!(
            fit_camera(&[Sphere { c: [0.0; 3], r: 1.0 }], FramingOptions { dir: [f64::NAN, 0.0, 1.0], ..opts })
                .is_none()
        );
        assert!(fit_camera(&[Sphere { c: [f64::NAN, 0.0, 0.0], r: 1.0 }], opts).is_none());
        assert!(fit_camera(&[Sphere { c: [0.0; 3], r: -1.0 }], opts).is_none());
        assert!(fit_camera(&[Sphere { c: [0.0; 3], r: 1.0 }], FramingOptions { fov_deg: 0.0, ..opts }).is_none());
        assert!(
            fit_camera(&[Sphere { c: [0.0; 3], r: 1.0 }], FramingOptions { fov_deg: 180.0, ..opts }).is_none()
        );
        assert!(fit_camera(&[Sphere { c: [0.0; 3], r: 1.0 }], FramingOptions { aspect: 0.0, ..opts }).is_none());
        assert!(fit_camera(&[Sphere { c: [0.0; 3], r: 1.0 }], FramingOptions { margin: 0.0, ..opts }).is_none());
        assert!(fit_camera(&[Sphere { c: [0.0; 3], r: 1.0 }], FramingOptions { push: 1.0, ..opts }).is_none());
        assert!(fit_camera(&[Sphere { c: [f64::MAX, 0.0, 0.0], r: f64::MAX }], opts).is_none());
    }
}

#[cfg(test)]
mod projection_tests {
    use super::{FramingOptions, Sphere, fit_camera};

    #[test]
    fn matching_lens_fits_the_subject_and_push_deliberately_moves_closer() {
        for fov in [20.0, 38.0] {
            let opts = FramingOptions {
                fov_deg: fov,
                shift: 0.0,
                dir: [0.0, 0.0, 1.0],
                push: 0.12,
                ..Default::default()
            };
            let fit = fit_camera(&[Sphere { c: [0.0; 3], r: 1.0 }], opts).unwrap();
            let project = |z: f64, lens: f64| 1.0 / (z * (lens.to_radians() / 2.0).tan());
            let start = project(fit.start[2], fov);
            assert!((start - 0.9 / 1.1).abs() < 1e-9);
            assert!((project(fit.end[2], fov) - start / 0.88).abs() < 1e-9);
            if fov == 38.0 {
                assert!(project(fit.start[2], 20.0) > 1.5);
            }
        }
    }
}
