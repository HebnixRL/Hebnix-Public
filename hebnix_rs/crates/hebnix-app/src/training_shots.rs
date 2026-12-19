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
pub const CAR_X: (i32, i32) = (-4000, 4000);
pub const CAR_Y: (i32, i32) = (-5020, 5020);
pub const CAR_Z: (i32, i32) = (17, 1997);
/// The arena's corners are cut: |x| + |y| stays under this.
const CORNER: i32 = 7940;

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
    /// Nose up (positive) or down.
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

fn snap_position(at: [i32; 3], ranges: [(i32, i32); 3]) -> [i32; 3] {
    let mut out = [0, 1, 2].map(|i| snap(at[i], ranges[i], POS_STEP));
    // pull a position in a cut corner back along Y
    let over = out[0].abs() + out[1].abs() - CORNER;
    if over > 0 {
        let pulled = out[1] - out[1].signum() * (over + POS_STEP - 1);
        out[1] = snap(pulled, ranges[1], POS_STEP);
    }
    out
}

impl Shot {
    /// Put every value on the grid and inside the arena.
    pub fn normalize(&mut self) {
        self.ball = snap_position(self.ball, [BALL_X, BALL_Y, BALL_Z]);
        self.car = snap_position(self.car, [CAR_X, CAR_Y, CAR_Z]);
        if let Some(old) = self.old_speed.take() {
            self.kph = (old.clamp(0, 6000) * 36 + 500) / 1000;
        }
        self.kph = self.kph.clamp(0, MAX_KPH);
        self.heading = snap(self.heading.rem_euclid(360), (0, 360), ANGLE_STEP) % 360;
        self.car_yaw = snap(self.car_yaw.rem_euclid(360), (0, 360), ANGLE_STEP) % 360;
        self.pitch = snap(self.pitch, (-90, 90), ANGLE_STEP);
        self.car_pitch = snap(self.car_pitch, (-90, 90), ANGLE_STEP);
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
/// Changes when the layout does, so an old code is refused instead of misread.
const VERSION: u128 = 3;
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

fn check(packed: u128) -> u128 {
    (packed.wrapping_mul(0x9E37_79B9) >> 7).wrapping_add(VERSION) % CHECK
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
    let mut number = packed * CHECK + check(packed);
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
    if sum != check(packed) {
        return Err(bad());
    }
    let mut values = [0i32; 13];
    for (value, (min, max, step)) in values.iter_mut().zip(LAYOUT).rev() {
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
