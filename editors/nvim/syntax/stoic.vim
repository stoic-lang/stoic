if exists("b:current_syntax") | finish | endif

syn region  stoicComment   start="<!--" end="-->"
" Look behind for `<`/`</`, so the `<` punctuation match (defined later and
" starting at the same column) can't swallow the tag name.
syn match   stoicTag       "\%(</\=\)\@<=\h\w*"
syn match   stoicTagPunct  "</\?\|/\?>"
syn match   stoicEvent     "@\%(&\|\~[+-]\?\)*\%(\h\w*\|\*\)" contains=stoicAnim,stoicBg
syn match   stoicAnim      "\~[+-]\?" contained
syn match   stoicBg        "&" contained
syn match   stoicField     "#\h\w*"
syn match   stoicArrow     "->" nextgroup=stoicRef skipwhite
syn match   stoicRef       "\%([[:alnum:]_]\+\%(-[[:alnum:]_]\+\)*\|\"[^\"]*\"\)\%(\.\%([[:alnum:]_]\+\%(-[[:alnum:]_]\+\)*\|\"[^\"]*\"\)\)*" contained
syn match   stoicName      "\%(<\h\w*[!?]\=\*\=\)\@<=:\h\w*"
syn match   stoicRepeat    "\%(<\h\w*[!?]\=\)\@<=\*"
syn match   stoicFieldRef  "\%(#\h\w*\)\@<==\zs\%([[:alnum:]_.-]\+\|\"[^\"]*\"\)"
syn match   stoicCmp       "\%([(,]\s*\)\@<=\%(>=\|<=\|[<>=!]\)"
syn match   stoicNumber    "\<\d\+\>"
syn region  stoicString    start=+"+ skip=+\\.+ end=+"\|$+
syn region  stoicString    start=+'+ skip=+\\.+ end=+'\|$+
" A string touching the word before it is a note: button"pill shaped"
syn match   stoicNote      "\%([[:alnum:]_*][!?]\=\)\@<=\"[^\"]*\""
syn match   stoicNote      "\%([[:alnum:]_*][!?]\=\)\@<='[^']*'"
" Strictness, touching the name it marks: <form!>, #email!, @hover?
syn match   stoicStrict    "\%([[:alnum:]_*]\)\@<=[!?]"
" Tests: =>"…" / =>!"…" expectations, +"…" / -"…" examples
syn match   stoicExpect    "=>!\="
syn match   stoicExample   "[+-]\ze\""
" A field's verdict: +=>="…" / -=>="…", what its examples report
syn match   stoicExample   "[+-]=>\ze="
syn keyword stoicCap       sort filter search edit hide resize group copy reorder
syn keyword stoicCap       add remove update duplicate archive export view

hi def link stoicComment  Comment
hi def link stoicTag      Tag
hi def link stoicTagPunct Delimiter
hi def link stoicEvent    Function
hi def link stoicAnim     Special
hi def link stoicBg       Keyword
hi def link stoicField    Identifier
hi def link stoicArrow    Operator
hi def link stoicRef      Identifier
hi def link stoicName     Type
hi def link stoicRepeat   Repeat
hi def link stoicFieldRef Identifier
hi def link stoicCmp      Operator
hi def link stoicNumber   Number
hi def link stoicString   String
hi def link stoicNote     SpecialComment
hi def link stoicExpect   Statement
hi def link stoicExample  Special
hi def link stoicCap      Keyword
hi def link stoicStrict   StorageClass

let b:current_syntax = "stoic"
