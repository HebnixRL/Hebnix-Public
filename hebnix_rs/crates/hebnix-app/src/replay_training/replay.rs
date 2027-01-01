//! A replay as replay training plays it: where the ball and every car are 30 times a second,
//! what each player pressed, their boost and flip, and the piece of it the game is given.
use boxcars::{Attribute, RigidBody};
use serde_json::{Value, json};
use std::collections::HashMap;
use std::path::Path;

/// Samples a second, about what a replay records.
pub const RATE: f64 = 30.0;
/// The longest piece the game gets.
pub const LONGEST: f64 = 30.0;
/// Two updates further apart than this are not one movement.
const GAP: f64 = 0.5;
/// Boost used in a second, as a share of a full tank.
const BOOST_USE: f32 = 1.0 / 3.0;
/// How fast a Heatseeker ball goes until somebody hits it.
const SEEK_SPEED: f32 = 2900.0;
/// "Never touches the ball again", in seconds.
const NEVER: f64 = 1.0e6;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode { Soccar, Hoops, Rumble, Dropshot, SnowDay, Heatseeker }

impl Mode {
    pub fn label(self) -> &'static str {
        match self {
            Mode::Soccar => "Soccar",
            Mode::Hoops => "Hoops",
            Mode::Rumble => "Rumble",
            Mode::Dropshot => "Dropshot",
            Mode::SnowDay => "Snow Day",
            Mode::Heatseeker => "Heatseeker",
        }
    }

    /// The game type its matches run on.
    pub fn game_info(self) -> &'static str {
        match self {
            Mode::Soccar => "GameInfo_Soccar_TA",
            Mode::Hoops => "GameInfo_Basketball_TA",
            Mode::Rumble => "GameInfo_Items_TA",
            Mode::Dropshot => "GameInfo_Breakout_TA",
            Mode::SnowDay => "GameInfo_Hockey_TA",
            Mode::Heatseeker => "GameInfo_GodBall_TA",
        }
    }

    /// The game tags all its matches run with.
    fn game_tags(self) -> &'static str {
        match self {
            Mode::Heatseeker => "Freeplay,Ball_God",
            _ => "Freeplay",
        }
    }

    fn of_object(name: &str) -> Option<Self> {
        let name = name.to_ascii_lowercase();
        let has = |part: &str| name.contains(part);
        if name.starts_with("archetypes.gameevent.") {
            return Some(if has("basketball") || has("hoops") { Mode::Hoops }
                else if has("items") { Mode::Rumble }
                else if has("breakout") { Mode::Dropshot }
                else if has("hockey") { Mode::SnowDay }
                else { return None });
        }
        if name.starts_with("archetypes.ball.") {
            return Some(if has("basketball") { Mode::Hoops }
                else if has("breakout") { Mode::Dropshot }
                else if has("puck") { Mode::SnowDay }
                else if has("ball_god") { Mode::Heatseeker }
                else { return None });
        }
        None
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Pose {
    pub at: [f32; 3],
    pub rot: [f32; 4],
    pub vel: [f32; 3],
    pub spin: [f32; 3],
}

#[derive(Clone, Copy, Debug, Default)]
pub struct Sample {
    pub pose: Pose,
    pub throttle: f32,
    pub steer: f32,
    pub handbrake: bool,
    pub boosting: bool,
    /// 0 to 1
    pub boost: f32,
    /// Neither a dodge nor a double jump is left.
    pub flip_used: bool,
    /// The next sample is somewhere else: a respawn or a kickoff.
    pub cut: bool,
}

/// The product slots a car shows, by the game's slot index: body, decal, wheels, boost, antenna,
/// topper, paint finish, accent finish, engine, trail and goal explosion.
pub const SLOTS: [usize; 11] = [0, 1, 2, 3, 4, 5, 7, 12, 13, 14, 15];
/// The Octane, for a player whose car the replay doesn't tell.
const OCTANE: u32 = 23;
/// How many entries of a segment's Inputs hold one player's look, seven numbers each.
pub const LOOK: usize = 4;

/// The car a player drives, as `SLOTS` has it.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Look {
    pub items: [u32; SLOTS.len()],
    pub paints: [u32; SLOTS.len()],
    /// Primary and accent colour, in the car's palettes.
    pub colours: Option<(u8, u8)>,
}

impl Look {
    fn wear(&mut self, l: &boxcars::Loadout) {
        let or = |v: Option<u32>| v.unwrap_or(0);
        // the finishes come with the car's colours
        let (finish, accent) = (self.items[6], self.items[7]);
        self.items = [l.body, l.decal, l.wheels, l.rocket_trail, l.antenna, l.topper, finish, accent, or(l.engine_audio), or(l.trail), or(l.goal_explosion)];
    }

    /// The numbers in the order ext-patches/replay-training.lua reads them.
    fn numbers(&self) -> [f32; LOOK * 7] {
        let mut out = [0.0; LOOK * 7];
        for i in 0..SLOTS.len() {
            out[i] = self.items[i] as f32;
            out[SLOTS.len() + i] = self.paints[i] as f32;
        }
        if self.items[0] == 0 {
            out[0] = OCTANE as f32;
        }
        if let Some((primary, accent)) = self.colours {
            out[22..25].copy_from_slice(&[1.0, f32::from(primary), f32::from(accent)]);
        }
        out
    }
}

/// How many entries of a segment's Inputs hold the rules, seven numbers each, after the looks.
pub const RULES: usize = 3;

/// The mutators a replay tells of. It names none: it has what they did to the cars and the ball.
/// None is a value the match left as it is. Gravity and game speed are not in a replay.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Rules {
    pub unlimited_boost: bool,
    pub no_boost: bool,
    /// How much boost comes back a second, after how long, and if only on the ground.
    pub recharge: f32,
    pub recharge_delay: f32,
    pub recharge_on_ground: bool,
    pub boost_strength: Option<f32>,
    pub boost_restriction: u8,
    pub ball_scale: Option<f32>,
    pub ball_bounce: Option<f32>,
    pub ball_car_bounce: Option<f32>,
    pub ball_gravity: Option<f32>,
    pub ball_speed: Option<f32>,
    pub jumps: Option<i32>,
    pub unlimited_jumps: bool,
    pub unlimited_dodge_time: bool,
    pub car_scale: Option<f32>,
    pub car_speed: Option<f32>,
    /// Items hand out boost of their own, so the game keeps its hands on it once you drive.
    pub items: bool,
    /// What only the game itself can set up: the ball's type and which items there are.
    pub tags: Vec<&'static str>,
}

