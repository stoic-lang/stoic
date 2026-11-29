-- A file icon for .stoic files, in whichever icon plugin is installed:
-- nvim-web-devicons or mini.icons. The glyph is Nerd Fonts' building_columns
-- (U+F19C); the colour is Stoic's verdigris. Without either plugin this does
-- nothing.
local glyph, color = "\u{f19c}", "#2D6A58"

local function devicons()
  local ok, devicons = pcall(require, "nvim-web-devicons")
  if not ok then return end
  devicons.set_icon({ stoic = { icon = glyph, color = color, cterm_color = "29", name = "Stoic" } })
  if devicons.set_icon_by_filetype then devicons.set_icon_by_filetype({ stoic = "stoic" }) end
end

local function mini()
  local ok, icons = pcall(require, "mini.icons")
  if not ok or not MiniIcons then return end
  vim.api.nvim_set_hl(0, "MiniIconsStoic", { fg = color, default = true })
  local cfg = MiniIcons.config or {}
  cfg.extension = vim.tbl_extend("force", cfg.extension or {}, { stoic = { glyph = glyph, hl = "MiniIconsStoic" } })
  cfg.filetype = vim.tbl_extend("force", cfg.filetype or {}, { stoic = { glyph = glyph, hl = "MiniIconsStoic" } })
  icons.setup(cfg)
end

-- Icon plugins are often lazy-loaded, so try now and again once startup is done.
local function register() devicons(); mini() end
register()
vim.api.nvim_create_autocmd("VimEnter", { once = true, callback = register })
