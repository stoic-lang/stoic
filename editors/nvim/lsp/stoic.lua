-- Picked up by vim.lsp.enable("stoic") (Neovim 0.11+).
return {
  cmd = { "stoic", "lsp" },
  filetypes = { "stoic" },
  root_markers = { "stoic.lock", "stoic.segments", ".git" },
  -- Neovim waits this long after typing stops before sending the edits
  -- (default 150 ms). The server folds edits that queue up while it's busy
  -- into one check, and checks a 400 KB spec in ~15 ms, so diagnostics can
  -- follow sooner. Edits are sent as ranges, and positions are utf-8 bytes
  -- (the server agrees to utf-8 when Neovim offers it).
  flags = { debounce_text_changes = 50 },
}