impl Rules {
    /// Whether this value says a car has unlimited boost. The game counts the reasons for it.
    fn is_unlimited(name: &str, attribute: &Attribute) -> bool {
        match (name, attribute) {
            ("TAGame.CarComponent_Boost_TA:UnlimitedBoostRefCount", Attribute::Int(v)) => *v > 0,
            ("TAGame.CarComponent_Boost_TA:bUnlimitedBoost", Attribute::Boolean(v)) => *v,
            _ => false,
        }
    }

    /// Takes in one value of a car, its boost or the ball.
    fn see(&mut self, name: &str, attribute: &Attribute) {
        let Some((class, what)) = name.rsplit_once(':') else { return };
        match (class, what, attribute) {
            ("TAGame.CarComponent_Boost_TA", "bNoBoost", Attribute::Boolean(v)) => self.no_boost = *v,
            ("TAGame.CarComponent_Boost_TA", "RechargeRate", Attribute::Float(v)) => self.recharge = *v,
            ("TAGame.CarComponent_Boost_TA", "RechargeDelay", Attribute::Float(v)) => self.recharge_delay = *v,
            ("TAGame.CarComponent_Boost_TA", "bRechargeGroundOnly", Attribute::Boolean(v)) => self.recharge_on_ground = *v,
            ("TAGame.CarComponent_Boost_TA", "BoostModifier", Attribute::Float(v)) => self.boost_strength = Some(*v),
            ("TAGame.CarComponent_Boost_TA", "BoostRestriction", Attribute::Byte(v)) => self.boost_restriction = *v,
            ("TAGame.Ball_TA", "ReplicatedBallScale", Attribute::Float(v)) => self.ball_scale = Some(*v),
            ("TAGame.Ball_TA", "ReplicatedWorldBounceScale", Attribute::Float(v)) => self.ball_bounce = Some(*v),
            ("TAGame.Ball_TA", "ReplicatedAddedCarBounceScale", Attribute::Float(v)) => self.ball_car_bounce = Some(*v),
            ("TAGame.Ball_TA", "ReplicatedBallGravityScale", Attribute::Float(v)) => self.ball_gravity = Some(*v),
            ("TAGame.Ball_TA", "ReplicatedBallMaxLinearSpeedScale", Attribute::Float(v)) => self.ball_speed = Some(*v),
            ("TAGame.Car_TA", "MaxNumJumps", Attribute::Int(v)) => self.jumps = Some(*v),
            ("TAGame.Car_TA", "bUnlimitedJumps", Attribute::Boolean(v)) => self.unlimited_jumps = *v,
            ("TAGame.Car_TA", "bUnlimitedTimeForDodge", Attribute::Boolean(v)) => self.unlimited_dodge_time = *v,
            ("TAGame.Car_TA", "ReplicatedCarScale", Attribute::Float(v)) => self.car_scale = Some(*v),
            ("TAGame.Car_TA", "ReplicatedCarMaxLinearSpeedScale", Attribute::Float(v)) => self.car_speed = Some(*v),
            _ => {}
        }
    }

    /// The tag of an object only one mutator brings into a match.
    fn tag_of(name: &str) -> Option<&'static str> {
        const BALLS: [(&str, &str); 4] = [("cubeball", "Ball_CubeBall"), ("beachball", "Ball_BeachBall"), ("anniversary", "Ball_Anniversary"), ("haunted", "Ball_Haunted")];
        const ITEMS: [&str; 8] = ["ItemsModeSlow", "ItemsModeBallManipulators", "ItemsModeCarManipulators", "ItemsModeSprings", "ItemsModeSpikes", "ItemsModeRugby", "ItemsModeHauntedBallBeam", "ItemsModeSelection"];
        if let Some(ball) = name.strip_prefix("Archetypes.Ball.") {
            let ball = ball.trim_start_matches("Ball_").to_ascii_lowercase();
            return BALLS.iter().find(|(part, _)| ball == *part).map(|(_, tag)| *tag);
        }
        let items = name.strip_prefix("Archetypes.Mutators.SubRules.")?;
        ITEMS.into_iter().find(|tag| items.eq_ignore_ascii_case(tag))
    }

    /// The numbers in the order ext-patches/replay-training.lua reads them. 0 leaves a value be.
    fn numbers(&self) -> [f32; RULES * 7] {
        let on = |v: bool| f32::from(u8::from(v));
        let or = |v: Option<f32>| v.unwrap_or(0.0);
        [
            on(self.unlimited_boost), on(self.no_boost), self.recharge, self.recharge_delay, on(self.recharge_on_ground), or(self.boost_strength), f32::from(self.boost_restriction),
            or(self.ball_scale), or(self.ball_bounce), or(self.ball_car_bounce), or(self.ball_gravity), or(self.ball_speed), self.jumps.map_or(0.0, |n| n as f32 + 1.0), on(self.unlimited_jumps),
            on(self.unlimited_dodge_time), or(self.car_scale), or(self.car_speed), on(self.items), 0.0, 0.0, 0.0,
        ]
    }
}

/// What a Heatseeker ball does at a time.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Seek {
    /// The team that hit it last, whose opponents' goal it goes for. -1 before the first hit.
    pub team: i8,
    pub speed: f32,
}

#[derive(Clone, Debug)]
pub struct Player {
    pub name: String,
    pub team: u8,
    /// One entry a sample, None while the player has no car.
    pub samples: Vec<Option<Sample>>,
    /// When this player touched the ball, in seconds.
    pub touches: Vec<f64>,
    pub look: Look,
}

#[derive(Clone, Debug)]
pub struct Goal {
    pub time: f64,
    pub player: String,
    pub team: u8,
}

#[derive(Clone, Debug)]
pub struct Replay {
    pub title: String,
    pub map: String,
    pub mode: Mode,
    pub players: Vec<Player>,
    /// One entry a sample, None while there is no ball. The bool is a cut, as in `Sample`.
    pub ball: Vec<Option<(Pose, bool)>>,
    /// One entry a sample in Heatseeker, else none.
    pub seek: Vec<Seek>,
    pub goals: Vec<Goal>,
    pub duration: f64,
    pub rules: Rules,
}

