//! The camera path: keyframes, what lies between them, and their files.
use crate::web_actions::DollyCurve as Curve;
use serde_json::{Map, Value, json};

/// Rotation units in a full turn.
const TURN: f64 = 65536.0;
/// The path is sampled this often, the game draws straight lines between two samples.
const STEP: f64 = 1.0 / 60.0;
/// Longer paths are sampled less often, so the game never has much more to read than this.
const MOST: f64 = 4000.0;
/// Two keyframes closer than this are one moment.
pub const SAME: f64 = 0.02;

/// Where the camera is at a moment: location, rotation (pitch, yaw, roll) and field of view.
pub type Pose = [f64; 7];

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Key {
    pub frame: i64,
    /// The replay's playback time, in seconds.
    pub time: f64,
    pub pose: Pose,
}

/// The short way from one angle to another.
fn turn(from: f64, to: f64) -> f64 {
    (to - from + TURN / 2.0).rem_euclid(TURN) - TURN / 2.0
}

/// Put a keyframe in, in place of one at the same moment. Keeps them in order.
pub fn insert(keys: &mut Vec<Key>, key: Key) {
    keys.retain(|k| (k.time - key.time).abs() >= SAME && k.frame != key.frame);
    let at = keys.partition_point(|k| k.time < key.time);
    keys.insert(at, key);
}

/// One value over time: `t` in the span from `times[i]` to `times[i + 1]`.
struct Channel<'a> {
    times: &'a [f64],
    values: Vec<f64>,
    curve: Curve,
    /// Slopes for Catmull-Rom, second derivatives for the spline.
    extra: Vec<f64>,
}

impl<'a> Channel<'a> {
    fn new(times: &'a [f64], values: Vec<f64>, curve: Curve) -> Self {
        let n = times.len();
        let slope = |a: usize, b: usize| (values[b] - values[a]) / (times[b] - times[a]);
        let extra = match curve {
            Curve::CatmullRom if n > 1 => (0..n).map(|i| slope(i.saturating_sub(1), (i + 1).min(n - 1))).collect(),
            Curve::Spline if n > 2 => {
                // the natural cubic spline's tridiagonal system, solved front to back and back again
                let (mut c, mut m) = (vec![0.0; n], vec![0.0; n]);
                for i in 1..n - 1 {
                    let (before, after) = (times[i] - times[i - 1], times[i + 1] - times[i]);
                    let pivot = 2.0 * (before + after) - before * c[i - 1];
                    c[i] = after / pivot;
                    m[i] = (6.0 * (slope(i, i + 1) - slope(i - 1, i)) - before * m[i - 1]) / pivot;
                }
                for i in (1..n - 1).rev() {
                    m[i] -= c[i] * m[i + 1];
                }
                m
            }
            _ => vec![0.0; n],
        };
        Self { times, values, curve, extra }
    }

    fn at(&self, i: usize, t: f64) -> f64 {
        let (a, b) = (self.values[i], self.values[i + 1]);
        let (ta, tb) = (self.times[i], self.times[i + 1]);
        let long = tb - ta;
        let u = ((t - ta) / long).clamp(0.0, 1.0);
        match self.curve {
            Curve::Linear => a + (b - a) * u,
            Curve::Cosine => a + (b - a) * (1.0 - (u * std::f64::consts::PI).cos()) / 2.0,
            Curve::CatmullRom => {
                let (u2, u3) = (u * u, u * u * u);
                a * (2.0 * u3 - 3.0 * u2 + 1.0) + b * (3.0 * u2 - 2.0 * u3)
                    + long * (self.extra[i] * (u3 - 2.0 * u2 + u) + self.extra[i + 1] * (u3 - u2))
            }
            Curve::Spline => {
                let v = 1.0 - u;
                v * a + u * b + long * long / 6.0 * ((v * v * v - v) * self.extra[i] + (u * u * u - u) * self.extra[i + 1])
            }
            Curve::Bezier => {
                // one curve with every keyframe as a control point: it only touches the first and the last
                let (first, last) = (self.times[0], self.times[self.times.len() - 1]);
                let w = ((t - first) / (last - first)).clamp(0.0, 1.0);
                let mut points = self.values.clone();
                for left in (1..points.len()).rev() {
                    for k in 0..left {
                        points[k] += (points[k + 1] - points[k]) * w;
                    }
                }
                points[0]
            }
        }
    }
}

