-- Freeplay checkpoint: rewind plus one quick checkpoint of car + ball.
-- Ported from E:\rl-checkpoint\checkpoint.py; read its docstring for the design.
-- Differs from it since the post-goal crash fix: rewind mode lives in InputIndex, not bRecording.
-- Each action's key and controller button. The game reads the ones picked in Hebnix from the
-- live settings (HbxLive.bind.freeplay-checkpoint.<action>.<key|pad>) while it runs; these apply
-- without live features. Keep them in step with DEFAULTS in patcher/freeplay_checkpoint.rs.
local BINDINGS = {
  save = { key = "None", pad = "None" }, -- None: never in PressedKeys, so unbound
  load = { key = "None", pad = "None" },
  rewind = { key = "F3", pad = "XboxTypeS_RightThumbStick" },
  -- playing: freeze / release the ball; rewinding: carry on with the car, the ball held there
  freeze_ball = { key = "None", pad = "None" },
  -- mirror car and ball left to right (X), live or the frame shown while rewinding
  mirror = { key = "None", pad = "None" },
}

-- Where the state lives. InputRecorder_TA has no spare fields, so:
--   MaxRecordTime            checkpoint boost, -1 while no checkpoint is saved
--   InputIndex (`shown`)     the frame shown while rewinding, 0 while playing
--   slot 0 of each array     the checkpoint
--   slot 1                   BallStates[1]: the frozen ball (scratch for a live mirror);
--                            CarStates[1]: scratch for a live mirror; Inputs[1]: control state
--   slots 2..                history, oldest first
-- Inputs[i] per history frame (and the checkpoint): Throttle boost, Steer/Pitch/Yaw the jump,
-- double jump and dodge timers, bJumped/bHandbrake the jump flags, Roll the recording clock.
-- Inputs[0].DodgeRight: Rewind hold timer. Inputs[1]: DodgeForward scrub hold timer,
-- bGrab / bAirRoll / bJump freeze-ball / mirror / load held last frame, bButtonMash the ball is frozen.
local HISTORY_SECONDS = 20 -- of driving; time spent rewinding doesn't count
local MAX_FRAMES = 12000 -- backstop if the clock stalls: 20 s at 600 fps
-- Rewind starts once its button is held this long (Hebnix's "Hold for" setting overrides it). A
-- shorter tap is left to the game, so the button can also be Reset Ball, which then works as usual.
local HOLD_SECONDS = 0.5 -- RL's TapTime (TAInput.ini): ResetTraining is BPT_Tap, so a shorter press is its tap
local END = "\x04\x0b\x4c" -- return; Nothing; EndOfScript

local function u16(n) return string.pack("<H", n) end

-- obj.member: Context, no fail flag, object, skip, return property, size, member
local function ctx(obj, member, ret)
  return E("\x19\x00", obj, u16(mem(member)), ret or NULL, "\x00", member)
end
local function var(r) return E("\x01", r) end
-- a vararg in the middle of an argument list keeps only its first value, so join it first
local function call(fn, ...) return E("\x1c", fn, E(...), "\x16") end
local function chain(x) return E("\x5e", x) end
local function native(op, ...) return E(string.char(op), E(...), "\x16") end
-- a && b (0x82) / a || b (0x84): b is skipped over when a decides
local function logical(op, a, b)
  return E(string.char(op), a, "\x18", u16(mem(b) + 1), b, "\x16")
end

local NONE, MINUS_ONE, ZERO, ONE = E("\x2a"), E("\x1d", string.pack("<i", -1)), E("\x25"), E("\x26")
local TWO = E("\x1d", string.pack("<i", 2)) -- the first history slot
local TRUE, FALSE = "\x27", "\x28"
local INT_ADD, INT_SUB, INT_LT, INT_GT, INT_EQ = 0x92, 0x93, 0x96, 0x97, 0x9a
local FLOAT_ADD, FLOAT_SUB, FLOAT_LT, FLOAT_GT, FLOAT_NE = 0xae, 0xaf, 0xb0, 0xb1, 0xb5
local NOT, AND, OR = 0x81, 0x82, 0x84
local STR_EQ = 0xcc

local function int_const(n) return E("\x1d", string.pack("<i", n)) end
local function float_const(f) return E("\x1e", string.pack("<f", f)) end
local function let(dst, src) return E("\x0f", dst, src) end
local function let_bool(dst, value) return E("\x14\x2d", dst, value) end
local function element(array, index) return E("\x57\x00\x00", index, array) end
local function length(array) return E("\x57\x01", array) end
local function remove(array, index, count) return E("\x57\x03", array, index, count, "\x0b\x16") end
local function field(prop, owner, base, target)
  return E("\x35", prop, owner, "\x00", target and "\x01" or "\x00", base)
end
local function log(text) return E("\xe7\x1f", text, "\x00\x48\x48\x16") end

local function stmts(...)
  local out = {}
  for _, x in ipairs({ ... }) do out[#out + 1] = { "stmt", x } end
  return out
end

local function player_move()
  local old = old_script("PlayerController_TA.Driving.PlayerMove")
  local code = bytes(old)
  -- The original: if (Car == none) { GotoState('Dead'); return; } global.PlayerMove(DeltaTime); return;
  assert(code:sub(1, 3) == "\x07\x1f\x00" and code:sub(-3) == END, "PlayerMove changed in this RL version")
  local head, tail = piece(code:sub(4, 11), 1), piece(code:sub(12, 27), 0)
  local global_call = piece(code:sub(28, -4), 1)
  assert(mem(head) == 12 and mem(tail) == 16 and bytes(global_call):byte(1) == 0x37, "PlayerMove layout differs")
  local lda = var(ref("ProjectX.PlayerController_X.LockedDebugActor"))
  local recorder_class = ref("InputRecorder_TA")
  local recorder = E("\x2e", recorder_class, lda)
  local standalone = native(0x9a, E("\x38\x3a"),
    chain(ctx(var(ref("Engine.Actor.WorldInfo")), var(ref("Engine.WorldInfo.NetMode")), ref("Engine.WorldInfo.NetMode"))),
    E("\x38\x3a\x24\x00"))
  local pri = ref("Vehicle_TA.PRI")
  local event = ctx(ctx(var(ref("PlayerController_TA.Car")), var(pri), pri),
    var(ref("PRI_TA.GameEvent")), ref("PRI_TA.GameEvent"))
  local match_type = chain(ctx(event, var(ref("GameEvent_TA.MatchType")), ref("GameEvent_TA.MatchType")))
  -- How the game itself tells (ArenaSoundManager_TA.IsFreeplay); online freeplay is another class.
  local freeplay = native(0xce, E("\x2e", ref("MatchType_Freeplay_TA"), match_type), NONE)
  local spawn = E("\x0f", lda, call(ref("Engine.Actor.Spawn"), E("\x20", recorder_class), "\x17", string.rep("\x48", 5)))
  local tick = chain(ctx(recorder, call(ref("InputRecorder_TA.StartRecord"))))
  return assemble({
    { "jn", "driving", head }, { "stmt", tail }, { "lbl", "driving" },
    { "jn", "spawned", native(0xcf, lda, NONE) },
    { "jn", "spawned", standalone },
    { "jn", "spawned", freeplay },
    { "stmt", spawn },
    { "stmt", log("cpt: checkpoint recorder spawned") },
    { "lbl", "spawned" },
    { "jn", "ticked", native(0xce, recorder, NONE) },
    { "stmt", tick },
    { "lbl", "ticked" },
    { "stmt", global_call },
    { "stmt", E(END) },
  })
end

local function start_record()
  local get_car, get_ball = call(ref("InputRecorder_TA.GetCar")), call(ref("InputRecorder_TA.GetBall"))
  local car_states, ball_states = var(ref("InputRecorder_TA.CarStates")), var(ref("InputRecorder_TA.BallStates"))
  local boost_store = var(ref("InputRecorder_TA.MaxRecordTime"))
  local rb_state = ref("RBActor_TA.RBState")
  local boost = ctx(get_car, var(ref("Vehicle_TA.BoostComponent")), ref("Vehicle_TA.BoostComponent"))
  local amount = ref("CarComponent_Boost_TA.CurrentBoostAmount")
  local pressed_keys = ctx(
    ctx(E("\x2e", ref("Engine.PlayerController"), var(ref("Engine.Actor.Owner"))),
      var(ref("Engine.PlayerController.PlayerInput")), ref("Engine.PlayerController.PlayerInput")),
    var(ref("Engine.Input.PressedKeys")), ref("Engine.Input.PressedKeys"))

  -- Bindings are kept between frames and looked up about once a second each. A live() read goes
  -- through UISavedValues_TA.Get, which Live Cosmetics hooks, and 30 a frame cost about 3 ms.
  -- The recorder has no spare field, so they sit in the class default of an input sequence's
  -- progress list, which the game only uses on its instances.
  local store
  do
    local prop = ref("PlayerInputSequence_TA.CurrentSequence")
    local member = E("\x02", prop)
    store = E("\x12\x00", E("\x20", ref("PlayerInputSequence_TA")), u16(mem(member)), prop, "\x00", member)
  end
  local SLOTS = { save = { key = 0, pad = 1 }, load = { key = 2, pad = 3 }, rewind = { key = 4, pad = 5 },
    freeze_ball = { key = 6, pad = 7 }, mirror = { key = 8, pad = 9 } }
  local HOLD_SLOT, SLOT_COUNT = 10, 11

  -- The name the live setting holds, or `default` while it is unset: "" without live features,
  -- "0" before Hebnix first writes it. A cleared controller button holds None.
  local function looked_up(key, default)
    local value = live(key)
    local unset = logical(OR, native(STR_EQ, value, E("\x1f\x00")), native(STR_EQ, value, E("\x1f0\x00")))
    local picked = E("\x38\x60", value) -- StringToName
    return E("\x45", unset, u16(mem(default)), default, u16(mem(picked)), picked)
  end
  local function bound(action, kind) return element(store, int_const(SLOTS[action][kind])) end
  local function held(action, kind)
    local arg = bound(action, kind)
    local find = E("\x5e\x57\x04", pressed_keys, "\x00", u16(mem(arg) + 1), arg, "\x16")
    return native(0x9b, find, MINUS_ONE)
  end
  local function any_held(action) return logical(OR, held(action, "key"), held(action, "pad")) end

  local inputs, shown = var(ref("InputRecorder_TA.Inputs")), var(ref("InputRecorder_TA.InputIndex"))
  -- Rewinding while InputIndex > 0 (the scrub keeps it in [1, Length-1]). Never set bRecording or
  -- bPlaying: with either set, the recorder's native tick reads Controller(Owner).Pawn without a
  -- none check, and crashes once the car is destroyed (the reset after a goal).
  local rewinding = native(INT_GT, shown, ZERO)
  local vehicle_inputs, car_input = ref("_Types_TA.VehicleInputs"), ref("Vehicle_TA.Input")

  -- GetCar().Input.<name>, read the way Mutator_Freeplay_Base_TA.ShouldStartRound reads Car.Input
  local function car_input_field(field_name, flag)
    local value = field(ref("_Types_TA.VehicleInputs." .. field_name), vehicle_inputs,
      ctx(get_car, var(car_input), car_input))
    return chain(flag and E("\x2d", value) or value)
  end
  local function boost_of(index, target)
    return field(ref("_Types_TA.VehicleInputs.Throttle"), vehicle_inputs, element(inputs, index), target)
  end

  local physics = ref("Engine.Actor.Physics")
  -- actor.SetPhysicsState(array[index]), skipped while actor has no physics: a scored ball
  -- runs SetPhysics(PHYS_None) + TerminateRBPhys() in Ball_TA.Explode, and setting its
  -- rigid body then crashes the game.
  local function set_state(label, actor, array, index)
    local has_physics = native(0x9b, E("\x38\x3a"), chain(ctx(actor, var(physics), physics)), E("\x38\x3a\x24\x00"))
    return {
      { "jn", label, has_physics },
      { "stmt", chain(ctx(actor, call(ref("RBActor_TA.SetPhysicsState"), element(array, index)))) },
      { "lbl", label },
    }
  end
  local function set_boost(value)
    return chain(ctx(boost, call(ref("CarComponent_Boost_TA.SetBoostAmount"), value)))
  end

  -- Jump state: Car.bJumped/bDoubleJumped plus each jump component's ActivityTime, the time
  -- spent in its current state (GetInactiveTime returns it while inactive). That time sets the
  -- flip window (Car_TA.IsWithinDodgeTimeWindow). Kept in spare Inputs fields beside the boost.
  local activity = ref("CarComponent_TA.ActivityTime")
  local function component(path)
    local p = ref(path)
    return ctx(get_car, var(p), p)
  end
  local timers = {
    { "Steer", component("Vehicle_TA.JumpComponent") },
    { "Pitch", component("Vehicle_TA.DoubleJumpComponent") },
    { "Yaw", component("Vehicle_TA.DodgeComponent") },
  }
  local flags = { { "bJumped", ref("Vehicle_TA.bJumped") }, { "bHandbrake", ref("Vehicle_TA.bDoubleJumped") } }
  local function input_field(field_name, index, target)
    return field(ref("_Types_TA.VehicleInputs." .. field_name), vehicle_inputs, element(inputs, index), target)
  end
  local function timer(c) return chain(ctx(c, var(activity), activity)) end
  local function flag(p) return chain(ctx(get_car, E("\x2d", var(p)), p)) end
  local function save_jump(index)
    local out = {}
    for _, t in ipairs(timers) do out[#out + 1] = { "stmt", let(input_field(t[1], index, true), timer(t[2])) } end
    for _, f in ipairs(flags) do
      out[#out + 1] = { "stmt", E("\x14\x2d", input_field(f[1], index, true), flag(f[2])) }
    end
    return out
  end
  -- Inputs[0] <- Inputs[from], field by field, so Inputs[0].DodgeRight (the hold timer) survives.
  local function copy_jump(from)
    local out = {}
    for _, t in ipairs(timers) do out[#out + 1] = { "stmt", let(input_field(t[1], ZERO, true), input_field(t[1], from)) } end
    for _, f in ipairs(flags) do
      out[#out + 1] = { "stmt", E("\x14\x2d", input_field(f[1], ZERO, true), E("\x2d", input_field(f[1], from))) }
    end
    return out
  end
  local function load_jump(index)
    local out = {}
    for _, t in ipairs(timers) do out[#out + 1] = { "stmt", let(timer(t[2]), input_field(t[1], index)) } end
    for _, f in ipairs(flags) do
      out[#out + 1] = { "stmt", E("\x14", flag(f[2]), E("\x2d", input_field(f[1], index))) }
    end
    return out
  end

  local steer = car_input_field("Steer")
  local last = native(INT_SUB, length(car_states), ONE)
  local shown_plus_one = native(INT_ADD, shown, ONE)
  local drive_input = logical(OR, logical(OR, logical(OR,
    native(FLOAT_NE, car_input_field("Throttle"), float_const(0)),
    car_input_field("bJump", true)),
    car_input_field("bActivateBoost", true)),
    car_input_field("bHandbrake", true))

  local function scrub(label, test, op)
    return { { "jn", label, test }, { "stmt", let(shown, native(op, shown, ONE)) }, { "lbl", label } }
  end
  -- After full lock is held `after` seconds, `steps` more frames a frame, the way it was steered.
  local scrub_time = input_field("DodgeForward", ONE)
  local function scrub_fast(label, after, steps)
    return {
      { "jn", label, native(FLOAT_GT, scrub_time, float_const(after)) },
      { "jn", label .. "_fwd", native(FLOAT_LT, steer, float_const(0)) },
      { "stmt", let(shown, native(INT_SUB, shown, int_const(steps))) },
      { "j", label },
      { "lbl", label .. "_fwd" },
      { "stmt", let(shown, native(INT_ADD, shown, int_const(steps))) },
      { "lbl", label },
    }
  end

  -- Inputs[1] bools: "x held last frame" for the press-only actions, and the frozen ball.
  local function flag_of(field_name) return E("\x2d", input_field(field_name, ONE)) end
  local function set_flag(field_name, value) return let_bool(input_field(field_name, ONE, true), value) end
  local frozen = flag_of("bButtonMash")
  -- Runs `body` on the frame `action` goes down, not while it stays down.
  local function on_press(action, last_frame, label, body)
    return {
      { "jn", label .. "_up", any_held(action) },
      { "jn", label .. "_done", native(NOT, flag_of(last_frame)) },
      { "stmt", set_flag(last_frame, TRUE) },
      body,
      { "j", label .. "_done" },
      { "lbl", label .. "_up" },
      { "stmt", set_flag(last_frame, FALSE) },
      { "lbl", label .. "_done" },
    }
  end

  -- Mirror left to right: X flips for positions and velocities. The angular velocity is a
  -- pseudovector, so it keeps X and flips Y and Z. The orientation is reflected in the world
  -- (M = diag(-1, 1, 1)) and then across the body's own left-right axis, or the car would turn
  -- around: M*R*L with L = diag(1, -1, 1), a proper rotation, so forward stays forward. As
  -- quaternions (TAGame imports no Quat members) that is roll(180) * q * pitch(180).
  local rbs, vector = ref("ProjectX._Types_X.ReplicatedRBState"), ref("Core.Object.Vector")
  local quat_product = ref("Core.Object.QuatProduct")
  local function half_turn(pitch, yaw, roll) -- RotationConst: Pitch, Yaw, Roll
    return call(ref("Core.Object.QuatFromRotator"), E("\x22", string.pack("<iii", pitch, yaw, roll)))
  end
  local half_roll, half_pitch = half_turn(0, 0, 32768), half_turn(32768, 0, 0)
  local function mirror(array, index)
    local function member(name, target)
      return field(ref("ProjectX._Types_X.ReplicatedRBState." .. name), rbs, element(array, index), target)
    end
    local out = {}
    local function flip(name, axis)
      local function value(target) return field(ref("Core.Object.Vector." .. axis), vector, member(name, target), target) end
      out[#out + 1] = { "stmt", let(value(true), native(FLOAT_SUB, float_const(0), value())) }
    end
    flip("Location", "X")
    flip("LinearVelocity", "X")
    flip("AngularVelocity", "Y")
    flip("AngularVelocity", "Z")
    out[#out + 1] = { "stmt", let(member("Quaternion", true),
      call(quat_product, call(quat_product, half_roll, member("Quaternion")), half_pitch)) }
    return out
  end

  -- Inputs[i].Roll: a clock that only runs while recording, so the history is HISTORY_SECONDS
  -- of driving at any frame rate.
  local function clock(index, target) return input_field("Roll", index, target) end
  local delta = chain(ctx(var(ref("Engine.Actor.WorldInfo")), var(ref("Engine.WorldInfo.DeltaSeconds")),
    ref("Engine.WorldInfo.DeltaSeconds")))
  -- Refresh: a slot is read when the game clock, offset by its share of a second, passes a whole
  -- second. No timer to store, and the reads land on different frames.
  local now = chain(ctx(var(ref("Engine.Actor.WorldInfo")), var(ref("Engine.WorldInfo.TimeSeconds")),
    ref("Engine.WorldInfo.TimeSeconds")))
  local refresh = {
    { "jn", "sized", native(INT_LT, length(store), int_const(SLOT_COUNT)) },
    { "stmt", let(length(store), int_const(SLOT_COUNT)) },
    { "lbl", "sized" },
  }
  local function read(slot, key, default)
    local at = native(FLOAT_ADD, now, float_const(slot / SLOT_COUNT))
    local due = native(0x9b, E("\x38\x44", at), E("\x38\x44", native(FLOAT_SUB, at, delta))) -- FloatToInt
    refresh[#refresh + 1] = { "jn", "read" .. slot, due }
    refresh[#refresh + 1] = { "stmt", let(element(store, int_const(slot)), looked_up(key, default)) }
    refresh[#refresh + 1] = { "lbl", "read" .. slot }
  end
  for _, action in ipairs({ "save", "load", "rewind", "freeze_ball", "mirror" }) do
    for _, kind in ipairs({ "key", "pad" }) do
      read(SLOTS[action][kind], "bind.freeplay-checkpoint." .. action .. "." .. kind,
        E("\x21", name(BINDINGS[action][kind])))
    end
  end
  read(HOLD_SLOT, "bind.freeplay-checkpoint.rewind.hold",
    E("\x38\x60", E("\x1f" .. string.format("%.2f", HOLD_SECONDS) .. "\x00")))

  local too_long = logical(OR, native(INT_GT, length(car_states), int_const(MAX_FRAMES + 2)),
    logical(AND, native(INT_GT, length(car_states), int_const(3)),
      native(FLOAT_GT, native(FLOAT_SUB, clock(last), clock(TWO)), float_const(HISTORY_SECONDS))))

  -- Inputs[0].DodgeRight: seconds Rewind has been held; -1 while a hold that already started or
  -- ended a rewind has not been let go.
  local function hold(target) return input_field("DodgeRight", ZERO, target) end
  local rewind_held = any_held("rewind")
  -- Seconds Rewind must be held, from HbxLive.bind.freeplay-checkpoint.rewind.hold ("0.00" rewinds
  -- on press), or HOLD_SECONDS while that is unset. Kept as a name: NameToString, StringToFloat.
  local hold_seconds = E("\x38\x4c", E("\x38\x57", element(store, int_const(HOLD_SLOT))))
  -- Save the frame at `index` as the checkpoint.
  local function save_from(index)
    return {
      stmts(let(element(car_states, ZERO), element(car_states, index)),
        let(element(ball_states, ZERO), element(ball_states, index)),
        let(boost_store, boost_of(index))),
      copy_jump(index),
    }
  end
  -- Carry on from the shown frame: it becomes the checkpoint (Load comes back to it, as in both
  -- BakkesMod plugins), the frames after it go, and the car (and the ball) are put there.
  -- `shown` must stay valid until both are put back, or they land on slot 0.
  local function resume(label, ball_too)
    return {
      save_from(shown),
      stmts(let(length(car_states), shown_plus_one), let(length(ball_states), shown_plus_one),
        let(length(inputs), shown_plus_one), log("cpt: resume")),
      set_state(label .. "_car", get_car, car_states, shown),
      load_jump(shown),
      ball_too and { set_state(label .. "_ball", get_ball, ball_states, shown), { "stmt", set_flag("bButtonMash", FALSE) } } or {},
      stmts(set_boost(boost_of(shown)), let(shown, ZERO)),
    }
  end

  local car_now = chain(ctx(get_car, var(rb_state), rb_state))
  local ball_now = chain(ctx(get_ball, var(rb_state), rb_state))
  local boost_now = chain(ctx(boost, var(amount), amount))
  local full_lock = logical(OR, native(FLOAT_LT, steer, float_const(-0.95)), native(FLOAT_GT, steer, float_const(0.95)))
  return assemble({
    refresh,
    { "jn", "end", native(0xce, get_car, NONE) },
    { "jn", "end", native(0xce, get_ball, NONE) },
    { "jn", "end", native(0xce, chain(boost), NONE) }, -- not there yet on the first frame
    { "jn", "end", native(0xce, chain(timers[1][2]), NONE) },
    { "jn", "end", native(0xce, chain(timers[2][2]), NONE) },
    { "jn", "end", native(0xce, chain(timers[3][2]), NONE) },
    -- Slots 0 and 1 (checkpoint, frozen ball and control state), no checkpoint saved yet.
    { "jn", "ready", native(INT_EQ, length(car_states), ZERO) },
    stmts(let(length(car_states), TWO), let(length(ball_states), TWO), let(length(inputs), TWO),
      let(boost_store, float_const(-1))),
    { "lbl", "ready" },
    -- Freeze ball. Rewinding: carry on with the car and hold the ball at the shown frame.
    -- Playing: freeze the ball where it is, or let it go.
    on_press("freeze_ball", "bGrab", "freeze", {
      { "jn", "freeze_playing", rewinding },
      stmts(let(element(ball_states, ONE), element(ball_states, shown)), set_flag("bButtonMash", TRUE), log("cpt: freeze ball")),
      resume("freeze", false),
      { "j", "freeze_done" },
      { "lbl", "freeze_playing" },
      { "jn", "freeze_on", frozen },
      stmts(set_flag("bButtonMash", FALSE), log("cpt: release ball")),
      { "j", "freeze_done" },
      { "lbl", "freeze_on" },
      stmts(let(element(ball_states, ONE), ball_now), set_flag("bButtonMash", TRUE), log("cpt: freeze ball")),
    }),
    -- Mirror. Rewinding: the shown frame, in place. Playing: the car and ball as they are (the
    -- frozen ball where it is held), through the scratch slot 1.
    on_press("mirror", "bAirRoll", "mirror", {
      { "jn", "mirror_playing", rewinding },
      mirror(car_states, shown), mirror(ball_states, shown),
      { "stmt", log("cpt: mirror") },
      { "j", "mirror_done" },
      { "lbl", "mirror_playing" },
      { "stmt", let(element(car_states, ONE), car_now) },
      mirror(car_states, ONE),
      set_state("mirror_car", get_car, car_states, ONE),
      { "jn", "mirror_live_ball", frozen },
      mirror(ball_states, ONE),
      { "j", "mirror_logged" },
      { "lbl", "mirror_live_ball" },
      { "stmt", let(element(ball_states, ONE), ball_now) },
      mirror(ball_states, ONE),
      set_state("mirror_ball", get_ball, ball_states, ONE),
      { "lbl", "mirror_logged" },
      { "stmt", log("cpt: mirror") },
    }),
    -- Load: the checkpoint becomes the newest frame and is shown as in a rewind, so the car and
    -- ball wait there until driving input carries on (as the plugin does), and steering scrubs
    -- back into what came before it.
    on_press("load", "bJump", "load_press", {
      { "jn", "load_press_done", native(FLOAT_GT, boost_store, float_const(-0.5)) },
      stmts(let(element(car_states, length(car_states)), element(car_states, ZERO)),
        let(element(ball_states, length(ball_states)), element(ball_states, ZERO)),
        let(length(inputs), length(car_states)),
        let(element(inputs, last), element(inputs, ZERO)),
        let(boost_of(last, true), boost_store),
        let(clock(last, true), clock(native(INT_SUB, last, ONE))),
        let(shown, last), set_flag("bButtonMash", FALSE),
        let(input_field("DodgeForward", ONE, true), float_const(0)), log("cpt: load")),
      { "j", "pin" },
    }),
    { "jn", "rewinding", native(NOT, rewinding) },
    -- Playing. Holding Rewind past HOLD_SECONDS rewinds; until then nothing is recorded, so the
    -- newest frame is from before the press (and before a Reset Ball on the same button).
    { "jn", "released", rewind_held },
    { "jn", "holding", native(FLOAT_LT, hold(), float_const(0)) },
    { "j", "record" },
    { "lbl", "holding" },
    -- a press of Rewind lets a frozen ball go, so a Reset Ball on the same button resets it
    stmts(let(hold(true), native(FLOAT_ADD, hold(), delta)), set_flag("bButtonMash", FALSE)),
    { "jn", "enter", native(FLOAT_LT, hold(), hold_seconds) },
    { "j", "trimmed" },
    { "lbl", "enter" },
    { "jn", "record", native(INT_GT, length(car_states), int_const(3)) },
    -- last - 1: the press frame may already hold the reset ball
    stmts(let(shown, native(INT_SUB, last, ONE)), let(hold(true), float_const(-1)),
      let(input_field("DodgeForward", ONE, true), float_const(0)), log("cpt: rewind")),
    { "j", "pin" },
    { "lbl", "released" },
    { "stmt", let(hold(true), float_const(0)) },
    { "j", "record" },
    -- Rewinding. A fresh press of Rewind carries on from the shown frame but leaves the ball to
    -- the game, which has just reset it when Reset Ball shares the button.
    { "lbl", "rewinding" },
    { "jn", "let_go", rewind_held },
    { "jn", "drive", native(NOT, native(FLOAT_LT, hold(), float_const(0))) },
    resume("press", false),
    { "stmt", let(hold(true), float_const(-1)) },
    { "j", "load" },
    { "lbl", "let_go" },
    { "stmt", let(hold(true), float_const(0)) },
    -- Driving input (or loading the checkpoint) carries on from the shown frame.
    { "lbl", "drive" },
    { "jn", "scrub", drive_input },
    resume("resume", true),
    { "j", "load" },
    { "lbl", "scrub" },
    { "jn", "lock_off", full_lock },
    { "stmt", let(input_field("DodgeForward", ONE, true), native(FLOAT_ADD, scrub_time, delta)) },
    { "j", "lock_done" },
    { "lbl", "lock_off" },
    { "stmt", let(input_field("DodgeForward", ONE, true), float_const(0)) },
    { "lbl", "lock_done" },
    scrub("back1", native(FLOAT_LT, steer, float_const(-0.05)), INT_SUB),
    scrub("back2", native(FLOAT_LT, steer, float_const(-0.6)), INT_SUB),
    scrub("fwd1", native(FLOAT_GT, steer, float_const(0.05)), INT_ADD),
    scrub("fwd2", native(FLOAT_GT, steer, float_const(0.6)), INT_ADD),
    scrub_fast("fast1", 0.5, 2),
    scrub_fast("fast2", 1.0, 4),
    scrub_fast("fast3", 2.0, 6),
    { "jn", "low", native(INT_LT, shown, TWO) }, { "stmt", let(shown, TWO) }, { "lbl", "low" },
    { "jn", "high", native(INT_GT, shown, last) }, { "stmt", let(shown, last) }, { "lbl", "high" },
    { "jn", "pin", any_held("save") },
    save_from(shown),
    { "lbl", "pin" },
    set_state("pin_car", get_car, car_states, shown),
    load_jump(shown),
    set_state("pin_ball", get_ball, ball_states, shown),
    { "stmt", set_boost(boost_of(shown)) },
    { "j", "load" },
    -- Playing: hold a frozen ball, record this frame, keep at most HISTORY_SECONDS of them.
    { "lbl", "record" },
    { "jn", "unfrozen", frozen },
    set_state("frozen_ball", get_ball, ball_states, ONE),
    { "lbl", "unfrozen" },
    stmts(let(element(car_states, length(car_states)), car_now),
      let(element(ball_states, length(ball_states)), ball_now),
      let(length(inputs), length(car_states)),
      let(boost_of(last, true), boost_now)),
    save_jump(last),
    { "stmt", let(clock(last, true), native(FLOAT_ADD, clock(native(INT_SUB, last, ONE)), delta)) },
    { "lbl", "trim" },
    { "jn", "trimmed", too_long },
    stmts(remove(car_states, TWO, ONE), remove(ball_states, TWO, ONE), remove(inputs, TWO, ONE)),
    { "j", "trim" },
    { "lbl", "trimmed" },
    { "jn", "load", any_held("save") },
    stmts(let(element(car_states, ZERO), car_now), let(element(ball_states, ZERO), ball_now),
      let(boost_store, boost_now)),
    copy_jump(last),
    { "lbl", "load" },
    { "lbl", "end" },
    { "stmt", E(END) },
  })
end

replace("PlayerController_TA.Driving.PlayerMove", player_move())
replace("InputRecorder_TA.StartRecord", start_record())
