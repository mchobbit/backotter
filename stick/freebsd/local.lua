-- BackOtter rescue stick (FreeBSD): the loader menu's entry "Back up this PC
-- to this stick" (docs/design/freebsd-stick-backup.md).  /boot/lua/loader.lua
-- loads this file, after loader.conf and before the menu, on BIOS and UEFI.
--
-- The entry boots the same system with bko.stick-backup=1 in the kernel's
-- environment, which BackOtter's console reads (stick/bsd/console).  The
-- default, by Enter or when the countdown ends, stays the rescue.  Whatever
-- goes wrong here leaves FreeBSD's own menu as it is: the stick still boots.

local ok, why = pcall(function()
	local core = require("core")
	local color = require("color")
	local menu = require("menu")

	local backup = {
		entry_type = core.MENU_ENTRY,
		name = "Back up this " .. color.highlight("P") ..
		    "C to this stick",
		func = function()
			loader.setenv("bko.stick-backup", "1")
			core.setSingleUser(false)
			core.boot()
			-- It didn't boot: the next choice isn't a backup.
			loader.unsetenv("bko.stick-backup")
		end,
		alias = {"p", "P"},
	}

	-- (The loader's Lua has no table library.)
	local entries = menu.welcome.entries
	local function with_backup()
		local all = {}
		for i, e in ipairs(entries()) do
			all[#all + 1] = e
			if i == 1 then
				all[#all + 1] = backup
			end
		end
		return all
	end
	-- An error while the menu is drawn would end it at the loader's
	-- prompt, so it is tried here first, and checked each time.
	assert(#with_backup() == #entries() + 1, "menu.welcome.entries")
	menu.welcome.entries = function()
		local good, all = pcall(with_backup)
		return good and all or entries()
	end
	loader.setenv("loader_menu_multi_user_prompt", "BackOtter rescue")
	loader.setenv("bko.stick-entry", "1")	-- For checks.sh: the entry is there.
end)
if not ok then
	print("BackOtter: no menu entry for the backup: " .. tostring(why))
end