/// The camera at every step of the way. Empty with fewer than two keyframes.
pub fn sample(keys: &[Key], location: Curve, rotation: Curve) -> Vec<(f64, Pose)> {
    if keys.len() < 2 {
        return Vec::new();
    }
    let times: Vec<_> = keys.iter().map(|k| k.time).collect();
    let channels: Vec<_> = (0..7).map(|c| {
        let mut values: Vec<_> = keys.iter().map(|k| k.pose[c]).collect();
        if (3..6).contains(&c) {
            values[0] = turn(0.0, values[0]);
            for i in 1..values.len() {
                values[i] = values[i - 1] + turn(values[i - 1], values[i]);
            }
        }
        Channel::new(&times, values, if (3..6).contains(&c) { rotation } else { location })
    }).collect();
    let step = STEP.max((times[times.len() - 1] - times[0]) / MOST);
    let mut path = Vec::new();
    for i in 0..times.len() - 1 {
        let steps = ((times[i + 1] - times[i]) / step).ceil().max(1.0) as usize;
        // the last keyframe ends its span, every other one starts the next
        for s in 0..steps + usize::from(i + 2 == times.len()) {
            let t = times[i] + (times[i + 1] - times[i]) * s as f64 / steps as f64;
            let mut pose: Pose = std::array::from_fn(|c| channels[c].at(i, t));
            // a curve that overshoots must not turn the picture inside out
            pose[6] = pose[6].clamp(5.0, 170.0);
            path.push((t, pose));
        }
    }
    path
}

/// The path as the game reads it, JSON for a CameraTrack_TA.
pub fn for_game(path: &[(f64, Pose)]) -> String {
    let round = |v: f64, places: i32| { let by = 10f64.powi(places); (v * by).round() / by };
    let vectors = |first: usize| path.iter().map(|(t, p)| json!({
        "InVal": round(*t, 5), "OutVal": { "X": round(p[first], 2), "Y": round(p[first + 1], 2), "Z": round(p[first + 2], 2) },
    })).collect::<Vec<_>>();
    json!({
        "LocationCurve": { "Points": vectors(0) },
        "RotationCurve": { "Points": vectors(3) },
        "FOVCurve": { "Points": path.iter().map(|(t, p)| json!({ "InVal": round(*t, 5), "OutVal": round(p[6], 3) })).collect::<Vec<_>>() },
    }).to_string()
}

/// The keyframes as a file, in the layout of BakkesMod's dolly cam, so paths go both ways.
pub fn to_json(keys: &[Key]) -> Value {
    let all: Map<_, _> = keys.iter().map(|k| {
        let p = &k.pose;
        (k.frame.to_string(), json!({
            "frame": k.frame, "timestamp": k.time, "FOV": p[6], "weight": 1.0,
            "location": { "x": p[0], "y": p[1], "z": p[2] },
            "rotation": { "pitch": p[3].round() as i64, "yaw": p[4].round() as i64, "roll": p[5].round() as i64 },
        }))
    }).collect();
    Value::Object(all)
}

pub fn save(keys: &[Key]) -> String {
    serde_json::to_string_pretty(&to_json(keys)).unwrap_or_default()
}

pub fn load(text: &str) -> Result<Vec<Key>, String> {
    let file = serde_json::from_str(text.trim_start_matches('\u{feff}')).map_err(|_| wrong())?;
    from_json(&file).and_then(|keys| if keys.is_empty() { Err(wrong()) } else { Ok(keys) })
}

fn wrong() -> String {
    "This isn't a camera path.".into()
}

pub fn from_json(file: &Value) -> Result<Vec<Key>, String> {
    let mut keys = Vec::new();
    for entry in file.as_object().ok_or_else(wrong)?.values() {
        let number = |v: &Value| v.as_f64().filter(|n| n.is_finite() && n.abs() < 1.0e7).ok_or_else(wrong);
        let (l, r) = (&entry["location"], &entry["rotation"]);
        let time = entry.get("timestamp").or_else(|| entry.get("timeStamp")).unwrap_or(&Value::Null);
        insert(&mut keys, Key {
            frame: number(&entry["frame"])? as i64,
            time: number(time)?,
            pose: [number(&l["x"])?, number(&l["y"])?, number(&l["z"])?, number(&r["pitch"])?, number(&r["yaw"])?, number(&r["roll"])?,
                number(&entry["FOV"])?.clamp(5.0, 170.0)],
        });
    }
    Ok(keys)
}

/// Move a loaded path onto this replay's clock, known from one moment of it. Frames aren't all
/// equally long, so a small difference far away from that moment says nothing.
pub fn onto_clock(keys: &mut [Key], frame: i64, time: f64, fps: f64) {
    let Some(near) = keys.iter().min_by_key(|k| (k.frame - frame).abs()).filter(|_| fps > 1.0) else { return };
    let away = (near.frame - frame) as f64 / fps;
    let off = time + away - near.time;
    if off.abs() > 0.5 + 0.03 * away.abs() {
        keys.iter_mut().for_each(|k| k.time += off);
    }
}

