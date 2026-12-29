-- Stadium TV: shows an image from a local web server on the TVs outside Champions Field.
--
-- The game can already put downloaded adverts on stadium screens (AdManager_TA). When a level
-- loads, its Kismet hands the screen meshes to RequestBillboardMeshUpdate, and 0.1 s later
-- BatchBillboardRequestsTimer asks PsyNet which adverts to show. The three TVs outside Champions
-- Field are in that list. This patch answers for them without asking PsyNet:
--
--   BatchBillboardRequestsTimer:
--     if (BillboardMeshUpdateRequests.Find('ZoneID', ZONE) != -1) {
--         CancelMapAds();                    // drops an advert request already on its way
--         WebImageCache.ReleaseImage(URL);   // so every map load asks the server again
--         CachedAdImages.Length = 0;
--         Ads.Length = 0; Ads.Length = 1;
--         Ads[0].ZoneID = ZONE; Ads[0].URL = URL;
--         CurrentAdIndex = -1;
--         GetNextImage();                    // the game's own download, then CompleteBillboardMeshRequests
--         return;
--     }
--     ...original...
--
--   CompleteBillboardMeshRequests, after it sets AdTexture on a screen:
--     if (BillboardRequest.ZoneID == ZONE) {
--         put the same picture in CustomAds, and set each of SCALARS on the screen's material
--     }
--
-- Moving pictures: once the still is up, the TVs keep asking for FRAME_URL, one request at a time,
-- and show each picture as soon as it is decoded. The server sets the pace by when it answers.
-- MapAdsState holds LOOPING (a value the game never uses) while this runs; the game's own
-- ClearAllRequests resets it before the next map loads, which ends the loop.
--
--   CompleteBillboardMeshRequests, at its end while LOOPING: keep the screen list, then
--     CreateArenaAdsRequest(); SetNextFrame(BatchBillboardRequestsTimer);
--   CreateArenaAdsRequest while LOOPING (borrowed because it has an array<string> local):
--     ImageDownloader = new OnlineImageDownloaderWeb;   // a new one has not seen the URL yet
--     ImageDownloader.RequestOnlineImages([FRAME_URL], MarkMapAdsResolved, true);
--   BatchBillboardRequestsTimer while LOOPING, once per game frame:
--     if the picture is there, put it on every TV and ask for the next; ask again after
--     RETRY_TICKS without one.
-- Every picture is a new texture, and the old ones stay in memory until the game's garbage
-- collection, so keep them small.
--
-- The TVs share advert zone 203 with a ribbon inside the stadium, so they get a zone of their own.
-- While the server is off, the game uses the copy in its web cache, or the normal Psyonix logo.
-- Maps without these TVs keep the original code path.
local URL = "http://127.0.0.1:17896/screen.png"
local FRAME_URL = "http://127.0.0.1:17896/frame.jpg"
local RETRY_TICKS = 600
local LOOPING = 3 -- EMapAdsState.MapAds_MAX
local MATERIAL = "CS_FX.Mat.TC_AdScreen_Goal_02_MIC"
local OLD_ZONE, ZONE = 203, 9203

