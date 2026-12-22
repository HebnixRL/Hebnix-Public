-- Queue casual and competitive together.
-- GetAccessiblePlaylists is what StartMatchmaking sends to the server. The game's version keeps
-- only the current screen's ticked playlists. This adds the standard Soccar playlists ticked on
-- other screens. Other modes stay per screen: the saved ticks keep old event modes that no
-- screen shows any more, and queueing them all would search those too.
--   ReturnValue = <the game's expression>;
--   for each standard playlist id:
--     if(MatchmakingSave.QuickMatchPlaylists.Find(GetOnlineGame().Playlists.IdToName(id)) != -1)
--       ReturnValue.AddUniqueItem(GetOnlineGame().Playlists.IdToName(id));
--   return ReturnValue;
local FUNCTION = "GFxData_Matchmaking_TA.GetAccessiblePlaylists"
-- casual 1v1 to 4v4, ranked 1v1, 2v2, 3v3 and 4v4
local STANDARD = { 1, 2, 3, 4, 10, 11, 13, 61 }

local function u16(n) return string.pack("<H", n) end
local function int(n) return E("\x1d", string.pack("<i", n)) end
local function var(r) return E("\x01", r) end
-- obj.member (Context, behind the 0x5e the game puts before it)
local function ctx(obj, member, ret)
  return E("\x5e\x19\x00", obj, u16(mem(member)), ret, "\x00", member)
end
-- an argument of an array function, after the memory size it and the closing 0x16 take
local function arg(value) return E(u16(mem(value) + 1), value, "\x16") end

local get_online_game = E("\x1c", ref("GFxData_OnlineMatch_TA.GetOnlineGame"), "\x16")
local playlists_property = ref("ProjectX.OnlineGame_Base_X.Playlists")
local playlists = ctx(get_online_game, var(playlists_property), playlists_property)

local save = ref("GFxData_Matchmaking_TA.MatchmakingSave")
local ticked_property = ref("MatchmakingSettingsSave_TA.QuickMatchPlaylists")
local ticked = ctx(var(save), var(ticked_property), ticked_property)

local result = E("\x2b", ref(FUNCTION .. ".ReturnValue"))
local id_to_name_return = ref("ProjectX.IOnlineGamePlaylists_X.IdToName.ReturnValue")

local old = old_script(FUNCTION)
local code = bytes(old)
-- the game's body is: return <expression>; then the implicit return and EndOfScript
assert(code:sub(1, 1) == "\x04" and code:sub(-7, -6) == "\x04\x3a" and code:sub(-1) == "\x4c",
  "GetAccessiblePlaylists changed in this RL version")
local expression = piece(code:sub(2, -8), refs(old) - 1)
local tail = piece(code:sub(-7), 1)

local items = { { "stmt", E("\x0f", result, expression) } }
for i, id in ipairs(STANDARD) do
  local id_name = ctx(playlists, E("\x1b", name("IdToName"), int(id), "\x16"), id_to_name_return)
  -- Find (0x57 0x04) has one more byte after the array than AddUniqueItem (0x57 0x0d)
  local find = E("\x5e\x57\x04", ticked, "\x00", arg(id_name))
  local skip = "skip" .. i
  items[#items + 1] = { "jn", skip, E("\x9b", find, int(-1), "\x16") }
  items[#items + 1] = { "stmt", E("\x5e\x57\x0d", result, arg(id_name)) }
  items[#items + 1] = { "lbl", skip }
end
items[#items + 1] = { "stmt", E("\x04", result) }
items[#items + 1] = { "stmt", tail }

replace(FUNCTION, assemble(items))
