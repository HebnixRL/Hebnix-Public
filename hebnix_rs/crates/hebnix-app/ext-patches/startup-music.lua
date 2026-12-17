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

insert_before_tail(APPLY_ICONS, E(set_first("Track", ref(SONG)), set_first("Icon", ref(COVER))), TAIL)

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