#[derive(Clone, Copy)]
struct Key { t: f64, pose: Pose }

/// The updates of one ball or car, split where it was gone.
#[derive(Default)]
struct Track { spans: Vec<Vec<Key>>, open: bool, gone_at: f64 }

impl Track {
    fn push(&mut self, t: f64, body: &RigidBody) {
        if !self.open {
            // a demolished car still sends its last place for a moment
            if !self.spans.is_empty() && t - self.gone_at < 1.0 {
                return;
            }
            self.spans.push(Vec::new());
            self.open = true;
        }
        let v = |v: &boxcars::Vector3f| [v.x, v.y, v.z];
        let q = body.rotation;
        let length = (q.x * q.x + q.y * q.y + q.z * q.z + q.w * q.w).sqrt();
        let rot = if length > 0.5 { [q.x / length, q.y / length, q.z / length, q.w / length] } else { [0.0, 0.0, 0.0, 1.0] };
        let pose = Pose {
            at: v(&body.location),
            rot,
            vel: body.linear_velocity.as_ref().map(v).unwrap_or_default(),
            // sent in hundredths; the game's SetRBAngularVelocity takes radians a second
            spin: body.angular_velocity.as_ref().map(v).unwrap_or_default().map(|v| v / 100.0),
        };
        let span = self.spans.last_mut().unwrap();
        match span.last_mut() {
            Some(last) if t <= last.t => last.pose = pose,
            _ => span.push(Key { t, pose }),
        }
    }

    fn end(&mut self, t: f64) {
        if self.open {
            self.open = false;
            self.gone_at = t;
            // it was there until now, even if it was at rest and sent nothing
            if let Some(span) = self.spans.last_mut() && let Some(last) = span.last().copied() && t > last.t {
                span.push(Key { t, pose: last.pose });
            }
        }
    }
}

/// A value that changes now and then: what it is at a time.
#[derive(Default)]
struct Steps<T>(Vec<(f64, T)>);
impl<T: Copy + Default> Steps<T> {
    fn at(&self, t: f64) -> T {
        self.0[..self.0.partition_point(|(at, _)| *at <= t)].last().map_or_else(T::default, |(_, v)| *v)
    }
}

#[derive(Default)]
struct Car {
    track: Track,
    pri: Option<usize>,
    throttle: Steps<f32>,
    steer: Steps<f32>,
    handbrake: Steps<bool>,
    boosting: Steps<bool>,
    boost: Vec<(f64, f32)>,
    /// jumps (false) and dodges or double jumps (true), and flip resets (None)
    jumps: Vec<(f64, Option<bool>)>,
    paint: Option<boxcars::TeamPaint>,
}

#[derive(Default, Clone)]
struct Pri {
    name: String,
    team: Option<u8>,
    id: String,
    /// as blue and as orange
    looks: [Look; 2],
}

#[derive(Clone, Copy)]
enum Part { Boost, Jump, Flip }

enum Actor {
    Car(usize),
    Ball(usize),
    Pri(usize),
    Team(u8),
    Part(Part, Option<usize>),
}

pub fn read(path: &Path) -> Result<Replay, String> {
    let bytes = std::fs::read(path).map_err(|e| format!("Could not open the replay: {e}"))?;
    let title = path.file_stem().and_then(|s| s.to_str()).unwrap_or("Replay").to_string();
    // the parser is someone else's code reading a file someone else may have made
    std::panic::catch_unwind(|| parse(&bytes, title)).unwrap_or_else(|_| Err("This replay can't be read.".into()))
}

