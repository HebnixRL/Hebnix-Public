-- Queue casual and competitive together.
-- The play menu sends what MatchmakingViewFilter_MenuTree_TA.GetAccessiblePlaylists returns:
-- the ticked, enabled playlists among the current folder's buttons. While Hebnix's toggle is
-- on, this makes it look at the buttons of every folder instead:
--   OfType(LastPlaylistFolder.ChildNodes, ..)
--     ->  OfType(toggle == "1" ? MenuTreeBuilder.AllNodes : LastPlaylistFolder.ChildNodes, ..)
-- Each button holds the playlist live on it now, so old ticks for modes with no button are
-- left out. The toggle is read while the game runs, so it needs no restart. The longer
-- expression moves the end of the function's one `if`, so that jump moves with it.
local FUNCTION = "MatchmakingViewFilter_MenuTree_TA.GetAccessiblePlaylists"
local END_OF_IF = 0x19e

local old = old_script(FUNCTION)
local code = bytes(old)

local function u16(n) return string.pack("<H", n) end

-- obj.member as the function already writes it: 0x19, object (0x01 field of this object,
-- 0x2b local), size, return property, member. Three references.
local function read(variable)
  local pattern = "\x19\x00" .. variable .. "(....)\x09\x00(....)\x00\x01%2"
  local from, to = code:find(pattern)
  assert(from and not code:find(pattern, to + 1), "GetAccessiblePlaylists changed in this RL version")
  return from, to
end

local all_from, all_to = read("\x01") -- MenuTreeBuilder.AllNodes
local child_from, child_to = read("%\x2b") -- LastPlaylistFolder.ChildNodes (0x2b is "+", so escaped)
local all = piece(code:sub(all_from, all_to), 3)
local child = piece(code:sub(child_from, child_to), 3)

-- cond ? all : child, where cond is live("...") == "1"
local on = E("\xcc", live("mods.queue-casual-competitive"), "\x1f1\x00\x16")
local choice = E("\x45", on, u16(mem(all)), all, u16(mem(child)), child)

local jump = "\x07" .. u16(END_OF_IF)
local at = code:find(jump, 1, true)
assert(at and at < child_from and not code:find(jump, at + 1, true),
  "GetAccessiblePlaylists' jump differs in this RL version")

local changed = code:sub(1, at - 1) .. "\x07" .. u16(END_OF_IF + mem(choice) - mem(child))
  .. code:sub(at + 3, child_from - 1) .. bytes(choice) .. code:sub(child_to + 1)
replace(FUNCTION, piece(changed, refs(old) - refs(child) + refs(choice)))
