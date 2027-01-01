//! Freeplay training shots: what a shot is, where it may be placed, the short share code
//! and the saved list.
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

/// Placement grid. The sliders and the share code use the same steps, so a shared shot is
/// exactly the saved one.
pub const POS_STEP: i32 = 10;
/// Ball speed is in km/h; 216 is the fastest the ball goes (6000 units a second).
pub const ANGLE_STEP: i32 = 2;
pub const MAX_KPH: i32 = 216;
pub const BALL_X: (i32, i32) = (-4000, 4000);
pub const BALL_Y: (i32, i32) = (-5020, 5020);
/// The ball rests at 93, a car at 17.
pub const BALL_Z: (i32, i32) = (93, 1953);
/// The car's ranges end where its wheels touch the walls and ceiling (see `surface`).
pub const CAR_X: (i32, i32) = (-4080, 4080);
pub const CAR_Y: (i32, i32) = (-5100, 5100);
pub const CAR_Z: (i32, i32) = (17, 2027);
/// The arena's corners are cut: |x| + |y| stays under this.
const BALL_CORNER: i32 = 7940;
const CAR_CORNER: i32 = 8040;

/// The arena's inside: walls at ±x and ±y, corners at |x| + |y|, the ceiling, and how round
/// the edges between them are.
const WALL_X: f64 = 4096.;
const WALL_Y: f64 = 5120.;
const WALL_CORNER: f64 = 8064.;
const CEILING: f64 = 2044.;
const EDGE_RADIUS: f64 = 256.;
/// The goal's opening, where there is no back wall.
const GOAL_HALF_WIDTH: f64 = 893.;
const GOAL_HEIGHT: f64 = 643.;
/// How far a car on its wheels is from the surface, and how much further still counts as on it.
const CAR_REST: f64 = 17.;
const SURFACE_REACH: f64 = 6.;
/// A box around every car body and its wheels, from the car's position:
/// back and front, half the width, bottom and top.
const CAR_LENGTH: (f64, f64) = (-56., 78.);
const CAR_HALF_WIDTH: f64 = 42.;
const CAR_HEIGHT: (f64, f64) = (-CAR_REST, 39.);

#[derive(Clone, Copy, PartialEq, Eq, Default, Debug, Serialize, Deserialize)]
pub enum Mode {
    #[default]
    Soccar,
    Heatseeker,
}

impl Mode {
    pub fn label(self) -> &'static str {
        match self {
            Mode::Soccar => "Soccar",
            Mode::Heatseeker => "Heatseeker",
        }
    }
}

/// Where the ball is sent. Orange's goal is at +Y, blue's at -Y.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Aim {
    OrangeNet,
    OrangeBackboard,
    BlueNet,
    BlueBackboard,
}

impl Aim {
    pub const ALL: [Aim; 4] = [Aim::OrangeNet, Aim::OrangeBackboard, Aim::BlueNet, Aim::BlueBackboard];

    pub fn label(self) -> &'static str {
        match self {
            Aim::OrangeNet => "Orange net",
            Aim::OrangeBackboard => "Orange backboard",
            Aim::BlueNet => "Blue net",
            Aim::BlueBackboard => "Blue backboard",
        }
    }

    fn target(self) -> [f32; 3] {
        match self {
            Aim::OrangeNet => [0., 5120., 320.],
            Aim::OrangeBackboard => [0., 5120., 1300.],
            Aim::BlueNet => [0., -5120., 320.],
            Aim::BlueBackboard => [0., -5120., 1300.],
        }
    }
}

/// Positions in Unreal units, angles in degrees. Heading 0 is +X, 90 is towards orange.
#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct Shot {
    pub name: String,
    pub mode: Mode,
    pub enabled: bool,
    /// Key name as hebnix_sdk::input knows it, empty for none.
    pub key: String,
    pub ball: [i32; 3],
    pub kph: i32,
    /// Speed in units a second, as shots saved before km/h hold it. normalize() converts it.
    #[serde(rename = "speed", skip_serializing)]
    pub old_speed: Option<i32>,
    pub heading: i32,
    pub pitch: i32,
    pub car: [i32; 3],
    pub car_yaw: i32,
    /// Nose up (positive) or down. On a surface it is measured from that surface, and the
    /// nose can't go below it.
    pub car_pitch: i32,
    /// The team whose goal a Heatseeker ball goes for, 0 blue or 1 orange.
    /// None follows the way the ball is launched.
    pub target: Option<u8>,
}