fn parse(bytes: &[u8], title: String) -> Result<Replay, String> {
    let replay = boxcars::ParserBuilder::new(bytes).must_parse_network_data().on_error_check_crc().parse()
        .map_err(|e| format!("This replay can't be read: {e}"))?;
    let frames = &replay.network_frames.as_ref().ok_or("This replay has no recorded frames.")?.frames;
    let first = frames.first().ok_or("This replay has no recorded frames.")?.time as f64;
    let header = |key: &str| replay.properties.iter().find(|(name, _)| name == key).map(|(_, value)| value);
    let title = header("ReplayName").and_then(|v| v.as_string()).filter(|s| !s.trim().is_empty()).map_or(title, str::to_string);
    let map = header("MapName").and_then(|v| v.as_string()).unwrap_or_default().to_string();

    let object = |id: boxcars::ObjectId| replay.objects.get(usize::from(id)).map_or("", String::as_str);
    let mut actors: HashMap<i32, Actor> = HashMap::new();
    let (mut cars, mut balls, mut pris): (Vec<Car>, Vec<Track>, Vec<Pri>) = Default::default();
    let mut mode = None;
    let mut seeks: Vec<(f64, Seek)> = Vec::new();
    let mut rules = Rules::default();
    // cars' boosts not seen unlimited yet, how many were, and how many there have been
    let (mut limited, mut unlimited, mut tanks) = (std::collections::HashSet::new(), 0, 0);
    let mut time = 0.0f64;
    let mut frame_times = Vec::with_capacity(frames.len());

    for frame in frames {
        // a clock that jumps back would fold the replay over itself
        time = time.max(f64::from(frame.time) - first);
        frame_times.push(time);
        for id in &frame.deleted_actors {
            match actors.remove(&id.0) {
                Some(Actor::Car(i)) => cars[i].track.end(time),
                Some(Actor::Ball(i)) => balls[i].end(time),
                _ => {}
            }
        }
        for new in &frame.new_actors {
            let name = object(new.object_id);
            mode = Mode::of_object(name).or(mode);
            let actor = if name.starts_with("Archetypes.Car.") {
                cars.push(Car::default());
                Actor::Car(cars.len() - 1)
            } else if name.starts_with("Archetypes.Ball.") {
                balls.push(Track::default());
                seeks.push((time, Seek { team: -1, speed: SEEK_SPEED }));
                Actor::Ball(balls.len() - 1)
            } else if name.ends_with("Default__PRI_TA") || name.contains("Default__PRI_") {
                pris.push(Pri::default());
                Actor::Pri(pris.len() - 1)
            } else if let Some(team) = name.strip_prefix("Archetypes.Teams.Team").and_then(|n| n.parse().ok()) {
                Actor::Team(team)
            } else if name.contains("CarComponent_Boost") {
                tanks += 1;
                limited.insert(new.actor_id.0);
                Actor::Part(Part::Boost, None)
            } else if name.contains("CarComponent_Dodge") || name.contains("CarComponent_DoubleJump") {
                Actor::Part(Part::Flip, None)
            } else if name.contains("CarComponent_Jump") {
                Actor::Part(Part::Jump, None)
            } else {
                actors.remove(&new.actor_id.0);
                continue;
            };
            actors.insert(new.actor_id.0, actor);
        }
        for update in &frame.updated_actors {
            let name = object(update.object_id);
            let gone = match &update.attribute {
                Attribute::Demolish(d) => Some(d.victim.0),
                Attribute::DemolishFx(d) => Some(d.victim.0),
                Attribute::DemolishExtended(d) => Some(d.victim.actor.0),
                _ => None,
            };
            if let Some(gone) = gone {
                if let Some(Actor::Car(i)) = actors.get(&gone) {
                    cars[*i].track.end(time);
                }
                continue;
            }
            rules.see(name, &update.attribute);
            if Rules::is_unlimited(name, &update.attribute) && limited.remove(&update.actor_id.0) {
                unlimited += 1;
            }
            match (actors.get(&update.actor_id.0), &update.attribute) {
                (Some(Actor::Car(i)), attribute) => {
                    let car = &mut cars[*i];
                    match (name, attribute) {
                        ("TAGame.RBActor_TA:ReplicatedRBState", Attribute::RigidBody(body)) => car.track.push(time, body),
                        ("Engine.Pawn:PlayerReplicationInfo", Attribute::ActiveActor(to)) if to.active => {
                            if let Some(Actor::Pri(pri)) = actors.get(&to.actor.0) {
                                car.pri = Some(*pri);
                            }
                        }
                        ("TAGame.Vehicle_TA:ReplicatedThrottle", Attribute::Byte(v)) => car.throttle.0.push((time, stick(*v))),
                        ("TAGame.Vehicle_TA:ReplicatedSteer", Attribute::Byte(v)) => car.steer.0.push((time, stick(*v))),
                        ("TAGame.Vehicle_TA:bReplicatedHandbrake", Attribute::Boolean(v)) => car.handbrake.0.push((time, *v)),
                        ("TAGame.Car_TA:TeamPaint", Attribute::TeamPaint(v)) => car.paint = Some(*v),
                        _ => {}
                    }
                }
                (Some(Actor::Ball(i)), Attribute::RigidBody(body)) => balls[*i].push(time, body),
                (Some(Actor::Ball(i)), Attribute::Explosion(_) | Attribute::ExtendedExplosion(_)) => balls[*i].end(time),
                (Some(Actor::Ball(_)), attribute) => if let Some((_, mut seek)) = seeks.last().copied() {
                    match (name, attribute) {
                        ("TAGame.Ball_TA:HitTeamNum", Attribute::Byte(v)) => seek.team = if *v < 2 { *v as i8 } else { -1 },
                        ("TAGame.Ball_God_TA:TargetSpeed", Attribute::Float(v)) => seek.speed = *v,
                        _ => continue,
                    }
                    seeks.push((time, seek));
                },
                (Some(Actor::Pri(i)), attribute) => match (name, attribute) {
                    ("TAGame.PRI_TA:ClientLoadouts", Attribute::TeamLoadout(v)) => {
                        pris[*i].looks[0].wear(&v.blue);
                        pris[*i].looks[1].wear(&v.orange);
                    }
                    ("TAGame.PRI_TA:ClientLoadout", Attribute::Loadout(v)) => pris[*i].looks.iter_mut().for_each(|look| look.wear(v)),
                    ("TAGame.PRI_TA:ClientLoadoutsOnline", Attribute::LoadoutsOnline(v)) => {
                        for (look, slots) in pris[*i].looks.iter_mut().zip([&v.blue, &v.orange]) {
                            look.paints = SLOTS.map(|slot| slots.get(slot).into_iter().flatten().find_map(|p| match p.value {
                                boxcars::ProductValue::OldPaint(id) | boxcars::ProductValue::NewPaint(id) => Some(id),
                                _ => None,
                            }).unwrap_or(0));
                        }
                    }
                    ("Engine.PlayerReplicationInfo:PlayerName", Attribute::String(v)) => pris[*i].name = v.clone(),
                    ("Engine.PlayerReplicationInfo:UniqueId", Attribute::UniqueId(v)) => pris[*i].id = format!("{:?}/{}", v.remote_id, v.local_id),
                    ("Engine.PlayerReplicationInfo:Team", Attribute::ActiveActor(to)) if to.active => {
                        if let Some(Actor::Team(team)) = actors.get(&to.actor.0) {
                            pris[*i].team = Some(*team);
                        }
                    }
                    _ => {}
                },
                (Some(Actor::Part(..)), Attribute::ActiveActor(to)) if name == "TAGame.CarComponent_TA:Vehicle" => {
                    let car = match actors.get(&to.actor.0) { Some(Actor::Car(i)) if to.active => Some(*i), _ => None };
                    if let Some(Actor::Part(_, owner)) = actors.get_mut(&update.actor_id.0) {
                        *owner = car.or(*owner);
                    }
                }
                (Some(Actor::Part(part, Some(car))), attribute) => {
                    let car = &mut cars[*car];
                    match (part, name, attribute) {
                        // counts up, odd while it is on
                        (Part::Boost, "TAGame.CarComponent_TA:ReplicatedActive", Attribute::Byte(v)) => car.boosting.0.push((time, v % 2 == 1)),
                        (Part::Jump, "TAGame.CarComponent_TA:ReplicatedActive", Attribute::Byte(v)) if v % 2 == 1 => car.jumps.push((time, Some(false))),
                        (Part::Flip, "TAGame.CarComponent_TA:ReplicatedActive", Attribute::Byte(v)) if v % 2 == 1 => car.jumps.push((time, Some(true))),
                        (Part::Flip, "TAGame.CarComponent_Dodge_TA:DodgesRefreshedCounter", _) => car.jumps.push((time, None)),
                        (Part::Boost, _, Attribute::ReplicatedBoost(v)) => car.boost.push((time, f32::from(v.boost_amount) / 255.0)),
                        (Part::Boost, "TAGame.CarComponent_Boost_TA:ReplicatedBoostAmount", Attribute::Byte(v)) => car.boost.push((time, f32::from(*v) / 255.0)),
                        _ => {}
                    }
                }
                _ => {}
            }
        }
    }
    cars.iter_mut().for_each(|car| car.track.end(time));
    balls.iter_mut().for_each(|ball| ball.end(time));

    let duration = time;
    let count = (duration * RATE).floor() as usize + 1;
    let mut players: Vec<Player> = Vec::new();
    let mut known: HashMap<String, usize> = HashMap::new();
    for car in &cars {
        let Some(pri) = car.pri.map(|i| &pris[i]).filter(|pri| !pri.name.is_empty()) else { continue };
        let id = if pri.id.is_empty() { format!("name/{}", pri.name) } else { format!("{}/{}", pri.id, pri.name) };
        let index = *known.entry(id).or_insert_with(|| {
            players.push(Player { name: pri.name.clone(), team: pri.team.unwrap_or(0), samples: vec![None; count], touches: Vec::new(), look: Look::default() });
            players.len() - 1
        });
        if let Some(team) = pri.team {
            players[index].team = team;
        }
        let mut look = pri.looks[usize::from(players[index].team.min(1))];
        // a car seen before its paint arrived keeps what an earlier one had
        let before = players[index].look;
        (look.colours, look.items[6], look.items[7]) = car.paint.map_or((before.colours, before.items[6], before.items[7]),
            |p| (Some((p.primary_color, p.accent_color)), p.primary_finish, p.accent_finish));
        players[index].look = look;
        sample_car(car, &mut players[index].samples);
    }
    // someone who left before driving isn't worth a bot
    players.retain(|p| p.samples.iter().flatten().count() as f64 >= RATE);
    if players.is_empty() {
        if replay.objects.iter().any(|name| name.starts_with("GameInfo_BladeBall.")) {
            return Err("Replay Training doesn't support this game mode.".into());
        }
        return Err("Nobody drives in this replay.".into());
    }
    players.sort_by_key(|p| p.team);

    let mut ball: Vec<Option<(Pose, bool)>> = vec![None; count];
    for track in &balls {
        sample_track(track, count, |i, pose, cut| ball[i] = Some((pose, cut)));
    }
    find_touches(&balls, &mut players);

    let goals = header("Goals").and_then(|v| v.as_array()).into_iter().flatten().filter_map(|goal| {
        let get = |key: &str| goal.iter().find(|(name, _)| name == key).map(|(_, value)| value);
        let frame = usize::try_from(get("frame")?.as_i32()?).ok()?;
        Some(Goal {
            time: *frame_times.get(frame.min(frame_times.len() - 1))?,
            player: get("PlayerName").and_then(|v| v.as_string()).unwrap_or_default().to_string(),
            team: get("PlayerTeam").and_then(|v| v.as_i32()).unwrap_or(0) as u8,
        })
    }).collect();
    let mode = mode.unwrap_or(Mode::Soccar);
    rules.items = mode == Mode::Rumble;
    // a mutator gives it to every car; a warm-up before the match or an item only to some
    rules.unlimited_boost = unlimited * 2 > tanks && !rules.items;
    rules.tags = replay.objects.iter().filter_map(|name| Rules::tag_of(name)).collect();
    rules.tags.sort_unstable();
    rules.tags.dedup();
    if rules.unlimited_boost || rules.no_boost {
        let boost = if rules.no_boost { 0.0 } else { 1.0 };
        players.iter_mut().flat_map(|p| p.samples.iter_mut().flatten()).for_each(|s| s.boost = boost);
    }
    let seek = if mode != Mode::Heatseeker { Vec::new() } else {
        (0..count).map(|i| {
            let known = seeks.partition_point(|(at, _)| *at <= i as f64 / RATE);
            seeks[..known].last().map_or(Seek { team: -1, speed: SEEK_SPEED }, |(_, seek)| *seek)
        }).collect()
    };
    Ok(Replay { title, map, mode, players, ball, seek, goals, duration, rules })
}

