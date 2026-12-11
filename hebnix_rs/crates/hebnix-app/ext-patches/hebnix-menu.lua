-- Hebnix's in-game menu: a HEBNIX tab in the game's Settings (the hidden Dev tab, rebuilt).
-- The movie (hebnix-menu.swf, sources in hebnix-menu\) calls Clubs.StripInvalidCharacters,
-- which this patch turns into a two-way bridge before the stock body runs:
--   "HbxMenu"          -> the text of <install>\TAGame\HbxMenu.txt (LoadFileToString resolves
--                         ..\..\ from Binaries\Win64)
--   "HbxMenuDo|<id>"   -> saves <id> to Documents\My Games\Rocket League\TAGame\HbxMenuAct.txt
--                         (SaveStringToFile resolves from Documents), returns ""
-- Anything else is the stock call, so club names are still cleaned.
-- Needs the LoadFileToString name, which Hebnix's live features or Workshop menu rename into a
-- spare slot. This patch doesn't claim that slot: if both features are removed, the slot goes
-- back to its old name and the menu stops reading, so Remove and Apply this patch again then.
movie("GFX_SettingsMenu_SF.upk", "GFX_SettingsMenu.SettingsMenu", "hebnix-menu.swf",
  "14a5088188e2033d2f61e7de7fd3abaef150cd7f5c9a865312c812fa82bc20ba")
-- HEBNIX SETTINGS in the main menu and the pause menu open Settings on that tab (group "DEV")
movie("GFX_MainMenu_SF.upk", "GFX_MainMenu.MainMenu", "hebnix-mainmenu.swf",
  "14f5a8b339d1ffac17c5cf597e1ec1922d55bacb751abb5905749a76082d51d8")
movie("GFX_MidGameMenu_SF.upk", "GFX_MidGameMenu.MidgameMenu", "hebnix-pausemenu.swf",
  "7e9dbf3bb51d37152bf8326a2208e2f4a48d573481b111a9e9af093bcb87a724")

local FUNCTION = "GFxData_Clubs_TA.StripInvalidCharacters"
local MENU_FILE = "..\\..\\TAGame\\HbxMenu.txt"
local ACTION_FILE = "..\\..\\TAGame\\HbxMenuAct.txt"
local DO = "HbxMenuDo|"

local function u16(n) return string.pack("<H", n) end
local function native(op, ...) return E(string.char(op), E(...), "\x16") end
local function str(s) return E("\x1f", s, "\x00") end
local function int_const(n) return E("\x1d", string.pack("<i", n)) end
-- class'<class>'.static.<call>: the result goes to `ret` (NULL: none)
local function static(class, body, ret) return E("\x5e\x12\x00\x20", ref(class), u16(mem(body)), ret or NULL, "\x00", body) end
local STR_EQ, MID = 0xcc, 0xd0

local old = old_script(FUNCTION)
assert(bytes(old):sub(1, 4) == "\x04\x5e\x12\x00", FUNCTION .. " changed in this RL version")
local text = E("\x2b", ref(FUNCTION .. ".Text"))

-- LoadFileToString is native and only known by name here, so it's a virtual call (0x1b)
local load = static("Core.FileSystem", E("\x1b", name("LoadFileToString"), str(MENU_FILE), text, "\x16"))
local save_ret = ref("Core.FileSystem.SaveStringToFile.ReturnValue")
local save = E("\x0e", save_ret, static("Core.FileSystem",
  E("\x1c", ref("Core.FileSystem.SaveStringToFile"), str(ACTION_FILE), native(MID, text, int_const(#DO), "\x48"), "\x16")))

replace(FUNCTION, assemble({
  { "jn", "action", native(STR_EQ, text, str("HbxMenu")) },
  { "stmt", load },
  { "stmt", E("\x04", text) },
  { "lbl", "action" },
  { "jn", "stock", native(STR_EQ, native(MID, text, int_const(0), int_const(#DO)), str(DO)) },
  { "stmt", save },
  { "stmt", E("\x04", str("")) },
  { "lbl", "stock" },
  { "stmt", old },
}))