impl Default for Shot {
    fn default() -> Self {
        Shot {
            name: String::new(),
            mode: Mode::Soccar,
            enabled: true,
            key: String::new(),
            ball: [0, 0, 93],
            kph: 54,
            old_speed: None,
            heading: 90,
            pitch: 10,
            car: [0, -2500, 17],
            car_yaw: 90,
            car_pitch: 0,
            target: None,
        }
    }
}

fn snap(value: i32, (min, max): (i32, i32), step: i32) -> i32 {
    let value = value.clamp(min, max);
    min + (value - min + step / 2) / step * step
}

fn snap_position(at: [i32; 3], ranges: [(i32, i32); 3], corner: i32) -> [i32; 3] {
    let mut out = [0, 1, 2].map(|i| snap(at[i], ranges[i], POS_STEP));
    // pull a position in a cut corner back along Y
    let over = out[0].abs() + out[1].abs() - corner;
    if over > 0 {
        let pulled = out[1] - out[1].signum() * (over + POS_STEP - 1);
        out[1] = snap(pulled, ranges[1], POS_STEP);
    }
    out
}

type Vec3 = [f64; 3];

fn dot(a: Vec3, b: Vec3) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

fn cross(a: Vec3, b: Vec3) -> Vec3 {
    [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]]
}

/// The nearest arena surface: its distance from `at` (negative when `at` is behind it) and the
/// direction it faces, into the arena. None well away from every surface.
fn surface(at: [i32; 3]) -> Option<(f64, Vec3)> {
    let at = at.map(f64::from);
    // The rounded arena is every point within EDGE_RADIUS of a smaller one with sharp edges.
    let mut core = [at[0], at[1], at[2].clamp(EDGE_RADIUS, CEILING - EDGE_RADIUS)];
    if at[0].abs() >= GOAL_HALF_WIDTH || at[2] >= GOAL_HEIGHT {
        let (x, y) = (at[0].abs(), at[1].abs());
        let (most_x, most_y) = (WALL_X - EDGE_RADIUS, WALL_Y - EDGE_RADIUS);
        let most_sum = WALL_CORNER - EDGE_RADIUS * std::f64::consts::SQRT_2;
        let (mut near_x, mut near_y) = (x.min(most_x), y.min(most_y));
        if near_x + near_y > most_sum {
            // onto the cut corner, between its two ends
            near_x = ((x - y + most_sum) / 2.).clamp(most_sum - most_y, most_x);
            near_y = most_sum - near_x;
        }
        core[0] = near_x.copysign(at[0]);
        core[1] = near_y.copysign(at[1]);
    }
    let inward = [0, 1, 2].map(|i| core[i] - at[i]);
    let length = dot(inward, inward).sqrt();
    (length > 1e-6).then(|| (EDGE_RADIUS - length, inward.map(|v| v / length)))
}

/// The surface a car at `at` stands on.
fn standing_on(at: [i32; 3]) -> Option<Vec3> {
    surface(at).filter(|(gap, _)| *gap <= CAR_REST + SURFACE_REACH).map(|(_, normal)| normal)
}

/// Tip `v` over the shortest way, from the floor onto a surface facing `normal`.
fn tip(v: Vec3, normal: Vec3) -> Vec3 {
    // a flat ceiling has no shortest way: keep the facing and turn the car over
    if normal[2] < -0.999 {
        return [v[0], v[1], -v[2]];
    }
    let half = [normal[0], normal[1], normal[2] + 1.];
    let along = dot(v, half) / half[2];
    [0, 1, 2].map(|i| v[i] - along * half[i] + 2. * v[2] * normal[i])
}

/// Where the car really goes: its position, and pitch, yaw and roll in degrees.
pub struct CarPose {
    pub at: [i32; 3],
    pub rotation: [f64; 3],
}

impl Shot {
    /// The car's wheels are on the floor, a wall, the ceiling or a curved edge between them.
    pub fn car_on_surface(&self) -> bool {
        standing_on(self.car).is_some()
    }

    /// The least `car_pitch` may be where the car is.
    pub fn min_car_pitch(&self) -> i32 {
        if self.car_on_surface() { 0 } else { -90 }
    }

