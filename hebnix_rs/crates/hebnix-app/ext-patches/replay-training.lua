-- Replay training: bots drive a piece of a replay in offline freeplay, and the player takes one
-- of them over, scrubs, or watches. Hebnix parses the replay and writes the files; everything
-- that has to happen on the game's own clock happens here.
--
-- Files, in TAGame\:
--   HbxReplay.txt         the controls, JSON for InputRecorder_TA.Inputs (see CONTROL below)
--   HbxReplayData.txt     the segment, JSON for a whole InputRecorder_TA: BallStates[frame],
--                         CarStates[frame * cars + car], Inputs[frame * cars + car], and after
--                         those one entry in Inputs a frame for the ball, then LOOK entries a
--                         player with their car, then RULES.entries with the match's mutators
--   HbxReplayName<i>.txt  player i's name
--
-- In a segment's Inputs, bButtonMash: the car exists, DodgeForward: when that player next
-- touches the ball (seconds), DodgeRight: boost (0..1), bJumped: the flip is used up. For the
-- ball bButtonMash: there is one, and in Heatseeker Throttle: the team that hit it last (-1
-- none), Steer: its speed. For both, bGrab: a cut, don't blend into the next frame.
--
-- A player's look is 28 numbers, seven an entry in the order of NUMBERS: a product id for each of
-- SLOTS (0 none), a paint id for each (0 none), 1 if colours follow, primary and accent colour.
--
-- Freeplay's mutator spawns one RTObjectBase_TA (an unused debug actor with a script Tick) that
-- owns a chain of InputRecorder_TA, used only as storage: Owner = STATE, its Owner = CONTROL,
-- its Owner = SEGMENT, its Owner = the game event. Never set a recorder's bRecording or
-- bPlaying: its native tick then crashes. The work is in an unused debug function whose locals
-- have the right types. Nothing runs on a client, or before Hebnix has written the controls
-- while the match runs, so a file left behind starts nothing.
local HOST = "PlayerControllerBase_TA.DebugMode.QueryCrosshair"
local END = "\x04\x0b\x4c" -- return; Nothing; EndOfScript
local PHYSICS_RATE = 120
local SCRUB_SPEED = 5 -- seconds of replay a second at full steer
local HOLD = 0.8 -- seconds a restarted segment waits before driving input starts it
local TIMEOUT = 8 -- seconds without a word from Hebnix before the session ends

local LOOK = 4
-- what this patch reads and writes; Hebnix asks for an update when it isn't its own
local VERSION = 3

local function u16(n) return string.pack("<H", n) end

-- An expression is { build = function(target) -> piece, ctx = goes through an object }.
-- The outermost use of a context starts with 5e, as in the game's own code.
local function node(build, ctx) return { build = build, ctx = ctx } end
local function raw(x, target)
  if type(x) == "table" then return x.build(target) end
  return x
end
local function V(x, target)
  if type(x) == "table" and x.ctx then return E("\x5e", x.build(target)) end
  return E(raw(x, target))
end
local function join(list) local out = E("") for _, x in ipairs(list) do out = E(out, V(x)) end return out end

local function int(n) return E("\x1d", string.pack("<i", n)) end
local function num(f) return E("\x1e", string.pack("<f", f)) end
local function text(s) return E("\x1f", s, "\x00") end
local function class(path) return E("\x20", ref(path)) end
local function name_const(s) return E("\x21", name(s)) end
local NONE, TRUE, FALSE, DEFAULT = "\x2a", "\x27", "\x28", "\x48"

local function op(code) return function(a, b) return E(string.char(code), V(a), b and V(b) or "", "\x16") end end
local NOT = op(0x81)
local iadd, isub, imul, ilt, igt, ieq, ine = op(0x92), op(0x93), op(0x90), op(0x96), op(0x97), op(0x9a), op(0x9b)
local fmul, fdiv, fadd, fsub = op(0xab), op(0xac), op(0xae), op(0xaf)
local flt, fgt, fge, feq, fne = op(0xb0), op(0xb1), op(0xb3), op(0xb4), op(0xb5)
local fmin, fmax, imax = op(0xf4), op(0xf5), op(0xfa)
local abs = op(0xba)
local concat, sne = op(0xf8), op(0xc0)
local is, isnt = op(0xcf), op(0xce)
local vadd, vsub, vmulf, neq = op(0xd7), op(0xd8), op(0xd4), op(0xfe)
local function either(a, b) b = V(b) return E("\x84", V(a), "\x18", u16(mem(b) + 1), b, "\x16") end
local function cast(kind) return function(x) return E("\x38", string.char(kind), V(x)) end end
local to_int, to_float, int_to_byte, byte_to_int = cast(0x44), cast(0x3f), cast(0x3d), cast(0x3a)
local int_str, float_str, bool_str, name_str = cast(0x53), cast(0x55), cast(0x54), cast(0x57)

-- object.member
local function member(obj, m, ret)
  return node(function()
    return E("\x19\x00", raw(obj), u16(mem(m)), ret or NULL, "\x00", m)
  end, true)
end
local function get(obj, path) local r = ref(path) return member(obj, E("\x01", r), r) end
local function get_bool(obj, path) local r = ref(path) return member(obj, E("\x2d\x01", r), r) end
local function mine(path) return E("\x01", ref(path)) end
local function fn(path, ...) return E("\x1c", ref(path), join({ ... }), "\x16") end
local function virtual(what, ...) return E("\x1b", name(what), join({ ... }), "\x16") end
local function call(obj, path, ...) return member(obj, fn(path, ...)) end
local function ask(obj, path, ...) return member(obj, fn(path, ...), ref(path .. ".ReturnValue")) end
local function send(obj, what, ...) return member(obj, virtual(what, ...)) end
local function as(path, x) return node(function() return E("\x2e", ref(path), V(x)) end) end
local function item(array, index)
  return node(function() return E("\x57\x00\x00", V(index), raw(array)) end, array.ctx)
