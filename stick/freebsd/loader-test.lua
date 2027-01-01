-- LUA loader-test.lua DIR IMAGES: runs BackOtter's boot screen as FreeBSD's loader would, in a made-up loader.
-- Prints "ok NAME" or "FAIL NAME: why" a case; exits 1 if one failed.  Time stands still but for loader.delay()
-- and for waiting in io.getchar().
-- boot-test.py types it into the booted image and runs it there (checks.sh, boot-screen) with DIR = /boot/lua,
-- so against FreeBSD's own core.lua.  test_freebsd_boot_screen.py runs it on stick/freebsd/loader, where there is
-- no core.lua: a stand-in does the little that the menu needs of it.

local dir, images = arg[1], arg[2]
local file_open = io.open
local core_file = file_open(dir .. "/core.lua")
if core_file then
	core_file:close()
end
package.path = dir .. "/?.lua"

local pngs = {}
local function png(name)
	if not pngs[name] then
		local f = assert(file_open(images .. "/" .. name, "rb"), "no picture " .. name)
		local h = f:read(33)
		f:close()
		assert(h:sub(13, 16) == "IHDR" and h:byte(25) == 8 and h:byte(26) == 6, name .. " isn't RGBA with 8 bits")
		pngs[name] = { (">I4I4"):unpack(h, 17) }
	end
	return table.unpack(pngs[name])
end