/// Where a point of the world is on a screen of this size, seen from `camera`. None behind it.
pub fn project(camera: &Pose, point: [f64; 3], width: f32, height: f32) -> Option<(f32, f32)> {
    let [(sp, cp), (sy, cy), (sr, cr)] = [3, 4, 5].map(|i| (camera[i] / TURN * std::f64::consts::TAU).sin_cos());
    let d: [f64; 3] = std::array::from_fn(|i| point[i] - camera[i]);
    let along = |axis: [f64; 3]| axis[0] * d[0] + axis[1] * d[1] + axis[2] * d[2];
    let depth = along([cp * cy, cp * sy, sp]);
    if depth < 10.0 {
        return None;
    }
    let right = along([sr * sp * cy - cr * sy, sr * sp * sy + cr * cy, -sr * cp]);
    let up = along([-(cr * sp * cy + sr * sy), cy * sr - cr * sp * sy, cr * cp]);
    // the field of view is the width's
    let scale = f64::from(width) / 2.0 / (camera[6].clamp(5.0, 170.0).to_radians() / 2.0).tan() / depth;
    Some((width / 2.0 + (right * scale) as f32, height / 2.0 - (up * scale) as f32))
}

#[cfg(test)]
mod tests {
    use super::*;

    const ALL: [Curve; 5] = [Curve::Linear, Curve::Cosine, Curve::CatmullRom, Curve::Spline, Curve::Bezier];

    fn key(frame: i64, time: f64, x: f64, yaw: f64) -> Key {
        Key { frame, time, pose: [x, 2.0 * x, 100.0, 0.0, yaw, 0.0, 90.0] }
    }

    fn at(path: &[(f64, Pose)], time: f64) -> Pose {
        path.iter().min_by(|a, b| (a.0 - time).abs().total_cmp(&(b.0 - time).abs())).unwrap().1
    }

    #[test]
    fn every_curve_goes_through_the_keyframes() {
        let keys = [key(0, 1.0, 0.0, 0.0), key(30, 2.0, 500.0, 9000.0), key(90, 4.5, -200.0, 3000.0), key(100, 5.0, 0.0, -4000.0)];
        for curve in ALL {
            let path = sample(&keys, curve, curve);
            assert!(path.windows(2).all(|w| w[0].0 < w[1].0 && w[1].0 - w[0].0 <= STEP + 1.0e-9), "{curve:?}");
            assert_eq!((path[0].0, path[path.len() - 1].0), (1.0, 5.0));
            assert!(path.iter().all(|(_, p)| p.iter().all(|v| v.is_finite())));
            for k in &keys {
                if curve == Curve::Bezier && k.time > 1.0 && k.time < 5.0 { continue; }
                let pose = at(&path, k.time);
                assert!(pose.iter().zip(&k.pose).all(|(a, b)| (a - b).abs() < 1.0e-6), "{curve:?} at {}: {pose:?}", k.time);
            }
        }
    }

    #[test]
    fn smooth_curves_have_no_corners() {
        let keys = [key(0, 0.0, 0.0, 0.0), key(30, 1.0, 1000.0, 0.0), key(120, 4.0, 0.0, 0.0), key(150, 5.0, 3000.0, 0.0)];
        for curve in [Curve::CatmullRom, Curve::Spline, Curve::Bezier] {
            let path = sample(&keys, curve, curve);
            let speed: Vec<_> = path.windows(2).map(|w| (w[1].1[0] - w[0].1[0]) / (w[1].0 - w[0].0)).collect();
            assert!(speed.windows(2).all(|w| (w[1] - w[0]).abs() < 400.0), "{curve:?}");
        }
        // evenly placed points on a line stay on it, at an even speed
        let line = [key(0, 0.0, 0.0, 0.0), key(1, 1.0, 10.0, 0.0), key(2, 2.0, 20.0, 0.0), key(3, 3.0, 30.0, 0.0)];
        for curve in [Curve::Linear, Curve::CatmullRom, Curve::Spline, Curve::Bezier] {
            assert!(sample(&line, curve, curve).iter().all(|(t, p)| (p[0] - 10.0 * t).abs() < 1.0e-6), "{curve:?}");
        }
    }

    #[test]
    fn the_camera_turns_the_short_way() {
        for curve in ALL {
            let path = sample(&[key(0, 0.0, 0.0, 32000.0), key(30, 1.0, 0.0, -32000.0)], curve, curve);
            assert!(path.iter().all(|(_, p)| p[4] >= 31999.0 && p[4] <= 33537.0), "{curve:?}");
        }
        // angles the game counted over a full turn are the same angle
        let path = sample(&[key(0, 0.0, 0.0, 65536.0 * 3.0 + 100.0), key(30, 1.0, 0.0, 200.0)], Curve::Linear, Curve::Linear);
        assert!(path.iter().all(|(_, p)| p[4] >= 99.0 && p[4] <= 201.0));
    }

