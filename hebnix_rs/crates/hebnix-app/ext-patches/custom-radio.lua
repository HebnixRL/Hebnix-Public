-- Custom Radio: the player's own playlists and songs in the in-game music player.
-- Hebnix writes the tables below (custom_radio/install.rs) and builds the matching sound banks.
--
--   CUES       { cue, stock event, new event }   a sound cue the game has spare, per song
--   COVERS     { texture, offset, file }         spare 256x256 covers, pixels handed in by Hebnix
--   PLAYLISTS  { number, label, icon, tracks = { { cue, icon } } }
--   TITLES     { marker, title, artist }         label/title/artist are string constants
--
--[[DATA]]

local END = "\x04\x0b\x4c" -- return; Nothing; EndOfScript

local function u16(n) return string.pack("<H", n) end
local function var(r) return E("\x01", r) end
local function ctx(obj, member, ret) return E("\x19\x00", obj, u16(mem(member)), ret or NULL, "\x00", member) end
local function let(dst, src) return E("\x0f", dst, src) end
local function element(array, index) return E("\x57\x00\x00", index, array) end
local function length(array) return E("\x57\x01", array) end
-- array.Add(1). Writing one past the end does not grow an out parameter or a member of another object
local function add(array) return E("\x57\x06", array, "\x26\x16") end

-- ---- 1. point each borrowed cue at its new event (same length, zero padded) ------------------

for _, c in ipairs(CUES) do
  local cue, stock, event = c[1], c[2], c[3]
  local at = data(cue):find(stock .. "\0", 1, true)
  assert(at and #event <= #stock, cue .. " changed in this RL version")
  write(cue, at - 1, event .. string.rep("\0", #stock - #event))
end

for _, c in ipairs(COVERS) do write(c[1], c[2], file(c[3])) end

-- ---- 2. the playlists -----------------------------------------------------------------------
-- MergePlaylists(DefaultPlaylists, NewPlaylists) builds the radio's list on every theme load.
-- Append to NewPlaylists (a fresh array each call, so nothing piles up). The function has no
-- jumps, so code can go in front of it.

local MERGE = "GFxData_MusicPlayer_TA.MergePlaylists"
local list = E("\x46", ref(MERGE .. ".NewPlaylists")) -- out parameter
local struct = ref("GFxData_MusicPlayer_TA.GFxMusicPlaylist")
local last = E("\x93", length(list), "\x26", "\x16") -- Length - 1
local function entry(prop, index, target)
  return E("\x35", ref("GFxData_MusicPlayer_TA.GFxMusicPlaylist." .. prop), struct,
    "\x00", target and "\x01" or "\x00", element(list, index))
end

local playlist_class = ref("MusicPlaylist_TA")
local tracks = ref("MusicPlaylist_TA.Tracks")
local icon = ref("MusicPlaylist_TA.Icon")
local playlist = entry("Playlist", last)
local track_struct = ref("MusicTheme_TA.PlaylistTrack")
local function track(prop, index)
  return E("\x35", ref("MusicTheme_TA.PlaylistTrack." .. prop), track_struct, "\x00\x01",
    element(ctx(playlist, var(tracks), tracks), index))
end
-- the game saves which playlists are on by name, so each gets its own (name + instance number)
local base_name = name("MusicPlaylist_TA"):sub(1, 4)

local build = {}
for _, p in ipairs(PLAYLISTS) do
  build[#build + 1] = add(list)
  build[#build + 1] = let(entry("Label", last, true), p.label)
  -- NewPlaylists[last].Playlist = new(self) MusicPlaylist_TA
  build[#build + 1] = let(entry("Playlist", last, true), E("\x11\x17\x0b\x0b\x20", playlist_class, "\x0b"))
  build[#build + 1] = let(ctx(playlist, var(icon)), E("\x20", ref(p.icon)))
  for i, t in ipairs(p.tracks) do
    local index = E("\x2c", string.char(i - 1))
    build[#build + 1] = add(ctx(playlist, var(tracks)))
    build[#build + 1] = let(track("Track", index), E("\x20", ref(t.cue)))
    build[#build + 1] = let(track("Icon", index), E("\x20", ref(t.icon)))
  end
  build[#build + 1] = let(entry("Icon", last, true), E("\x20", ref(p.icon)))
  build[#build + 1] = let(entry("PlaylistName", last, true), E("\x21", base_name .. string.pack("<i4", p.number)))
  build[#build + 1] = E("\x14\x2d", entry("bSelected", last, true), "\x27")
end

local old_merge = old_script(MERGE)
assert(bytes(old_merge):sub(-1) == "\x4c", MERGE .. " changed in this RL version")
build[#build + 1] = old_merge
replace(MERGE, E(table.unpack(build)))

-- ---- 3. the now-playing title ---------------------------------------------------------------
-- HandleTrackStart localises the title from the song's marker, which has no text for ours.

local START = "GFxData_MusicPlayer_TA.HandleTrackStart"
local old_start = old_script(START)
assert(bytes(old_start):sub(-3) == END, START .. " changed in this RL version")
local marker = E("\x2b", ref(START .. ".FileMarker"))
local title = var(ref("GFxData_MusicPlayer_TA.TrackTitle"))
local artist = var(ref("GFxData_MusicPlayer_TA.TrackArtist"))

local code = {}
for i, t in ipairs(TITLES) do
  local done = "t" .. i
  code[#code + 1] = { "jn", done, E("\xcc", marker, E("\x1f", t[1], "\x00"), "\x16") }
  code[#code + 1] = { "stmt", let(title, t[2]) }
  code[#code + 1] = { "stmt", let(artist, t[3]) }
  code[#code + 1] = { "lbl", done }
end
insert_before_tail(START, assemble(code, mem(old_start) - 3), 3)