/// A stick position from its byte.
fn stick(value: u8) -> f32 {
    ((f32::from(value) - 128.0) / 127.0).clamp(-1.0, 1.0)
}

fn slerp(a: [f32; 4], mut b: [f32; 4], k: f32) -> [f32; 4] {
    let mut dot: f32 = (0..4).map(|i| a[i] * b[i]).sum();
    if dot < 0.0 {
        b = b.map(|v| -v);
        dot = -dot;
    }
    let (wa, wb) = if dot > 0.9995 { (1.0 - k, k) } else {
        let angle = dot.min(1.0).acos();
        (((1.0 - k) * angle).sin() / angle.sin(), (k * angle).sin() / angle.sin())
    };
    let out: [f32; 4] = std::array::from_fn(|i| a[i] * wa + b[i] * wb);
    let length = out.iter().map(|v| v * v).sum::<f32>().sqrt().max(1.0e-6);
    out.map(|v| v / length)
}

fn distance(a: [f32; 3], b: [f32; 3]) -> f32 {
    (0..3).map(|i| (a[i] - b[i]).powi(2)).sum::<f32>().sqrt()
}

fn length(v: [f32; 3]) -> f32 {
    distance(v, [0.0; 3])
}

/// Whether `a` can have moved to `b`, or was put there.
fn jumped(a: &Key, b: &Key) -> bool {
    let reach = length(a.pose.vel).max(length(b.pose.vel)) * (b.t - a.t) as f32;
    distance(a.pose.at, b.pose.at) > reach * 1.5 + 250.0
}

/// Between two updates: a curve that keeps both speeds, so nothing jerks between them.
fn between(a: &Key, b: &Key, t: f64) -> Pose {
    let dt = (b.t - a.t) as f32;
    let k = (((t - a.t) / (b.t - a.t)) as f32).clamp(0.0, 1.0);
    let (k2, k3) = (k * k, k * k * k);
    let at = std::array::from_fn(|i| {
        (2.0 * k3 - 3.0 * k2 + 1.0) * a.pose.at[i] + (k3 - 2.0 * k2 + k) * dt * a.pose.vel[i]
            + (3.0 * k2 - 2.0 * k3) * b.pose.at[i] + (k3 - k2) * dt * b.pose.vel[i]
    });
    let mix = |a: [f32; 3], b: [f32; 3]| std::array::from_fn(|i| a[i] + (b[i] - a[i]) * k);
    Pose { at, rot: slerp(a.pose.rot, b.pose.rot, k), vel: mix(a.pose.vel, b.pose.vel), spin: mix(a.pose.spin, b.pose.spin) }
}

