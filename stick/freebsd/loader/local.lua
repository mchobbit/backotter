-- FreeBSD's loader.lua reads this file, if there is one, just before it shows its menu.  BackOtter's
-- boot screen takes the menu's place (docs/design/freebsd-boot-screen.md); FreeBSD's own files stay as they
-- are.  Whatever goes wrong with it, FreeBSD's menu comes instead.  That one starts the stick by itself after
-- a while; BackOtter's waits for a key.
local ok, err = pcall(function()
	require("backotter").install(require("menu"))
end)
if not ok then
	print("BackOtter's boot screen can't start: " .. tostring(err))
end
-- FreeBSD's menu, for when it comes, gets the entry that backs this PC up to the stick.
ok, err = pcall(function()
	require("backotter-backup").install()
end)
if not ok then
	print("BackOtter: no entry for the backup in FreeBSD's menu: " .. tostring(err))
end
