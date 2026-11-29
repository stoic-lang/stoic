; Elements
(tag_name) @tag
(repeat) @keyword.repeat

; Reuse: <button:share->ui.buttons.like>
(open_tag ":" @punctuation.delimiter)
(open_tag "->" @operator)
(element_name) @type
(file_part) @module
(element_ref "." @punctuation.delimiter)
["<" ">" "</" "/>"] @tag.delimiter

; Data binding: <table="employees">, <text=x>
(binding "=" @operator)


; Events: @click="increment x", @&+hover, @*
(event "@" @punctuation.special)
(event_name) @function
(wildcard) @character.special
(animation) @keyword.modifier
(background) @keyword.coroutine
(event "=" @operator)
(event handler: (word) @function.call)

; Fields: #firstname(>1, <=32, !" ")->"lowercased"
(field "#" @punctuation.special)
(field_name) @property
(field "->" @operator)
(field "=" @operator)
(field_ref) @property
(capability) @function.builtin
(action) @constant
(length_rule operator: _ @operator)
(not_contains "!" @operator)
(format (string) @string.special)
(example "+" @diff.plus)
(example "-" @diff.minus)
(example (string) @string.special)
(literal_example "+=" @diff.plus)
(literal_example "-=" @diff.minus)
(literal_example (literal) @constant.builtin)
(reports "=>" @keyword.return)
(reports "=" @keyword.return)
(reports value: (string) @string.special)
(verdict "+=>" @diff.plus)
(verdict "-=>" @diff.minus)
(verdict "=" @keyword.return)
(verdict value: (string) @string.special)
(or_value "|" @operator)
(or_value (literal) @constant.builtin)
(field_given "^" @keyword)
(field_given (string) @string)
(expect "=>" @keyword.return)
(expect "!" @keyword.return)
(expect (string) @string)
(checked_expect "=>" @keyword.return)
(checked_expect "=" @keyword.return)
(expect_label) @label
(checked_expect value: (string) @string.special)
(given "^" @keyword)
(given (string) @string)

; Removals: <service:worker->api #-database @-crash @-* />
(field_removal "#" @punctuation.special)
(event_removal "@" @punctuation.special)
(field_removal "-" @diff.minus)
(event_removal "-" @diff.minus)
; The names keep their @property / @function / @character.special colour
; from the generic patterns and are struck through on top.
(field_removal name: _ @markup.strikethrough)
(event_removal name: _ @markup.strikethrough)

; Strictness: <form!>, #email!, @~hover?
(strictness) @keyword.modifier

; Literals
(number) @number
(string) @string
(comment) @comment @spell
(kept_comment) @comment.documentation @spell
(note) @string.documentation @spell

["(" ")" "[" "]"] @punctuation.bracket
"," @punctuation.delimiter

; Bindings come last so they win over the generic element_ref captures.
(binding (element_ref (element_name) @variable))