end
local function count(array) return node(function() return E("\x57\x01", raw(array)) end, array.ctx) end
-- `owner` is the struct that declares the field, when `struct` only inherits it
local function field(base, struct, what, owner)
  return node(function(target)
    return E("\x35", ref((owner or struct) .. "." .. what), ref(struct), "\x00", target and "\x01" or "\x00", raw(base, target))
  end, base.ctx)
end
local function flag(base, struct, what)
  local f = field(base, struct, what)
  return node(function(target) return E("\x2d", f.build(target)) end, f.ctx)
end
local function static(path, m, ret)
  return E("\x5e\x12\x00", class(path), u16(mem(m)), ret or NULL, "\x00", m)
end
-- a class default, as a variable
local function default(class_path, prop)
  local r = ref(class_path .. "." .. prop)
  local m = E("\x02", r)
  return E("\x12\x00", class(class_path), u16(mem(m)), r, "\x00", m)
end

local function let(dst, src) return { "stmt", E("\x0f", V(dst, true), V(src)) } end
local function set(dst, value) return { "stmt", E("\x14", V(dst, true), V(value)) } end
local function run(x) return { "stmt", V(x) } end
local label_count = 0
local function fresh() label_count = label_count + 1 return "L" .. label_count end
-- `if` every condition holds then `body` else `other`. A condition is an expression.
local function when(conditions, body, other)
  local no, done, out = fresh(), fresh(), {}
  for _, c in ipairs(conditions) do out[#out + 1] = { "jn", no, V(c) } end
  out[#out + 1] = body
  if other then out[#out + 1] = { "j", done } end
  out[#out + 1] = { "lbl", no }
  if other then out[#out + 1] = other end
  out[#out + 1] = { "lbl", done }
  return out
end
-- `assemble`, where a jump may take an expression as its condition
local function build(list, base)
  local function plain(x)
    if type(x) ~= "table" then return x end
    if x[1] == "jn" then return { "jn", x[2], V(x[3]) } end
    local out = {}
    for n, entry in ipairs(x) do out[n] = plain(entry) end
    return out
  end
  return assemble(plain(list), base)
end
local function goto_(label) return { "j", label } end
local function label(l) return { "lbl", l } end

-- ---- types ----
local RB, INPUTS = "ProjectX._Types_X.ReplicatedRBState", "_Types_TA.VehicleInputs"
local VECTOR, ROTATOR, PROXY, QUAT = "Core.Object.Vector", "Core.Object.Rotator", "_AITypes_TA.AIProxyData", "Core.Object.Quat"

-- ---- locals of the host function ----
local function l(what) return node(function() return E("\x2b", ref(HOST .. "." .. what)) end) end
local event, pc, bot = l("SelfActor"), l("Target"), l("DebugAIController")
local STATE, CONTROL = field(l("SelfData"), PROXY, "Actor"), field(l("SelfData"), PROXY, "Vehicle")
local SEGMENT, ball = field(l("TargetData"), PROXY, "Actor"), field(l("TargetData"), PROXY, "Vehicle")
local alpha, dt = field(l("SelfData"), PROXY, "Radius"), field(l("SelfData"), PROXY, "Bounce")
local number = l("ImpactTime")
local i, frame, index = field(l("Angle"), ROTATOR, "Pitch"), field(l("Angle"), ROTATOR, "Yaw"), field(l("Angle"), ROTATOR, "Roll")
local next_index = field(field(l("SelfData"), PROXY, "Rotation"), ROTATOR, "Pitch")
local steps = field(field(l("SelfData"), PROXY, "Rotation"), ROTATOR, "Yaw")
local cars = field(field(l("SelfData"), PROXY, "Rotation"), ROTATOR, "Roll")
local began = field(field(l("TargetData"), PROXY, "Rotation"), ROTATOR, "Pitch")

-- two strings nothing else uses, as class defaults
local TEXT, LAST_TEXT = default("SeqAct_ConcatenateStrings_TA", "StringResult"), default("SeqAct_GetFTEState_TA", "CheckpointName")

-- ---- what the recorders hold ----
local function car_states(r) return get(r, "InputRecorder_TA.CarStates") end
local function ball_states(r) return get(r, "InputRecorder_TA.BallStates") end
local function inputs(r) return get(r, "InputRecorder_TA.Inputs") end
local function state(slot, vector, axis) return field(field(item(car_states(STATE), int(slot)), RB, vector), vector == "Quaternion" and QUAT or VECTOR, axis) end
local function state_flag(what) return flag(item(inputs(STATE), int(0)), INPUTS, what) end

local time, last_step = get(STATE, "InputRecorder_TA.MaxRecordTime"), get(STATE, "InputRecorder_TA.InputIndex")
local seen_seek, seen_session, seen_roster = state(0, "Location", "X"), state(0, "Location", "Y"), state(0, "Location", "Z")
local taken, hold, report = state(0, "LinearVelocity", "X"), state(0, "LinearVelocity", "Y"), state(0, "LinearVelocity", "Z")
local touch_base, no_ball, settle = state(0, "AngularVelocity", "X"), state(0, "AngularVelocity", "Y"), state(0, "AngularVelocity", "Z")
local seen_watch, silence, retry = state(1, "Location", "X"), state(1, "Location", "Y"), state(1, "Location", "Z")
local poll, seen_pause, release = state(1, "LinearVelocity", "X"), state(1, "LinearVelocity", "Y"), state(1, "LinearVelocity", "Z")
local paused, live = state_flag("bHandbrake"), state_flag("bJump")
local running, armed = state_flag("bActivateBoost"), state_flag("bJumped")
local pose = item(ball_states(STATE), int(0))

-- CONTROL: Inputs[0] and [1] are Hebnix's settings, then one entry a player (Throttle: team),
-- then an empty entry, the input of a car that is held still.
local function control(slot, what) return field(item(inputs(CONTROL), int(slot)), INPUTS, what) end
local function control_flag(slot, what) return flag(item(inputs(CONTROL), int(slot)), INPUTS, what) end
local want_seek, want_session, want_roster = control(0, "Throttle"), control(0, "Steer"), control(0, "Pitch")
local want_taken, seek_time = control(0, "Yaw"), control(0, "Roll")
local loop_start, loop_end = control(0, "DodgeForward"), control(0, "DodgeRight")
local want_active, want_paused = control_flag(0, "bHandbrake"), control_flag(0, "bJump")
local car_count, frame_count, rate = control(1, "Throttle"), control(1, "Steer"), control(1, "Pitch")
local want_pause, want_watch = control(1, "Yaw"), control(1, "Roll")
local function team_of(player) return to_int(field(item(inputs(CONTROL), iadd(int(2), player)), INPUTS, "Throttle")) end
local still = item(inputs(CONTROL), iadd(int(2), cars))

local function sample(what) return field(item(inputs(SEGMENT), index), INPUTS, what) end
local function sample_flag(what, at) return flag(item(inputs(SEGMENT), at or index), INPUTS, what) end
local ball_entry = iadd(imul(to_int(frame_count), cars), frame)

-- ---- the match ----
local players = get(event, "GameEvent_TA.Players")
local balls = get(event, "GameEvent_Soccar_TA.GameBalls")
local my_pri = get(pc, "PlayerController_TA.PRI")
local my_pawn = get(pc, "Engine.Controller.Pawn")
local my_car = as("Car_TA", my_pawn)
local bot_pawn = get(bot, "Engine.Controller.Pawn")
local bot_car = as("Car_TA", bot_pawn)
local function ai_at(slot) return as("AIController_TA", item(players, slot)) end
local function pri_of(controller) return as("PRI_TA", get(controller, "Engine.Controller.PlayerReplicationInfo")) end
local function boost_of(car) return get(car, "Vehicle_TA.BoostComponent") end
local function my_input(what) return field(get(my_car, "Vehicle_TA.Input"), INPUTS, what) end
local function my_flag(what) return flag(get(my_car, "Vehicle_TA.Input"), INPUTS, what) end
local function in_state(what)
  return neq(member(event, E("\x71\x1c\x16"), ref("Core.Object.GetStateName.ReturnValue")), name_const(what))
end
-- a scored ball, or a car on its first frame, has no physics: setting its rigid body crashes
local function has_body(actor)
  return ine(byte_to_int(get(actor, "Engine.Actor.Physics")), byte_to_int("\x24\x00"))
end
local exporter = as("MatchStatsExporter_TA", E("\x1c", ref("Core.Object.FindObject"),
  text("Transient.MatchStatsExporter_TA_0"), class("MatchStatsExporter_TA"), "\x16"))

local function load_file(path)
  return { "stmt", static("Core.FileSystem", E("\x1b", name("LoadFileToString"), V(path), TEXT, "\x16")) }
end
local function decode_into(object)
  return { "stmt", static("ProjectX.JSONSerializer_X", fn("ProjectX.JSONSerializer_X.DecodeObject", object, TEXT)) }
end
local function player_name(slot) return concat(concat(text("..\\..\\TAGame\\HbxReplayName"), int_str(slot)), text(".txt")) end
local function goals(on) return run(call(event, "GameEvent_Soccar_TA.SetGoalsEnabled", on)) end

-- Put `actor` where `list` says it is at `index`, blended into `next_index` by `alpha` unless
-- the replay cuts there.
local function drive(actor, list, cut)
  local function part(what, target) return field(pose, RB, what) end
  local function next_part(what) return field(item(list, next_index), RB, what) end
  local function blend(what) return let(part(what), vadd(part(what), vmulf(vsub(next_part(what), part(what)), alpha))) end
  local function stop(what)
    return { let(field(part(what), VECTOR, "X"), num(0)), let(field(part(what), VECTOR, "Y"), num(0)), let(field(part(what), VECTOR, "Z"), num(0)) }
  end
  return {
    let(pose, item(list, index)),
    when({ fgt(alpha, num(0)), NOT(cut) }, {
      blend("Location"), blend("LinearVelocity"), blend("AngularVelocity"),
      let(part("Quaternion"), E("\x1c", ref("Core.Object.QuatSlerp"), V(part("Quaternion")), V(next_part("Quaternion")), V(alpha), TRUE, "\x16")),
    }),
    when({ paused }, { stop("LinearVelocity"), stop("AngularVelocity") }),
    run(call(actor, "RBActor_TA.SetPhysicsState", pose)),
  }
end

local function remove_pawn(controller) return when({ isnt(get(controller, "Engine.Controller.Pawn"), NONE) }, { run(ask(get(controller, "Engine.Controller.Pawn"), "Engine.Actor.Destroy")) }) end
local function restart_player(controller) return run(member(event, virtual("RestartPlayer", controller), ref("GameEvent_TA.RestartPlayer.ReturnValue"))) end

-- Every bot out, last first. Its car goes before it, or the controller blows it up.
local function remove_bots()
  local again, stop = fresh(), fresh()
  return {
    let(i, isub(count(players), int(1))),
    label(again),
    { "jn", stop, igt(i, int(0)) },
    let(bot, ai_at(i)),
    when({ isnt(bot, NONE) }, { remove_pawn(bot), run(ask(bot, "Engine.Actor.Destroy")) }),
    let(i, isub(i, int(1))),
    goto_(again),
    label(stop),
    let(bot, NONE),
  }
end

local function join_team(team)
  return {
    remove_pawn(pc),
    run(call(event, "GameEvent_Team_TA.SetPlayerTeam", pc, team)),
    restart_player(pc),
    run(call(my_pri, "PRI_TA.SetPawnType", "\x24\x00")),
  }
end

-- Back to the start of the segment. While playing, it waits there for driving input.
local function restart()
  return {
    let(time, loop_start), set(live, FALSE), let(settle, num(0.5)),
    when({ fge(taken, num(0)) }, { set(paused, TRUE), let(hold, num(HOLD)) }),
    goals(FALSE),
    run(send(event, "ResetPickups")),
  }
end

local function send_report()
  local function pair(key, value) return concat(text(key), value) end
  local parts = {
    pair('{"Event":"HebnixReplayTraining","Data":{"version":' .. VERSION .. ',"time":', float_str(time)), pair(',"paused":"', bool_str(paused)),
    pair('","live":"', bool_str(live)), pair('","running":"', bool_str(running)), pair('","player":', float_str(taken)),
    pair(',"session":', float_str(seen_session)), pair(',"seek":', float_str(seen_seek)),
    pair(',"bots":', int_str(isub(count(players), int(1)))),
    pair(',"loaded":', int_str(count(car_states(SEGMENT)))), pair(',"balls":', int_str(count(ball_states(SEGMENT)))),
    pair(',"state":"', name_str(member(event, E("\x71\x1c\x16"), ref("Core.Object.GetStateName.ReturnValue")))), text('"}}'),
  }
  local whole = parts[1]
  for n = 2, #parts do whole = concat(whole, parts[n]) end
  -- the send reads its argument through the variable's address, so it needs a variable
  return { let(TEXT, whole), run(call(exporter, "MatchStatsExporter_TA.SendDataToSockets", TEXT)), let(TEXT, text("")) }
end

-- Player `i`'s car from the replay for `bot`, whose car is out of the game meanwhile: a car
-- takes its look when it spawns. The game loads the products as it does for anyone online.
local function dress()
  -- product slots by index, as SLOTS in Hebnix's replay.rs
  local SLOTS = { 0, 1, 2, 3, 4, 5, 7, 12, 13, 14, 15 }
  local NUMBERS = { "Throttle", "Steer", "Pitch", "Yaw", "Roll", "DodgeForward", "DodgeRight" }
  -- an element of a fixed array, `var int Things[2]`
  local function slot_of(array, index)
    return node(function() return E("\x1a", V(index), raw(array)) end, array.ctx)
  end
  local LOADOUT, CLIENT = "_Types_TA.LoadoutData", "_Types_TA.ClientLoadoutData"
  local PAINT, COLOUR = "_Types_TA.LoadoutTeamPaint", "_Types_TA.LoadoutTeamColor"
  local pri = pri_of(bot)
  local first = iadd(imul(to_int(frame_count), iadd(cars, int(1))), imul(i, int(LOOK)))
  -- worked out once, in a local every later user sets anew: a function has 64 KiB at most
  local function look(n) return field(item(inputs(SEGMENT), iadd(index, int(n // 7))), INPUTS, NUMBERS[n % 7 + 1]) end
  local out = { remove_pawn(bot), let(index, first) }
  local function add(x) out[#out + 1] = x end
  for team = 0, 1 do
    local loadout = slot_of(get(pri, "PRI_TA.FullLoadouts"), int(team))
    local products = field(loadout, LOADOUT, "Products", CLIENT)
    local painted = field(slot_of(get(pri, "PRI_TA.FullLoadoutAttributes"), int(team)), "_Types_TA.LoadoutAttributesArray", "Products")
    local colours = field(loadout, LOADOUT, "TeamPaint")
    add(when({ ilt(count(products), int(16)) }, { let(count(products), int(16)) }))
    add(let(count(painted), int(0)))
    add(let(count(painted), int(16)))
    for n, slot in ipairs(SLOTS) do
      add(let(item(products, int(slot)), to_int(look(n - 1))))
      local attributes = field(item(painted, int(slot)), "_Types_TA.ProductAttributesArray", "Attributes")
      add(when({ fgt(look(#SLOTS + n - 1), num(0)) }, {
        let(count(attributes), int(1)),
        let(item(attributes, int(0)), static("ProductAttribute_Painted_TA",
          fn("ProductAttribute_Painted_TA.CreateInstance", to_int(look(#SLOTS + n - 1))), ref("ProductAttribute_Painted_TA.CreateInstance.ReturnValue"))),
      }))
    end
    add(when({ fgt(look(22), num(0)) }, {
      let(field(colours, PAINT, "TeamColorID", COLOUR), int_to_byte(to_int(look(23)))),
      let(field(colours, PAINT, "CustomColorID", COLOUR), int_to_byte(to_int(look(24)))),
    }))
  end
  add(run(call(pri, "PRI_TA.SetLoadouts", get(pri, "PRI_TA.FullLoadouts"), get(pri, "PRI_TA.FullLoadoutAttributes"))))
  add(let(settle, num(0.5))) -- the car comes back at once
  return out
end

-- The replay's mutators. Freeplay gives every car the boost picked in the player's own training
-- settings, so what the replay had is set over it. The numbers are in the order of
-- Rules::numbers in Hebnix's replay.rs; where 0 isn't a value of its own it means "leave it".
local RULES = { entries = 3 }
-- run before any of the others: they find the numbers through next_index, which whoever moves a
-- car or the ball sets anew
function RULES.find() return let(next_index, isub(count(inputs(SEGMENT)), int(RULES.entries))) end
function RULES.get(n)
  local NUMBERS = { "Throttle", "Steer", "Pitch", "Yaw", "Roll", "DodgeForward", "DodgeRight" }
  local entry = n < 7 and next_index or iadd(next_index, int(n // 7))
  return field(item(inputs(SEGMENT), entry), INPUTS, NUMBERS[n % 7 + 1])
end
-- boost and jumps of a car; plain values, so cheap enough for every frame
function RULES.boost(car)
  local rule, BOOST = RULES.get, "CarComponent_Boost_TA."
  local boost = boost_of(car)
  return {
    let(get(boost, BOOST .. "UnlimitedBoostRefCount"), to_int(rule(0))),
    set(get_bool(boost, BOOST .. "bNoBoost"), fgt(rule(1), num(0))),
    let(get(boost, BOOST .. "RechargeRate"), rule(2)), let(get(boost, BOOST .. "RechargeDelay"), rule(3)),
    set(get_bool(boost, BOOST .. "bRechargeGroundOnly"), fgt(rule(4), num(0))),
    when({ fgt(rule(5), num(0)) }, { let(get(boost, BOOST .. "BoostModifier"), rule(5)) }),
    when({ fgt(rule(6), num(0)) }, { let(get(boost, BOOST .. "BoostRestriction"), int_to_byte(to_int(rule(6)))) }),
    when({ fgt(rule(12), num(0)) }, { let(get(car, "Car_TA.MaxNumJumps"), isub(to_int(rule(12)), int(1))) }),
    when({ fgt(rule(13), num(0)) }, { set(get_bool(car, "Car_TA.bUnlimitedJumps"), TRUE) }),
    when({ fgt(rule(14), num(0)) }, { set(get_bool(car, "Car_TA.bUnlimitedTimeForDodge"), TRUE) }),
  }
end
-- a size or speed, through the game's own setter, once: it builds the physics anew
function RULES.once(object, n, value, setter)
  return when({ fgt(RULES.get(n), num(0)), fne(get(object, value), RULES.get(n)) }, { run(call(object, setter, RULES.get(n))) })
end
function RULES.body(car)
  return {
    RULES.once(car, 15, "Car_TA.ReplicatedCarScale", "Car_TA.SetCarScale"),
    RULES.once(car, 16, "Car_TA.ReplicatedCarMaxLinearSpeedScale", "Car_TA.SetCarMaxLinearSpeedScale"),
  }
end
function RULES.ball()
  return {
    RULES.once(ball, 7, "Ball_TA.ReplicatedBallScale", "Ball_TA.SetBallScale"),
    RULES.once(ball, 8, "Ball_TA.ReplicatedWorldBounceScale", "Ball_TA.SetWorldBounceScale"),
    RULES.once(ball, 9, "Ball_TA.ReplicatedAddedCarBounceScale", "Ball_TA.SetCarBounceScale"),
    RULES.once(ball, 10, "Ball_TA.ReplicatedBallGravityScale", "Ball_TA.SetBallGravityScale"),
    RULES.once(ball, 11, "Ball_TA.ReplicatedBallMaxLinearSpeedScale", "Ball_TA.SetBallMaxLinearSpeedScale"),
  }
end

-- the bot freeplay itself adds in Rumble; the same way to get its car
local bot_asset
do
  local code = bytes(old_script("Mutator_Freeplay_TA.SpawnDummyBot"))
  local from = assert(code:find("\x5e\x19\x00\x12\x00\x20", 1, true), "SpawnDummyBot changed in this RL version") - 5
  local to = assert(code:find("\x16\x5e\x19\x00\x01", from, true), "SpawnDummyBot changed in this RL version")
  assert(code:byte(from) == 0x2e, "SpawnDummyBot changed in this RL version")
  bot_asset = piece(code:sub(from, to), 6)
end

local function main()
  local function owner_of(x) return as("InputRecorder_TA", get(x, "Engine.Actor.Owner")) end
  local delta = get(mine("Engine.Actor.WorldInfo"), "Engine.WorldInfo.DeltaSeconds")
  local next_bot, bots_done = "next_bot", "bots_done"
  local god_ball = as("Ball_God_TA", ball)
  return {
    let(STATE, as("InputRecorder_TA", mine("Engine.Actor.Owner"))),
    let(CONTROL, owner_of(STATE)), let(SEGMENT, owner_of(CONTROL)),
    let(event, as("GameEvent_Soccar_TA", get(SEGMENT, "Engine.Actor.Owner"))),
    { "jn", "end", isnt(event, NONE) },
    let(pc, ask(event, "GameEvent_TA.GetLocalPrimaryPlayer")),
    { "jn", "end", isnt(pc, NONE) },
    { "jn", "end", isnt(my_pri, NONE) },
    let(dt, delta),
    when({ ieq(count(car_states(STATE)), int(0)) }, {
      let(count(car_states(STATE)), int(2)), let(count(ball_states(STATE)), int(1)), let(count(inputs(STATE)), int(1)),
      let(taken, num(-9)), let(seen_watch, num(-9)), let(time, num(0)), let(LAST_TEXT, text("")),
    }),

    -- What Hebnix wants. The first text is only remembered: it may be left from another match.
    let(poll, fsub(poll, dt)), let(silence, fadd(silence, dt)),
    when({ flt(poll, num(0)) }, {
      let(poll, num(0.03)), let(TEXT, text("")),
      load_file(text("..\\..\\TAGame\\HbxReplay.txt")),
      when({ sne(TEXT, LAST_TEXT) }, {
        let(LAST_TEXT, TEXT),
        when({ armed }, { let(silence, num(0)), decode_into(CONTROL) }),
        set(armed, TRUE),
      }),
      let(TEXT, text("")),
    }),

    let(report, fsub(report, dt)),
    { "jn", "idle", igt(count(inputs(CONTROL)), int(2)) },
    { "jn", "idle", want_active },
    { "jn", "idle", flt(silence, num(TIMEOUT)) },
    set(running, TRUE),
    let(cars, to_int(car_count)),
    when({ flt(report, num(0)) }, { let(report, num(0.05)), send_report() }),

    -- A new segment. Its numbers only count once all of it is there.
    when({ fne(want_session, seen_session) }, {
      let(seen_session, want_session),
      let(count(car_states(SEGMENT)), int(0)), let(count(ball_states(SEGMENT)), int(0)), let(count(inputs(SEGMENT)), int(0)),
      load_file(text("..\\..\\TAGame\\HbxReplayData.txt")),
      decode_into(SEGMENT), let(TEXT, text("")),
    }),
    { "jn", "end", ieq(count(car_states(SEGMENT)), imul(to_int(frame_count), cars)) },
    { "jn", "end", ieq(count(inputs(SEGMENT)), iadd(imul(to_int(frame_count), iadd(cars, int(1))), iadd(imul(cars, int(LOOK)), int(RULES.entries)))) },
    { "jn", "end", ieq(count(ball_states(SEGMENT)), to_int(frame_count)) },
    { "jn", "end", igt(count(ball_states(SEGMENT)), int(1)) },

    -- The replay's players, one bot a frame. Players[0] is you, Players[n + 1] is player n.
    when({ fne(want_roster, seen_roster) }, { let(seen_roster, want_roster), remove_bots() }),
    when({ ilt(isub(count(players), int(1)), cars) }, {
      let(i, isub(count(players), int(1))),
      let(bot, ask(event, "GameEvent_TA.SpawnBotController")),
      when({ isnt(bot, NONE) }, {
        let(get(bot, "AIController_TA.ForcedTeam"), int_to_byte(team_of(i))),
        run(call(event, "GameEvent_TA.AddBot", bot, bot_asset)),
        run(call(bot, "AIController_TA.DoNothing")),
        let(TEXT, text("")), load_file(player_name(i)),
        run(send(pri_of(bot), "SetPlayerName", TEXT)), let(TEXT, text("")),
        dress(),
      }),
      let(bot, NONE),
    }),

    -- Who you are: a player (on that player's team) or, below 0, a spectator.
    when({ fne(want_taken, taken) }, {
      let(taken, want_taken),
      when({ flt(taken, num(0)) }, {
        when({ ine(byte_to_int(get(my_pri, "PRI_TA.PawnType")), int(1)) }, { remove_pawn(pc), run(call(my_pri, "PRI_TA.Spectate")) }),
        let(seen_watch, num(-9)),
      }, {
        when({ either(ine(byte_to_int(get(my_pri, "PRI_TA.PawnType")), int(0)),
          isnt(get(my_pri, "Engine.PlayerReplicationInfo.Team"), item(get(event, "GameEvent_Team_TA.Teams"), team_of(to_int(taken))))) },
          { join_team(team_of(to_int(taken))) }),
        set(paused, TRUE), set(live, FALSE), let(hold, num(0.3)), goals(FALSE),
      }),
      let(settle, num(0.5)),
    }),

    -- Freeplay waits for driving input before a round; go straight on. After a goal the game
    -- plays its explosion and comes back here.
    when({ in_state("Countdown") }, { run(call(event, "GameEvent_TA.StartEvent")), restart() }),
    { "jn", "end", in_state("Active") },

    when({ fne(want_seek, seen_seek) }, {
      let(seen_seek, want_seek), let(time, seek_time), set(paused, want_paused), set(live, FALSE),
      let(settle, num(0.5)), let(hold, num(0)), goals(FALSE), let(began, int(1)), let(seen_pause, want_pause),
    }),
    when({ fne(want_pause, seen_pause) }, {
      let(seen_pause, want_pause), set(paused, want_paused), let(began, int(1)),
      -- pausing puts everyone, you too, back on the replay
      when({ paused }, { set(live, FALSE), goals(FALSE), let(hold, num(0)) }),
    }),

    -- Held still as a player: steering scrubs, driving carries on from there.
    let(settle, fsub(settle, dt)), let(retry, fsub(retry, dt)),
    when({ paused, fge(taken, num(0)), isnt(my_car, NONE) }, {
      let(hold, fsub(hold, dt)),
      when({ flt(hold, num(0)) }, {
        when({ either(either(fne(my_input("Throttle"), num(0)), my_flag("bJump")), my_flag("bActivateBoost")) }, {
          set(paused, FALSE), let(began, int(1)),
        }, {
          when({ fgt(abs(my_input("Steer")), num(0.15)) }, {
            let(time, fadd(time, fmul(fmul(my_input("Steer"), abs(my_input("Steer"))), fmul(dt, num(SCRUB_SPEED))))),
            let(settle, num(0.2)),
          }),
        }),
      }),
    }),

    -- The clock counts physics steps, so cars never stutter against the simulation.
    let(ball, NONE),
    when({ igt(count(balls), int(0)) }, { let(ball, item(balls, int(0))) }),
    when({ isnt(ball, NONE), has_body(ball) }, {
      let(no_ball, num(0)),
      let(steps, isub(ask(ball, "RBActor_TA.GetPhysicsFrame"), last_step)),
      let(last_step, ask(ball, "RBActor_TA.GetPhysicsFrame")),
      when({ NOT(paused), igt(steps, int(0)), ilt(steps, int(60)) }, {
        let(time, fadd(time, fdiv(to_float(steps), num(PHYSICS_RATE)))),
      }),
    }, {
      let(ball, NONE), let(no_ball, fadd(no_ball, dt)),
      when({ fgt(no_ball, num(1.5)) }, { let(no_ball, num(0)), run(send(event, "ResetBalls")) }),
    }),
    when({ NOT(paused), fge(time, loop_end) }, { restart(), let(began, int(1)) }),
    let(time, fmax(loop_start, fmin(time, loop_end))),

    -- time -> frame and how far into the next one
    let(number, fmul(time, rate)),
    let(frame, to_int(number)),
    when({ igt(frame, isub(to_int(frame_count), int(2))) }, { let(frame, isub(to_int(frame_count), int(2))) }),
    let(alpha, fmin(fsub(number, to_float(frame)), num(1))),

    -- Your car: on the replay while held still, yours from then on.
    when({ fge(taken, num(0)) }, {
      let(index, iadd(imul(frame, cars), to_int(taken))), let(next_index, iadd(index, cars)),
      when({ is(my_car, NONE) }, {
        when({ flt(retry, num(0)) }, { let(retry, num(0.5)), restart_player(pc) }),
      }, {
        when({ isnt(boost_of(my_car), NONE), has_body(my_car), either(paused, igt(began, int(0))) }, {
          drive(my_car, car_states(SEGMENT), sample_flag("bGrab")),
          run(call(boost_of(my_car), "CarComponent_Boost_TA.SetBoostAmount", sample("DodgeRight"))),
          set(get_bool(my_car, "Vehicle_TA.bJumped"), sample_flag("bJumped")),
          set(get_bool(my_car, "Vehicle_TA.bDoubleJumped"), sample_flag("bJumped")),
          let(touch_base, to_float(get(my_car, "Vehicle_TA.LastBallTouchFrame"))),
          let(release, sample("DodgeForward")),
        }),
        -- Rumble's items hand out boost of their own while you drive; else the rules hold, also
        -- for a car that came back after a demolition
        when({ isnt(boost_of(my_car), NONE), has_body(my_car) }, {
          RULES.find(),
          when({ either(either(paused, igt(began, int(0))), feq(RULES.get(17), num(0))) }, { RULES.boost(my_car) }),
          RULES.body(my_car),
        }),
      }),
    }),

    -- The ball: on the replay until you touch it, or the player you replace would have.
    when({ isnt(ball, NONE), NOT(live) }, {
      when({ NOT(paused), fge(taken, num(0)), isnt(my_car, NONE),
        either(fgt(to_float(get(my_car, "Vehicle_TA.LastBallTouchFrame")), touch_base), fge(time, release)) }, {
        set(live, TRUE), goals(TRUE),
      }, {
        let(index, frame), let(next_index, iadd(frame, int(1))),
        when({ sample_flag("bButtonMash", ball_entry) }, {
          drive(as("RBActor_TA", ball), ball_states(SEGMENT), sample_flag("bGrab", ball_entry)),
          -- Heatseeker: the goal it goes for and how fast, so it carries on from here by itself
          when({ isnt(god_ball, NONE) }, {
            let(number, field(item(inputs(SEGMENT), ball_entry), INPUTS, "Throttle")),
            when({ fge(number, num(0)) }, { run(call(ball, "Ball_TA.SetHitTeamNum", int_to_byte(to_int(number)))) },
              { run(call(ball, "Ball_TA.SetHitTeamNum", default("Ball_TA", "HitTeamNum"))) }),
            let(number, field(item(inputs(SEGMENT), ball_entry), INPUTS, "Steer")),
            when({ fne(get(god_ball, "Ball_God_TA.TargetSpeed"), number) }, {
              let(get(god_ball, "Ball_God_TA.TargetSpeed"), number), run(call(god_ball, "Ball_God_TA.OnTargetSpeedChanged")),
            }),
          }),
        }),
      }),
    }),

    when({ isnt(ball, NONE) }, { RULES.find(), RULES.ball() }),

    -- Everyone else.
    let(i, int(0)),
    label("bot"),
    { "jn", bots_done, ilt(i, cars) },
    { "jn", bots_done, ilt(iadd(i, int(1)), count(players)) },
    let(bot, ai_at(iadd(i, int(1)))),
    { "jn", next_bot, isnt(bot, NONE) },
    let(index, iadd(imul(frame, cars), i)), let(next_index, iadd(index, cars)),
    when({ sample_flag("bButtonMash"), ine(i, to_int(taken)) }, {
      when({ is(bot_car, NONE) }, {
        -- Demolished by you: the game brings it back as in a match. Otherwise the replay says
        -- it is here, so it comes back now.
        when({ either(either(paused, fgt(settle, num(0))), NOT(sample_flag("bButtonMash", imax(isub(index, cars), i)))) }, { restart_player(bot) }),
      }, {
        when({ isnt(boost_of(bot_car), NONE), has_body(bot_car) }, {
          drive(bot_car, car_states(SEGMENT), sample_flag("bGrab")),
          run(call(boost_of(bot_car), "CarComponent_Boost_TA.SetBoostAmount", fmax(sample("DodgeRight"), num(0.05)))),
          when({ paused }, {
            let(get(bot, "AIController_TA.Input"), still), run(call(bot_car, "Car_TA.SetVehicleInput", still)),
          }, {
            let(get(bot, "AIController_TA.Input"), item(inputs(SEGMENT), index)),
            run(call(bot_car, "Car_TA.SetVehicleInput", item(inputs(SEGMENT), index))),
          }),
          RULES.find(), RULES.boost(bot_car), RULES.body(bot_car),
        }),
      }),
    }, {
      -- gone in the replay: blown up if you were there to see it
      when({ isnt(bot_car, NONE) }, {
        when({ NOT(paused), flt(settle, num(0)), ine(i, to_int(taken)) }, { run(call(bot_car, "Car_TA.Demolish", NONE, DEFAULT)) }, { remove_pawn(bot) }),
      }),
    }),
    label(next_bot),
    let(i, iadd(i, int(1))),
    goto_("bot"),
    label(bots_done),

    -- Watching: point the replay camera at the player picked in Hebnix.
    when({ flt(taken, num(0)), fne(want_watch, seen_watch), isnt(as("Camera_Replay_TA", get(pc, "Engine.PlayerController.PlayerCamera")), NONE) }, {
      let(seen_watch, want_watch),
      when({ fge(seen_watch, num(0)), ilt(iadd(to_int(seen_watch), int(1)), count(players)) }, {
        run(call(as("Camera_Replay_TA", get(pc, "Engine.PlayerController.PlayerCamera")), "Camera_Replay_TA.SetFocusActor",
          concat(text("Player_Bot_"), get(pri_of(item(players, iadd(to_int(seen_watch), int(1)))), "Engine.PlayerReplicationInfo.PlayerName")))),
        run(call(as("Camera_Replay_TA", get(pc, "Engine.PlayerController.PlayerCamera")), "Camera_Replay_TA.SetCameraMode", name_const("PlayerView"))),
      }),
    }),
    goto_("end"),

    -- No session: give freeplay back as it was.
    label("idle"),
    when({ running }, {
      set(running, FALSE), remove_bots(), goals(TRUE),
      set(paused, FALSE), set(live, FALSE), let(taken, num(-9)), let(seen_roster, num(0)), let(seen_session, num(0)),
      when({ ine(byte_to_int(get(my_pri, "PRI_TA.PawnType")), int(0)) }, { join_team(int(0)) }, { restart_player(pc) }),
      run(send(event, "ResetBalls")),
    }),
    when({ flt(report, num(0)) }, { let(report, num(0.5)), send_report() }),
    label("end"),
    { "stmt", E(END) },
  }
end

replace(HOST, build(main()))

-- RTObjectBase_TA.Tick: ours when a recorder owns the actor, else what it was.
do
  local TICK = "RTObjectBase_TA.Tick"
  local code = bytes(old_script(TICK))
  assert(#code == 24 and code:sub(1, 1) == "\x1c" and code:sub(12, 12) == "\x1b" and code:sub(-3) == END, TICK .. " changed in this RL version")
  local net_mode = byte_to_int(get(mine("Engine.Actor.WorldInfo"), "Engine.WorldInfo.NetMode"))
  replace(TICK, build({
    { "stmt", piece(code:sub(1, 11), 2) },
    { "jn", "original", isnt(as("InputRecorder_TA", mine("Engine.Actor.Owner")), NONE) },
    { "jn", "done", ine(net_mode, byte_to_int("\x24\x03")) }, -- never on a client (NM_Client)
    { "stmt", fn(HOST) },
    { "j", "done" },
    { "lbl", "original" },
    { "stmt", piece(code:sub(12, 21), 0) },
    { "lbl", "done" },
    { "stmt", E(END) },
  }))
end

-- Mutator_Freeplay_Base_TA.Init: every freeplay match gets the actor and its storage.
do
  local INIT = "Mutator_Freeplay_Base_TA.Init"
  assert(bytes(old_script(INIT)):sub(-3) == END, INIT .. " changed in this RL version")
  local match = E("\x01", ref("Mutator_Freeplay_Base_TA.SoccarGame"))
  local function spawn(path, owner)
    return ask(match, "Engine.Actor.Spawn", class(path), owner, DEFAULT, DEFAULT, DEFAULT, DEFAULT, DEFAULT)
  end
  local chain = match
  for _ = 1, 3 do chain = spawn("InputRecorder_TA", chain) end
  -- Freeplay just made both goals orange's, and Heatseeker looks for blue's to place its ball and
  -- blue's cars. Its list has blue's first.
  local goals_list = get(match, "GameEvent_Soccar_TA.Goals")
  insert_before_tail(INIT, build({
    when({ isnt(as("GameEvent_GodBall_TA", match), NONE), igt(count(goals_list), int(1)) }, {
      let(get(item(goals_list, int(0)), "Goal_TA.TeamNum"), "\x24\x00"),
    }),
    run(spawn("RTObjectBase_TA", chain)),
  }, mem(old_script(INIT)) - 3), 3)
end

-- The game's JSON reader isn't known to fill a property that is never saved, and the recorder's
-- arrays are marked so. Nothing else uses the class, so take the mark (0x2000) off.
for _, list in ipairs({ "CarStates", "BallStates", "Inputs" }) do
  local path = "InputRecorder_TA." .. list
  -- after net index, tag, next and super come one array dimension and the flags
  assert(data(path):sub(17, 24) == "\x01\0\0\0\0\x20\x40\0", path .. " changed in this RL version")
  write(path, 21, "\0")
end
