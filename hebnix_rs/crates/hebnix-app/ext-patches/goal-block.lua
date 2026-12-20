-- Goal block for Heatseeker. Ball_TA.OnHitGoal runs when a ball reaches a goal and, in the
-- original, only raises EventHitGoal, which makes the game score. This patch stops that for a
-- blocked goal and pushes the ball back out, so the goal acts as an invisible wall:
--
--   if (NetMode != NM_Client && Ball_God_TA(self) != none
--       && ((int(Goal.TeamNum) == 0 && live("goal-block.blue") == "1")
--        || (int(Goal.TeamNum) == 1 && live("goal-block.orange") == "1"))) {
--       SetHitTeamNum(byte(GetTargetTeamIndex()));   // the backboard rule: the ball now targets the other team
--       if (RBState.LinearVelocity Dot (Goal.WorldCenter - Location) > 0.0)   // heading into the net
--           AddForce(Goal.Direction * (RBState.LinearVelocity Dot Goal.Direction) * -2.0, ForceMode_Velocity);
--       return;
--   }
--   EventHitGoal(self, Goal);
--
-- The team swap is what Ball_God_TA.OnHitWorld does on a backboard hit, so a blocked goal behaves
-- like the backboard: the ball is thrown back out and goes for the other net.
-- The push is the mirror image of the velocity across the goal's own axis, whichever way that
-- axis points. Only a Heatseeker ball (Ball_God_TA) is touched, and a client never runs it, so
-- only the host of the match decides. Hebnix writes HbxLive.goal-block.blue and .orange ("1"
-- blocks that goal) to the live settings, which needs Live Cosmetics; without them live() gives
-- "" and every goal scores as usual. A second function, at the end, fills the goal list on
-- Workshop maps that leave it empty; it needs no live setting.
local END = "\x04\x0b\x4c" -- return; Nothing; EndOfScript
local RETURN = "\x04\x0b"
local FUNCTION = "Ball_TA.OnHitGoal"

local function u16(n) return string.pack("<H", n) end
local function ctx(obj, member, ret)
  return E("\x19\x00", obj, u16(mem(member)), ret or NULL, "\x00", member)
end
local function var(r) return E("\x01", r) end
local function chain(x) return E("\x5e", x) end
local function native(op, ...) return E(string.char(op), E(...), "\x16") end
local function call(fn, ...) return E("\x1c", fn, E(...), "\x16") end
-- a && b (0x82) / a || b (0x84): b is skipped over when a decides
local function logical(op, a, b)
  return E(string.char(op), a, "\x18", u16(mem(b) + 1), b, "\x16")
end
local function field(prop, owner, base, target)
  return E("\x35", prop, owner, "\x00", target and "\x01" or "\x00", base)
end

local NONE = E("\x2a")
local INT_EQ, INT_NE, FLOAT_GT = 0x9a, 0x9b, 0xb1
local AND, OR, STR_EQ = 0x82, 0x84, 0xcc
local OBJ_NE = 0xce
local VEC_SUB, VEC_TIMES_FLOAT, DOT = 0xd8, 0xd4, 0xdb
local FORCE_MODE_VELOCITY = "\x24\x02"
local OMITTED = "\x48"

local function float_const(f) return E("\x1e", string.pack("<f", f)) end
local function member_of(obj, prop) return chain(ctx(obj, var(prop), prop)) end

local goal = E("\x2b", ref("Ball_TA.OnHitGoal.Goal"))
local team = ref("Goal_TA.TeamNum")
local function team_is(n)
  return native(INT_EQ, E("\x38\x3a"), member_of(goal, team), E("\x38\x3a\x24", string.char(n)))
end
local function key_is_on(key)
  return native(STR_EQ, live(key), E("\x1f1\x00"))
end

-- never on a client (NM_Client is 3), only for a Heatseeker ball
local net_mode = ref("Engine.WorldInfo.NetMode")
local not_client = native(INT_NE, E("\x38\x3a"),
  chain(ctx(var(ref("Engine.Actor.WorldInfo")), var(net_mode), net_mode)), E("\x38\x3a\x24\x03"))
local heatseeker = native(OBJ_NE, E("\x2e", ref("Ball_God_TA"), "\x17"), NONE)
local blocked = logical(OR,
  logical(AND, team_is(0), key_is_on("goal-block.blue")),
  logical(AND, team_is(1), key_is_on("goal-block.orange")))
