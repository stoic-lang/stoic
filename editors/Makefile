# Build the tree-sitter parser and install it into the Neovim runtime folder.
TS_DIR := tree-sitter-stoic
TS     := $(TS_DIR)/node_modules/.bin/tree-sitter
SO     := nvim/parser/stoic.so

all: $(SO)

$(TS):
	cd $(TS_DIR) && npm install --silent

$(TS_DIR)/src/parser.c: $(TS_DIR)/grammar.js | $(TS)
	cd $(TS_DIR) && ./node_modules/.bin/tree-sitter generate

SRC    := $(TS_DIR)/src/parser.c $(TS_DIR)/src/scanner.c

$(SO): $(SRC)
	mkdir -p nvim/parser
	cc -shared -fPIC -O2 -std=c11 -I $(TS_DIR)/src $(SRC) -o $@

test: $(TS_DIR)/src/parser.c
	cd $(TS_DIR) && ./node_modules/.bin/tree-sitter test

# Neovim driving `stoic lsp` (needs nvim 0.11+ and stoic on PATH).
test-nvim:
	nvim --headless --clean -i NONE --cmd "set rtp^=$(CURDIR)/nvim" -l nvim/test/lsp.lua

test-nvim-icons:
	nvim --headless --clean -i NONE --cmd "set rtp^=$(CURDIR)/nvim" -l nvim/test/icons.lua

clean:
	rm -f $(SO)

.PHONY: all test test-nvim test-nvim-icons clean