fn sample_track(track: &Track, count: usize, mut put: impl FnMut(usize, Pose, bool)) {
    for span in &track.spans {
        let (Some(first), Some(last)) = (span.first(), span.last()) else { continue };
        let from = (first.t * RATE).ceil() as usize;
        let to = ((last.t * RATE).floor() as usize).min(count.saturating_sub(1));
        let mut at = 0;
        for i in from..=to {
            let t = i as f64 / RATE;
            while at + 1 < span.len() && span[at + 1].t <= t {
                at += 1;
            }
            let a = &span[at];
            let Some(b) = span.get(at + 1) else {
                put(i, a.pose, true);
                continue;
            };
            let next = (i + 1) as f64 / RATE;
            let jump = jumped(a, b);
            // the last sample before it is somewhere else, or gone
            let cut = i == to || (jump && b.t <= next);
            if jump || b.t - a.t > GAP {
                // at rest until the next update
                put(i, Pose { vel: [0.0; 3], spin: [0.0; 3], ..a.pose }, cut);
            } else {
                put(i, between(a, b, t), cut);
            }
        }
    }
}

/// Up, from a car's own point of view.
fn up_z(q: [f32; 4]) -> f32 {
    1.0 - 2.0 * (q[0] * q[0] + q[1] * q[1])
}

fn sample_car(car: &Car, out: &mut [Option<Sample>]) {
    let count = out.len();
    let mut boost = car.boost.first().map_or(1.0 / 3.0, |(_, v)| *v);
    let (mut next_boost, mut next_jump) = (0, 0);
    let (mut used, mut jumped_at) = (false, None);
    let mut before = None;
    sample_track(&car.track, count, |i, pose, cut| {
        let t = i as f64 / RATE;
        let boosting = car.boosting.at(t);
        let step = before.map_or(0.0, |b: usize| (i - b) as f32 / RATE as f32);
        before = Some(i);
        if boosting {
            boost = (boost - BOOST_USE * step).max(0.0);
        }
        while let Some((_, value)) = car.boost.get(next_boost).filter(|(at, _)| *at <= t) {
            boost = *value;
            next_boost += 1;
        }
        // four wheels on the ground give the flip back; a jump off a wall does too, below
        if pose.at[2] < 30.0 && up_z(pose.rot) > 0.9 {
            (used, jumped_at) = (false, None);
        }
        while let Some((at, what)) = car.jumps.get(next_jump).filter(|(at, _)| *at <= t) {
            (used, jumped_at) = match what {
                Some(false) => (false, Some(*at)),
                Some(true) => (true, None),
                None => (false, None),
            };
            next_jump += 1;
        }
        // a flip has to follow its jump within a second and a bit
        let late = jumped_at.is_some_and(|at| t - at > 1.45);
        out[i] = Some(Sample {
            pose, cut, boosting, boost,
            throttle: car.throttle.at(t),
            steer: car.steer.at(t),
            handbrake: car.handbrake.at(t),
            flip_used: used || late,
        });
    });
}

/// A touch is a change of the ball's speed that gravity doesn't explain, with a car beside it.
fn find_touches(balls: &[Track], players: &mut [Player]) {
    for span in balls.iter().flat_map(|track| &track.spans) {
        for pair in span.windows(2) {
            let (a, b) = (&pair[0], &pair[1]);
            let dt = (b.t - a.t) as f32;
            if dt <= 0.0 || f64::from(dt) > GAP || jumped(a, b) {
                continue;
            }
            let mut change: [f32; 3] = std::array::from_fn(|i| b.pose.vel[i] - a.pose.vel[i]);
            change[2] += 650.0 * dt;
            if length(change) < 80.0 {
                continue;
            }
            let i = (b.t * RATE).round() as usize;
            let near = players.iter_mut().filter_map(|p| {
                let car = p.samples.get(i).copied().flatten()?;
                Some((distance(car.pose.at, b.pose.at), p))
            }).min_by(|(a, _), (b, _)| a.total_cmp(b));
            if let Some((_, player)) = near.filter(|(away, _)| *away < 260.0)
                && player.touches.last().is_none_or(|last| a.t - last > 0.1) {
                player.touches.push(a.t);
            }
        }
    }
}

/// `value`, short enough that a segment stays small.
fn short(value: f32, places: i32) -> Value {
    let scale = 10f64.powi(places);
    json!((f64::from(value) * scale).round() / scale)
}

fn state(pose: Option<&Pose>) -> Value {
    let Some(p) = pose else { return json!({ "Quaternion": { "X": 0, "Y": 0, "Z": 0, "W": 1 } }) };
    let v = |v: [f32; 3], places| json!({ "X": short(v[0], places), "Y": short(v[1], places), "Z": short(v[2], places) });
    json!({
        "Quaternion": { "X": short(p.rot[0], 4), "Y": short(p.rot[1], 4), "Z": short(p.rot[2], 4), "W": short(p.rot[3], 4) },
        "Location": v(p.at, 1), "LinearVelocity": v(p.vel, 1), "AngularVelocity": v(p.spin, 3),
    })
}

impl Replay {
    /// The game tags its match opens with, comma separated.
    pub fn game_tags(&self) -> String {
        let boost = if self.rules.no_boost { Some("NoBooster") } else if self.rules.unlimited_boost { Some("UnlimitedBooster") } else { None };
        // these two also take the boost pads away, as in the replay
        std::iter::once(self.mode.game_tags()).chain(boost).chain(self.rules.tags.iter().copied()).collect::<Vec<_>>().join(",")
    }

    /// How many samples a segment from `start` to `end` has, and the first one.
    pub fn frames(&self, start: f64, end: f64) -> (usize, usize) {
        let first = ((start * RATE).round() as usize).min(self.ball.len().saturating_sub(2));
        let last = ((end * RATE).round() as usize).clamp(first + 1, self.ball.len().saturating_sub(1).max(first + 1));
        (first, (last - first + 1).min((LONGEST * RATE) as usize + 2))
    }

