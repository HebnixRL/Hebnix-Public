-- Dolly cam: the camera of a replay flies along a path. Hebnix keeps the keyframes and works out
-- the path between them; the game only reads off where the camera is at the current moment, on
-- its own clock, so the camera is as smooth as the replay.
--
-- Files, in TAGame\:
--   HbxDolly.txt      the controls, JSON for a CameraTrackPoint_TA (see CONTROL below)
--   HbxDollyPath.txt  the path, JSON for a CameraTrack_TA: LocationCurve, RotationCurve (rotator
--                     units, never wrapping around) and FOVCurve, over the replay's playback time
--
-- Both classes belong to the game's own unfinished camera track. Only their class defaults are
-- used, as storage that is always there: numbers and curves, never an object, which the garbage
-- collector would not see there. A track the game makes itself starts by clearing its curves.
--
-- Everything runs in Camera_Replay_TA and only with a GameInfo_Replay_TA, which only an opened
-- replay has: not in a match, a goal replay or freeplay.
local UPDATE, FINAL = "Camera_Replay_TA.UpdateCamera", "Camera_Replay_TA.UpdateAspectRatio"
local END = "\x04\x0b\x4c" -- return; Nothing; EndOfScript
local TIMEOUT = 3 -- seconds without a word from Hebnix before the camera is let go
-- what this patch reads and writes; Hebnix asks for an update when it isn't its own
local VERSION = 1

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
local NONE, TRUE = "\x2a", "\x27"

local function op(code) return function(a, b) return E(string.char(code), V(a), V(b), "\x16") end end
local isub, igt = op(0x93), op(0x97)
local fadd, fsub = op(0xae), op(0xaf)
local flt, fgt, fle, fge, fne = op(0xb0), op(0xb1), op(0xb2), op(0xb3), op(0xb5)
local concat, seq, sne = op(0xf8), op(0xcc), op(0xc0)
local isnt, vadd, name_eq = op(0xce), op(0xd7), op(0xfe)
local function cast(kind) return function(x) return E("\x38", string.char(kind), V(x)) end end
local to_int, to_vector = cast(0x44), cast(0x39)
local int_str, float_str, bool_str = cast(0x53), cast(0x55), cast(0x54)

-- object.member
local function member(obj, m, ret)
  return node(function() return E("\x19\x00", raw(obj), u16(mem(m)), ret or NULL, "\x00", m) end, true)
end
local function get(obj, path) local r = ref(path) return member(obj, E("\x01", r), r) end
local function mine(path) return E("\x01", ref(path)) end
local function fn(path, ...) return E("\x1c", ref(path), join({ ... }), "\x16") end
local function call(obj, path, ...) return member(obj, fn(path, ...)) end
local function ask(obj, path, ...) return member(obj, fn(path, ...), ref(path .. ".ReturnValue")) end
local function as(path, x) return node(function() return E("\x2e", ref(path), V(x)) end) end
local function item(array, index)
  return node(function(target) return E("\x57\x00\x00", V(index), raw(array, target)) end, array.ctx)
end
local function count(array) return node(function(target) return E("\x57\x01", raw(array, target)) end, array.ctx) end
local function field(base, struct, what)
  return node(function(target)
    return E("\x35", ref(struct .. "." .. what), ref(struct), "\x00", target and "\x01" or "\x00", raw(base, target))
  end, type(base) == "table" and base.ctx)
end
local function static(path, m, ret) return E("\x5e\x12\x00", class(path), u16(mem(m)), ret or NULL, "\x00", m) end
-- a class default, as a variable
local function default(class_path, prop)
  return node(function()
    local r = ref(class_path .. "." .. prop)
    local m = E("\x02", r)
    return E("\x12\x00", class(class_path), u16(mem(m)), r, "\x00", m)
  end, true)
end

