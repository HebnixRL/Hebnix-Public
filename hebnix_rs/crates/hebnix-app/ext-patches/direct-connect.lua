-- Direct connect: type `!connect <address>` in the text chat and the game runs
-- `open <address>`, so you join a match by IP, e.g. `!connect 203.0.113.7:7777`.
-- Extra URL options go on the end the way `open` takes them: `!connect 203.0.113.7:7777?Lan`.
-- The message is not sent to anyone.
--
-- Needs a text chat (a match or freeplay), and the host has to forward UDP 7777 to their PC.
-- Hooks GFxData_Chat_TA.DispatchChatMessage, where every message you send goes through before
-- PlayerControllerBase_TA.Say_TA. The call runs on that same player controller, copied from
-- the game's own Say_TA call.

local FUNCTION = "GFxData_Chat_TA.DispatchChatMessage"
local COMMAND = "!connect "
local END = "\x04\x0b\x4c" -- return; Nothing; EndOfScript

local function u16(n) return string.pack("<H", n) end
local function lit(s) return E("\x1f", s, "\x00") end
-- int(byte n)
local function byte_int(n) return E("\x38\x3a\x24", string.char(n)) end

local old = old_script(FUNCTION)
local code = bytes(old)
assert(code:sub(-3) == END, FUNCTION .. " changed in this RL version")

-- the game's own `PlayerControllerBase_TA(Shell.Player.Actor).Say_TA(..)` statement:
--   5E 19 01 <cast of Shell.Player.Actor> <skip> <return property> 00 <call>
local statement = string.find(code, "\x5e\x19\x01\x2e", 1, true)
local say = string.find(code, "\x1b" .. name("Say_TA"), 1, true)
assert(statement and say and statement < say, FUNCTION .. ": the Say_TA call was not found")
assert(code:sub(say - 5, say - 1) == "\0\0\0\0\0", FUNCTION .. ": the Say_TA call has a different shape")
-- up to the skip: 6 object references (the cast class, then Shell, Player, Actor each twice)
local controller = piece(code:sub(statement, say - 8), 6)
assert(mem(controller) == say - 7 - statement + 6 * 4, FUNCTION .. ": the controller expression has a different size")

-- ConsoleCommand("open " $ Mid(Message, 9, 255), false), as Hebnix's !map runs servertravel
local message = E("\x2b", ref(FUNCTION .. ".Message"))
local rest = E("\xd0", message, byte_int(#COMMAND), byte_int(255), "\x16")
local console = E("\x1b", name("ConsoleCommand"), "\xf8", lit("open "), rest, "\x16", "\x28", "\x16")
local connect = E(controller, u16(mem(console)), ref("Engine.Actor.ConsoleCommand.ReturnValue"), "\x00", console)

-- Left(Message, 9) ~= "!connect "
local is_connect = E("\xbf\x80", message, byte_int(#COMMAND), "\x16", lit(COMMAND), "\x16")

-- if it is a !connect, open it and return before the message is sent; the rest is the original
local head = assemble({
  { "jn", "send", is_connect },
  { "stmt", connect },
  { "stmt", E("\x04\x0b") },
  { "lbl", "send" },
})
replace(FUNCTION, E(head, old))
