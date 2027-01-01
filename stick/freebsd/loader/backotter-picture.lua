-- BackOtter's boot screen with pictures (docs/design/freebsd-boot-screen.md), for backotter.lua.
-- stick/art/make-freebsd-art.py draws the pictures, and writes backotter-places.lua: where they stand.
--
-- The loader's gfx.fb_putimage() has traps:
--   A picture must not begin above the text console's first line, or the loader writes outside its copy
--   of the screen: TOP is the first line that is safe.  Only gfx.fb_drawrect() may draw above it, in one of
--   the console's 256 colours.  So the wall is white there, and the evening dark grey.
--   Left = 0 means "at the right side", so only a picture as wide as the screen can begin in column 0.
--   It needs memory for the picture and for what it makes of it, of 64 MB in all: hence the pieces.

local places = require("backotter-places")

local M = {}
local CSI = "\027["
local DIR = "/boot/images/backotter/"
local NOSCROLL = 2		-- don't reserve the place in the text console

local W, H, top, side		-- the screen; its first safe line; the columns left of the text console
local at			-- the line of places.screens for this screen
local left, y0			-- the menu's left edge and top
local lines, cell		-- the text console's lines, and how high one is

local function env(name)
	return tonumber(loader.getenv(name))
end

local function put(name, x, y, w, h)
	local x2, y2 = 0, 0
	if w then
		x2, y2 = x + w, y + h
	end
	if x < 1 or y < top or not gfx.fb_putimage(DIR .. name .. ".png", x, y, x2, y2, NOSCROLL) then
		error("can't show " .. name)
	end
end

-- A picture across the whole screen, from line Y to line Y2.
local function across(name, y, y2)
	local ok = gfx.fb_putimage(DIR .. name .. ".png", 0, y, W - side, y2, NOSCROLL)
	if ok and side > 0 then
		-- The columns that are left: again, as far right as it goes.
		ok = gfx.fb_putimage(DIR .. name .. ".png", side + 1, y, W, y2, NOSCROLL)
	end
	if not ok then
		error("can't show " .. name)
	end
end

local function plain(colour, y, y2)
	printc(CSI .. "38;5;" .. colour .. "m")
	gfx.fb_drawrect(0, y, W, y2, 1)
end

-- Design pixels (a screen 1080 high) in this screen's.
local function px(v)
	return v * H // 1080
end

function M.fits()
	W, H, lines = env("screen.width"), env("screen.height"), env("LINES")
	local columns = env("COLUMNS")
	local fw, fh = (loader.getenv("screen.font") or ""):match("(%d+)x(%d+)")
	local depth = env("screen.depth")
	-- 8 bits a colour: with 10, the loader draws every picture black and reports no error.
	if not (W and H and lines and columns and fw and gfx and (depth == 24 or depth == 32)) then
		return false
	end
	cell = tonumber(fh)
	top = (H - lines * cell) // 2 + 1
	side = (W - columns * tonumber(fw)) // 2
	for _, s in ipairs(places.screens) do
		if H >= s.lines and H <= s.lines_to and W >= s.columns and W <= s.columns_to and
		    (H > W or not s.upright) then
			at = s
			left = W * s.left // 100 + s.left_px
			y0 = H * s.top // 100 + s.top_px
			return top >= 1 and side >= 0 and y0 - s.margin >= top
		end
	end
	return false
end

-- --- The wall and the otter -------------------------------------------------------------------------

