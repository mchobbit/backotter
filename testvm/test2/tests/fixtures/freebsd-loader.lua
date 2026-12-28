-- LUA freebsd-loader.lua DIR: runs BackOtter's boot screen (DIR = stick/freebsd/loader) as FreeBSD's loader
-- would, with a made-up loader, for test_freebsd_boot_screen.py.  Prints "ok NAME" or "FAIL NAME: why" a case.
-- Time stands still but for loader.delay() and for waiting in io.getchar().

local dir = arg[1]
local file_open = io.open
package.path = dir .. "/?.lua"

local pngs = {}
local function png(name)
	if not pngs[name] then
		local f = assert(file_open(dir .. "/images/" .. name, "rb"), "no picture " .. name)
		local h = f:read(33)
		f:close()
		assert(h:sub(13, 16) == "IHDR" and h:byte(25) == 8 and h:byte(26) == 6, name .. " isn't RGBA with 8 bits")
		pngs[name] = { (">I4I4"):unpack(h, 17) }
	end
	return table.unpack(pngs[name])
end

-- Runs the menu with ENV and the KEYS { second, bytes }...; what it did.
local function run(env, keys, broken)
	local s = { env = {}, now = 0, booted = false, pictures = 0, text = "", freebsd = false, reboot = false, left = false }
	for k, v in pairs({ autoboot_delay = "10", boot_multicons = "YES", ["hw.uart.console"] = "io:1016,br:115200" }) do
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
		s.single, s.verbose_, s.safe = core.su, core.verbose, core.sm
		if broken ~= "kernel" then
			coroutine.yield("boot")
		end
	end
	_G.loader = {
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
			end
		end,
	}
	_G.cli_execute_unparsed = function(c) assert(c == "boot"); boot() end
	_G.print = function() end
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
		end,
		fb_putimage = function(path, x, y, x2, y2, flags)
			in_picture()
			if broken == "picture" and path:find("otter%-3") then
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
	for _, m in ipairs({ "backotter", "backotter-picture", "backotter-places", "core", "config", "menu" }) do
		package.loaded[m] = nil
	end
	core = {
		isUEFIBoot = function() return s.env["efi-version"] ~= nil end,
		setSingleUser = function(v) core.su = v end,
		setVerbose = function() core.verbose = not core.verbose end,
		setSafeMode = function() core.sm = not core.sm end,
		boot = boot,
		getConsoleName = function()
			if s.env.boot_multicons then
				return s.env.boot_serial and "Dual (Serial primary)" or "Dual (Video primary)"
			end
			return s.env.boot_serial and "Serial" or "Video"
		end,
		nextConsoleChoice = function()
			if s.env.boot_multicons then
				if s.env.boot_serial then
					s.env.boot_serial = nil
				else
					s.env.boot_multicons, s.env.boot_serial = nil, "YES"
				end
			elseif s.env.boot_serial then
				s.env.boot_serial = nil
			else
				s.env.boot_multicons, s.env.boot_serial = "YES", "YES"
			end
		end,
	}
	package.loaded.core, package.loaded.config = core, {}
	local menu = { run = function() s.freebsd = true end }
	package.loaded.menu = menu
	if broken == "module" then
		package.loaded["backotter"] = {}
	elseif broken == "code" then
		core.getConsoleName = nil	-- an error on the way
	end
	local co = coroutine.create(function()
		dofile(dir .. "/local.lua")
		menu.run()
		s.left = true
	end)
	local ok, how = coroutine.resume(co)
	_G.io = real_io
	assert(ok, how)
	s.how, s.seen = how, seen
	return s
end

