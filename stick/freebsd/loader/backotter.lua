-- BackOtter's boot screen for FreeBSD's loader (docs/design/freebsd-boot-screen.md): the menu, its
-- keys and its text versions.  backotter-picture.lua draws the version with pictures.
--
-- Each of the loader's consoles gets the best it can show:
--   picture  the pictures, on a UEFI PC's screen
--   frame    text on the same screen: after "Plain text screen", or if a picture fails
--   vga      text on a BIOS PC's screen: 80x25, 16 colours, CP437
--   plain    text on a serial line, and on UEFI's own text console: ASCII
-- The loader's Lua has whole numbers alone, no table library and little of the others.

local core = require("core")
local config = require("config")
local backup = require("backotter-backup")

local M = {}
local CSI = "\027["

-- What a row does is in ACTIONS, by its letter.  Every row has one, and test_freebsd_boot_screen.py
-- checks that the pictures show the same.  The first screen's rows are the Linux stick's.  TEXT is the title in the
-- text versions, which have no second line for a row.  The backup's letter is U, as in FreeBSD's own menu: an arrow
-- key ends in A, B, C or D, and Home and End in H and F, so a damaged one could count as such a letter.
M.first = {
	{ key = "r", title = "Restore this PC" },
	{ key = "u", title = "Back up this PC", text = "Back up this PC to this stick" },
	{ key = "o", title = "Other Options..." },
}
M.options = {
	{ key = "v", title = "Show more messages" },
	{ key = "m", title = "Safe mode" },
	{ key = "s", title = "Maintenance shell" },
	{ key = "c", title = "Console" },
	{ key = "p", title = "FreeBSD loader prompt" },
	{ key = "t", title = "Plain text screen" },
	{ key = "e", title = "Reboot" },
	{ key = "q", title = "Back" },
}

local options			-- M.options, without "Plain text screen" where there are no pictures
local menu, at			-- M.first or options, and the number of the selected row
local all			-- the loader's consoles, as its variable "console" has them
local kinds			-- { { name = console, kind = "picture" ... } ... }
local picture			-- backotter-picture.lua, if this PC's screen can show it
local plain_wanted		-- after "Plain text screen"

-- --- What the consoles are ---------------------------------------------------------------------

local function framebuffer()
	return loader.getenv("screen.depth") ~= nil
end

local function screen(what)
	return tonumber(loader.getenv(what))
end