    /// The car tilted to the surface it stands on and resting on it. In the air it keeps its
    /// own angles, and is only moved if a part of it would be inside a surface.
    pub fn car_pose(&self) -> CarPose {
        let (yaw, pitch) = (f64::from(self.car_yaw).to_radians(), f64::from(self.car_pitch).to_radians());
        let mut front = [yaw.cos() * pitch.cos(), yaw.sin() * pitch.cos(), pitch.sin()];
        let mut up = [-pitch.sin() * yaw.cos(), -pitch.sin() * yaw.sin(), pitch.cos()];
        let standing = standing_on(self.car);
        if let Some(normal) = standing {
            front = tip(front, normal);
            up = tip(up, normal);
        }
        let right = cross(up, front);
        let mut at = self.car.map(f64::from);
        if let Some((gap, normal)) = surface(self.car) {
            // how far the box around the car reaches towards the surface
            let (f, r, u) = (dot(front, normal), dot(right, normal), dot(up, normal));
            let reach = -((f * CAR_LENGTH.0).min(f * CAR_LENGTH.1)
                - r.abs() * CAR_HALF_WIDTH
                + (u * CAR_HEIGHT.0).min(u * CAR_HEIGHT.1));
            if standing.is_some() || reach > gap {
                at = [0, 1, 2].map(|i| at[i] + normal[i] * (reach - gap));
            }
        }
        // back to the game's angles; roll is measured from the level car with this pitch and yaw
        let pitch = front[2].clamp(-1., 1.).asin();
        let yaw = front[1].atan2(front[0]);
        let level_right = [-yaw.sin(), yaw.cos(), 0.];
        let level_up = [-pitch.sin() * yaw.cos(), -pitch.sin() * yaw.sin(), pitch.cos()];
        let roll = dot(up, level_right).atan2(dot(up, level_up));
        CarPose { at: at.map(|v| v.round() as i32), rotation: [pitch, yaw, roll].map(f64::to_degrees) }
    }

    /// Turn the car towards the ball, along the surface it stands on.
    pub fn face_ball(&mut self) {
        let mut to = [0, 1, 2].map(|i| f64::from(self.ball[i] - self.car[i]));
        if let Some(normal) = standing_on(self.car) {
            // the way back from `tip`: the same turn with the axis reversed
            to = if normal[2] < -0.999 { to } else {
                let flipped = tip([-to[0], -to[1], to[2]], normal);
                [-flipped[0], -flipped[1], flipped[2]]
            };
        }
        self.car_yaw = to[1].atan2(to[0]).to_degrees().round() as i32;
    }

    /// Put every value on the grid and inside the arena.
    pub fn normalize(&mut self) {
        self.ball = snap_position(self.ball, [BALL_X, BALL_Y, BALL_Z], BALL_CORNER);
        self.car = snap_position(self.car, [CAR_X, CAR_Y, CAR_Z], CAR_CORNER);
        if let Some(old) = self.old_speed.take() {
            self.kph = (old.clamp(0, 6000) * 36 + 500) / 1000;
        }
        self.kph = self.kph.clamp(0, MAX_KPH);
        self.heading = snap(self.heading.rem_euclid(360), (0, 360), ANGLE_STEP) % 360;
        self.car_yaw = snap(self.car_yaw.rem_euclid(360), (0, 360), ANGLE_STEP) % 360;
        self.pitch = snap(self.pitch, (-90, 90), ANGLE_STEP);
        self.car_pitch = snap(self.car_pitch, (-90, 90), ANGLE_STEP).max(self.min_car_pitch());
        self.target = self.target.map(|team| team.min(1));
    }

    /// The speed in the game's units a second (centimetres).
    pub fn speed_units(&self) -> i32 {
        (self.kph * 1000 + 18) / 36
    }

    pub fn velocity(&self) -> [f32; 3] {
        let (heading, pitch) = ((self.heading as f32).to_radians(), (self.pitch as f32).to_radians());
        let speed = self.speed_units() as f32;
        let flat = speed * pitch.cos();
        [flat * heading.cos(), flat * heading.sin(), speed * pitch.sin()]
    }

    /// Point the ball's velocity at `aim`.
    pub fn aim(&mut self, aim: Aim) {
        let target = aim.target();
        let d = [0, 1, 2].map(|i| target[i] - self.ball[i] as f32);
        self.heading = d[1].atan2(d[0]).to_degrees().round() as i32;
        self.pitch = d[2].atan2(d[0].hypot(d[1])).to_degrees().round() as i32;
        self.target = Some(u8::from(target[1] > 0.));
        self.normalize();
    }