local out = io.stdout
local function case(name, f)
	local ok, err = pcall(f)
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
for _, z in ipairs(SIZES) do
	for _, font in ipairs({ { 8, 16 }, { 10, 18 }, { 12, 24 }, { 16, 32 }, { 32, 64 } }) do
		if z[1] // font[1] >= 80 and z[2] // font[2] >= 25 then
			case(("pictures %dx%d with letters of %dx%d"):format(z[1], z[2], font[1], font[2]), function()
				local s = run(screen(z[1], z[2], font[1], font[2]), TOUR)
				assert(not s.freebsd, "FreeBSD's menu came")
				assert(s.how == "boot" and s.booted == 18 and s.single and s.verbose_ and s.safe, "the keys did something else")
				assert(s.pictures > 60, "too few pictures: " .. s.pictures)
				assert(s.seen["night-1.png"], "no evening after the start")
			end)
		end
	end
end

for name, env in pairs({ bios = { console = "vidconsole" }, ["bios and serial"] = { console = "comconsole vidconsole" },
    ["uefi text"] = { console = "efi", ["efi-version"] = "2.70", COLUMNS = "100", LINES = "31" },
    ["bios, the test copy"] = { console = "comconsole,vidconsole,efi" },
    ["uefi pictures, the test copy"] = screen(1280, 800, 16, 32, { console = "comconsole,vidconsole,efi" }),
    ["bios without a serial port, the test copy"] = { console = "comconsole,vidconsole,efi", ["hw.uart.console"] = false },
    ["uefi pictures without a serial port, the test copy"] = screen(1280, 800, 16, 32,
	{ console = "comconsole,vidconsole,efi", ["hw.uart.console"] = false }),
    ["uefi pictures and serial"] = screen(1280, 800, 16, 32, { console = "comconsole efi" }) }) do
	case(name .. ": starts by itself after 10 s", function()
		local s = run(env)
		assert(s.how == "boot" and s.booted == 10 and not s.freebsd)
	end)
end
case("a screen too small for 80x25: FreeBSD's menu", function()
	local s = run(screen(480, 320, 8, 16))
	assert(s.left and s.freebsd)
end)
case("a BIOS PC's keys", function()
	-- Its arrow keys come as 0.
	local s = run({ console = "vidconsole" }, { { 1, "\0" }, { 2, "\r" }, { 3, "\0" }, { 4, "\r" }, { 5, "t" }, { 6, ESC }, { 7, "b" } })
	assert(s.how == "boot" and s.booted == 7 and s.safe and not s.single and s.pictures == 0, s.how)
end)
case("Space stops the countdown", function()
	assert(run(screen(1920, 1080, 16, 32), { { 1, " " } }).how == "waits")
end)
case("autoboot_delay NO waits", function()
	assert(run(screen(1920, 1080, 16, 32, { autoboot_delay = "NO" })).how == "waits")
end)
case("autoboot_delay -1 starts at once", function()
	local s = run(screen(1920, 1080, 16, 32, { autoboot_delay = "-1" }))
	assert(s.how == "boot" and s.booted == 0)
end)
case("restart", function()
	assert(run(screen(1920, 1080, 16, 32), { { 1, "r" } }).reboot)
end)
case("Esc goes to the loader's prompt, which doesn't start by itself", function()
	local s = run(screen(1920, 1080, 16, 32), { { 1, ESC } })
	assert(s.left and not s.booted and not s.freebsd and s.env.autoboot_delay == "NO")
end)
case("a picture that can't be read: text instead, and it starts by itself", function()
	local s = run(screen(1920, 1080, 16, 32), {}, "picture")
	assert(s.how == "boot" and s.booted == 10 and not s.freebsd and s.text:find("Start BackOtter", 1, true))
end)
case("a kernel that can't be loaded: the prompt", function()
	local s = run(screen(1920, 1080, 16, 32), { { 2, "\r" } }, "kernel")
	assert(s.left and not s.freebsd and s.booted == 2 and s.env.autoboot_delay == "NO")
	s = run({ console = "vidconsole" }, {}, "kernel")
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
case("the consoles are as before", function()
	local s = run(screen(1920, 1080, 16, 32, { console = "comconsole, efi" }), { { 1, "o" } })
	assert(s.how == "waits" and s.env.console == "comconsole, efi")
end)