local function find_consoles()
	kinds = {}
	all = loader.getenv("console") or ""
	local uefi = core.isUEFIBoot()
	-- The loader sets this when a serial port answers.  Without one, console=comconsole would turn on every console.
	local port = loader.getenv("hw.uart.console") or not all:find("[ ,]")
	local there, missing = {}, false
	for name in all:gmatch("[^ ,]+") do
		local kind
		if (name == "vidconsole" and uefi) or ((name == "efi" or name == "eficom") and not uefi) or
		    (name == "comconsole" and not port) then
			missing = true
		else
			there[#there + 1] = name
		end
		if name == "eficom" or (name == "comconsole" and port) then
			kind = "plain"
		elseif name == "efi" and uefi then
			kind = framebuffer() and (picture and not plain_wanted and "picture" or "frame") or "plain"
		elseif name == "vidconsole" and not uefi then
			kind = framebuffer() and "frame" or "vga"
		end
		if kind == "frame" and (screen("COLUMNS") < 80 or screen("LINES") < 25) then
			error("a screen too small")
		end
		if kind then
			kinds[#kinds + 1] = { name = name, kind = kind }
		end
	end
	if missing then
		-- The loader would say "console vidconsole is unavailable" across the pictures each time.
		all = ""
		for i, name in ipairs(there) do
			all = all .. (i > 1 and "," or "") .. name
		end
	end
	if #kinds == 0 then
		error("no console that it knows: " .. all)
	end
end

local function in_menu(key)
	for i, row in ipairs(menu) do
		if row.key == key then
			return i
		end
	end
end

local function no_pictures()
	picture = nil
	local key = menu and menu == options and menu[at].key
	options = {}
	for _, row in ipairs(M.options) do
		if row.key ~= "t" then
			options[#options + 1] = row
		end
	end
	if key then
		menu = options
		at = in_menu(key) or 1
	end
end

-- DRAW(kind) on each console alone.  If a picture fails, that screen gets text from then on, and every console
-- gets TEXT(kind) anew: the list of rows may be another now.
local function each(draw, text)
	local ok, err, i = true, nil, 1
	while ok and i <= #kinds do
		local c = kinds[i]
		if #kinds > 1 then
			loader.setenv("console", c.name)
		end
		ok, err = pcall(draw, c.kind)
		i = i + 1
		if not ok and c.kind == "picture" then
			no_pictures()
			c.kind, draw, ok, i = "frame", text, true, 1
		end
	end
	if #kinds > 1 then
		loader.setenv("console", all)
	end
	if not ok then
		error(err, 0)
	end
end

-- --- Text ----------------------------------------------------------------------------------------

local GROUND = 235		-- of the loader's 256 colours, behind the text on a UEFI PC's screen
-- Colours, as SGR has them.  "frame" is the loader's own terminal, which knows 256.
local C16 = { text = "0;37", loud = "0;37;1", name = "0;33;1", soft = "0;37", bar = "0;30;43" }
local STYLE = {
	vga = C16,
	plain = C16,
	frame = { text = "0;38;5;230;48;5;" .. GROUND, loud = "0;38;5;231;48;5;" .. GROUND, name = "0;38;5;215;48;5;" .. GROUND,
	    soft = "0;38;5;250;48;5;" .. GROUND, bar = "0;38;5;234;48;5;222" },
}
-- The otter's colours: ground, outline, inside of the ears, brown, light, white.  A BIOS screen has only 8 backgrounds.
local INKS = {
	vga = { ["."] = 0, ["0"] = 0, ["8"] = 8, ["6"] = 3, ["7"] = 7, ["f"] = 15 },
	frame = { ["."] = GROUND, ["0"] = 233, ["8"] = 52, ["6"] = 130, ["7"] = 180, ["f"] = 230 },
}
-- The upper half of a letter's place, the lower half, both.
local HALVES = { vga = { "\223", "\220", "\219" }, frame = { "\226\150\128", "\226\150\132", "\226\150\136" } }

-- The left half of it, two lines to a row of text.  The ledge is lines 27 and 28.
local OTTER = {
	"...........66666", "........66666666", "......6666666666", "..66.66666666666", ".688666666666666", ".688866666666666",
	".666666666666666", "..66666660006666", "..66666607f00666", "..6666660ff00666", "..66666600000666", "..66666660006666",
	".777776666666600", ".ffff77666666000", "7ffffff7777f6000", "7ffffffffffff000", "7ffffffffffff700", "7ffffffffffffff7",
	".ffffffff7fffff7", ".7ffffffff7ffff7", "..7ffffffff77770", "..67fffffffffff7", ".66677ffffffffff", ".6666677ffffffff",
	".0000006777fffff", "0666666606667777", "066666660666ffff", "066666660fffffff", ".00.00.0........", "................",
}
local ASCII = [[
        .-"""""""""""-.
   .--./               \.--.
  ( (                     ) )
   '-|    .-.     .-.    |-'
     |   ( o )   ( o )   |
    .'    '-' ___ '-'    '.
 --/  .--.  .(###).  .--.  \--
 --|      '.  '|'  .'      |--
 --\   '-.__.-' '-.__.-'   /--
    '-._               _.-'
    .--.--.'--...--'.--.--.
___(  (  (  )_____(  )  )  )___
    '--'--'         '--'--'
]]
local NAME = {
	[[ ___          _    ___  _   _]],
	[[| _ ) __ _ __| |__/ _ \| |_| |_ ___ _ _]],
	[[| _ \/ _` / _| / / (_) |  _|  _/ -_) '_|]],
	[[|___/\__,_\__|_\_\\___/ \__|\__\___|_|]],
}
-- The same for the screens that have blocks, two lines to a row of text.
local BLOCKS = {
	"###............#.....##...#....#............",
	"#..#..##...###.#..#.#..#.###..###...##..#.##",
	"###.....#.#....#.#..#..#..#....#...#..#.##..",
	"#..#..###.#....##...#..#..#....#...####.#...",
	"#..#.#..#.#....#.#..#..#..#....#...#....#...",
	"###...###..###.#..#..##....##...##..###.#...",
}
local WIDTH, LEDGE, COUNT, KEYS = 44, 20, 22, 24	-- a menu row's width; the rows of the text screen

-- To row Y and column X of the 80x25 part in the middle of the screen.
local function go(kind, y, x)
	if kind == "frame" then
		y = y + (screen("LINES") - 25) // 2
		x = x + (screen("COLUMNS") - 80) // 2
	end
	printc(CSI .. y .. ";" .. x .. "H")
end

local function say(kind, y, x, style, text)
	go(kind, y, x)
	printc(CSI .. STYLE[kind][style] .. "m" .. text)
end

-- The whole screen in one of the terminal's colours: the lines and columns beside the text, too.
local function fill(colour)
	printc(CSI .. "r" .. CSI .. "0;38;5;" .. colour .. ";48;5;" .. colour .. "m")
	gfx.fb_drawrect(0, 0, screen("screen.width"), screen("screen.height"), 1)
	printc(CSI .. "H" .. CSI .. "J")
end

local function otter(kind)
	local x, y = 47, 6
	if kind == "plain" then
		for l in ASCII:gmatch("[^\n]+") do
			say(kind, y + 2, x - 1, "text", l)
			y = y + 1
		end
		return
	end
	local ink, half = INKS[kind], HALVES[kind]
	say(kind, LEDGE, 1, "text", "")
	printc(CSI .. (kind == "vga" and "0;37;1;47m" or "38;5;230;48;5;180m") .. half[1]:rep(80))
	for i = 1, #OTTER, 2 do
		local up, low = OTTER[i], OTTER[i + 1]
		-- The other half is its mirror image, but the light in both eyes comes from the left.
		up, low = up .. up:reverse():gsub("00f70", "07f00"), low .. low:reverse():gsub("00ff0", "0ff00")
		go(kind, y + (i - 1) // 2 + 1, x)
		local last
		for c = 1, 32 do
			local u, l = up:sub(c, c), low:sub(c, c)
			local a, b, char = ink[u], ink[l], half[1]
			if i == 27 and u == "f" then
				a, b = ink["f"], ink["7"]
			end
			if kind == "vga" and b > 7 then	-- a light background would blink
				a, b, char = b, a, half[2]
				if b > 7 then
					b = b - 8
				end
			end
			if u == l then
				char = kind == "vga" and half[3] or " "
			end
			local sgr = kind == "vga" and ("0;" .. (30 + a % 8) .. (a > 7 and ";1;" or ";") .. (40 + b)) or
			    ("38;5;" .. a .. ";48;5;" .. b)
			printc((sgr ~= last and CSI .. sgr .. "m" or "") .. char)
			last = sgr
		end
	end
end

local function name(kind)
	if kind == "plain" then
		for i, l in ipairs(NAME) do
			say(kind, i + 1, 3, "name", l)
		end
		return
	end
	local half = HALVES[kind]
	for i = 1, #BLOCKS, 2 do
		local l = ""
		for c = 1, #BLOCKS[i] do
			local up, low = BLOCKS[i]:sub(c, c) == "#", BLOCKS[i + 1]:sub(c, c) == "#"
			l = l .. (up and low and half[3] or up and half[1] or low and half[2] or " ")
		end
		say(kind, (i - 1) // 2 + 3, 3, "name", l)
	end
end

local CONSOLES = {		-- what core.getConsoleName() can say
	{ "Dual (Serial primary)", "serial-both", "serial, copy on screen" },
	{ "Dual (Video primary)", "video-both", "screen, copy on serial" },
	{ "Serial", "serial", "serial only" },
	{ "Video", "video", "screen only" },
}

-- What stands at the right of a row: the picture's name and the words.
function M.state(row)
	if row.key == "v" or row.key == "m" then
		local on = row.key == "v" and core.verbose or row.key == "m" and core.sm
		return on and "on" or "off", on and "On" or "Off"
	elseif row.key == "c" then
		local now = core.getConsoleName():gsub("\027%[[%d;]*m", "")
		for _, c in ipairs(CONSOLES) do
			if now == c[1] then
				return c[2], c[3]
			end
		end
		return nil, now
	end
end

local function text_row(kind, i)
	local row, on = menu[i], i == at
	local key = row.key:upper()
	if menu == options and row.key == "q" then
		key = "Esc"
	end
	local _, state = M.state(row)
	local title = row.text or row.title
	if row.key == "t" and plain_wanted then
		title = "Screen with pictures"
	end
	local left = (on and " > [" or "   [") .. key .. "] " .. title
	state = (state or "") .. " "
	local y = menu == M.first and 10 + 2 * i or 10 + i
	say(kind, y, 2, on and "bar" or "text", left .. (" "):rep(WIDTH - #left - #state) .. state)
end

local function text_keys(kind)
	-- A BIOS PC's loader can't tell the arrow keys apart: each goes to the next row.
	local move = kind == "vga" and "Arrow key: next row" or "Up, Down: choose"
	say(kind, KEYS, 3, "soft", move .. "   Enter: " .. (menu == M.first and "start" or "OK   Esc: back") ..
	    "   Or press a letter.")
end

local function text_menu(kind)
	if kind == "frame" then
		printc(CSI .. "?25l")
		fill(GROUND)
	else
		printc(CSI .. "0m" .. CSI .. "H" .. CSI .. "J")
	end
	name(kind)
	say(kind, 7, 3, "soft", "for FreeBSD")
	say(kind, 10, 3, "loud", menu == M.first and "Hello. Let's look after this PC." or "Other Options")
	otter(kind)
	for i = 1, #menu do
		text_row(kind, i)
	end
	text_keys(kind)
end

local function text_count(kind, n)
	say(kind, COUNT, 3, "loud", n and ("Starting in " .. n .. " s.  Space: wait ") or (" "):rep(40))
end

-- Leaves the menu for plain text in the terminal's own colours.
local function text_clear(kind)
	if kind == "frame" or kind == "picture" then
		fill(0)
		printc(CSI .. "?25h")
	end
	printc(CSI .. "0m" .. CSI .. "H" .. CSI .. "J")
end

-- --- The same on every console -------------------------------------------------------------------

local function draw_menu()
	each(function(kind)
		if kind == "picture" then
			picture.menu(menu, at, M)
		else
			text_menu(kind)
		end
	end, text_menu)
end

local function draw_rows(...)
	local rows = { ... }
	each(function(kind)
		for _, i in ipairs(rows) do
			if kind == "picture" then
				picture.row(menu, i, i == at, M)
			else
				text_row(kind, i)
			end
		end
	end, text_menu)
end

local function draw_count(n)
	each(function(kind)
		if kind == "picture" then
			picture.count(n)
		else
			text_count(kind, n)
		end
	end, text_menu)
end

local function select(i)
	i = (i - 1) % #menu + 1
	if i ~= at then
		local was = at
		at = i
		draw_rows(was, at)
	end
end

local function open(which, i)
	menu, at = which, i or 1
	draw_menu()
end

-- --- Keys ----------------------------------------------------------------------------------------

local ahead			-- a byte that was read too early

local function key_there()
	return ahead ~= nil or io.ischar()
end

local function next_byte()
	local c = ahead or io.getchar()
	ahead = nil
	return c
end

local function waiting(ms)
	for _ = 1, ms // 5 do
		if key_there() then
			return true
		end
		loader.delay(5000)
	end
	return false
end

-- One key: "up", "down", "enter", "esc", "back", "next", "space", a letter or a digit; "" for others.
-- An arrow key is ESC [ A or ESC O A; ESC with nothing after it is the Esc key.  A "[" alone is an arrow key whose
-- ESC got lost.  Once one has begun, all of it belongs to it, however late it comes: its last byte must not count as
-- a letter, nor a number in it (ESC [ 2 ~ is Insert) as the digit of a row.  An ESC on the way begins a new one, and
-- an Enter (CR or LF, in no arrow key) ends it and counts as itself: after a "[" that somebody typed it must not seem dead.
local function read_key()
	local c = next_byte()
	local function more()			-- the sequence's next byte; whether it goes on
		c = next_byte()
		if c == 13 or c == 10 then
			ahead = c
			return false
		end
		return true
	end
	if c == 27 or c == 91 then		-- ESC, "["
		repeat
			if c == 27 then
				if not waiting(150) then
					return "esc"
				end
				if not more() then
					return ""
				end
			end
			if c ~= 27 then
				if c ~= 91 and c ~= 79 then	-- "[", "O"
					return ""
				end
				if not more() then
					return ""
				end
				if c == 91 then			-- ESC [ [ A: F1 on a Linux console
					if not more() or c ~= 27 then
						return ""
					end
				end
				while c ~= 27 and (c < 64 or c > 126) do
					if not more() then
						return ""
					end
				end
			end
		until c ~= 27
		return ({ [65] = "up", [66] = "down" })[c] or ""
	elseif c == 13 or c == 10 then
		-- Some terminals send CR LF or CR NUL for Enter.
		if c == 13 and waiting(50) then
			c = next_byte()
			ahead = c ~= 10 and c ~= 0 and c or nil
		end
		return "enter"
	elseif c == 8 or c == 127 then
		return "back"
	elseif c == 9 then			-- Tab
		return "next"
	elseif c == 0 or c == 224 then		-- all of a BIOS PC's arrow keys
		for _, k in ipairs(kinds) do
			if k.name == "vidconsole" then
				return "next"
			end
		end
	elseif c == 32 then
		return "space"
	elseif c > 32 and c < 127 then
		return string.char(c):lower()
	end
	return ""
end

-- --- What the rows do ------------------------------------------------------------------------------

-- The loader's prompt.  It is C code's, which would first start the stick by itself.
local function prompt(...)
	loader.setenv("autoboot_delay", "NO")
	each(text_clear, text_clear)
	for _, l in ipairs({ ... }) do
		print(l)
	end
	print("Type \"menu\" and press Enter for BackOtter's menu, or \"boot\" to start BackOtter.")
	return "leave"
end

local function text_start(kind)
	text_clear(kind)
	if kind == "frame" then
		fill(GROUND)
	end
	printc(CSI .. STYLE[kind].name .. "mStarting BackOtter...\n" .. CSI .. STYLE[kind].soft .. "m" ..
	    "Loading it from the stick. This can take a minute.\n\n")
end

-- Before every start.  None is a backup but the row's own, whatever was tried before.
local function start()
	loader.unsetenv("bko.stick-backup")
	each(function(kind)
		if kind == "picture" then
			picture.start()
		else
			text_start(kind)
		end
	end, text_start)
	loader.setenv("twiddle_divisor", "16")
end

local function failed()
	-- The loader looks for the kernel in several places, and keeps the last one's message alone: "can't find
	-- 'kernel'", even if the first one's file is damaged.
	local last = loader.command_error()
	local why = "BackOtter could not start."
	if not config.kernel_loaded then
		local file = "/boot/" .. (loader.getenv("kernel") or "kernel") .. "/kernel"
		why = "BackOtter could not start: its kernel, " .. file .. ",\n" ..
		    (lfs.attributes(file, "mode") == "file" and "is on the stick but can't be read." or "is missing.")
	end
	core.setSingleUser(false)		-- or "boot" would still give the maintenance shell
	return prompt(why, "",
	    "The loader's last message: " .. ((last == nil or last == "") and "none" or last), "",
	    "Try another USB port, or write the stick again: a file on it may be damaged.", "")
end

local function boot()
	start()
	core.boot()			-- comes back only if it failed
	return failed()
end

local ACTIONS = {
	r = function()
		core.setSingleUser(false)
		return boot()
	end,
	u = function()
		start()
		backup.boot()			-- comes back only if it failed
		return failed()
	end,
	s = function()
		core.setSingleUser(true)
		return boot()
	end,
	e = function()
		each(text_clear, text_clear)
		print("Rebooting...")
		loader.perform("reboot")
	end,
	o = function()
		open(options)
	end,
	q = function()
		open(M.first, #M.first)		-- to Other Options, the last row
	end,
	v = function()
		core.setVerbose()
		draw_rows(at)
	end,
	m = function()
		core.setSafeMode()
		draw_rows(at)
	end,
	c = function()
		core.nextConsoleChoice()
		draw_rows(at)
	end,
	p = function()
		return prompt("FreeBSD's loader prompt.")
	end,
	t = function()
		if not picture then
			return
		end
		plain_wanted = not plain_wanted
		find_consoles()
		draw_menu()
	end,
}

-- Does what KEY asks; "leave" when the menu is over.
local function press(key)
	if key == "up" then
		select(at - 1)
	elseif key == "down" or key == "next" then
		select(at + 1)
	elseif key == "enter" then
		return ACTIONS[menu[at].key]()
	elseif key == "esc" or key == "back" then
		if menu == options then
			return ACTIONS.q()
		elseif key == "esc" then
			return ACTIONS.p()
		end
	elseif key:match("^[1-9]$") then
		if menu[tonumber(key)] then
			select(tonumber(key))
			return ACTIONS[menu[at].key]()
		end
	elseif ACTIONS[key] and (key ~= "q" or menu == options) then
		if not in_menu(key) and (key == "v" or key == "m" or key == "c") then
			open(options)			-- so that the row can show what it does
		end
		if in_menu(key) then
			select(in_menu(key))
		end
		return ACTIONS[key]()
	end
end

-- --- The menu ----------------------------------------------------------------------------------------

-- Counts down from SECONDS; the key that stopped it, or nil when the time is up.
local function count_down(seconds)
	local stop, shown = loader.time() + seconds, nil
	while true do
		local left = stop - loader.time()
		if left <= 0 then
			return nil
		end
		if left ~= shown then
			shown = left
			draw_count(left)
		end
		if key_there() then
			local key = read_key()
			if key ~= "enter" then
				draw_count(nil)
			end
			return key
		end
		loader.delay(20000)
	end
end

function M.run()
	-- The menu waits for a key, as the Linux stick's does, unless the image sets bko_menu_delay to a number of seconds
	-- (-1: none, not even the menu).  autoboot_delay isn't ours: it is for FreeBSD's menu and for the loader's own
	-- C code, which start the stick by themselves when this menu can't come.
	local delay = tonumber(loader.getenv("bko_menu_delay") or "")

	-- The little turning bar would show in the pictures while the loader reads them.
	loader.setenv("twiddle_divisor", "1000000")
	local ok
	ok, picture = pcall(require, "backotter-picture")
	menu, options = M.first, M.options
	if not (ok and framebuffer() and core.isUEFIBoot() and picture.fits()) then
		no_pictures()
	end
	find_consoles()
	if delay == -1 then
		return boot()
	end
	open(M.first)
	local result
	if delay then
		local key = count_down(delay)
		if key == nil then
			start()
			cli_execute_unparsed(loader.getenv("menu_timeout_command") or "boot")
			return failed()
		end
		result = key ~= "space" and press(key)
	end
	while result ~= "leave" do
		result = press(read_key())
	end
end

-- Puts this menu in the place of FreeBSD's, for the loader's start and for its command "menu".
function M.install(theirs)
	local run, delay = theirs.run, loader.getenv("autoboot_delay")
	theirs.run = function()
		local ok, err = pcall(M.run)
		loader.setenv("twiddle_divisor", "16")
		if not ok then
			if all and all ~= "" then
				loader.setenv("console", all)
			end
			-- FreeBSD's menu is to count down, also after prompt() has set this to NO.
			if delay then
				loader.setenv("autoboot_delay", delay)
			else
				loader.unsetenv("autoboot_delay")
			end
			printc(CSI .. "0m" .. CSI .. "H" .. CSI .. "J")
			print("BackOtter's boot screen stopped: " .. tostring(err))
			return run()
		end
	end
end

return M
