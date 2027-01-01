-- stadium_tv puts a window, such as a browser with Instagram reels, on the screens outside
-- Champions Field. The browser script in assets/ tells it where the reel is on the page and
-- does what the keys ask for.
local plugin = {}

local LOOKS = {
    "Stretch to fill the screen",
    "Stretch a little, blurred sides",
    "Whole reel, blurred sides",
    "Fill the screen, cut off the rest",
}
local FITS = { "stretch", "half", "whole", "crop" }
local LOOK_NAMES = { "Stretched", "Stretched a little", "Whole reel", "Cut to fit" }

-- setting, label, default key, what the key does, what it does while the second key is held
local KEYS = {
    { "stv_key_up", "Previous reel (with the second key: start it again)", "up", "up", "restart" },
    { "stv_key_down", "Next reel", "down", "down", nil },
    { "stv_key_right", "Like (with the second key: 5 seconds ahead)", "right", "like", "forward" },
    { "stv_key_left", "Comments (with the second key: 5 seconds back)", "left", "comments", "back" },
    { "stv_key_look", "With the second key: another look", "f9", nil, "look" },
}
local SECOND_KEY = "stv_key_second"
local SECOND_DEFAULT = "left shift"

local STEADY = 500 -- milliseconds the page must keep still, so the picture doesn't chase a scroll

local windows = {}  -- what the picker lists
local capture = nil -- the window being shown
local shown = nil   -- the layout on the screens, to send only changes
local problem = nil -- why nothing is showing
local view = nil    -- {ratio, reel, comments} as last told by the page
local view_at = 0   -- when it last changed
local held = {}     -- keys that were down on the last tick
local auto = nil    -- the auto-next setting the page was last told
local version = nil -- of the browser script

local function fit()
    local look = hebnix.get_string("stv_look", LOOKS[1])
    for i, name in ipairs(LOOKS) do
        if name == look then return FITS[i], i end
    end
    return FITS[1], 1
end

-- where things go on the screens, for the newest view of the page
local function layout()
    local look = fit()
    if not view then
        return { fit = "whole" }, "window"
    end
    local reel, comments = view.reel, view.comments
    local areas
    if not comments then
        areas = { { from = reel, fit = look } }
    else
        local overlap = math.min(reel[1] + reel[3], comments[1] + comments[3]) - math.max(reel[1], comments[1])
        if overlap > reel[3] * 0.2 then
            -- in a narrow window the comments cover the reel. It still goes first, as its edges
            -- are what the page is found by, and the comments go over it.
            areas = { { from = reel, fit = look }, { from = comments, fit = "whole" } }
        else
            areas = {
                { from = reel, to = { 0, 0, 0.4, 1 }, fit = look == "whole" and "whole" or "half" },
                { from = comments, to = { 0.4, 0, 0.6, 1 }, fit = "whole" },
            }
        end
    end
    return { page = view.ratio, areas = areas }, view.text .. look
end

local function show()
    if not capture then return end
    local options, key = layout()
    if key == shown then return end
    local ok, err = pcall(hebnix.tv.show, capture, options)
    if ok then
        shown, problem = key, nil
    else
        shown, problem = nil, tostring(err):match("^[^\n]*")
    end
end

local function stop()
    if capture then
        hebnix.capture.window_capture_stop(capture)
        capture = nil
    end
    shown = nil
    hebnix.tv.off()
end

local function start(window)
    stop()
    problem = nil
    capture = hebnix.capture.window_capture_start(window.id, { fps = 30, cursor = false })
    if capture then
        show()
        if problem then
            local why = problem
            stop()
            problem = why
        end
    else
        problem = "That window can't be shared."
    end
end

local function tell_auto()
    auto = hebnix.get_bool("stv_auto", true)
    hebnix.tv.send(auto and "auto on" or "auto off")
end

local function next_look()
    local _, i = fit()
    i = i % #LOOKS + 1
    hebnix.set("stv_look", LOOKS[i])
    hebnix.toast("Stadium TV: " .. LOOK_NAMES[i])
end

local function act(command)
    if command == "look" then
        next_look()
    elseif not hebnix.tv.send(command) then
        hebnix.toast("Stadium TV: no reels page is listening. Is the browser script installed?")
    end
end

local function check_keys()
    local second = hebnix.is_bind_pressed(hebnix.get_string(SECOND_KEY, SECOND_DEFAULT))
    for _, key in ipairs(KEYS) do
        local down = hebnix.is_bind_pressed(hebnix.get_string(key[1], key[3]))
        if down and not held[key[1]] then
            local command = key[4]
            if second then command = key[5] end
            if command and hebnix.rl_focused() then act(command) end
        end
        held[key[1]] = down
    end