    /// The piece of the replay the game drives, as the JSON of one InputRecorder_TA. What each
    /// field holds is in ext-patches/replay-training.lua.
    pub fn segment(&self, start: f64, end: f64) -> String {
        let (first, count) = self.frames(start, end);
        let (mut cars, mut inputs) = (Vec::new(), Vec::new());
        for i in first..first + count {
            for player in &self.players {
                let sample = player.samples.get(i).copied().flatten();
                cars.push(state(sample.as_ref().map(|s| &s.pose)));
                let Some(s) = sample else {
                    inputs.push(json!({}));
                    continue;
                };
                let next = player.touches.iter().find(|t| **t >= i as f64 / RATE).map_or(NEVER, |t| t - first as f64 / RATE);
                inputs.push(json!({
                    "Throttle": short(s.throttle, 2), "Steer": short(s.steer, 2),
                    "DodgeForward": short(next as f32, 2), "DodgeRight": short(s.boost, 3),
                    "bHandbrake": s.handbrake, "bActivateBoost": s.boosting, "bHoldingBoost": s.boosting,
                    "bJumped": s.flip_used, "bGrab": s.cut, "bButtonMash": true,
                }));
            }
        }
        let ball = |i: usize| self.ball.get(i).copied().flatten();
        let balls: Vec<_> = (first..first + count).map(|i| state(ball(i).as_ref().map(|(pose, _)| pose))).collect();
        inputs.extend((first..first + count).map(|i| ball(i).map_or_else(|| json!({}), |(_, cut)| match self.seek.get(i) {
            Some(seek) => json!({ "bGrab": cut, "bButtonMash": true, "Throttle": seek.team, "Steer": seek.speed }),
            None => json!({ "bGrab": cut, "bButtonMash": true }),
        })));
        let seven = |n: &[f32]| json!({
            "Throttle": n[0], "Steer": n[1], "Pitch": n[2], "Yaw": n[3], "Roll": n[4], "DodgeForward": n[5], "DodgeRight": n[6],
        });
        for player in &self.players {
            inputs.extend(player.look.numbers().chunks(7).map(seven));
        }
        inputs.extend(self.rules.numbers().chunks(7).map(seven));
        json!({ "CarStates": cars, "BallStates": balls, "Inputs": inputs }).to_string()
    }
}

/// What the list of replays says about one, from its header alone.
pub struct Headline {
    pub title: String,
    pub map: String,
    pub team_size: i32,
    pub score: (i32, i32),
    pub players: Vec<String>,
    pub mode: &'static str,
}

