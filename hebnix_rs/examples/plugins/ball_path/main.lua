-- ball_path draws where the ball is going in the game itself, red when it ends in a goal
local plugin = {}

local SECONDS, COLOR, MARKS = "ball_path_seconds", "ball_path_color", "ball_path_marks"

-- what was last sent, and ticks until it is sent again: the game forgets it when it restarts
local sent = nil
local wait = 0

local function options()
    return {
        seconds = hebnix.get_number(SECONDS, 3),
        color = hebnix.get_string(COLOR, "#32a0ff"),
        marks = hebnix.get_bool(MARKS, true),
    }
end

function plugin.on_tick()
    local o = options()
    local now = string.format("%.2f %s %s", o.seconds, o.color, tostring(o.marks))
    wait = wait - 1
    if now == sent and wait > 0 then return end
    wait = 300
    if hebnix.rl_connected() and pcall(hebnix.ball.show_path, o) then
        sent = now
    end
end

function plugin.on_unload()
    pcall(hebnix.ball.show_path, false)
end

function plugin.on_settings(ui)
    ui.label("Draws the ball's path in game. Needs Chat functions and Extended plugins on, and the Stats API.")
    ui.space(6)
    ui.slider(SECONDS, "Seconds ahead", 1, 6, 3)
    ui.color_picker(COLOR, "Color", "#32a0ff")
    ui.checkbox(MARKS, "Mark bounces", true)
end

return plugin