-- Runs the menu with ENV and the KEYS { second, bytes }...; what it did.  Keys that are left when it ends at the
-- loader's prompt are for the menu again, as after the command "menu".  BROKEN: "kernel" (it can't be read),
-- "no kernel", "boot" (an error while it starts), "module", "code", "prompt" (an error on the way to the loader's
-- prompt), "second time" (an error when the menu comes again after that), "other menu" (FreeBSD's has no welcome.entries), or a part of a picture's path, which then can't be drawn.
local function run(env, keys, broken)
	local s = { env = {}, starts = {}, now = 0, booted = false, pictures = 0, tried = 0, text = "", freebsd = false, reboot = false, left = false }
	-- As boot-tail.release has them (test_freebsd_boot_screen.py compares).
	for k, v in pairs({ autoboot_delay = "10", bko_menu_delay = "NO", boot_multicons = "YES", kernel = "kernel", ["hw.uart.console"] = "io:1016,br:115200" }) do
		s.env[k] = v
	end
	for k, v in pairs(env) do
		s.env[k] = v or nil		-- false: not set
	end
	local W, H = tonumber(s.env["screen.width"]), tonumber(s.env["screen.height"])
	local queue, seen = {}, {}
	for _, k in ipairs(keys or {}) do
		for i = 1, #k[2] do
			queue[#queue + 1] = { k[1] * 1000000, k[2]:byte(i) }
		end
	end
	local row, col = 1, 1
	local core
	-- The consoles that work, of those in the variable.
	local function consoles()
		local c = s.env.console
		return s.env["hw.uart.console"] and c or c:gsub("comconsole,?", "")
	end
	local function boot()
		s.booted = s.now // 1000000
		-- What the kernel gets.
		s.single, s.verbose, s.safe = s.env.boot_single, s.env.boot_verbose, s.env.boot_safe
		s.starts[#s.starts + 1] = s.env["bko.stick-backup"] == "1" and "backup" or s.single and "shell" or "rescue"
		if broken == "boot" then
			error("an error while it starts")
		end
		if broken ~= "kernel" and broken ~= "no kernel" then
			coroutine.yield("boot")
		end
	end
	_G.lfs = {
		attributes = function(path)
			assert(path == "/boot/kernel/kernel", path)
			return broken ~= "no kernel" and "file" or nil
		end,
	}
	_G.loader = {
		version = 3000,
		has_feature = function() return true end,
		getenv = function(k) return s.env[k] end,
		setenv = function(k, v)
			assert(type(v) == "string")
			-- The loader writes "console vidconsole is unavailable" on the screen.
			assert(k ~= "console" or not v:find(s.env["efi-version"] and "vidconsole" or "efi"), "no such console: " .. v)
			assert(k ~= "console" or v ~= "comconsole" or s.env["hw.uart.console"], "no serial port: all consoles would be on")
			s.env[k] = v
		end,
		unsetenv = function(k) s.env[k] = nil end,
		time = function() return s.now // 1000000 end,
		delay = function(us) s.now = s.now + us end,
		command_error = function() return "can't find 'kernel'" end,
		perform = function(c)
			if c == "reboot" then
				s.reboot = true
				coroutine.yield("reboot")
			elseif c == "boot" then
				boot()
			end
			return c:find("^load ") and (broken == "kernel" or broken == "no kernel") and 1 or 0
		end,
	}
	_G.cli_execute_unparsed = function(c) assert(c == "boot"); core.boot() end
	_G.print = function(t)
		if broken == "prompt" then
			assert(s.env.autoboot_delay == "NO")
			broken = nil
			error("an error on the way")
		end
		s.text = s.text .. tostring(t) .. "\n"
	end
	_G.printc = function(t)
		local c = consoles()
		local graphic = W and c:find("efi")
		local columns, lines = 80, c == "comconsole" and 24 or 25
		if graphic then
			columns, lines = tonumber(s.env.COLUMNS), tonumber(s.env.LINES)
		end
		if c:find("comconsole") and t:find("[\128-\255]") then
			error("bytes that aren't ASCII on " .. c)
		end
		s.text = s.text .. t
		for colour in t:gmatch("38;5;(%d+)") do
			s.colour = colour
		end
		t = t:gsub("[\226][\128-\191][\128-\191]", "#")
		while t ~= "" do
			local a, b, last = t:find("^\027%[([%d;?]*)", 1)
			if a then
				local cmd = t:sub(b + 1, b + 1)
				assert(cmd:find("[HJmrhl]"), "escape " .. cmd)
				-- Only the loader's own terminal knows these.
				assert(graphic or not (cmd:find("[rhl]") or last:find("38;5")), "escape for a console that can't: " .. last .. cmd)
				if cmd == "H" then
					row, col = last:match("^(%d+);(%d+)$")
					row, col = tonumber(row) or 1, tonumber(col) or 1
					assert(row >= 1 and row <= lines and col >= 1, "line " .. row)
				end
				t = t:sub(b + 2)
			elseif t:sub(1, 1) == "\n" then
				row, col, t = row + 1, 1, t:sub(2)
			else
				local words = t:match("^[^\027\n]+")
				col = col + #words
				assert(col <= columns + 1, "text beyond the last column: " .. words)
				t = t:sub(#words + 1)
			end
		end
	end
	local function in_picture()
		local c = consoles()
		assert(W and c:find("efi") and not c:find("com"), "a picture on " .. c)
	end
	_G.gfx = {
		fb_drawrect = function(x, y, x2, y2)
			in_picture()
			assert(x >= 0 and y >= 0 and x2 <= W and y2 <= H)
			local function over(p)
				return p and x < p[3] and x2 > p[1] and y < p[4] and y2 > p[2]
			end
			if s.colour == "231" then		-- white, as the wall: where the countdown was, and the very top
				assert(not over(s.card), ("white over the menu, from %d,%d to %d,%d"):format(x, y, x2, y2))
				s.wiped = s.wiped or over(s.hello)
			else					-- another screen: text, the evening
				s.card, s.hello = nil, nil
			end
		end,
		fb_putimage = function(path, x, y, x2, y2, flags)
			s.tried = s.tried + 1
			in_picture()
			if broken and path:find(broken, 1, true) then
				return false
			end
			local w, h = png(assert(path:match("^/boot/images/backotter/(.*)$")))
			local fw, fh = s.env["screen.font"]:match("(%d+)x(%d+)")
			local oy, ox = (H - s.env.LINES * fh) // 2, (W - s.env.COLUMNS * fw) // 2
			if x2 == 0 then
				x2, y2 = x + w, y + h
			end
			local wide, high = x2 - x, y2 - y
			if x == 0 then		-- at the right side; the loader's copy of the screen begins at ox
				assert(wide == W - ox, "a picture that begins in column 0 and isn't as wide as the screen: " .. path)
				x, x2 = 0, wide
			end
			assert(flags == 2 and x >= 0 and wide >= 2 and high >= 2 and x2 <= W and y2 <= H and y >= oy + 1,
			    path .. " outside the screen: " .. x .. "," .. y .. " to " .. x2 .. "," .. y2)
			-- Words and rows aren't scaled, or they would blur.
			assert(path:find("wall") or path:find("ledge") or path:find("otter%-") or path:find("small%-") or
			    path:find("night%-%d%.") or (wide == w and high == h), path .. " is scaled")
			assert(wide * high * 4 <= 34000000, path .. " takes too much memory")
			-- The wall comes first; what is drawn again later, where the countdown was, must leave the menu alone.
			if path:find("card") then
				s.card = { x, y, x2, y2 }
			elseif path:find("hello") then
				s.hello, s.wiped = { x, y, x2, y2 }, false
			elseif path:find("wall") and x == 0 then
				s.card, s.hello = nil, nil
			elseif path:find("wall") and s.card then
				assert(x >= s.card[3] or x2 <= s.card[1] or y >= s.card[4] or y2 <= s.card[2], path .. " over the menu")
			end
			s.pictures = s.pictures + 1
			seen[path:match("[^/]*$")] = true
			return true
		end,
	}
	if not W then
		_G.gfx = nil
	end
	local real_io = _G.io
	_G.io = {
		ischar = function() return queue[1] ~= nil and queue[1][1] <= s.now end,
		getchar = function()
			if not queue[1] then
				coroutine.yield("waits")
			end
			s.now = math.max(s.now, queue[1][1])
			return table.remove(queue, 1)[2]
		end,
	}
	for _, m in ipairs({ "backotter", "backotter-picture", "backotter-places", "backotter-backup", "core", "color", "config", "hook",
	    "menu" }) do
		package.loaded[m] = nil
	end
	if core_file then
		core = require("core")
	else
		local function setting(name, field)
			return function(on)
				if on == nil then
					on = not core[field]
				end
				core[field], s.env[name] = on, on and "YES" or nil
			end
		end
		core = {
			isUEFIBoot = function() return s.env["efi-version"] ~= nil end,
			setSingleUser = setting("boot_single", "su"),
			setVerbose = setting("boot_verbose", "verbose"),
			setSafeMode = setting("boot_safe", "sm"),
			boot = boot,
			getConsoleName = function()
				return (s.env.boot_multicons and "Dual (Serial primary)" or "Serial")
				    :gsub("Serial", s.env.boot_serial and "Serial" or "Video")
			end,
			nextConsoleChoice = function()
				local both, serial = s.env.boot_multicons, s.env.boot_serial
				s.env.boot_multicons = (both and serial or not both and not serial) and "YES" or nil
				s.env.boot_serial = not serial and "YES" or nil
			end,
		}
		package.loaded.core, package.loaded.config = core, {}
		package.loaded.color = { highlight = function(t) return t end }
	end
	local menu = { run = function()
		s.freebsd = true
		assert(s.env.autoboot_delay == "10", "FreeBSD's menu doesn't start the stick by itself")
	end }
	if broken ~= "other menu" then
		menu.welcome = { entries = function() return { { name = "one" }, { name = "two" } } end }
	end
	s.menu = menu
	package.loaded.menu = menu
	if broken == "module" then
		package.loaded["backotter"] = {}
	elseif broken == "code" then
		core.getConsoleName = nil	-- an error on the way
	end
	local co = coroutine.create(function()
		dofile(dir .. "/local.lua")
		menu.run()
		while (queue[1] or broken == "second time") and not s.freebsd do
			if broken == "second time" then
				assert(s.env.autoboot_delay == "NO")
				core.isUEFIBoot = nil
			end
			menu.run()
		end
		s.left = true
	end)
	local ok, how = coroutine.resume(co)
	_G.io = real_io
	assert(ok, how)
	assert(not s.wiped, "the greeting stays wiped")
	s.how, s.seen = how, seen
	return s
end

local out, cases, failures = io.stdout, 0, 0
local function case(name, f)
	local ok, err = pcall(f)
	cases, failures = cases + 1, failures + (ok and 0 or 1)
	out:write(ok and "ok " .. name .. "\n" or "FAIL " .. name .. ": " .. tostring(err) .. "\n")
end

local function screen(w, h, fw, fh, more)
	local e = { ["efi-version"] = "2.70", console = "efi", ["screen.width"] = tostring(w), ["screen.height"] = tostring(h),
	    ["screen.depth"] = "32", ["screen.font"] = fw .. "x" .. fh, COLUMNS = tostring(w // fw), LINES = tostring(h // fh) }
	for k, v in pairs(more or {}) do
		e[k] = v
	end
	return e
end

local UP, DOWN, ESC = "\027[A", "\027[B", "\027"
local TOUR = { { 1, DOWN }, { 2, DOWN }, { 3, DOWN }, { 4, UP }, { 5, " " }, { 6, "o" }, { 7, "v" }, { 8, "m" }, { 9, "c" }, { 10, "c" },
    { 11, "c" }, { 12, "c" }, { 13, DOWN .. DOWN .. DOWN .. DOWN }, { 14, UP }, { 15, "t" }, { 16, DOWN .. UP }, { 17, "t" }, { 18, "3" } }
local SIZES = { { 640, 480 }, { 800, 600 }, { 1024, 768 }, { 1152, 864 }, { 1280, 720 }, { 1280, 768 }, { 1280, 800 }, { 1280, 1024 },
    { 1360, 768 }, { 1366, 768 }, { 1400, 1050 }, { 1440, 900 }, { 1600, 900 }, { 1600, 1200 }, { 1680, 1050 }, { 1920, 1080 }, { 1920, 1200 },
    { 1920, 1440 }, { 2048, 1536 }, { 2160, 1440 }, { 2256, 1504 }, { 2560, 1080 }, { 2560, 1440 }, { 2560, 1600 }, { 2880, 1800 },
    { 3000, 2000 }, { 3440, 1440 }, { 3840, 2160 }, { 600, 1024 }, { 720, 1280 }, { 768, 1024 }, { 800, 1280 }, { 1080, 1920 }, { 1200, 1920 },
    { 1440, 2560 }, { 1600, 2560 } }
-- Whether the menu showed a countdown: the plate, or the text versions' line.
local function counted(s)
	for name in pairs(s.seen) do
		if name:find("^count") or name:find("^digit") then
			return true
		end
	end
	return s.text:find("Starting in", 1, true) ~= nil or s.text:find("Space", 1, true) ~= nil
end
for _, z in ipairs(SIZES) do
	for _, font in ipairs({ { 8, 16 }, { 10, 18 }, { 12, 24 }, { 14, 28 }, { 16, 32 }, { 32, 64 } }) do
		if z[1] // font[1] >= 80 and z[2] // font[2] >= 25 then
			case(("pictures %dx%d with letters of %dx%d"):format(z[1], z[2], font[1], font[2]), function()
				for _, delay in ipairs({ "NO", "10" }) do	-- without the countdown's plate, and with it
					local s = run(screen(z[1], z[2], font[1], font[2], { bko_menu_delay = delay }), TOUR)
					assert(not s.freebsd, "FreeBSD's menu came")
					assert(s.how == "boot" and s.booted == 18 and s.single and s.verbose and s.safe, "the keys did something else")
					assert(s.pictures > 60, "too few pictures: " .. s.pictures)
					assert(s.seen["night-1.png"], "no evening after the start")
					assert(counted(s) == (delay == "10"), "the countdown's plate")
				end
			end)
		end
	end
end
case("any size: pictures that all fit, or text from the start", function()
	local n = 0
	for w = 640, 4000, 73 do
		for h = 400, 2700, 61 do
			for _, font in ipairs({ { 8, 16 }, { 12, 24 }, { 16, 32 } }) do
				if w // font[1] >= 80 and h // font[2] >= 25 then
					local s = run(screen(w, h, font[1], font[2]), { { 1, "o" } })
					local text = s.text:find("Restore this PC", 1, true) or s.text:find("Maintenance", 1, true)
					assert(s.how == "waits" and (s.tried == 0) == (text ~= nil),
					    ("%dx%d with letters of %dx%d: %d pictures and text"):format(w, h, font[1], font[2], s.pictures))
					n = n + (s.pictures > 0 and 1 or 0)
				end
			end
		end
	end
	assert(n > 2000, "too few sizes with pictures: " .. n)
	assert(run(screen(2304, 1728, 16, 32)).tried == 0)
end)
case("hardly upright: the countdown goes, and the menu and the greeting stay", function()
	for _, z in ipairs({ { 640, 650, 8, 16 }, { 641, 670, 8, 32 }, { 660, 700, 8, 16 }, { 800, 1280, 8, 16 }, { 1080, 1920, 12, 24 } }) do
		local s = run(screen(z[1], z[2], z[3], z[4], { bko_menu_delay = "10" }), { { 2, " " } })
		assert(counted(s))
		assert(s.how == "waits" and s.card and s.hello and s.pictures > 20, z[1] .. "x" .. z[2] .. ": " .. s.pictures)
	end
end)
case("10 bits a colour: text", function()
	local s = run(screen(1920, 1080, 16, 32, { ["screen.depth"] = "30", bko_menu_delay = "10" }))
	assert(s.how == "boot" and s.booted == 10 and s.pictures == 0 and not s.freebsd)
end)

for name, env in pairs({ bios = { console = "vidconsole" }, ["bios and serial"] = { console = "comconsole vidconsole" },
    ["uefi text"] = { console = "efi", ["efi-version"] = "2.70", COLUMNS = "100", LINES = "31" },
    ["bios, the test copy"] = { console = "comconsole,vidconsole,efi" },
    ["uefi pictures, the test copy"] = screen(1280, 800, 16, 32, { console = "comconsole,vidconsole,efi" }),
    ["bios without a serial port, the test copy"] = { console = "comconsole,vidconsole,efi", ["hw.uart.console"] = false },
    ["uefi pictures without a serial port, the test copy"] = screen(1280, 800, 16, 32,
	{ console = "comconsole,vidconsole,efi", ["hw.uart.console"] = false }),
    ["uefi pictures and serial"] = screen(1280, 800, 16, 32, { console = "comconsole efi" }) }) do
	case(name .. ": waits for a key, however long", function()
		local s = run(env)
		assert(s.how == "waits" and #s.starts == 0 and not s.freebsd and not counted(s))
		for _, wait in ipairs({ 11, 3600 }) do
			s = run(env, { { wait, "\r" } })
			assert(s.how == "boot" and s.booted == wait and s.starts[1] == "rescue" and not counted(s))
		end
	end)
	case(name .. ": starts by itself after 3 s where the image says so, as the test copy does", function()
		env.bko_menu_delay = "3"
		local s = run(env)
		assert(s.how == "boot" and s.booted == 3 and s.starts[1] == "rescue" and not s.freebsd and counted(s))
	end)
end
case("a screen too small for 80x25: FreeBSD's menu", function()
	local s = run(screen(480, 320, 8, 16))
	assert(s.left and s.freebsd)
end)
case("a BIOS PC's keys", function()
	-- Its arrow keys come as 0.
	local s = run({ console = "vidconsole" }, { { 1, "\0\0" }, { 2, "\r" }, { 3, "\0" }, { 4, "\r" }, { 5, "t" }, { 6, ESC }, { 7, "r" } })
	assert(s.how == "boot" and s.booted == 7 and s.safe and not s.single and s.pictures == 0, s.how)
end)
case("Space stops the countdown", function()
	local s = run(screen(1920, 1080, 16, 32, { bko_menu_delay = "10" }), { { 1, " " } })
	assert(s.how == "waits" and counted(s))
end)
case("bko_menu_delay: a number counts, -1 starts at once, all else waits; autoboot_delay says nothing here", function()
	for delay, at in pairs({ ["10"] = 10, ["1"] = 1, ["-1"] = 0, ["NO"] = false, ["no"] = false, [""] = false, ["soon"] = false }) do
		for _, theirs in ipairs({ "10", "-1", "NO" }) do
			local s = run(screen(1920, 1080, 16, 32, { bko_menu_delay = delay, autoboot_delay = theirs }))
			assert(s.how == (at and "boot" or "waits") and s.booted == at, delay .. ": " .. s.how)
		end
	end
	assert(run(screen(1920, 1080, 16, 32, { bko_menu_delay = false })).how == "waits", "not set")
end)
case("reboot", function()
	assert(run(screen(1920, 1080, 16, 32), { { 1, "e" } }).reboot)
	assert(run({ console = "vidconsole" }, { { 1, "o" }, { 2, "6" } }).reboot)
end)
case("Esc goes to the loader's prompt, which doesn't start by itself", function()
	local s = run(screen(1920, 1080, 16, 32), { { 1, ESC } })
	assert(s.left and not s.booted and not s.freebsd and s.env.autoboot_delay == "NO")
end)
case("a picture that can't be read: text instead, and it still waits, or counts", function()
	for delay, at in pairs({ ["NO"] = false, ["10"] = 10 }) do
		local s = run(screen(1920, 1080, 16, 32, { bko_menu_delay = delay }), {}, "/otter-3")
		assert(s.booted == at and not s.freebsd and s.text:find("Restore this PC", 1, true) and counted(s) == (delay == "10"))
	end
end)
case("a row's picture that can't be read: the shorter list on every console", function()
	for _, c in ipairs({ "efi comconsole", "comconsole efi" }) do
		local s = run(screen(1920, 1080, 16, 32, { console = c }), { { 1, "o" }, { 2, DOWN:rep(6) }, { 3, UP }, { 4, "r" } }, "/q-s-")
		assert(s.how == "boot" and s.booted == 4 and s.starts[1] == "rescue" and not s.freebsd, c .. ": " .. s.text:sub(-200))
	end
end)
case("half an arrow key or a function key doesn't start anything", function()
	for _, k in ipairs({ "[B", "\027[[B", "\027[11~", "\027OQ", "\027\027[B" }) do
		local s = run(screen(1920, 1080, 16, 32), { { 1, k } })
		assert(s.how == "waits", k:sub(2) .. ": " .. s.how)
	end
	-- It still moves: to Other Options, and there to Safe mode.
	assert(run(screen(1920, 1080, 16, 32), { { 1, "[B[B" }, { 2, "\r" }, { 3, "[B" }, { 4, "\r" }, { 5, "r" } }).safe)
end)
case("CR LF and CR NUL are one Enter", function()
	for _, c in ipairs({ "vidconsole", "comconsole vidconsole" }) do
		for _, enter in ipairs({ "\r", "\n", "\r\n", "\r\0" }) do
			local s = run({ console = c }, { { 1, "o" }, { 2, "\t" }, { 3, enter }, { 4, "\t" }, { 5, enter } })
			assert(s.how == "boot" and s.booted == 5 and s.safe and s.single, s.how)
		end
	end
	-- A key straight after Enter still counts.
	assert(run({ console = "vidconsole" }, { { 1, "o" }, { 2, "\t" }, { 3, "\rs" } }).safe)
end)
case("a zero byte without a BIOS screen does nothing", function()
	local s = run(screen(1920, 1080, 16, 32, { console = "comconsole efi" }), { { 1, "\0" }, { 2, "\224" }, { 3, "\r" } })
	assert(s.how == "boot" and s.booted == 3)
end)
case("a kernel that can't be loaded: the prompt", function()
	for broken, words in pairs({ kernel = "is on the stick but can't be read", ["no kernel"] = "is missing" }) do
		local s = run(screen(1920, 1080, 16, 32), { { 2, "s" } }, broken)
		assert(s.left and s.single and not s.env.boot_single, "boot would give the maintenance shell")
		assert(s.text:find(words, 1, true), s.text:sub(-500))
	end
	local s = run(screen(1920, 1080, 16, 32), { { 2, "\r" } }, "kernel")
	assert(s.left and not s.freebsd and s.booted == 2 and s.env.autoboot_delay == "NO")
	s = run({ console = "vidconsole", bko_menu_delay = "10" }, {}, "kernel")
	assert(s.left and not s.freebsd and s.booted == 10 and s.env.autoboot_delay == "NO")
end)
case("a broken file: FreeBSD's menu", function()
	local s = run(screen(1920, 1080, 16, 32), {}, "module")
	assert(s.left and s.freebsd and s.env.autoboot_delay == "10")
end)
case("an error in the menu: FreeBSD's menu", function()
	local s = run({ console = "comconsole vidconsole" }, { { 1, "o" } }, "code")
	assert(s.left and s.freebsd and s.env.console == "comconsole vidconsole")
end)
case("an error on the way to the loader's prompt, or in the menu after it: FreeBSD's menu, which still counts", function()
	for _, broken in ipairs({ "prompt", "second time" }) do
		local s = run({ console = "comconsole vidconsole" }, { { 1, ESC } }, broken)	-- (The stand-in for that menu looks.)
		assert(s.left and s.freebsd and s.env.autoboot_delay == "10", broken)
	end
end)
-- On every kind of console.
local KINDS = { pictures = screen(1280, 800, 14, 28), bios = { console = "vidconsole" }, serial = { console = "comconsole" } }
local function kinds_case(name, f)
	for kind, env in pairs(KINDS) do
		case(name .. ", " .. kind, function() f(env, kind) end)
	end
end
kinds_case("B does nothing, and no damaged arrow key starts anything", function(env)
	local P = 400000		-- microseconds: longer than the menu waits after ESC
	for _, parts in ipairs({ { "b" }, { "B" }, { "\027[\027[B" }, { "OB" }, { "\027[", "B" }, { "\027O", "B" }, { "\027", "OB" }, { "\0271;5B" },
	    { "\027[", "2~" }, { "\027[1;", "2B" }, { "\027O", "2B" }, { "[", "2~" }, { "\027\027OB" }, { "\027[[", "B" }, { "\027", "[B" } }) do
		for _, first in ipairs({ "", "o" }) do		-- on the first screen, and on Other Options
			local keys = { { 1, " " .. first } }
			for i, bytes in ipairs(parts) do
				keys[#keys + 1] = { 2 + i * P / 1000000, bytes }
			end
			local s = run(env, keys)
			local what = first .. " " .. table.concat(parts, " pause "):gsub("\027", "ESC ")
			assert(#s.starts == 0 and not s.booted and not s.freebsd and not s.reboot, what .. " started " .. table.concat(s.starts, " "))
			if parts[1] == "b" or parts[1] == "B" then
				assert(s.how == "waits" and not s.left)
				-- And nothing is chosen by it: Enter does what it did before.
				s = run(env, { { 1, " b" }, { 2, "\r" } })
				assert(s.starts[1] == "rescue")
			end
		end
	end
	-- A slow arrow key, and one that comes after half another, still move: to Other Options and Safe mode.
	local s = run(env, { { 1, " \027[" }, { 2, "B\027[\027[B" }, { 3, "\r" }, { 4, "\027O" }, { 5, "B" }, { 6, "\r" }, { 7, "r" } })
	assert(s.safe and s.starts[1] == "rescue")
	s = run(env, { { 1, " o" }, { 2, "\027[\027OB" }, { 3, "\r" }, { 4, "r" } })
	assert(s.safe and not s.verbose, "the ESC inside a sequence didn't begin a new one")
	-- Enter after one that broke off ends it, and is an Enter.
	for _, broken in ipairs({ "[", "\027[", "\027O", "\027[1;", "\027[[", "[2" }) do
		for _, enter in ipairs({ "\r", "\n", "\r\n" }) do
			s = run(env, { { 1, " " .. broken }, { 2, enter } })
			assert(s.booted and #s.starts == 1 and s.starts[1] == "rescue",
			    broken:gsub("\027", "ESC ") .. ": Enter after it seems dead")
		end
	end
end)
kinds_case("the backup's row: its letter, its digit, and Enter on it start a backup, not single user", function(env, kind)
	for _, keys in ipairs({ { { 2, "u" } }, { { 1, " " }, { 2, "2" } }, { { 1, kind == "bios" and "\0" or DOWN }, { 2, "\r" } },
	    { { 1, "o" }, { 2, "u" } } }) do
		-- Also where a start before it left the single user's variable set.
		for _, single in ipairs({ false, "YES" }) do
			local e = { boot_single = single }
			for k, v in pairs(env) do
				e[k] = v
			end
			local s = run(e, keys)
			assert(s.how == "boot" and s.booted == 2 and not s.single and not s.freebsd and #s.starts == 1 and
			    s.starts[1] == "backup", table.concat(s.starts, " ") .. (s.single and ", single user" or ""))
		end
	end
end)
kinds_case("everything else starts the rescue and no backup, even with bko.stick-backup set at the prompt", function(env)
	local e = { ["bko.stick-backup"] = "1" }
	for k, v in pairs(env) do
		e[k] = v
	end
	assert(run(e).how == "waits")
	for _, c in ipairs({ { { { 1, "\r" } }, "rescue" }, { { { 1, "r" } }, "rescue" }, { { { 1, "1" } }, "rescue" },
	    { { { 1, "s" } }, "shell" } }) do
		local s = run(e, c[1])
		assert(s.how == "boot" and #s.starts == 1 and s.starts[1] == c[2], table.concat(s.starts, " "))
	end
end)
kinds_case("a backup that can't start: the prompt, and no backup after it", function(env)
	for _, broken in ipairs({ "kernel", "no kernel" }) do
		-- The prompt's "boot" starts what the variables say.
		local s = run(env, { { 2, "u" } }, broken)
		assert(s.left and not s.freebsd and s.booted == 2 and s.env.autoboot_delay == "NO" and s.text:find("could not start", 1, true))
		assert(s.starts[1] == "backup" and not s.env["bko.stick-backup"] and not s.env.boot_single)
		for key, what in pairs({ ["r"] = "rescue", ["\r"] = "rescue", ["s"] = "shell", ["u"] = "backup" }) do
			s = run(env, { { 2, "u" }, { 3, key } }, broken)
			assert(s.left and #s.starts == 2 and s.starts[1] == "backup" and s.starts[2] == what, table.concat(s.starts, " "))
			assert(not s.env["bko.stick-backup"] and not s.env.boot_single)
		end
	end
	-- After the maintenance shell, too, a backup isn't single user.
	local s = run(env, { { 2, "s" }, { 3, "u" } }, "kernel")
	assert(s.starts[2] == "backup" and not s.single)
end)
kinds_case("an error while a backup starts: FreeBSD's menu, and no backup by itself", function(env)
	local s = run(env, { { 2, "u" } }, "boot")
	assert(s.freebsd and s.starts[1] == "backup" and not s.env["bko.stick-backup"])
end)
kinds_case("Esc on the second screen goes back to Other Options", function(env)
	local s = run(env, { { 1, "o" }, { 2, ESC }, { 3, "\r" }, { 4, "v" }, { 5, ESC }, { 6, env.console == "vidconsole" and "\0" or DOWN },
	    { 7, "\r" } })
	assert(s.how == "boot" and s.booted == 7 and s.verbose and s.starts[1] == "rescue")
end)
case("the text says where the backup goes", function()
	assert(run({ console = "comconsole" }).text:find("[U] Back up this PC to this stick", 1, true))
end)
case("the backup's row in FreeBSD's menu leaves BackOtter's boot screen as it is", function()
	for broken, entry in pairs({ ["none"] = "1", ["other menu"] = false }) do
		local s = run({ console = "comconsole" }, {}, broken)
		assert(s.how == "waits" and not s.freebsd and s.text:find("Restore this PC", 1, true))
		assert((s.env["bko.stick-hidden-entry"] or false) == entry and not s.env["bko.stick-backup"])
	end
end)
case("the backup's row is in FreeBSD's menu, below the default", function()
	local s = run(screen(1920, 1080, 16, 32), {}, "module")
	local e = s.menu.welcome.entries()
	assert(s.freebsd and #e == 3 and e[1].name == "one" and e[2].alias[1] == "u" and e[2].name:find("to this stick", 1, true))
end)
case("FreeBSD's menu: a backup that can't start isn't tried again", function()
	local s = run({ console = "comconsole" }, {}, "module")
	local tried
	_G.loader.perform = function(c)
		if c == "boot" then
			tried = s.env["bko.stick-backup"]
		end
		return 1
	end
	if not core_file then
		package.loaded.core.boot = function() _G.loader.perform("boot") end
	end
	s.menu.welcome.entries()[2].func()
	assert(tried == "1" and not s.env["bko.stick-backup"])
end)
case("the consoles are as before", function()
	local s = run(screen(1920, 1080, 16, 32, { console = "comconsole, efi" }), { { 1, "o" } })
	assert(s.how == "waits" and s.env.console == "comconsole, efi")
end)
out:write(("%d cases, %d failed, with %s core.lua\n"):format(cases, failures, core_file and "FreeBSD's" or "a stand-in for"))
os.exit(failures == 0)
