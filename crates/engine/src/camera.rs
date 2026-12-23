//! Camera maths for Scene editing: orbit, pan, dolly, frame subject, and
//! evaluating a shot's keys. Pure functions; the page only displays the result.

pub type Vec3 = [f64; 3];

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

/// Degrees of yaw or pitch per stage pixel.
pub const ORBIT_DEG_PER_PX: f64 = 0.3;
pub const MIN_DISTANCE: f64 = 2.0;
pub const MAX_DISTANCE: f64 = 3500.0;
pub const DEFAULT_FOV: f64 = 38.0;

/// A camera: where it is and what it looks at.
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

    /// Position and target move together along the camera's right and up axes. One pixel moves
    /// `distance * tan(fov / 2) * 2 / 900` units.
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

    /// A view along an axis (`x`, `y` or `z`, from the positive side) at the current distance.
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

    /// Frame Subject: the target is the centre of the union of the spheres; the position backs
    /// away along the view direction by `r / sin(fov / 2) * 1.1`.
    pub fn frame(&self, spheres: &[(Vec3, f64)], fov: f64) -> Option<Cam> {
        let (c, r) = union(spheres)?;
        let dir = norm(sub(self.target, self.pos));
        let back = r / (fov.to_radians() / 2.0).sin() * 1.1;
        Some(Cam { pos: sub(c, scale(dir, back.clamp(MIN_DISTANCE, MAX_DISTANCE))), target: c })
    }
}

/// The smallest sphere (by a simple growing scheme) holding every sphere given.
pub fn union(spheres: &[(Vec3, f64)]) -> Option<(Vec3, f64)> {
    let mut it = spheres.iter().filter(|(c, r)| c.iter().all(|v| v.is_finite()) && r.is_finite());
    let (mut c, mut r) = *it.next()?;
    for (c2, r2) in it {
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

/// One camera key as stored: time, position, target and the ease into it.
#[derive(Clone, Debug, PartialEq)]
pub struct Key {
    pub t: f64,
    pub pos: Vec3,
    pub target: Vec3,
    pub linear: bool,
}

fn smooth(x: f64) -> f64 {
    x * x * (3.0 - 2.0 * x)
}

/// What keys say at shot time `t`: the first key holds before it, keys interpolate with the ease
/// of the later key between, and after the last key the position drifts.
pub fn eval(keys: &[Key], drift: Vec3, t: f64) -> Option<Cam> {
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
    if !b.linear {
        x = smooth(x);
    }
    let mix = |p: Vec3, q: Vec3| add(p, scale(sub(q, p), x));
    Some(Cam { pos: mix(a.pos, b.pos), target: mix(a.target, b.target) })
}

/// Which key an edit changes: within 0.05 s of the playhead, else the nearest.
pub fn key_at(keys: &[Key], playhead: f64) -> Option<usize> {
    keys.iter().enumerate().min_by(|(_, a), (_, b)| (a.t - playhead).abs().total_cmp(&(b.t - playhead).abs())).map(|(i, _)| i)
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
        // 0.3 degrees per pixel: 100 px is 30 degrees of yaw.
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
        let f = c.frame(&[([-10.0, 0.0, 0.0], 5.0), ([10.0, 0.0, 0.0], 5.0)], 38.0).expect("framed");
        assert_eq!(f.target, [0.0, 0.0, 0.0]);
        let r = 15.0;
        let want = r / (19f64.to_radians()).sin() * 1.1;
        assert!((f.distance() - want).abs() < 1e-6);
        assert!(c.frame(&[], 38.0).is_none());
    }

    #[test]
    fn keys_interpolate_hold_and_drift() {
        let keys = vec![
            Key { t: 0.0, pos: [0.0, 0.0, 0.0], target: [0.0; 3], linear: false },
            Key { t: 2.0, pos: [10.0, 0.0, 0.0], target: [0.0; 3], linear: true },
        ];
        assert_eq!(eval(&keys, [1.0, 0.0, 0.0], -1.0).map(|c| c.pos[0]), Some(0.0));
        assert_eq!(eval(&keys, [1.0, 0.0, 0.0], 1.0).map(|c| c.pos[0]), Some(5.0), "linear into the later key");
        assert_eq!(eval(&keys, [1.0, 0.0, 0.0], 4.0).map(|c| c.pos[0]), Some(12.0), "drift after the last key");
        let smooth_keys = vec![keys[0].clone(), Key { linear: false, ..keys[1].clone() }];
        assert!((eval(&smooth_keys, [0.0; 3], 0.5).map(|c| c.pos[0]).unwrap_or(0.0) - 1.5625).abs() < 1e-9);
        assert_eq!(key_at(&keys, 1.9), Some(1));
        assert_eq!(key_at(&keys, 0.04), Some(0));
    }
}