    /// The team whose goal the ball heads for: 0 blue, 1 orange.
    pub fn target_team(&self) -> u8 {
        self.target.unwrap_or_else(|| u8::from(self.velocity()[1] >= 0.0))
    }
}

// ---- share codes ------------------------------------------------------------

const DIGITS: &[u8] = b"0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz";
/// Changes when the layout does, so an old code isn't misread.
const VERSION: u128 = 4;
/// Codes from when the car stopped short of the walls (OLD_CAR) are still read.
const OLD_VERSION: u128 = 3;
const OLD_CAR: [(i32, i32, i32); 3] = [(-4000, 4000, POS_STEP), (-5020, 5020, POS_STEP), (17, 1997, POS_STEP)];
const CHECK: u128 = 251;

/// (min, max, step) of every number in a code, in order.
const LAYOUT: [(i32, i32, i32); 13] = [
    (BALL_X.0, BALL_X.1, POS_STEP),
    (BALL_Y.0, BALL_Y.1, POS_STEP),
    (BALL_Z.0, BALL_Z.1, POS_STEP),
    (0, MAX_KPH, 1),
    (0, 360 - ANGLE_STEP, ANGLE_STEP),
    (-90, 90, ANGLE_STEP),
    (CAR_X.0, CAR_X.1, POS_STEP),
    (CAR_Y.0, CAR_Y.1, POS_STEP),
    (CAR_Z.0, CAR_Z.1, POS_STEP),
    (0, 360 - ANGLE_STEP, ANGLE_STEP),
    (0, 1, 1),
    (-90, 90, ANGLE_STEP),
    (0, 2, 1),
];

/// Two versions never give the same check for one number.
fn check(packed: u128, version: u128) -> u128 {
    ((packed.wrapping_mul(0x9E37_79B9) >> 7) % CHECK + version) % CHECK
}

/// The shot as about 17 letters and digits. The name and key stay with whoever made it.
pub fn encode(shot: &Shot) -> String {
    let mut s = shot.clone();
    s.normalize();
    let values = [
        s.ball[0], s.ball[1], s.ball[2], s.kph, s.heading, s.pitch,
        s.car[0], s.car[1], s.car[2], s.car_yaw, i32::from(s.mode == Mode::Heatseeker), s.car_pitch, s.target.map_or(0, |team| i32::from(team) + 1),
    ];
    let mut packed = 0u128;
    for (value, (min, max, step)) in values.into_iter().zip(LAYOUT) {
        packed = packed * ((max - min) / step + 1) as u128 + ((value - min) / step) as u128;
    }
    let mut number = packed * CHECK + check(packed, VERSION);
    let mut out = Vec::new();
    loop {
        out.push(DIGITS[(number % 62) as usize]);
        number /= 62;
        if number == 0 {
            break;
        }
    }
    out.reverse();
    String::from_utf8(out).unwrap_or_default()
}

/// The shot a code holds, unnamed and without a key.
pub fn decode(code: &str) -> Result<Shot, String> {
    let bad = || "That is not a shot code.".to_string();
    let code = code.trim();
    if code.is_empty() || code.len() > 20 {
        return Err(bad());
    }
    let mut number = 0u128;
    for c in code.bytes() {
        let digit = DIGITS.iter().position(|d| *d == c).ok_or_else(bad)?;
        number = number * 62 + digit as u128;
    }
    let (mut packed, sum) = (number / CHECK, number % CHECK);
    let mut layout = LAYOUT;
    if sum == check(packed, OLD_VERSION) {
        layout[6..9].copy_from_slice(&OLD_CAR);
    } else if sum != check(packed, VERSION) {
        return Err(bad());
    }
    let mut values = [0i32; 13];
    for (value, (min, max, step)) in values.iter_mut().zip(layout).rev() {
        let radix = ((max - min) / step + 1) as u128;
        *value = min + (packed % radix) as i32 * step;
        packed /= radix;
    }
    if packed != 0 {
        return Err(bad());
    }
    let [bx, by, bz, kph, heading, pitch, cx, cy, cz, car_yaw, mode, car_pitch, target] = values;
    Ok(Shot {
        mode: if mode == 1 { Mode::Heatseeker } else { Mode::Soccar },
        ball: [bx, by, bz],
        kph,
        heading,
        pitch,
        car: [cx, cy, cz],
        car_yaw,
        car_pitch,
        target: (target > 0).then(|| target as u8 - 1),
        ..Shot::default()
    })
}

// ---- saved shots ------------------------------------------------------------