local active = logical(AND, not_client, logical(AND, heatseeker, blocked))

local rb_state, rbs = var(ref("RBActor_TA.RBState")), ref("ProjectX._Types_X.ReplicatedRBState")
local velocity = field(ref("ProjectX._Types_X.ReplicatedRBState.LinearVelocity"), rbs, rb_state)
local direction = member_of(goal, ref("Goal_TA.Direction"))
local to_net = native(VEC_SUB, member_of(goal, ref("Goal_TA.WorldCenter")), var(ref("Engine.Actor.Location")))
local heading_in = native(FLOAT_GT, native(DOT, velocity, to_net), float_const(0))
local mirror = native(VEC_TIMES_FLOAT, native(VEC_TIMES_FLOAT, direction, native(DOT, velocity, direction)), float_const(-2))
local push = call(ref("RBActor_TA.AddForce"), mirror, FORCE_MODE_VELOCITY, OMITTED)
-- SetHitTeamNum(byte(GetTargetTeamIndex())), as Ball_God_TA.OnHitWorld writes it
local swap = call(ref("Ball_TA.SetHitTeamNum"), E("\x38\x3d", E("\x1c", ref("Ball_God_TA.GetTargetTeamIndex"), "\x16")))

-- "Would have scored" mark (HbxLive.goal-block.marker is "1"): a blocked hit leaves a ring in the
-- goal's team colour where the ball went in, for MARK_SECONDS. OnHitGoal writes it and
-- GFxHUD_TA.DrawHUD draws it. Neither function can keep state of its own, so it sits in the
-- class defaults of debug properties the game never reads there:
--   hit_at    where the ball was
--   until_    WorldInfo time the ring goes, positive for the blue goal, negative for orange
--   along_x   1 when the goal faces along X, so the ring stands in the YZ plane instead of XZ
-- Only the goal's own two planes, so nothing is set up per map.
local MARK_SECONDS = 1.5
local RADIUS, DOTS, DOT = 130, 32, 6 -- ring radius in game units (the ball is about 92), dots, pixels

local FLOAT_ADD, FLOAT_SUB, FLOAT_LT, ABS, VEC_ADD = 0xae, 0xaf, 0xb0, 0xba, 0xd7
local function let(dst, src) return E("\x0f", dst, src) end
local function class_default(class, property)
  local prop = ref(class .. "." .. property)
  local member = E("\x02", prop)
  return E("\x12\x00", E("\x20", ref(class)), u16(mem(member)), prop, "\x00", member)
end
local function ternary(cond, a, b) return E("\x45", cond, u16(mem(a)), a, u16(mem(b)), b) end

local hit_at = class_default("AIController_TA", "DebugDriveDestination")
local until_ = class_default("CrowdSoundManagerBase_TA", "DebugLastExcitementSoundTime")
local along_x = class_default("EngineShare_TA", "DebugClientCorrectionStartTime")

local seconds = ref("Engine.WorldInfo.TimeSeconds")
local now = chain(ctx(var(ref("Engine.Actor.WorldInfo")), var(seconds), seconds))
local vector = ref("Core.Object.Vector")
local function axis(of, letter) return field(ref("Core.Object.Vector." .. letter), vector, of) end
local function abs(x) return native(ABS, x) end
-- .X/.Y/.Z of what a function returns. The 1 makes the game copy the value first; axis()
-- is for stored variables only and crashes the game on a returned one.
local function returned(of, letter)
  return E("\x35", ref("Core.Object.Vector." .. letter), vector, "\x01\x00", of)
end

local expiry = native(FLOAT_ADD, now, float_const(MARK_SECONDS))
local mark = {
  { "jn", "unmarked", key_is_on("goal-block.marker") },
  { "stmt", let(hit_at, var(ref("Engine.Actor.Location"))) },
  { "stmt", let(until_, ternary(team_is(0), expiry, native(FLOAT_SUB, float_const(0), expiry))) },
  { "stmt", let(along_x, ternary(
    native(FLOAT_LT, abs(axis(direction, "Y")), abs(axis(direction, "X"))), float_const(1), float_const(0))) },
  { "lbl", "unmarked" },
}

local canvas = var(ref("Engine.HUD.Canvas"))
local function on_canvas(function_name, ret, ...)
  return ctx(canvas, call(ref("Engine.Canvas." .. function_name), ...), ret)
