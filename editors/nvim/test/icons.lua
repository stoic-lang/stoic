-- The .stoic icon reaches nvim-web-devicons and mini.icons. Stand-ins for
-- both plugins record what plugin/stoic_icons.lua registers.
-- Run with `make -C editors test-nvim-icons` (needs nvim 0.10+).
local got = {}
package.loaded["nvim-web-devicons"] = {
  set_icon = function(t) got.devicons = t.stoic end,
  set_icon_by_filetype = function(t) got.devicons_ft = t.stoic end,
}
MiniIcons = { config = {} }
package.loaded["mini.icons"] = { setup = function(cfg) got.mini = cfg.extension and cfg.extension.stoic end }

vim.cmd("runtime! plugin/stoic_icons.lua")

local failures = 0
local function expect(ok, why) if not ok then failures = failures + 1; io.stderr:write("FAIL " .. why .. "\n") end end
expect(got.devicons and got.devicons.icon == "\u{f19c}" and got.devicons.color == "#2D6A58", "devicons gets the .stoic icon")
expect(got.devicons_ft == "stoic", "devicons maps the stoic filetype")
expect(got.mini and got.mini.glyph == "\u{f19c}" and got.mini.hl == "MiniIconsStoic", "mini.icons gets the .stoic icon")
if failures == 0 then io.stdout:write("icons: ok\n") end
vim.cmd(failures == 0 and "qa!" or "cq!")
