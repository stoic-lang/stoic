-- End to end with a real client: Neovim drives `stoic lsp` through
-- lsp/stoic.lua, once offering utf-8 positions and once only utf-16.
-- Run with `make -C editors test-nvim` (needs nvim 0.11+ and `stoic` on PATH).
--
-- Each run opens a file holding <m:f #a"😀 é" #b->c />, an unknown field `c`
-- after a 4-byte (2 UTF-16 units) emoji and a 2-byte é, and checks that the
-- diagnostic lands on `c`, that hover finds `#b` after the emoji, and that
-- an edit (sent as a range) fixing `c` clears the diagnostic.
local uv = vim.uv
local failures = 0

local function check(encoding)
  local file = vim.fn.tempname() .. ".stoic"
  vim.fn.writefile({ '<m:f #a"😀 é" #b->c />' }, file)
  vim.lsp.config("stoic", { capabilities = { general = { positionEncodings = { encoding } } } })
  vim.lsp.enable("stoic")
  vim.cmd("edit " .. vim.fn.fnameescape(file))
  local buf = vim.api.nvim_get_current_buf()
  local function fail(why)
    failures = failures + 1
    io.stdout:write(string.format("FAIL (%s): %s\n", encoding, why))
  end

  if not vim.wait(10000, function() return #vim.diagnostic.get(buf) > 0 end, 5) then
    return fail("no diagnostics (is `stoic` on PATH?)")
  end
  local client = vim.lsp.get_clients({ bufnr = buf, name = "stoic" })[1]
  if client.offset_encoding ~= encoding then
    fail("negotiated " .. tostring(client.offset_encoding))
  end
  if client.server_capabilities.textDocumentSync.change ~= 2 then
    fail("the server doesn't ask for incremental sync")
  end
  local line = vim.api.nvim_buf_get_lines(buf, 0, 1, false)[1]
  local col_c = line:find("->c", 1, true) + 1 -- 0-based byte column of `c`
  local d = vim.diagnostic.get(buf)[1]
  if d.col ~= col_c or d.end_col ~= col_c + 1 then
    fail(string.format("the diagnostic spans bytes %d-%d, `c` is %d-%d", d.col, d.end_col, col_c, col_c + 1))
  end

  local b = line:find("#b", 1, true) -- 0-based byte column of `b`
  local pos = vim.lsp.util.make_given_range_params({ 1, b }, { 1, b }, buf, client.offset_encoding).range.start
  local hover = client:request_sync("textDocument/hover", { textDocument = { uri = vim.uri_from_bufnr(buf) }, position = pos }, 5000, buf)
  local text = hover and hover.result and hover.result.contents.value or ""
  if not text:find("`#b`", 1, true) then
    fail("hover after the emoji found " .. vim.inspect(text))
  end

  local t0 = uv.hrtime()
  vim.api.nvim_buf_set_text(buf, 0, col_c, 0, col_c + 1, { "a" })
  if not vim.wait(10000, function() return #vim.diagnostic.get(buf) == 0 end, 5) then
    fail("the edit didn't clear the diagnostic: " .. vim.inspect(vim.diagnostic.get(buf)))
  end
  io.stdout:write(string.format("ok (%s): diagnostics followed the edit in %.0f ms\n", encoding, (uv.hrtime() - t0) / 1e6))
  client:stop(true)
  vim.wait(2000, function() return client:is_stopped() end, 10)
  vim.cmd("bwipeout!")
  os.remove(file)
end

check("utf-8")
check("utf-16")
vim.cmd(failures == 0 and "qa!" or "cq!")