-- The screen fades between two pictures: CustomAds (the Rocket League logo) and AdTexture (the
-- Psyonix logo, a 10 x 10 flipbook). Both get our picture with the same framing, so the fade has
-- nothing to show. A sprite sheet needs BAd_Columns / BAd_Rows set to its layout.
--
-- The TV's surface covers only part of the picture: u 0.033 to 0.920 and v 0.137 to 0.918,
-- measured on a test card in game. The material places it at uv * Tile + Pan / 2 (this fits the
-- game's own values and the test card). These fit the picture to the surface, less about 1%.
local TILE_U, TILE_V = 1.115, 1.265
local PAN_U, PAN_V = 2 * (0.5 - 0.4765 * TILE_U), 2 * (0.5 - 0.5275 * TILE_V)
local SCALARS = {
  { "BAd_Columns", 1.0 }, { "BAd_Rows", 1.0 },
  { "BTileU", TILE_U }, { "BTileV", TILE_V }, { "BPanU", PAN_U }, { "BPanV", PAN_V },
  { "TileU", TILE_U }, { "TileV", TILE_V }, { "PanU", PAN_U }, { "PanV", PAN_V },
}

local function u16(n) return string.pack("<H", n) end
local function i32(n) return string.pack("<i", n) end
-- obj.member: Context, no fail flag, object, skip, return property, size, member
local function ctx(obj, member, ret)
  return E("\x19\x00", obj, u16(mem(member)), ret or NULL, "\x00", member)
end
local function var(r) return E("\x01", r) end
local function call(fn, ...) return E("\x1c", fn, E(...), "\x16") end
local function chain(x) return E("\x5e", x) end
local function native(op, ...) return E(string.char(op), E(...), "\x16") end
local function int_const(n) return E("\x1d", i32(n)) end
local function float_const(f) return E("\x1e", string.pack("<f", f)) end
local function str(s) return E("\x1f", s, "\x00") end
local function let(dst, src) return E("\x0f", dst, src) end
local function length(array) return E("\x57\x01", array) end
local function field(prop, owner, base, target)
  return E("\x35", prop, owner, "\x00", target and "\x01" or "\x00", base)
end
local INT_EQ, INT_NE = 0x9a, 0x9b
local ZERO, ONE = E("\x25"), E("\x26")
local RETURN = E("\x04\x0b")
local NONE = E("\x2a")
local INT_ADD, INT_LT, INT_GT, OBJ_NE = 0x92, 0x96, 0x97, 0xce

local state = var(ref("AdManager_TA.MapAdsState"))
local downloader = var(ref("AdManager_TA.ImageDownloader"))
local index = var(ref("AdManager_TA.CurrentAdIndex"))
local function byte_const(n) return E("\x24", string.char(n)) end
local looping = native(INT_EQ, E("\x38\x3a"), state, E("\x38\x3a"), byte_const(LOOPING))
-- a delegate to one of this object's own functions
local function own(fn) return E("\x43", name(fn), NULL) end
local ask_for_frame = call(ref("AdManager_TA.CreateArenaAdsRequest"))
local next_tick = chain(E("\x12\x00\x20", ref("ProjectX.Timers_X"),
  u16(mem(call(ref("ProjectX.Timers_X.SetNextFrame"), own("BatchBillboardRequestsTimer")))), NULL, "\x00",
  call(ref("ProjectX.Timers_X.SetNextFrame"), own("BatchBillboardRequestsTimer"))))

-- Give the TVs their own advert zone in AdManager_TA's defaults.
do
  local defaults = "Default__AdManager_TA"
  local raw = data(defaults)
  local at = raw:find(MATERIAL .. "\0", 1, true)
  assert(at and not raw:find(MATERIAL .. "\0", at + 1, true), "the TV material is not listed exactly once")
  -- the ZoneID property: name, type IntProperty, size 4, array index 0, value
  local tag = raw:find(name("ZoneID") .. name("IntProperty") .. i32(4) .. i32(0), at, true)
  assert(tag and tag - at < 64, "the TV's ZoneID is not where it was")
  assert(raw:sub(tag + 24, tag + 27) == i32(OLD_ZONE), "the TV's zone is not " .. OLD_ZONE)
  write(defaults, tag + 24 - 1, i32(ZONE))
end

-- BatchBillboardRequestsTimer
do
  local path = "AdManager_TA.BatchBillboardRequestsTimer"
  local original = old_script(path)
  -- no jumps in it, so it can move down unchanged
  assert(bytes(original):sub(1, 3) == "\x5e\x19\x00" and bytes(original):sub(-3) == "\x04\x0b\x4c"
    and mem(original) == 0x5d, "BatchBillboardRequestsTimer changed in this RL version")

  local requests = var(ref("AdManager_TA.BillboardMeshUpdateRequests"))
  local ads = var(ref("AdManager_TA.Ads"))
  local info = ref("RPC_AdsGet_TA.AdInfo")
  local function first_ad(prop)
    return field(ref("RPC_AdsGet_TA.AdInfo." .. prop), info, E("\x57\x00\x00", ZERO, "\x01", ref("AdManager_TA.Ads")), true)
  end
  local wanted = E("\x21", name("ZoneID"), int_const(ZONE), "\x16")
  local found = E("\x57\x05", requests, "\x00", u16(mem(wanted)), wanted)

  local get = ref("Core.ObjectProvider.Get")
  local image_cache = ctx(call(ref("Core.Object.GetObjectProvider")),
    call(get, "\x20", ref("ProjectX.WebImageCache_X")), ref("Core.ObjectProvider.Get.ReturnValue"))

  local struct = "AdManager_TA.BillboardUpdateRequestData"
  local function of_request(prop)
    return field(ref(struct .. "." .. prop), ref(struct), E("\x57\x00\x00", index, requests))
  end
  local picture = chain(ctx(downloader,
    call(ref("IpDrv.OnlineImageDownloaderWeb.GetOnlineImageTexture"), str(FRAME_URL)),
    ref("IpDrv.OnlineImageDownloaderWeb.GetOnlineImageTexture.ReturnValue")))
  -- CompleteBillboardMeshRequests already gave each TV a material of its own
  local screen = E("\x2e", ref("Engine.MaterialInstanceConstant"), chain(ctx(of_request("Mesh"),
    call(ref("Engine.MeshComponent.GetMaterial"), of_request("MaterialIndex")),
    ref("Engine.MeshComponent.GetMaterial.ReturnValue"))))
  local function show(slot)
    return chain(ctx(screen, E("\x1b", name("SetTextureParameterValue"), slot, picture, "\x16")))
  end

  replace(path, assemble({
    { "jn", "idle", looping },
    { "jn", "waiting", native(OBJ_NE, picture, NONE) },
    { "stmt", let(index, ZERO) },
    { "lbl", "each" },
    { "jn", "shown", native(INT_LT, index, length(requests)) },
    { "jn", "skip", native(INT_EQ, of_request("ZoneID"), int_const(ZONE)) },
    { "stmt", show(E("\x21", name("AdTexture"))) },
    { "stmt", show(E("\x38\x60", str("CustomAds"))) },
    { "lbl", "skip" },
    { "stmt", let(index, native(INT_ADD, index, ONE)) },
    { "j", "each" },
    { "lbl", "waiting" },
    { "stmt", let(index, native(INT_ADD, index, ONE)) },
    { "jn", "again", native(INT_GT, index, int_const(RETRY_TICKS)) },
    { "lbl", "shown" },
    { "stmt", ask_for_frame },
    { "stmt", let(index, ZERO) },
    { "lbl", "again" },
    { "stmt", next_tick },
    { "stmt", RETURN },
    { "lbl", "idle" },
    { "jn", "original", native(INT_NE, found, int_const(-1)) },
    { "stmt", call(ref("AdManager_TA.CancelMapAds")) },
    { "stmt", chain(ctx(image_cache, call(ref("ProjectX.WebImageCache_X.ReleaseImage"), str(URL)))) },
    { "stmt", let(length(var(ref("AdManager_TA.CachedAdImages"))), ZERO) },
    { "stmt", let(length(ads), ZERO) },
    { "stmt", let(length(ads), ONE) },
    { "stmt", let(first_ad("ZoneID"), int_const(ZONE)) },
    { "stmt", let(first_ad("URL"), str(URL)) },
    { "stmt", let(var(ref("AdManager_TA.CurrentAdIndex")), int_const(-1)) },
    { "stmt", call(ref("AdManager_TA.GetNextImage")) },
    { "stmt", RETURN },
    { "lbl", "original" },
    { "stmt", original },
  }))
end

-- CompleteBillboardMeshRequests
do
  local path = "AdManager_TA.CompleteBillboardMeshRequests"
  local original = old_script(path)
  local code = bytes(original)
  -- The loop ends with IteratorNext (0x31) at 0x134 and IteratorPop (0x30) at 0x135.
  local NEXT, POP = 0x134, 0x135
  local tail_at = code:find("\x16\x31\x30\x0f\x57\x01\x01", 1, true)
  assert(tail_at and mem(original) == 0x150, "CompleteBillboardMeshRequests changed in this RL version")
  local head, tail = code:sub(1, tail_at), code:sub(tail_at + 1)
  local tail_refs = 2 -- BillboardMeshUpdateRequests, MarkMapAdsResolved
  local head_refs = refs(original) - tail_refs
  assert(#head + 4 * head_refs == NEXT, "the loop of CompleteBillboardMeshRequests moved")

  local request = E("\x2b", ref(path .. ".BillboardRequest"))
  local struct = "AdManager_TA.BillboardUpdateRequestData"
  local zone = field(ref(struct .. ".ZoneID"), ref(struct), request)
  local material = E("\x2b", ref(path .. ".MatInstConst"))
  local second = E("\x1b", name("SetTextureParameterValue"), "\x38\x60", str("CustomAds"),
    "\x2b", ref(path .. ".AdTexture"), "\x16")
  local items = {
    { "jn", "next", native(INT_EQ, zone, int_const(ZONE)) },
    { "stmt", chain(ctx(material, second)) },
    { "stmt", let(state, byte_const(LOOPING)) },
  }
  for _, s in ipairs(SCALARS) do
    -- StringToName: these names are not in TAGame.upk
    local set = E("\x1b", name("SetScalarParameterValue"), "\x38\x60", str(s[1]), float_const(s[2]), "\x16")
    items[#items + 1] = { "stmt", chain(ctx(material, set)) }
  end
  items[#items + 1] = { "lbl", "next" }
  local extra = assemble(items, NEXT)

  -- Everything that jumps to the end of the loop now has further to go.
  local moved, count
  moved, count = head:gsub("\x07" .. u16(NEXT):gsub("%W", "%%%0"), function() return "\x07" .. u16(NEXT + mem(extra)) end)
  assert(count == 2, "expected 2 jumps to the end of the loop, found " .. count)
  local exit_at = moved:find("\x48" .. u16(POP), 1, true)
  assert(exit_at == 13, "the loop's exit is not where it was")
  moved = moved:sub(1, exit_at) .. u16(POP + mem(extra)) .. moved:sub(exit_at + 3)

  -- After the loop: with a TV found, keep the list and start on the frames.
  local start = assemble({
    { "jn", "done", looping },
    { "stmt", ask_for_frame },
    { "stmt", let(index, ZERO) },
    { "stmt", next_tick },
    { "stmt", RETURN },
    { "lbl", "done" },
  }, POP + 1 + mem(extra))

  replace(path, E(piece(moved, head_refs), extra, tail:sub(1, 2), start, piece(tail:sub(3), tail_refs)))
end

-- CreateArenaAdsRequest
do
  local path = "AdManager_TA.CreateArenaAdsRequest"
  local original = old_script(path)
  local code = bytes(original)
  local OUT = 0xdb -- where its only jump goes
  local _, jumps = code:gsub("\x07" .. "\xdb%z", "")
  assert(mem(original) == 0x181 and jumps == 1 and code:sub(-7, -6) == "\x04\x3a", "CreateArenaAdsRequest changed in this RL version")

  local urls = E("\x2b", ref(path .. ".AllowedContentTypes"))
  local make = E("\x11\x0b\x0b\x0b\x20", ref("IpDrv.OnlineImageDownloaderWeb"), "\x0b")
  local request = E("\x1b", name("RequestOnlineImages"), urls, own("MarkMapAdsResolved"), "\x27", "\x16")
  local prefix = assemble({
    { "jn", "original", looping },
    { "stmt", let(downloader, make) },
    { "stmt", let(length(urls), ONE) },
    { "stmt", let(E("\x57\x00\x00", ZERO, urls), str(FRAME_URL)) },
    { "stmt", chain(ctx(downloader, request)) },
    { "stmt", E("\x04\x2a") },
    { "lbl", "original" },
  })
  local moved = code:gsub("\x07" .. "\xdb%z", function() return "\x07" .. u16(OUT + mem(prefix)) end)
  replace(path, E(prefix, piece(moved, refs(original))))
end
