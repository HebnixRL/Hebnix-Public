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
-- "" and every goal scores as usual.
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

-- The original body is a single delegate call with no jumps, so it can follow the block as it is.
local old = old_script(FUNCTION)
local code = bytes(old)
assert(#code == 24 and code:byte(1) == 0x42 and code:sub(-3) == END, "Ball_TA.OnHitGoal changed in this RL version")
local original = piece(code:sub(1, -4), refs(old))

replace(FUNCTION, assemble({
  { "jn", "scores", active },
  { "stmt", swap },
  { "jn", "blocked", heading_in },
  { "stmt", push },
  { "lbl", "blocked" },
  { "stmt", E(RETURN) },
  { "lbl", "scores" },
  { "stmt", original },
  { "stmt", E(END) },
}))
