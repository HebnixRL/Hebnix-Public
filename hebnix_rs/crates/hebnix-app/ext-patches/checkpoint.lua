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
}
local HISTORY = 3600 -- frames: 15 s at 240 fps, 30 s at 120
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
local TRUE, FALSE = "\x27", "\x28"
local INT_ADD, INT_SUB, INT_LT, INT_GT, INT_EQ = 0x92, 0x93, 0x96, 0x97, 0x9a
local FLOAT_LT, FLOAT_GT, FLOAT_NE = 0xb0, 0xb1, 0xb5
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

  -- The key name the live setting holds, or the default while it is unset: "" without live
  -- features, "0" before Hebnix first writes it. A cleared controller button holds None.
  local function bound(action, kind)
    local value = live("bind.freeplay-checkpoint." .. action .. "." .. kind)
    local unset = logical(OR, native(STR_EQ, value, E("\x1f\x00")), native(STR_EQ, value, E("\x1f0\x00")))
    local default, picked = E("\x21", name(BINDINGS[action][kind])), E("\x38\x60", value) -- StringToName
    return E("\x45", unset, u16(mem(default)), default, u16(mem(picked)), picked)
  end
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

  local steer = car_input_field("Steer")
  local last = native(INT_SUB, length(car_states), ONE)
  local shown_plus_one = native(INT_ADD, shown, ONE)
  local drive_input = logical(OR, logical(OR, logical(OR,
    native(FLOAT_NE, car_input_field("Throttle"), float_const(0)),
    car_input_field("bJump", true)),
    car_input_field("bActivateBoost", true)),
    any_held("load"))

  local function scrub(label, test, op)
    return { { "jn", label, test }, { "stmt", let(shown, native(op, shown, ONE)) }, { "lbl", label } }
  end

  local car_now = chain(ctx(get_car, var(rb_state), rb_state))
  local ball_now = chain(ctx(get_ball, var(rb_state), rb_state))
  local boost_now = chain(ctx(boost, var(amount), amount))
  return assemble({
    { "jn", "end", native(0xce, get_car, NONE) },
    { "jn", "end", native(0xce, get_ball, NONE) },
    { "jn", "end", native(0xce, chain(boost), NONE) }, -- not there yet on the first frame
    -- Slot 0 is the checkpoint, none saved yet.
    { "jn", "ready", native(INT_EQ, length(car_states), ZERO) },
    stmts(let(length(car_states), ONE), let(length(ball_states), ONE), let(length(inputs), ONE),
      let(boost_store, float_const(-1))),
    { "lbl", "ready" },
    -- Enter rewind at the newest frame.
    { "jn", "entered", native(NOT, rewinding) },
    { "jn", "entered", any_held("rewind") },
    { "jn", "entered", native(INT_GT, length(car_states), ONE) },
    stmts(let(shown, last), log("cpt: rewind")),
    { "lbl", "entered" },
    { "jn", "record", rewinding },
    -- Rewinding. Driving input (or loading the checkpoint) resumes from the shown frame.
    { "jn", "scrub", drive_input },
    stmts(let(length(car_states), shown_plus_one), let(length(ball_states), shown_plus_one),
      let(length(inputs), shown_plus_one), let(shown, ZERO), log("cpt: resume")),
    { "j", "pin" },
    { "lbl", "scrub" },
    scrub("back1", native(FLOAT_LT, steer, float_const(-0.05)), INT_SUB),
    scrub("back2", native(FLOAT_LT, steer, float_const(-0.6)), INT_SUB),
    scrub("fwd1", native(FLOAT_GT, steer, float_const(0.05)), INT_ADD),
    scrub("fwd2", native(FLOAT_GT, steer, float_const(0.6)), INT_ADD),
    { "jn", "low", native(INT_LT, shown, ONE) }, { "stmt", let(shown, ONE) }, { "lbl", "low" },
    { "jn", "high", native(INT_GT, shown, last) }, { "stmt", let(shown, last) }, { "lbl", "high" },
    { "jn", "pin", any_held("save") },
    stmts(let(element(car_states, ZERO), element(car_states, shown)),
      let(element(ball_states, ZERO), element(ball_states, shown)),
      let(boost_store, boost_of(shown))),
    { "lbl", "pin" },
    set_state("pin_car", get_car, car_states, shown),
    set_state("pin_ball", get_ball, ball_states, shown),
    { "stmt", set_boost(boost_of(shown)) },
    { "j", "load" },
    -- Playing: record this frame, keep at most HISTORY frames.
    { "lbl", "record" },
    stmts(let(element(car_states, length(car_states)), car_now),
      let(element(ball_states, length(ball_states)), ball_now),
      let(length(inputs), length(car_states)),
      let(boost_of(last, true), boost_now)),
    { "jn", "trimmed", native(INT_GT, length(car_states), int_const(HISTORY + 1)) },
    stmts(remove(car_states, ONE, ONE), remove(ball_states, ONE, ONE), remove(inputs, ONE, ONE)),
    { "lbl", "trimmed" },
    { "jn", "load", any_held("save") },
    stmts(let(element(car_states, ZERO), car_now), let(element(ball_states, ZERO), ball_now),
      let(boost_store, boost_now)),
    -- Load the checkpoint, if one was saved.
    { "lbl", "load" },
    { "jn", "end", logical(AND, native(FLOAT_GT, boost_store, float_const(-0.5)), any_held("load")) },
    set_state("load_car", get_car, car_states, ZERO),
    set_state("load_ball", get_ball, ball_states, ZERO),
    { "stmt", set_boost(boost_store) },
    { "lbl", "end" },
    { "stmt", E(END) },
  })
end

replace("PlayerController_TA.Driving.PlayerMove", player_move())
replace("InputRecorder_TA.StartRecord", start_record())