#[derive(Clone, Default, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct Library {
    /// Starts the last shot again.
    pub reset_key: String,
    pub shots: Vec<Shot>,
}

impl Library {
    fn path() -> PathBuf {
        crate::config::base_dir().join("training-shots.json")
    }

    pub fn load() -> Library {
        let mut library: Library = std::fs::read(Self::path()).ok().and_then(|bytes| serde_json::from_slice(&bytes).ok()).unwrap_or_default();
        library.shots.iter_mut().for_each(Shot::normalize);
        library
    }

    pub fn save(&self) -> Result<(), String> {
        std::fs::create_dir_all(crate::config::base_dir()).map_err(|e| e.to_string())?;
        let bytes = serde_json::to_vec_pretty(self).map_err(|e| e.to_string())?;
        std::fs::write(Self::path(), bytes).map_err(|e| format!("Could not save the shots: {e}"))
    }

    /// "Shot {saved shots of that mode + 1}".
    pub fn next_name(&self, mode: Mode) -> String {
        format!("Shot {}", self.shots.iter().filter(|s| s.mode == mode).count() + 1)
    }

    /// Add `shot`, naming it if it has no name. Returns its index.
    pub fn add(&mut self, mut shot: Shot) -> usize {
        shot.name = shot.name.trim().chars().take(40).collect();
        if shot.name.is_empty() {
            shot.name = self.next_name(shot.mode);
        }
        shot.normalize();
        self.shots.push(shot);
        self.shots.len() - 1
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn codes_round_trip_and_stay_short() {
        for mode in [Mode::Soccar, Mode::Heatseeker] {
            for (ball, car) in [([-4000, -5020, 93], [4000, 5020, 1997]), ([1230, -870, 1013], [-10, 20, 17])] {
                let mut shot = Shot { mode, ball, car, kph: 216, heading: 358, pitch: -90, car_yaw: 180, car_pitch: -90, target: Some(1), ..Shot::default() };
                shot.normalize();
                let code = encode(&shot);
                assert!(code.len() <= 17, "{code}");
                assert_eq!(decode(&code).unwrap(), shot);
            }
        }
    }

    fn assert_pose(shot: &Shot, at: [i32; 3], front: Vec3, up: Vec3) {
        let pose = shot.car_pose();
        assert_eq!(pose.at, at);
        // the axes the game makes of these angles
        let [(sp, cp), (sy, cy), (sr, cr)] = pose.rotation.map(|a| a.to_radians().sin_cos());
        let got_front = [cp * cy, cp * sy, sp];
        let got_up = [-(cr * sp * cy + sr * sy), cy * sr - cr * sp * sy, cr * cp];
        for i in 0..3 {
            assert!((got_front[i] - front[i]).abs() < 1e-6, "front {got_front:?}, wanted {front:?}");
            assert!((got_up[i] - up[i]).abs() < 1e-6, "up {got_up:?}, wanted {up:?}");
        }
    }

    fn car(car: [i32; 3], car_yaw: i32, car_pitch: i32) -> Shot {
        let mut shot = Shot { car, car_yaw, car_pitch, ..Shot::default() };
        shot.normalize();
        shot
    }

    #[test]
    fn the_car_rests_on_every_surface() {
        // floor
        assert_pose(&car([0, -2500, 17], 90, 0), [0, -2500, 17], [0., 1., 0.], [0., 0., 1.]);
        // backboard, driving up it, along it and down it
        assert_pose(&car([0, 9999, 1297], 90, 0), [0, 5103, 1297], [0., 0., 1.], [0., -1., 0.]);
        assert_pose(&car([0, 9999, 1297], 0, 0), [0, 5103, 1297], [1., 0., 0.], [0., -1., 0.]);
        assert_pose(&car([0, 9999, 1297], 270, 0), [0, 5103, 1297], [0., 0., -1.], [0., -1., 0.]);
        // side wall and ceiling
        assert_pose(&car([-9999, 0, 1007], 90, 0), [-4079, 0, 1007], [0., 1., 0.], [1., 0., 0.]);
        assert_pose(&car([0, 0, 9999], 0, 0), [0, 0, 2027], [1., 0., 0.], [0., 0., -1.]);
    }

    #[test]
    fn the_curved_edge_tilts_the_car_part_of_the_way() {
        let shot = car([4080, 0, 17], 0, 0);
        let [pitch, _, roll] = shot.car_pose().rotation;
        assert!((40. ..50.).contains(&pitch) && roll.abs() < 1e-6, "{pitch} {roll}");
        let corner = car([3500, 4540, 1007], 0, 0);
        assert!(corner.car_on_surface());
        let at = corner.car_pose().at;
        assert!((f64::from(at[0] + at[1]) - (WALL_CORNER - CAR_REST * std::f64::consts::SQRT_2)).abs() < 2., "{at:?}");
    }

    #[test]
    fn the_nose_stays_out_of_the_surface() {
        assert_eq!(car([0, 5100, 1297], 90, -40).car_pitch, 0);
        assert_eq!(car([0, 0, 17], 90, -40).car_pitch, 0);
        assert_eq!(car([0, 0, 1007], 90, -40).car_pitch, -40);
        // a car in the air next to a wall is pushed out until its nose clears it
        assert_eq!(car([4050, 0, 1007], 0, 0).car_pose().at, [4018, 0, 1007]);
        // nothing to drive on across the open goal
        assert_pose(&car([0, 5100, 17], 90, 0), [0, 5100, 17], [0., 1., 0.], [0., 0., 1.]);
    }

    #[test]
    fn facing_the_ball_works_on_a_wall() {
        for (at, ball) in [([4080, 0, 1007], [1000, 2000, 1013]), ([0, 5100, 1297], [500, 0, 93]), ([500, 0, 2027], [0, 900, 93])] {
            let mut shot = Shot { ball, ..car(at, 0, 0) };
            shot.face_ball();
            shot.normalize();
            let [pitch, yaw, _] = shot.car_pose().rotation.map(f64::to_radians);
            let front = [yaw.cos() * pitch.cos(), yaw.sin() * pitch.cos(), pitch.sin()];
            let normal = standing_on(shot.car).unwrap();
            let to = [0, 1, 2].map(|i| f64::from(ball[i] - shot.car[i]));
            let along = [0, 1, 2].map(|i| to[i] - normal[i] * dot(to, normal));
            assert!(dot(front, along) / dot(along, along).sqrt() > 0.999);
        }
    }

    #[test]
    fn codes_from_before_the_walls_still_work() {
        // the default shot, packed as version 3 did
        let mut layout = LAYOUT;
        layout[6..9].copy_from_slice(&OLD_CAR);
        let values = [0, 0, 93, 54, 90, 10, 0, -2500, 17, 90, 0, 0, 0];
        let packed = values.into_iter().zip(layout).fold(0u128, |packed, (value, (min, max, step))| {
            packed * ((max - min) / step + 1) as u128 + ((value - min) / step) as u128
        });
        let mut number = packed * CHECK + (packed.wrapping_mul(0x9E37_79B9) >> 7).wrapping_add(3) % CHECK;
        let mut code = Vec::new();
        while number > 0 {
            code.insert(0, DIGITS[(number % 62) as usize]);
            number /= 62;
        }
        let mut shot = Shot::default();
        shot.normalize();
        assert_eq!(decode(std::str::from_utf8(&code).unwrap()).unwrap(), shot);
    }

    #[test]
    fn typos_are_refused() {
        let code = encode(&Shot::default());
        let mut typo = code.clone().into_bytes();
        let last = typo.len() - 1;
        typo[last] = if typo[last] == b'A' { b'B' } else { b'A' };
        assert!(decode(std::str::from_utf8(&typo).unwrap()).is_err());
        assert!(decode("").is_err());
        assert!(decode("not a code!").is_err());
    }

    #[test]
    fn shots_saved_before_kph_keep_their_speed() {
        let mut shot: Shot = serde_json::from_str(r#"{"speed":1500}"#).unwrap();
        shot.normalize();
        assert_eq!((shot.kph, shot.speed_units()), (54, 1500));
    }

    #[test]
    fn default_names_count_per_mode() {
        let mut library = Library::default();
        library.add(Shot::default());
        library.add(Shot { mode: Mode::Heatseeker, ..Shot::default() });
        assert_eq!(library.next_name(Mode::Soccar), "Shot 2");
        assert_eq!(library.shots[1].name, "Shot 1");
    }

    #[test]
    fn aiming_points_at_the_goal() {
        let mut shot = Shot::default();
        shot.aim(Aim::BlueNet);
        assert_eq!((shot.heading, shot.target_team()), (270, 0));
        shot.aim(Aim::OrangeBackboard);
        assert_eq!((shot.heading, shot.target_team()), (90, 1));
    }
}