local function wall(from, to)
	for i = from, to do
		local y, y2 = px(places.bands[i]), px(places.bands[i + 1])
		across("wall-" .. i, i == 1 and top or y, i < #places.bands - 1 and y2 + 1 or y2)
	end
end

-- The pieces of the otter that lie left of its head's middle + RIGHT, so that they end at column X.
local function otter(name, x, y, h, right, scale)
	local cuts, first = places.cuts, nil
	for i = 1, #cuts - 1 do
		if cuts[i + 1] <= right then
			local x1, x2 = x + (cuts[i] - right) * scale // 1080, x + (cuts[i + 1] - right) * scale // 1080
			x1 = x1 < 1 and 1 or x1
			put(name .. "-" .. i, x1, y, x2 - x1, h)
			first = first or x1
		end
	end
	return first
end

-- The wall and the ledge from column X to column X2, beside the otter and scaled as it is.
local function beside(x, x2, y, h)
	while x2 - x > 1 do
		local w = x2 - x > 1000 and 900 or x2 - x
		put("wall-low", x, y, w, h)
		x = x + w
	end
end

local function room()
	printc(CSI .. "?25l" .. CSI .. "r")
	plain(231, 0, top)
	local small = H <= 624 and "small" or "otter"
	if at.upright then
		-- The whole otter as wide as the screen, on a ledge high enough for the key line.
		local h = W * 930 // 1280
		local y = H - H * 6 // 100 - h
		across("wall-1", top, y + 1)
		across("wall-low", y, y + h)
		across("ledge", y + h - 1, H)
		otter(W <= 800 and "small" or "otter", W, y, h, 640, W * 1080 // 1280)
		return
	end
	wall(1, #places.bands - 1)
	-- In GRUB's picture the head stands 460 right of the middle; the nearest piece ends at the screen's side.
	local want, right = W * 540 // H - 460, nil
	for i = 2, #places.cuts do
		local c = places.cuts[i]
		if not right or (c > want and c - want or want - c) < (right > want and right - want or want - right) then
			right = c
		end
	end
	local x = W
	if want > right + 60 then		-- a very wide screen: plain wall right of the otter
		x = W - px(want - right)
	end
	local y = px(places.bands[2])
	beside(1, otter(small, x, y, H - y, right, H), y, H - y)
	beside(x, W, y, H - y)
end

-- --- The menu ------------------------------------------------------------------------------------------

function M.row(menu, i, selected, B)
	local how, y = selected and "s" or "n", nil
	if menu == B.first then
		y = y0 + at.row + (i - 1) * at.step
		put("first-" .. i .. how .. "-" .. at.scale, left, y)
		return
	end
	y = y0 + at.options + (i - 1) * at.options_step
	put(menu[i].key .. "-" .. how .. "-" .. at.scale, left, y)
	local state = B.state(menu[i])
	if state then
		put("state-" .. state .. "-" .. how .. "-" .. at.scale, left + (menu[i].key == "c" and at.console_x or at.switch_x), y + at.state_y)
	end
end

function M.menu(menu, chosen, B)
	room()
	local first = menu == B.first
	put((first and "hello" or "title") .. at.scale, left + at.text, y0)
	put((first and "card" or "options-card") .. at.scale, left - at.margin, y0 + (first and at.card or at.options) - at.margin)
	for i = 1, #menu do
		if i ~= chosen then
			M.row(menu, i, false, B)
		end
	end
	M.row(menu, chosen, true, B)
	local x = left
	if at.upright then
		x = (W - (first and at.keys_width or at.options_keys_width)) // 2
	end
	-- In the middle of the ledge, or of what an upright screen has below it.
	local y = at.upright and H - H * 35 // 1000 or H - H * 45 // 1000
	put((first and "keys" or "options-keys") .. at.keys, x, y - at.keys_height // 2)
end

-- The countdown's plate at the top right with N seconds; nil: none.
function M.count(n)
	local x, y = W - at.count_width - at.count_height // 2, top + at.count_height // 3
	if n == nil or n > 99 then
		if at.upright then
			-- The wall's first picture reaches down behind the menu there.  Up here it is still all white.
			printc(CSI .. "38;5;231m")
			gfx.fb_drawrect(x, top, W, y + at.count_height, 1)
			if y + at.count_height > y0 and x < left + at.width then
				put("hello" .. at.scale, left + at.text, y0)	-- on a screen that is hardly upright
			end
		else
			gfx.fb_putimage(DIR .. "wall-1.png", x, top, W, px(places.bands[2]) + 1, NOSCROLL)
		end
		return
	end
	put((n > 9 and "count2-" or "count-") .. at.count, x, y)
	if n > 9 then
		put("digit-" .. n // 10 .. "-" .. at.count, x + at.digit_x, y + at.digit_y)
		x = x + at.digit_step
	end
	put("digit-" .. n % 10 .. "-" .. at.count, x + at.digit_x, y + at.digit_y)
end

-- --- After Enter -------------------------------------------------------------------------------------------

-- The evening, and below it a few lines of the text console for the loader's messages.
function M.start()
	local rows = lines // 5
	local y2 = top - 1 + (lines - rows) * cell
	plain(234, 0, top)
	plain(234, y2, H)
	local high = y2 - top
	for i = 1, 4 do
		across("night-" .. i, top + high * (i - 1) // 4, top + high * i // 4 + (i < 4 and 1 or 0))
	end
	put("night-words" .. at.scale, (W - at.words_width) // 2, top + (high - at.words_height) // 2)
	printc(CSI .. "0;38;5;245;48;5;234m" .. CSI .. (lines - rows + 1) .. ";" .. lines .. "r" .. CSI .. (lines - rows + 1) .. ";1H" .. CSI .. "J")
end

return M
