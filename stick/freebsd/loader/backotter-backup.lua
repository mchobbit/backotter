-- BackOtter rescue stick (FreeBSD): what starts a backup of this PC to the
-- stick (docs/design/freebsd-stick-backup.md, "How the menu entry works").
-- M.boot() is the row "Back up this PC" of BackOtter's boot screen
-- (backotter.lua).  M.install() gives FreeBSD's own menu, which comes only when
-- the boot screen can't, an entry that does the same; local.lua calls it.
--
-- Either boots the same system with bko.stick-backup=1 in the kernel's
-- environment, which BackOtter's console reads (stick/bsd/console).  The
-- default, by Enter or when the countdown ends, stays the rescue.

local core = require("core")

local M = {}

-- Comes back only if it didn't boot.  The next start, from a menu or with
-- "boot" at the loader's prompt, is then the rescue and no backup.
function M.boot()
	loader.setenv("bko.stick-backup", "1")
	core.setSingleUser(false)
	local ok, err = pcall(core.boot)
	loader.unsetenv("bko.stick-backup")
	if not ok then
		error(err, 0)
	end
end

-- The entry in FreeBSD's menu.  If this fails, that menu stays as it is: the
-- stick still boots.
function M.install()
	local color = require("color")
	local menu = require("menu")

	local backup = {
		entry_type = core.MENU_ENTRY,
		-- B and R are taken in this menu.
		name = "Back " .. color.highlight("u") .. "p this PC to this stick",
		func = M.boot,
		alias = {"u", "U"},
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
	-- For checks.sh: the entry is in FreeBSD's menu.  Not that anybody sees it.
	loader.setenv("bko.stick-hidden-entry", "1")
end

return M