pub fn headline(path: &Path) -> Option<Headline> {
    let bytes = std::fs::read(path).ok()?;
    std::panic::catch_unwind(|| {
        let replay = boxcars::ParserBuilder::new(&bytes).never_parse_network_data().never_check_crc().parse().ok()?;
        let get = |key: &str| replay.properties.iter().find(|(name, _)| name == key).map(|(_, value)| value);
        let int = |key: &str| get(key).and_then(|v| v.as_i32()).unwrap_or(0);
        let text = |key: &str| get(key).and_then(|v| v.as_string()).unwrap_or_default().to_string();
        let players = get("PlayerStats").and_then(|v| v.as_array()).into_iter().flatten().filter_map(|p| {
            p.iter().find(|(name, _)| name == "Name").and_then(|(_, v)| v.as_string()).map(str::to_string)
        }).collect();
        let mode = if replay.objects.iter().any(|name| name.starts_with("GameInfo_BladeBall.")) { "BladeBall" } else {
            replay.objects.iter().find_map(|name| Mode::of_object(name)).unwrap_or(Mode::Soccar).label()
        };
        Some(Headline { mode, title: text("ReplayName"), map: text("MapName"), team_size: int("TeamSize"), score: (int("Team0Score"), int("Team1Score")), players })
    }).ok()?
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key(t: f64, x: f32, speed: f32) -> Key {
        Key { t, pose: Pose { at: [x, 0.0, 17.0], rot: [0.0, 0.0, 0.0, 1.0], vel: [speed, 0.0, 0.0], ..Default::default() } }
    }

    #[test]
    fn a_steady_car_stays_steady_between_updates() {
        let track = Track { spans: vec![vec![key(0.0, 0.0, 900.0), key(0.2, 180.0, 900.0), key(0.4, 360.0, 900.0)]], ..Default::default() };
        let mut seen = Vec::new();
        sample_track(&track, 13, |i, pose, cut| seen.push((i, pose.at[0], cut)));
        assert_eq!(seen.len(), 13);
        for (i, x, cut) in seen {
            assert!((x - i as f32 * 30.0).abs() < 0.1, "{i}: {x}");
            assert_eq!(cut, i == 12);
        }
    }

    #[test]
    fn a_respawn_is_a_cut_not_a_flight() {
        let track = Track { spans: vec![vec![key(0.0, 0.0, 0.0), key(0.2, 4000.0, 0.0), key(0.4, 4000.0, 0.0)]], ..Default::default() };
        let mut seen = Vec::new();
        sample_track(&track, 13, |_, pose, cut| seen.push((pose.at[0], cut)));
        assert!(seen.iter().all(|(x, _)| *x == 0.0 || *x == 4000.0), "{seen:?}");
        assert_eq!(seen.iter().position(|(_, cut)| *cut), Some(5));
    }

    /// The list's mode, read without the match itself, is the one the match opens with.
    #[test]
    #[ignore = "needs a folder of replays"]
    fn real_headlines() {
        let folder = std::env::var("HEBNIX_REPLAYS").expect("HEBNIX_REPLAYS");
        let files: Vec<_> = std::fs::read_dir(folder).unwrap().flatten().map(|e| e.path())
            .filter(|p| p.extension().is_some_and(|e| e == "replay")).collect();
        let mut seen = std::collections::BTreeMap::new();
        std::thread::scope(|scope| {
            let jobs: Vec<_> = files.chunks(files.len().div_ceil(4).max(1)).map(|part| scope.spawn(move || {
                part.iter().map(|path| {
                    let mode = headline(path).unwrap().mode;
                    match read(path) {
                        Ok(replay) => assert_eq!(mode, replay.mode.label(), "{}", path.display()),
                        Err(error) => assert!(mode == "BladeBall" || error.starts_with("Nobody"), "{}: {error}", path.display()),
                    }
                    mode
                }).collect::<Vec<_>>()
            })).collect();
            for mode in jobs.into_iter().flat_map(|job| job.join().unwrap()) {
                *seen.entry(mode).or_insert(0) += 1;
            }
        });
        println!("MODES {seen:?}");
    }

    #[test]
    fn mutators_are_read_from_what_they_did() {
        let mut rules = Rules::default();
        for (name, value) in [
            ("TAGame.CarComponent_Boost_TA:RechargeRate", Attribute::Float(0.1)),
            ("TAGame.CarComponent_Boost_TA:BoostModifier", Attribute::Float(2.0)),
            ("TAGame.Ball_TA:ReplicatedBallScale", Attribute::Float(1.5)),
            ("TAGame.Car_TA:MaxNumJumps", Attribute::Int(0)),
            ("TAGame.Car_TA:bUnlimitedJumps", Attribute::Boolean(true)),
        ] {
            rules.see(name, &value);
        }
        let count = "TAGame.CarComponent_Boost_TA:UnlimitedBoostRefCount";
        assert!(Rules::is_unlimited(count, &Attribute::Int(3)) && !Rules::is_unlimited(count, &Attribute::Int(0)));
        let n = rules.numbers();
        assert_eq!((n[2], n[5], n[7], n[12], n[13]), (0.1, 2.0, 1.5, 1.0, 1.0));
        assert_eq!((n[8], n[15]), (0.0, 0.0), "what the replay doesn't tell is left alone");
        assert_eq!(Rules::tag_of("Archetypes.Ball.CubeBall"), Some("Ball_CubeBall"));
        assert_eq!(Rules::tag_of("Archetypes.Ball.Ball_BeachBall"), Some("Ball_BeachBall"));
        assert_eq!(Rules::tag_of("Archetypes.Ball.Ball_Default"), None);
        assert_eq!(Rules::tag_of("Archetypes.Mutators.SubRules.ItemsModeSpikes"), Some("ItemsModeSpikes"));
        assert_eq!(Rules::tag_of("Archetypes.Mutators.SubRules.ItemsMode"), None, "Rumble's own");
    }

    /// Reads real replays: HEBNIX_REPLAYS is a folder, HEBNIX_REPLAY_LIMIT how many of its newest.
    #[test]
    #[ignore = "needs a folder of replays"]
    fn real_replays() {
        let folder = std::env::var("HEBNIX_REPLAYS").expect("HEBNIX_REPLAYS");
        let limit = std::env::var("HEBNIX_REPLAY_LIMIT").ok().and_then(|n| n.parse().ok()).unwrap_or(40);
        let mut files: Vec<_> = std::fs::read_dir(folder).unwrap().flatten().map(|e| e.path())
            .filter(|p| p.extension().is_some_and(|e| e == "replay")).collect();
        files.sort_by_key(|p| std::cmp::Reverse(std::fs::metadata(p).and_then(|m| m.modified()).ok()));
        let mut failed = 0;
        for path in files.iter().take(limit) {
            let replay = match read(path) {
                Ok(replay) => replay,
                Err(error) => {
                    // a few recordings are saved from the lobby, before anyone has a car
                    failed += usize::from(!error.starts_with("Nobody") && !error.contains("support this game mode"));
                    println!("FAILED {}: {error}", path.display());
                    continue;
                }
            };
            // how far a car is from where its own speed takes it, over a tenth of a second
            let (mut off, mut n, mut top, mut spin) = (0.0f64, 0u32, 0.0f32, 0.0f32);
            for player in &replay.players {
                for pair in player.samples.windows(4) {
                    if let (Some(a), Some(b)) = (pair[0], pair[3]) && !pair[..3].iter().any(|s| s.is_none_or(|s| s.cut)) {
                        let want: [f32; 3] = std::array::from_fn(|i| a.pose.at[i] + (a.pose.vel[i] + b.pose.vel[i]) * 0.05);
                        off += f64::from(distance(want, b.pose.at));
                        n += 1;
                        top = top.max(length(a.pose.vel));
                        spin = spin.max(length(a.pose.spin));
                    }
                }
            }
            let touches: Vec<_> = replay.players.iter().map(|p| p.touches.len()).collect();
            let json = replay.segment(30.0, 60.0);
            println!("{:?} {} {:.0}s teams {:?} goals {} off {:.1} top {:.0} spin {:.1} touches {:?} segment {} KB", replay.mode, replay.map,
                replay.duration, replay.players.iter().map(|p| p.team).collect::<Vec<_>>(), replay.goals.len(), off / f64::from(n.max(1)), top, spin, touches, json.len() / 1024);
            let parsed: Value = serde_json::from_str(&json).unwrap();
            let (_, count) = replay.frames(30.0, 60.0);
            assert_eq!(parsed["BallStates"].as_array().unwrap().len(), count);
            assert_eq!(parsed["CarStates"].as_array().unwrap().len(), count * replay.players.len());
            assert!(spin < 6.1, "cars turn at 5.5 radians a second at most");
            assert_eq!(parsed["Inputs"].as_array().unwrap().len(), count * (replay.players.len() + 1) + replay.players.len() * LOOK + RULES);
            println!("RULES {:?} {} {:?}", replay.mode, replay.game_tags(), Rules { tags: Vec::new(), ..replay.rules.clone() });
            assert_eq!(replay.rules.unlimited_boost, replay.mode == Mode::Heatseeker);
            assert_eq!(replay.rules.recharge > 0.0, replay.mode == Mode::Dropshot);
            assert!(replay.players.iter().all(|p| p.look.items[0] != 0), "every player has a car");
            assert_eq!(replay.seek.is_empty(), replay.mode != Mode::Heatseeker);
            // the ball goes for the other goal: orange is at the positive end
            let (mut right, mut all) = (0, 0);
            for (seek, ball) in replay.seek.iter().zip(&replay.ball) {
                if let Some((pose, false)) = ball && seek.team >= 0 && pose.vel[1].abs() > 1500.0 {
                    all += 1;
                    right += u32::from((pose.vel[1] > 0.0) == (seek.team == 0));
                }
            }
            assert!(all == 0 || f64::from(right) / f64::from(all) > 0.9, "{right} of {all}");
        }
        assert_eq!(failed, 0);
    }
}