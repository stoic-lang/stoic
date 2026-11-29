# Stoic results reporter, printed by `stoic harness --lang sh`. Regenerate it rather than edit it.
# Source it from a POSIX sh test script (stoic harness --lang sh --out stoic-results.sh), then:
#   observe fee500 44                  # pass fee500 = 44: VALUE written as given, already in
#                                      # Stoic's value notation (44, true, null, 'text', [1, 2])
#   observe checkout total 1800        # pass checkout total = 1800
#   observe_text greet "$(greet ada)"  # pass greet = 'hello, ada': TEXT written as a string
#   passed t; failed t "why"; skipped t "why"; dispute t "why the test looks wrong"
# Each call appends one line to results.txt (or $STOIC_RESULTS) with one printf, so tests in
# parallel processes can share it. A bad argument prints why on stderr and returns 2,
# writing nothing.
# It never empties the file, so delete it before each run (stoic verify --run does).

stoic_nl_='
'
stoic_write_() { printf '%s\n' "$1" >>"${STOIC_RESULTS:-results.txt}"; }
stoic_refuse_() { printf 'stoic: %s\n' "$1" >&2; return 2; }
stoic_id_() {
  case $1 in
  '' | *[[:space:]:=]*) stoic_refuse_ "'$1' isn't a test ID (no spaces, ':' or '=')" ;;
  esac
}
stoic_label_() {
  case $1 in
  '' | *[!A-Za-z0-9_]*) stoic_refuse_ "'$1' isn't a label (letters, digits and _)" ;;
  esac
}
stoic_one_line_() {
  printf '%s\n' "$1" | awk 'NF { sub(/^[ \t]+/, ""); sub(/[ \t]+$/, ""); s = s (s == "" ? "" : " | ") $0 } END { printf "%s", s }'
}
# TEXT as a single-quoted string: backslash, quote, newline and tab escaped, other control
# characters as \u00XX. The x after TEXT keeps a final newline from being lost.
stoic_quote_() {
  printf '%sx' "$1" | awk '
    BEGIN { for (i = 1; i < 32; i++) e[sprintf("%c", i)] = sprintf("\\u%04x", i)
            e[sprintf("%c", 127)] = "\\u007f"; e["\t"] = "\\t"; e["\\"] = "\\\\"; e["\047"] = "\\\047" }
    { if (NR > 1) s = s "\\n"; n = length($0)
      for (i = 1; i <= n; i++) { c = substr($0, i, 1); s = s ((c in e) ? e[c] : c) } }
    END { sub(/x$/, "", s); printf "\047%s\047", s }'
}

observe() {
  case $# in
  2) stoic_id_ "$1" || return; set -- "$1" "$2" ;;
  3) stoic_id_ "$1" && stoic_label_ "$2" || return; set -- "$1 $2" "$3" ;;
  *) stoic_refuse_ "use: observe ID [LABEL] VALUE"; return ;;
  esac
  case $2 in
  '' | *"$stoic_nl_"*) stoic_refuse_ "observe $1: the value must be one line, and not empty"; return ;;
  esac
  stoic_write_ "pass $1 = $2"
}
observe_text() {
  case $# in
  2) stoic_id_ "$1" || return; stoic_write_ "pass $1 = $(stoic_quote_ "$2")" ;;
  3) stoic_id_ "$1" && stoic_label_ "$2" || return; stoic_write_ "pass $1 $2 = $(stoic_quote_ "$3")" ;;
  *) stoic_refuse_ "use: observe_text ID [LABEL] TEXT" ;;
  esac
}
passed() {
  [ $# -eq 1 ] || { stoic_refuse_ "use: passed ID"; return; }
  stoic_id_ "$1" || return
  stoic_write_ "pass $1"
}
stoic_report_() {
  stoic_id_ "$2" || return
  stoic_why_=$(stoic_one_line_ "${3-}")
  stoic_write_ "$1 $2${stoic_why_:+: $stoic_why_}"
}
failed() { stoic_report_ fail "$@"; }
skipped() { stoic_report_ skip "$@"; }
dispute() {
  stoic_id_ "$1" || return
  [ -n "$(stoic_one_line_ "${2-}")" ] || { stoic_refuse_ "dispute $1 needs a reason: why the test looks wrong"; return; }
  stoic_report_ dispute "$@"
}
