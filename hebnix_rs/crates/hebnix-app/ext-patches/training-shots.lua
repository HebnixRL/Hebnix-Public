-- Freeplay training shots. Hebnix writes TAGame\HbxTraining.ini, and while it holds a shot
-- the game puts the ball and your car there every frame. Stopping (writing "HbxShot0") lets
-- them go, so the ball flies off with the shot's velocity. goal-block.lua draws that velocity
-- as a dotted line from the ball (only one patch may hook the HUD). Nothing is kept between frames but the file's text.
--
-- The text is "HbxShot1" and then 13 numbers, 6 digits each, every one with 100000 added:
--   ball x y z, ball velocity x y z, car x y z, car yaw (rotator units),
--   the team that last hit the ball (Heatseeker: it heads for the other one), ball speed,
--   car pitch (rotator units)
--
-- Offline only: a client never runs it, and Hebnix only writes a shot in freeplay.
-- Hooks: freeplay's own Active.Tick (empty in the game) and Active.Tick of a soccar match
-- (the Heatseeker practice lobby).
local END = "\x04\x0b\x4c" -- return; Nothing; EndOfScript
local FREEPLAY = "GameEvent_Tutorial_FreePlay_TA.Active.Tick"
local MATCH = "GameEvent_Soccar_TA.Active.Tick"

local function u16(n) return string.pack("<H", n) end
local function ctx(obj, member, ret)
  return E("\x19\x00", obj, u16(mem(member)), ret or NULL, "\x00", member)
end
local function var(r) return E("\x01", r) end
local function chain(x) return E("\x5e", x) end
local function native(op, ...) return E(string.char(op), E(...), "\x16") end
local function call(fn, ...) return E("\x1c", fn, E(...), "\x16") end
local function by_name(fn, ...) return E("\x1b", name(fn), E(...), "\x16") end
local function field(prop, owner, base, target)
  return E("\x35", prop, owner, "\x00", target and "\x01" or "\x00", base)
end
local function let(dst, src) return E("\x0f", dst, src) end
local function int_const(n) return E("\x1d", string.pack("<i", n)) end
local function float_const(f) return E("\x1e", string.pack("<f", f)) end
local function text(s) return E("\x1f", s, "\x00") end
local function byte_const(n) return E("\x24", string.char(n)) end

local NONE, ZERO, NOTHING = E("\x2a"), E("\x25"), E("\x48")
local INT_NE, INT_GT, FLOAT_SUB, FLOAT_GT = 0x9b, 0x97, 0xaf, 0xb1
local STR_EQ, OBJ_NE, VEC_ADD, VEC_TIMES_FLOAT = 0xcc, 0xce, 0xd7, 0xd4

-- Where the file's text goes: the class default of a string only shown on server
-- maintenance, so goal-block.lua's HUD code can read what the game event loaded.
local store
do
  local prop = ref("HUDBase_TA.ServerMaintString")
  local member = E("\x02", prop)
  store = E("\x12\x00", E("\x20", ref("HUDBase_TA")), u16(mem(member)), prop, "\x00", member)
end

-- Only the renamed slot: under its old name the game has no such function to call.
local ok, loader = pcall(name, "LoadFileToString")
assert(ok,"The game's file loader is missing")

local function load_file()
  local read = E("\x1b", loader, text("..\\..\\TAGame\\HbxTraining.ini"), store, "\x16")
  return E("\x5e\x12\x00\x20", ref("Core.FileSystem"), u16(mem(read)), NULL, "\x00", read)
end

local function mid(at, length) return by_name("Mid", store, int_const(at), int_const(length)) end
local holding = native(STR_EQ, mid(0, 8), text("HbxShot1"))
-- the i-th number (from 0); 38 4c is StringToFloat
local function number(i)
  return native(FLOAT_SUB, E("\x38\x4c", mid(8 + 6 * i, 6)), float_const(100000))
end
local function int_of(value) return E("\x38\x44", value) end

local vector = ref("Core.Object.Vector")
local rbs = ref("ProjectX._Types_X.ReplicatedRBState")
local rb_state = ref("RBActor_TA.RBState")
local function rb(actor) return ctx(actor, var(rb_state), rb_state) end
local function rb_member(actor, member_name, target)
  return field(ref("ProjectX._Types_X.ReplicatedRBState." .. member_name), rbs, rb(actor), target)