local function let(dst, src) return { "stmt", E("\x0f", V(dst, true), V(src)) } end
local function run(x) return { "stmt", V(x) } end
local label_count = 0
local function when(conditions, body)
  label_count = label_count + 1
  local no, out = "L" .. label_count, {}
  for _, c in ipairs(conditions) do out[#out + 1] = { "jn", no, V(c) } end
  out[#out + 1] = body
  out[#out + 1] = { "lbl", no }
  return out
end

-- ---- types and storage ----
local VECTOR, ROTATOR = "Core.Object.Vector", "Core.Object.Rotator"
local POV = "ProjectX.Camera_X.CameraOrientation"
local TRACK, POINT, STATE = "CameraTrack_TA", "CameraTrackPoint_TA", "CameraState_CameraTrack_TA"
local CURVE, CURVE_FLOAT = "Core.Object.InterpCurveVector", "Core.Object.InterpCurveFloat"

-- two strings nothing else uses, as class defaults. By address they go without the 5e.
local function text_slot(class_path, prop) return raw(default(class_path, prop)) end
local TEXT, LAST_TEXT = text_slot("SeqAct_ConcatenateStrings_TA", "StringResult"), text_slot("SeqAct_ToggleUIOverlay_TA", "UIOverlayName")

-- CONTROL, as Hebnix's dolly_cam/mod.rs writes it: which path it wrote last, whether to follow it
-- (above 0, a new number shows Hebnix is still here), the frame to skip to (below 0 none) with a
-- number that is new for every skip, and the seconds between two reports.
local want_path, want_seek = default(POINT, "FOV"), default(POINT, "Time")
local function control(axis) return field(default(POINT, "Location"), VECTOR, axis) end
local want_active, want_frame, want_interval = control("X"), control("Y"), control("Z")

local function stored(axis) return field(default(STATE, "AccumulatedMove"), VECTOR, axis) end
local poll, silence = default(STATE, "LastReplayTime"), default(STATE, "LastFOV")
local report, seen_path, seen_seek = stored("X"), stored("Y"), stored("Z")

local location_points = field(default(TRACK, "LocationCurve"), CURVE, "Points")
local rotation_points = field(default(TRACK, "RotationCurve"), CURVE, "Points")
local fov_points = field(default(TRACK, "FOVCurve"), CURVE_FLOAT, "Points")

local replay = get(as("GameInfo_Replay_TA", get(mine("Engine.Actor.WorldInfo"), "Engine.WorldInfo.Game")), "GameInfo_Replay_TA.Replay")
local now = ask(replay, "Replay_TA.GetPlaybackTime")
local flying = name_eq(mine("Camera_Replay_TA.CameraMode"), name_const("Fly"))

local function load_file(path)
  return { "stmt", static("Core.FileSystem", E("\x1b", name("LoadFileToString"), V(text(path)), TEXT, "\x16")) }
end
local function decode_into(class_path)
  local object = static("ProjectX._SharedHelpers", fn("ProjectX._SharedHelpers.GetDefaultObject", class(class_path)),
    ref("ProjectX._SharedHelpers.GetDefaultObject.ReturnValue"))
  return { "stmt", static("ProjectX.JSONSerializer_X", fn("ProjectX.JSONSerializer_X.DecodeObject", object, TEXT)) }
end

local exporter = as("MatchStatsExporter_TA", E("\x1c", ref("Core.Object.FindObject"),
  text("Transient.MatchStatsExporter_TA_0"), class("MatchStatsExporter_TA"), "\x16"))

-- Where the camera and the replay are. Everything in one report is from the same frame.
local function send_report()
  local function pair(key, value) return concat(text(key), value) end
  local pov = mine("ProjectX.Camera_X.PostProcessPOV")
  local function at(axis) return float_str(field(field(pov, POV, "CalculatedLocation"), VECTOR, axis)) end
  local function turned(axis) return int_str(field(field(pov, POV, "Rotation"), ROTATOR, axis)) end
  local parts = {
    pair('{"Event":"HebnixDollyCam","Data":{"version":' .. VERSION .. ',"frame":', int_str(get(replay, "Replay_TA.CurrentFrame"))),
    pair(',"frames":', int_str(get(replay, "Replay_TA.NumFrames"))), pair(',"fps":', float_str(get(replay, "Replay_TA.RecordFPS"))),
    pair(',"time":', float_str(now)),
    pair(',"x":', at("X")), pair(',"y":', at("Y")), pair(',"z":', at("Z")),
    pair(',"pitch":', turned("Pitch")), pair(',"yaw":', turned("Yaw")), pair(',"roll":', turned("Roll")),
    pair(',"fov":', float_str(field(pov, POV, "FOV"))), pair(',"fly":"', bool_str(flying)),
    pair('","path":', float_str(seen_path)), pair(',"points":', int_str(count(fov_points))),
    pair(',"match":"', get(replay, "Replay_TA.MatchGUID")), text('"}}'),
  }
  local whole = parts[1]
  for n = 2, #parts do whole = concat(whole, parts[n]) end
  -- the send reads its argument through the variable's address, so it needs a variable
  return { let(TEXT, whole), run(call(exporter, "MatchStatsExporter_TA.SendDataToSockets", TEXT)), let(TEXT, text("")) }
end

-- Every frame of a replay, also while it is paused. DeltaTime is real time by then.
do
  local old = old_script(UPDATE)
  assert(bytes(old):sub(1, 2) == "\xb7\x2b" and bytes(old):sub(-3) == END, UPDATE .. " changed in this RL version")
  local dt = E("\x2b", ref(UPDATE .. ".DeltaTime"))
  insert_before_tail(UPDATE, assemble({
    when({ isnt(replay, NONE) }, {
      let(poll, fsub(poll, dt)), let(silence, fadd(silence, dt)), let(report, fsub(report, dt)),
      when({ flt(poll, num(0)) }, {
        let(poll, num(0.03)), let(TEXT, text("")),
        load_file("..\\..\\TAGame\\HbxDolly.txt"),
        when({ sne(TEXT, text("")), sne(TEXT, LAST_TEXT) }, {
          let(LAST_TEXT, TEXT), let(silence, num(0)), decode_into(POINT),
        }),
        let(TEXT, text("")),
      }),
      when({ fne(want_path, seen_path) }, {
        let(seen_path, want_path),
        let(count(location_points), int(0)), let(count(rotation_points), int(0)), let(count(fov_points), int(0)),
        load_file("..\\..\\TAGame\\HbxDollyPath.txt"), decode_into(TRACK), let(TEXT, text("")),
      }),
      when({ fne(want_seek, seen_seek) }, {
        let(seen_seek, want_seek),
        -- as the replay viewer's own timeline skips
        when({ fge(want_frame, num(0)), flt(silence, num(TIMEOUT)) }, {
          run(call(replay, "Replay_TA.SkipToFrame", to_int(want_frame), TRUE)), run(call(replay, "Replay_TA.Tick", num(0))),
        }),
      }),
      when({ flt(report, num(0)), isnt(exporter, NONE) }, {
        let(report, num(0.5)),
        when({ flt(silence, num(TIMEOUT)) }, { let(report, want_interval) }),
        send_report(),
      }),
    }),
  }, mem(old) - 3), 3)
end

-- The last step before the game places the camera. In Fly mode nothing after it moves it.
do
  local old = old_script(FINAL)
  assert(bytes(old):sub(1, 3) == "\x07" .. u16(mem(old) - 3) and bytes(old):sub(-3) == END, FINAL .. " changed in this RL version")
  local pov = E("\x46", ref(FINAL .. ".OutPOV"))
  local function out(what) return field(pov, POV, what) end
  local function curve(kind, which)
    return fn("Core.Object.EvalInterpCurve" .. kind, raw(default(TRACK, which)), now)
  end
  local function moment(index) return field(item(fov_points, index), "Core.Object.InterpCurvePointFloat", "InVal") end
  local function angle(axis) return to_int(field(out("Focus"), VECTOR, axis)) end
  local owner = mine("Engine.Camera.PCOwner")
  insert_before_tail(FINAL, assemble({
    when({
      fgt(want_active, num(0)), flt(silence, num(TIMEOUT)), isnt(replay, NONE), flying,
      igt(count(fov_points), int(0)), igt(count(location_points), int(0)), igt(count(rotation_points), int(0)),
      -- before the first keyframe and after the last the camera is yours
      fge(now, moment(int(0))), fle(now, moment(isub(count(fov_points), int(1)))),
    }, {
      let(out("CalculatedLocation"), curve("Vector", "LocationCurve")),
      -- there are no spare locals: Focus holds the angles until it gets its own value
      let(out("Focus"), curve("Vector", "RotationCurve")),
      let(out("Rotation"), E("\x71\x4a", fn("Core.Object.MakeRotator", angle("X"), angle("Y"), angle("Z")), "\x16")),
      let(out("Focus"), vadd(out("CalculatedLocation"), to_vector(out("Rotation")))),
      let(out("Distance"), num(1)),
      let(out("FOV"), curve("Float", "FOVCurve")),
      -- the free camera goes on from here when the path ends
      let(mine("Engine.Camera.DefaultFOV"), out("FOV")),
      when({ seq(mine("Camera_Replay_TA.FocusActorString"), text("")), isnt(owner, NONE) }, {
        run(member(owner, E("\x71\x0b", V(out("CalculatedLocation")), "\x16"))),
        run(member(owner, E("\x71\x2b", V(out("Rotation")), "\x16"))),
      }),
    }),
  }, mem(old) - 3), 3)
end

-- The game's JSON reader isn't known to fill a property that is never saved, and the curves are
-- marked so. Take the mark (0x2000) off, as nothing saves the class.
for _, curve in ipairs({ "LocationCurve", "RotationCurve", "FOVCurve" }) do
  local path = TRACK .. "." .. curve
  -- after net index, tag, next and super come one array dimension and the flags
  assert(data(path):sub(17, 24) == "\x01\0\0\0\0\x20\x40\0", path .. " changed in this RL version")
  write(path, 21, "\0")
end
