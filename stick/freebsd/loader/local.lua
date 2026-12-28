-- FreeBSD's loader.lua reads this file, if there is one, just before it shows its menu.  BackOtter's
-- boot screen takes the menu's place (docs/design/freebsd-boot-screen.md); FreeBSD's own files stay as they
-- are.  Whatever goes wrong with it, FreeBSD's menu comes instead, and starts the stick by itself as well.
local ok, err = pcall(function()
	require("backotter").install(require("menu"))
end)
if not ok then
	print("BackOtter's boot screen can't start: " .. tostring(err))
end