    #[test]
    fn a_long_path_stays_small() {
        let path = sample(&[key(0, 0.0, 0.0, 0.0), key(9000, 300.0, 1.0, 0.0), key(18000, 600.0, 0.0, 0.0)], Curve::Spline, Curve::Spline);
        assert!(path.len() <= MOST as usize + 4);
        assert!(sample(&[key(0, 0.0, 0.0, 0.0)], Curve::Spline, Curve::Spline).is_empty());
    }

    #[test]
    fn keyframes_stay_in_order_and_one_a_moment() {
        let mut keys = Vec::new();
        for k in [key(60, 2.0, 1.0, 0.0), key(0, 0.0, 2.0, 0.0), key(30, 1.0, 3.0, 0.0), key(30, 1.0, 4.0, 0.0), key(61, 2.01, 5.0, 0.0)] {
            insert(&mut keys, k);
        }
        assert_eq!(keys.iter().map(|k| (k.frame, k.pose[0])).collect::<Vec<_>>(), [(0, 2.0), (30, 4.0), (61, 5.0)]);
    }

    #[test]
    fn files_go_both_ways() {
        let mut keys = vec![key(5, 0.25, 12.5, 100.0), key(120, 4.0, -7.25, -200.0)];
        assert_eq!(load(&save(&keys)).unwrap(), keys);
        let theirs = r#"{"300":{"FOV":60.0,"frame":300,"location":{"x":1.0,"y":2.0,"z":3.0},"rotation":{"pitch":-5,"roll":0,"yaw":7},"timeStamp":10.0,"weight":1.0}}"#;
        assert_eq!(load(theirs).unwrap(), [Key { frame: 300, time: 10.0, pose: [1.0, 2.0, 3.0, -5.0, 7.0, 0.0, 60.0] }]);
        for bad in ["", "[]", "{}", "{\"a\":{}}", "{\"1\":{\"frame\":1}}"] {
            assert!(load(bad).is_err(), "{bad}");
        }
        // the same clock, give or take: nothing moves
        let before = keys.clone();
        onto_clock(&mut keys, 3000, 100.0, 30.0);
        assert_eq!(keys, before);
        // another clock: all of it moves by the same
        onto_clock(&mut keys, 120, 24.0, 30.0);
        assert_eq!((keys[0].time, keys[1].time), (20.25, 24.0));
    }

    #[test]
    fn the_game_gets_three_curves_of_one_length() {
        let path = sample(&[key(0, 1.0, 0.0, 0.0), key(30, 2.0, 5.0, 10.0)], Curve::Spline, Curve::Linear);
        let game: Value = serde_json::from_str(&for_game(&path)).unwrap();
        for curve in ["LocationCurve", "RotationCurve", "FOVCurve"] {
            assert_eq!(game[curve]["Points"].as_array().unwrap().len(), path.len());
        }
        let last = path.len() - 1;
        assert_eq!(game["LocationCurve"]["Points"][last], json!({ "InVal": 2.0, "OutVal": { "X": 5.0, "Y": 10.0, "Z": 100.0 } }));
        // pitch, yaw, roll, as the patch's MakeRotator takes them
        assert_eq!(game["RotationCurve"]["Points"][last]["OutVal"], json!({ "X": 0.0, "Y": 10.0, "Z": 0.0 }));
        assert_eq!(game["FOVCurve"]["Points"][0], json!({ "InVal": 1.0, "OutVal": 90.0 }));
    }

    #[test]
    fn points_land_where_the_camera_sees_them() {
        let camera = |pitch: f64, yaw: f64, roll: f64| [0.0, 0.0, 0.0, pitch, yaw, roll, 90.0];
        let near = |got: Option<(f32, f32)>, x: f32, y: f32| got.is_some_and(|g| (g.0 - x).abs() < 0.1 && (g.1 - y).abs() < 0.1);
        let see = |c: Pose, p| project(&c, p, 1920.0, 1080.0);
        assert!(near(see(camera(0.0, 0.0, 0.0), [100.0, 0.0, 0.0]), 960.0, 540.0));
        // Y is to the right and Z up, with 90 degrees the edge is as far out as it is ahead
        assert!(near(see(camera(0.0, 0.0, 0.0), [100.0, 100.0, 0.0]), 1920.0, 540.0));
        assert!(near(see(camera(0.0, 0.0, 0.0), [100.0, 0.0, 50.0]), 960.0, 60.0));
        assert!(near(see(camera(0.0, 16384.0, 0.0), [0.0, 100.0, 0.0]), 960.0, 540.0));
        assert!(near(see(camera(8192.0, 0.0, 0.0), [100.0, 0.0, 100.0]), 960.0, 540.0));
        assert!(see(camera(0.0, 0.0, 0.0), [-100.0, 0.0, 0.0]).is_none());
    }
}
