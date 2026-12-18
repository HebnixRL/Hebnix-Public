-- Startup music: swaps the title (startup) track for Primate & Nersha - Gravity, with its cover.
--
-- Two parts:
--  1. A hook in MusicTheme_TA.ApplyIcons. GFxData_MusicPlayer_TA.HandleThemeChange runs every
--     theme through it (`MusicTheme = InTheme.ApplyIcons()`) before it reads TitleTracks, and the
--     theme can be the one the server sends (MusicThemeConfig via PsyNetStaticData), which
--     replaces the one shipped in the package. The hook overwrites TitleTracks[0].Track and .Icon
--     with Gravity just before ApplyIcons returns, so it wins online and offline.
--     (A write past the end of a dynamic array grows it, so a theme with no title track gets one.)
--  2. Same-size data writes into the shipped theme archetype (what plays offline), plus its
--     NeverPlayInFirstTracklist so the shuffle doesn't open on Gravity right after the startup
--     screen. Skipped if the archetype's layout isn't one this patch knows; the hook still works.
--
-- To use another song, change SONG and COVER to any AkSoundCue and Texture path in TAGame.upk
-- (RLedit versions are the ones the stock title tracks use).

local SONG = "MX_OST_Season24.PrimateAndNersha_Gravity_RLedit"
local COVER = "UI_MusicPlaylistThumbs.ArtistSingles.PrimateAndNersha_Gravity"
-- Optional extras, off at 0. Hebnix fills them from its Startup Music page.
local START_SECONDS = 0.0 -- start the song this many seconds in
local LOGO_SECONDS = 0.0 -- how long the startup logo shows (the game clamps it to 2.5 to 5 s)
local STOCK_SONG = "MX_OST_Monstercat_Vol2020.Slushii_AllINeed_RLEdit"
local STOCK_COVER = "UI_MusicPlaylistThumbs.ArtistSingles.Slushii_AllINeed"

-- ---- 1. the hook --------------------------------------------------------------------------

local APPLY_ICONS = "MusicTheme_TA.ApplyIcons"
-- ApplyIcons ends `return self; return;`: Return Self, Return ReturnNothing(prop), EndOfScript
local TAIL = 9

local code = bytes(old_script(APPLY_ICONS))
assert(code:sub(-TAIL, -6) == "\x04\x17\x04\x3a" and code:sub(-1) == "\x4c",
  "MusicTheme_TA.ApplyIcons changed in this RL version")

local ZERO = "\x25"
local title_tracks = E("\x01", ref("MusicTheme_TA.TitleTracks"))
-- TitleTracks[0].<prop> = value: StructMember, no skip, assignment target, element 0
local function set_first(prop, value)
  return E("\x0f", E("\x35", ref("MusicTheme_TA.PlaylistTrack." .. prop), ref("MusicTheme_TA.PlaylistTrack"),
    "\x00\x01", "\x57\x00\x00", ZERO, title_tracks), E("\x20", value))
end

local hook = E(set_first("Track", ref(SONG)), set_first("Icon", ref(COVER)))
if LOGO_SECONDS > 0 then
  -- StartupLogoDisplayDurationMS belongs to PlaylistTitleTrack, the struct TitleTracks holds
  hook = E(hook, E("\x0f", E("\x35", ref("MusicTheme_TA.PlaylistTitleTrack.StartupLogoDisplayDurationMS"),
    ref("MusicTheme_TA.PlaylistTitleTrack"), "\x00\x01", "\x57\x00\x00", ZERO, title_tracks),
    E("\x1e", string.pack("<f", LOGO_SECONDS * 1000))))
end
insert_before_tail(APPLY_ICONS, hook, TAIL)

-- ---- 1b. start time ------------------------------------------------------------------------
-- PlayMusicTrack(Track) plays the cue; while the title tracks are active (bTitleTracksActive,
-- which the game clears once the first one finishes) it then calls
-- AkMusicDevice.Seek(Track.Cue, START_SECONDS). Inserted before the function's closing
-- `return`, so no jump target moves; the function's own jumps to its end land on the new code.
if START_SECONDS > 0 then
  local PLAY = "GFxData_MusicPlayer_TA.PlayMusicTrack"
  local old_play = old_script(PLAY)
  local END = "\x04\x0b\x4c" -- return; Nothing; EndOfScript
  assert(bytes(old_play):sub(-3) == END, "GFxData_MusicPlayer_TA.PlayMusicTrack changed in this RL version")
  local function u16(n) return string.pack("<H", n) end
  local cue = E("\x5e", E("\x19\x00", E("\x2b", ref(PLAY .. ".Track")), u16(9), ref("MusicTrack_TA.Cue"), "\x00",
    E("\x01", ref("MusicTrack_TA.Cue"))))
  local call = E("\x1c", ref("AkAudio.AkMusicDevice.Seek"), E(cue, E("\x1e", string.pack("<f", START_SECONDS))), "\x16")
  local seek = E("\x5e", E("\x12\x00", E("\x20", ref("AkAudio.AkMusicDevice")), u16(mem(call)), NULL, "\x00", call))
  local active = E("\x2d", E("\x01", ref("GFxData_MusicPlayer_TA.bTitleTracksActive")))
  insert_before_tail(PLAY, assemble({ { "jn", "done", active }, { "stmt", seek }, { "lbl", "done" } }, mem(old_play) - 3), 3)
end

-- ---- 2. the shipped theme (offline) ---------------------------------------------------------

local THEME = "Archetypes.Misc.MusicPlaylist_Default"
-- the archetype's layout shifts when the game updates, so try the known layouts:
-- {TitleTracks[1].Track value, NeverPlayInFirstTracklist value}
local LAYOUTS = { {252, 316}, {256, 320} }

local old = data(THEME)
local function at(off) return old:sub(off + 1, off + 4) end

local stock = bytes(E(ref(STOCK_SONG)))
local stock_cover = bytes(E(ref(STOCK_COVER)))
for _, l in ipairs(LAYOUTS) do
  -- the cover is the Icon property right after Track (8 name + 8 type + 4 size + 4 index)
  local icon = l[1] + 28
  if at(l[1]) == stock and at(l[2]) == stock and at(icon) == stock_cover then
    local song = bytes(E(ref(SONG)))
    write(THEME, l[1], song)
    write(THEME, l[2], song)
    write(THEME, icon, bytes(E(ref(COVER))))
    break
  end
end