end
local function set_vector(actor, member_name, x, y, z)
  local out = {}
  for i, value in ipairs({ x, y, z }) do
    local axis = ref("Core.Object.Vector." .. ({ "X", "Y", "Z" })[i])
    out[i] = { "stmt", let(field(axis, vector, rb_member(actor, member_name, true), true), value) }
  end
  return out
end

local physics = ref("Engine.Actor.Physics")
local function has_physics(actor)
  return native(INT_NE, E("\x38\x3a"), chain(ctx(actor, var(physics), physics)), E("\x38\x3a\x24\x00"))
end
local function set_state(actor)
  return chain(ctx(actor, call(ref("RBActor_TA.SetPhysicsState"), rb(actor))))
end

-- never on a client (NM_Client is 3)
local net_mode = ref("Engine.WorldInfo.NetMode")
local not_client = native(INT_NE, E("\x38\x3a"),
  chain(ctx(var(ref("Engine.Actor.WorldInfo")), var(net_mode), net_mode)), E("\x38\x3a\x24\x03"))

-- One frame of holding the shot, inside a game event.
local function tick()
  local balls, cars = var(ref("GameEvent_Soccar_TA.GameBalls")), var(ref("GameEvent_TA.Cars"))
  local ball, car = E("\x57\x00\x00", ZERO, balls), E("\x57\x00\x00", ZERO, cars)
  local god = E("\x2e", ref("Ball_God_TA"), ball)
  local target_speed = ref("Ball_God_TA.TargetSpeed")
  local rotation_ref = ref("Engine.Actor.Rotation")
  local rotation = ctx(car, var(rotation_ref), rotation_ref)
  local rotator = ref("Core.Object.Rotator")
  local function set_rotation(axis, value)
    local prop = ref("Core.Object.Rotator." .. axis)
    return { "stmt", let(field(prop, rotator, rotation, true), value) }
  end
  local zero = float_const(0)
  return {
    { "jn", "done", not_client },
    { "stmt", load_file() },
    { "jn", "done", holding },
    { "jn", "car", native(INT_GT, E("\x57\x01", balls), ZERO) },
    { "jn", "car", native(OBJ_NE, ball, NONE) },
    -- a scored ball has no physics, and setting its rigid body then crashes the game
    { "jn", "car", has_physics(ball) },
    { "jn", "soccar", native(OBJ_NE, god, NONE) },
    { "stmt", chain(ctx(ball, call(ref("Ball_TA.SetHitTeamNum"), E("\x38\x3d", int_of(number(10)))))) },
    { "stmt", let(ctx(god, var(target_speed), target_speed), number(11)) },
    { "lbl", "soccar" },
    set_vector(ball, "Location", number(0), number(1), number(2)),
    set_vector(ball, "LinearVelocity", number(3), number(4), number(5)),
    set_vector(ball, "AngularVelocity", zero, zero, zero),
    { "stmt", set_state(ball) },
    { "lbl", "car" },
    { "jn", "done", native(INT_GT, E("\x57\x01", cars), ZERO) },
    { "jn", "done", native(OBJ_NE, car, NONE) },
    { "jn", "done", has_physics(car) },
    set_rotation("Pitch", int_of(number(12))),
    set_rotation("Yaw", int_of(number(9))),
    set_rotation("Roll", ZERO),
    set_vector(car, "Location", number(6), number(7), number(8)),
    set_vector(car, "LinearVelocity", zero, zero, zero),
    set_vector(car, "AngularVelocity", zero, zero, zero),
    { "stmt", let(rb_member(car, "Quaternion", true), call(ref("Core.Object.QuatFromRotator"), rotation)) },
    { "stmt", set_state(car) },
    { "lbl", "done" },
  }
end

-- Add `section` before the function's end. Jumps of the game's own code that go to the
-- end land on the section, which then ends the same way.
local function append(path, section)
  local old = old_script(path)
  local code = bytes(old)
  assert(code:sub(-3) == END, path .. " changed in this RL version")
  insert_before_tail(path, assemble(section, mem(old) - 3), 3)
end

append(FREEPLAY, tick())
append(MATCH, tick())