end
local function project(at) return on_canvas("Project", ref("Engine.Canvas.Project.ReturnValue"), at) end
local function byte_const(n) return E("\x24", string.char(n)) end
local function colour(r, g, b)
  return on_canvas("SetDrawColor", nil, byte_const(r), byte_const(g), byte_const(b), byte_const(255))
end

-- A ring of dots around the hit, each projected on its own, so it has the goal's perspective.
local function ring(plane_x)
  local out = {}
  for i = 0, DOTS - 1 do
    local angle = i * 2 * math.pi / DOTS
    local side, up = math.cos(angle) * RADIUS, math.sin(angle) * RADIUS
    local offset = E("\x23", string.pack("<fff", plane_x and 0 or side, plane_x and side or 0, up))
    local dot = project(native(VEC_ADD, hit_at, offset))
    out[#out + 1] = { "stmt", on_canvas("SetPos", nil,
      native(FLOAT_SUB, returned(dot, "X"), float_const(DOT / 2)),
      native(FLOAT_SUB, returned(dot, "Y"), float_const(DOT / 2)), OMITTED) }
    out[#out + 1] = { "stmt", on_canvas("DrawRect", nil, float_const(DOT), float_const(DOT), OMITTED) }
  end
  return out
end

-- Training's shot (ext-patches/training-shots.lua) keeps its file's text in this class default;
-- while it starts with "HbxShot1" the ball's velocity is drawn as a dotted line. It is drawn here
-- because only one patch may hook the HUD's draw. Without Training the text never matches.
local function training_line()
  local shot = class_default("HUDBase_TA", "ServerMaintString")
  local holding = native(STR_EQ, E("\x1b", name("Mid"), shot, E("\x1d", string.pack("<i", 0)),
    E("\x1d", string.pack("<i", 8)), "\x16"), E("\x1fHbxShot1\x00"))
  local INT_GT = 0x97
  local event = E("\x2e", ref("GameEvent_Soccar_TA"), call(ref("HUDBase_TA.GetGameEvent")))
  local balls_ref = ref("GameEvent_Soccar_TA.GameBalls")
  local balls = ctx(event, var(balls_ref), balls_ref)
  local ball = E("\x57\x00\x00", E("\x25"), balls)
  local velocity = chain(field(ref("ProjectX._Types_X.ReplicatedRBState.LinearVelocity"), rbs,
    ctx(ball, var(ref("RBActor_TA.RBState")), ref("RBActor_TA.RBState"))))
  local out = {
    { "jn", "line_done", holding },
    { "jn", "line_done", native(OBJ_NE, canvas, NONE) },
    { "jn", "line_done", native(OBJ_NE, event, NONE) },
    { "jn", "line_done", native(INT_GT, E("\x57\x01", balls), E("\x25")) },
    { "jn", "line_done", native(OBJ_NE, ball, NONE) },
    { "stmt", colour(255, 220, 40) },
  }
  for k = 1, 14 do
    local point = native(VEC_ADD, member_of(ball, ref("Engine.Actor.Location")),
      native(VEC_TIMES_FLOAT, velocity, float_const(k * 0.035)))
    local dot = project(point)
    local skip = "line_dot" .. k
    out[#out + 1] = { "jn", skip, native(FLOAT_GT, returned(dot, "Z"), float_const(0)) } -- behind the camera
    out[#out + 1] = { "stmt", on_canvas("SetPos", nil,
      native(FLOAT_SUB, returned(dot, "X"), float_const(DOT / 2)),
      native(FLOAT_SUB, returned(dot, "Y"), float_const(DOT / 2)), OMITTED) }
    out[#out + 1] = { "stmt", on_canvas("DrawRect", nil, float_const(DOT), float_const(DOT), OMITTED) }
    out[#out + 1] = { "lbl", skip }
  end
  out[#out + 1] = { "lbl", "line_done" }
  return out
end

-- Appended to the HUD's draw. A time left over from another map is out of range and draws nothing.
local function draw_hook()
  local code = bytes(old_script("GFxHUD_TA.DrawHUD"))
  assert(code:sub(-3) == END, "GFxHUD_TA.DrawHUD changed in this RL version")
  local base = mem(old_script("GFxHUD_TA.DrawHUD")) - #END
  insert_before_tail("GFxHUD_TA.DrawHUD", assemble({
    { "jn", "done", native(FLOAT_LT, now, abs(until_)) },
    { "jn", "done", native(FLOAT_LT, native(FLOAT_SUB, abs(until_), now), float_const(MARK_SECONDS + 1)) },
    { "jn", "done", native(FLOAT_GT, returned(project(hit_at), "Z"), float_const(0)) },
    { "jn", "orange", native(FLOAT_GT, until_, float_const(0)) },
    { "stmt", colour(0, 130, 255) },
    { "j", "coloured" },
    { "lbl", "orange" },
    { "stmt", colour(255, 135, 0) },
    { "lbl", "coloured" },
    { "jn", "faces_x", native(FLOAT_LT, along_x, float_const(0.5)) },
    ring(false),
    { "j", "done" },
    { "lbl", "faces_x" },
    ring(true),
    { "lbl", "done" },
    training_line(),
  }, base), #END)
end

draw_hook()

-- The original body is a single delegate call with no jumps, so it can follow the block as it is.
local old = old_script(FUNCTION)
local code = bytes(old)
assert(#code == 24 and code:byte(1) == 0x42 and code:sub(-3) == END, "Ball_TA.OnHitGoal changed in this RL version")
local original = piece(code:sub(1, -4), refs(old))

replace(FUNCTION, assemble({
  { "jn", "scores", active },
  { "stmt", swap },
  { "jn", "blocked", heading_in },
  mark,
  { "stmt", push },
  { "lbl", "blocked" },
  { "stmt", E(RETURN) },
  { "lbl", "scores" },
  { "stmt", original },
  { "stmt", E(END) },
}))

-- Workshop maps: InitField takes the goal list from the map's pylon (Goals = Pylon.Goals),
-- and a map can have both goal volumes and an empty list. Soccar still scores there, but
-- Heatseeker aims and spawns by that list, so no ball and no car appear. Append:
--
--   if (Goals.Length == 0) {
--       for (team = 0; team <= 1; team++)   // written out as two loops
--           foreach WorldInfo.AllActors(class'GoalVolume_TA', TempPylon)   // the local, reused
--               if (int(GoalVolume_TA(TempPylon).Goal.TeamNum) == team)
--                   Goals.AddItem(GoalVolume_TA(TempPylon).Goal);
--   }
--
-- Heatseeker reads Goals[team] directly, so blue's goal has to come first whatever order the
-- map keeps its volumes in. A map that lists its goals is left as it is.
local FIELD = "GameEvent_Soccar_TA.InitField"
local field_old = old_script(FIELD)
local field_code = bytes(field_old)
assert(field_code:sub(-3) == END, FIELD .. " changed in this RL version")
local before = piece(field_code:sub(1, -4), refs(field_old))

local goals = E("\x01", ref("GameEvent_Soccar_TA.Goals"))
local volume = E("\x2b", ref(FIELD .. ".TempPylon"))
local world = var(ref("Engine.Actor.WorldInfo"))
local every_volume = chain(ctx(world,
  call(ref("Engine.Actor.AllActors"), E("\x20", ref("GoalVolume_TA")), volume)))
local goal_prop = ref("GoalVolume_TA.Goal")
local its_goal = member_of(volume, goal_prop)
local its_team = chain(ctx(ctx(volume, var(goal_prop), goal_prop), var(team), team))
local add_goal = E("\x57\x07", goals, u16(mem(its_goal) + 1), its_goal, "\x16")
local empty = native(INT_EQ, E("\x57\x01", goals), E("\x25"))

-- jump targets are memory offsets from the start of the function. `at` is where the loop starts.
local function add_team(number, at)
  local wanted = native(INT_EQ, E("\x38\x3a"), its_team, E("\x38\x3a\x24", string.char(number)))
  -- IteratorNext (31) comes after 2f, the call, the end offset and the body; IteratorPop (30) next
  local next_at = at + 1 + mem(every_volume) + 2 + 3 + mem(wanted) + mem(add_goal)
  return E("\x2f", every_volume, u16(next_at + 1), "\x07", u16(next_at), wanted, add_goal, "\x31\x30")
end
local first = mem(before) + 3 + mem(empty)
local blue = add_team(0, first)
local orange = add_team(1, first + mem(blue))
local fill = E("\x07", u16(first + mem(blue) + mem(orange)), empty, blue, orange)

replace(FIELD, E(before, fill, END))