end

-- "view 1.25,left,top,width,height" and four more numbers while the comments are open
local function read_view(text)
    local n = {}
    for number in text:gmatch("[^,]+") do
        n[#n + 1] = tonumber(number)
    end
    if #n ~= 5 and #n ~= 9 then return end
    if n[1] <= 0 or n[4] <= 0 or n[5] <= 0 or (n[8] and (n[8] <= 0 or n[9] <= 0)) then return end
    if view and view.text == text then return end
    view = {
        text = text,
        ratio = n[1],
        reel = { n[2], n[3], n[4], n[5] },
        comments = n[6] and { n[6], n[7], n[8], n[9] } or nil,
    }
    view_at = hebnix.unix_millis()
end

function plugin.on_load()
    windows = hebnix.capture.windows()
    -- keeps a browser script that is already installed connected
    local ok, err = pcall(hebnix.tv.script, "stadium-tv.user.js")
    if ok then
        hebnix.tv.send("report") -- a page that stayed connected says again where things are
    else
        problem = tostring(err):match("^[^\n]*")
    end
end

function plugin.on_unload()
    stop()
end

function plugin.on_ws_message(id, text)
    if id ~= "tv" then return end
    local kind, rest = text:match("^(%a+) ?(.*)$")
    if kind == "hello" then
        version = rest
        tell_auto()
    elseif kind == "view" then
        read_view(rest)
    elseif kind == "note" then
        hebnix.log("browser: " .. rest:sub(1, 100))
    end
end

function plugin.on_tick()
    if not capture then return end
    if not hebnix.capture.window_capture_active(capture) then
        stop()
        problem = "The window is no longer shared: it was closed, or the picker was cancelled."
        return
    end
    if not view or hebnix.unix_millis() - view_at > STEADY then show() end
    if auto ~= hebnix.get_bool("stv_auto", true) then tell_auto() end
    check_keys()
end

function plugin.on_settings(ui)
    ui.label("Shows a window on the three screens outside Champions Field.")
    local status = hebnix.tv.status()
    if problem then
        ui.colored_label("#e74c3c", problem)
    elseif not capture then
        ui.colored_label("#e0a030", "Nothing is shared.")
    elseif not hebnix.capture.window_capture_frame(capture) then
        ui.colored_label("#e0a030", "Waiting for the window...")
    elseif view and not status.page_found and status.game then
        ui.colored_label("#e0a030", "Looking for the reel in the window...")
    elseif status.game then
        ui.colored_label("#2ecc71", string.format("On the screens, %.0f pictures a second.", status.fps))
    else
        ui.colored_label("#2ecc71", "Ready. Load a map on Champions Field.")
    end

    ui.space(6)
    local titles, by_title = {}, {}
    for _, window in ipairs(windows) do
        local title = window.process ~= "" and (window.title .. " (" .. window.process .. ")") or window.title
        if not by_title[title] then
            titles[#titles + 1] = title
            by_title[title] = window
        end
    end
    local picked = #titles > 0 and ui.combo_box("stv_window", "Window", titles) or nil
    if ui.button("Refresh the list") then windows = hebnix.capture.windows() end
    if capture then
        if ui.button("Stop sharing") then stop() end
    elseif picked and ui.button("Share this window") then
        start(by_title[picked])
    end

    ui.space(6)
    ui.combo_box("stv_look", "Look", LOOKS)
    ui.checkbox("stv_auto", "Go to the next reel when one ends", true)

    ui.space(6)
    ui.heading("Instagram reels")
    if status.page then
        ui.colored_label("#2ecc71", "Browser script connected" .. (version and (", version " .. version) or "") .. ".")
    else
        ui.colored_label("#e0a030", "Browser script not connected.")
        ui.label("Without it the whole window is shown and the keys do nothing. Install Violentmonkey in "
            .. "the browser, open the address below there, then reload Instagram.")
    end
    if ui.button("Install the browser script") then
        local ok, address = pcall(hebnix.tv.script, "stadium-tv.user.js")
        if ok then
            hebnix.open_url(address)
        else
            problem = tostring(address):match("^[^\n]*")
        end
    end
    ui.label("http://127.0.0.1:17896/script.user.js")

    ui.space(6)
    ui.label("These keys work while Rocket League has the focus. The game gets them too.")
    for _, key in ipairs(KEYS) do
        ui.keybind(key[1], key[2], key[3])
    end
    ui.keybind(SECOND_KEY, "Second key, held", SECOND_DEFAULT)
end

return plugin
