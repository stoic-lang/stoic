vim.bo.commentstring = "<!-- %s -->"
vim.bo.iskeyword = "@,48-57,_"

-- Tree-sitter highlighting/folds when parser/stoic.so is built (`make -C editors`);
-- otherwise syntax/stoic.vim stays in charge.
if pcall(vim.treesitter.start) then
  vim.wo[0][0].foldmethod = "expr"
  vim.wo[0][0].foldexpr = "v:lua.vim.treesitter.foldexpr()"
  vim.wo[0][0].foldlevel = 99
end
