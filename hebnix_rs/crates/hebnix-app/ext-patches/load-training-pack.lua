-- Load training pack: open a custom training pack from its code, from any menu.
--
-- A plugin calls hebnix.stats_send("LoadReplay", {TrainingCode = "XXXX-XXXX-XXXX-XXXX"}) and gets a
-- TrainingPackLaunch event back once the game has taken the code.
--
-- SocketCommand_LoadReplay_TA.CanApply sees that key first, and does what the Training Browser does:
--
--   if (CommandJson.HasKey("TrainingCode")) {
--     Filename = CommandJson.GetStringValue("TrainingCode");
--     if (Store.GetObject(class'GFxData_TrainingModeBrowser_TA') == None)
--       Store.CreateObject(class'GFxData_TrainingModeBrowser_TA');
--     Pack = Store.CreateObject(class'GFxData_TrainingMode_TA');
--     if (Pack == None) return false;
--     Pack.SaveData.TrainingData.Code = Filename;
--     Pack.Play('None', true);          // downloads, saves and opens the pack
--     Path = "{\"Event\":\"TrainingPackLaunch\",\"Data\":{\"Accepted\":true}}";
--     Exporter.SendDataToSockets(Path); // tells plugins that the patch is here
--     return false;                     // there is no replay to load
--   }
--
-- A game without this patch finds no FileName or Path in the command and ignores it, so
-- a plugin can always send it. A real LoadReplay command works as before.
--
-- The function has no local variables to spare, so the CommandJson parameter, not needed
-- after its code is read, holds Pack. Filename and Path belong to this one command object.

local FUNCTION = "SocketCommand_LoadReplay_TA.CanApply"
local BROWSER = "GFxData_TrainingModeBrowser_TA"
local PACK = "GFxData_TrainingMode_TA"
local STORE = "ProjectX.GFxDataStore_X"

local function u16(n) return string.pack("<H", n) end
local function str(s) return E("\x1f", s, "\x00") end
local function var(path) return E("\x01", ref(path)) end
local function param(name) return E("\x2b", ref(FUNCTION .. "." .. name)) end
local function class(path) return E("\x20", ref(path)) end
local function call(path, args) return E("\x1c", ref(path), args or "", "\x16") end
local DEFAULT, NONE = "\x48", "\x2a"
-- 0xcf is object ==, 0xce is !=: the game runs `if (ReplayViewer 0xce None) ReplayViewer.SetSlomo(..)` in SocketCommand_GameSpeed_TA.Apply
local function is_none(object) return E("\xcf", object, NONE, "\x16") end
-- a line in Launch.log, written the way the original function logs its error
local function log(text) return E("\xe7", str("LoadTrainingPack: " .. text), "\x21" .. name("StatsAPI"), DEFAULT, "\x16") end

-- target.member; `result` is the member's value property, NULL when it is not used
local function ctx(target, member, result) return E("\x19\x00", target, u16(mem(member)), result, "\x00", member) end
local function static(class_path, member, result)
  return E("\x12\x00", class(class_path), u16(mem(member)), result, "\x00", member)
end
local function get(target, path) return ctx(target, var(path), ref(path)) end
local function ask(target, path, args) return ctx(target, call(path, args), ref(path .. ".ReturnValue")) end
local function stmt(p) return E("\x5e", p) end    -- starts every outermost context, as in the game

-- the same shell the game's SocketCommand_TA.GetReplayViewer finds
local singleton = E("\x1c", ref("Core.Object.GetSingleton"), class("ProjectX.OnlineGame_X"), "\x16")
local player = stmt(get(ask(singleton, "ProjectX.OnlineGame_X.GetPrimaryPlayer"), "Core.Object.Outer"))
local engine = static("ProjectX.GFxEngine_X", call("ProjectX.GFxEngine_X.GetInstance", DEFAULT),
  ref("ProjectX.GFxEngine_X.GetInstance.ReturnValue"))
local shell = ask(engine, "ProjectX.GFxEngine_X.GetShell", player)
local store = get(shell, "ProjectX.GFxShell_X.DataStore")

local code, reply = var("SocketCommand_LoadReplay_TA.Filename"), var("SocketCommand_LoadReplay_TA.Path")
local json, pack = param("CommandJson"), param("CommandJson")
local key = str("TrainingCode")
local function create(path) return stmt(ask(store, STORE .. ".CreateObject", E(class(path), DEFAULT, DEFAULT))) end

local training = get(get(pack, PACK .. ".SaveData"), "SaveData_GameEditor_Training_TA.TrainingData")
local exporter = E("\x2e", ref("MatchStatsExporter_TA"), "\x1c", ref("Core.Object.FindObject"),
  str("Transient.MatchStatsExporter_TA_0"), class("MatchStatsExporter_TA"), "\x16")
local RETURN_FALSE = E("\x04\x28")

local head = assemble({
  { "jn", "replay", stmt(ask(json, "Engine.JsonObject.HasKey", key)) },
  { "stmt", E("\x0f", code, stmt(ask(json, "Engine.JsonObject.GetStringValue", key))) },
  { "jn", "browser", is_none(stmt(ask(store, STORE .. ".GetObject", E(class(BROWSER), DEFAULT)))) },
  { "stmt", create(BROWSER) },
  { "lbl", "browser" },
  { "stmt", E("\x0f", pack, create(PACK)) },
  { "jn", "play", is_none(pack) },
  { "stmt", log("the game did not create the pack") },
  { "stmt", RETURN_FALSE },
  { "lbl", "play" },
  { "stmt", log("opening the pack") },
  { "stmt", E("\x0f", stmt(get(training, "TrainingEditorData_TA.Code")), code) },
  { "stmt", stmt(ctx(pack, call(PACK .. ".Play", E("\x21" .. name("None"), "\x27")), NULL)) },
  { "stmt", log("sent to Play") },
  { "stmt", E("\x0f", reply, str('{"Event":"TrainingPackLaunch","Data":{"Accepted":true}}')) },
  { "stmt", stmt(ctx(exporter, call("MatchStatsExporter_TA.SendDataToSockets", reply), NULL)) },
  { "stmt", RETURN_FALSE },
  { "lbl", "replay" },
})

-- the original, rebuilt behind the new part because its two jumps have to move
local old = old_script(FUNCTION)
local original = bytes(old)
assert(#original == 94 and mem(old) == 106, FUNCTION .. " changed in this Rocket League version, or is patched already")
assert(original:sub(1, 1) == "\x07" and original:sub(2, 3) == u16(93), FUNCTION .. ": the first jump is different")
local rest = piece(original:sub(4), refs(old))
replace(FUNCTION, E(head, "\x07", u16(93 + mem(head)), rest))
