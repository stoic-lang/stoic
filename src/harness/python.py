# Stoic results reporter, printed by `stoic harness --lang python`. Regenerate it rather than edit it.
# Save it as a module (stoic harness --lang python --out tests/stoic_results.py), then:
#   from stoic_results import observe, passed, failed, skipped, dispute
#   observe("fee500", fee(500))          # pass fee500 = 44
#   observe("checkout", "total", total)  # pass checkout total = 1800
#   failed("t", err); dispute("t", "why the test looks wrong")
# Each call appends one line to results.txt (or $STOIC_RESULTS) in one write, so tests in
# parallel processes can share it. Values are written in Stoic's value notation; one it
# can't write faithfully (NaN, -0.0, a set, bytes, a datetime or class instance) raises.
# It never empties the file, so delete it before each run (stoic verify --run does).
import decimal
import math
import os
import re

__all__ = ["observe", "passed", "failed", "skipped", "dispute", "stoic_value"]

_ID = re.compile(r"[^\s:=]+\Z")
_LABEL = re.compile(r"\w+\Z")
_BARE = re.compile(r"[A-Za-z_][A-Za-z0-9_]*\Z")
_ESCAPES = {"\\": "\\\\", "'": "\\'", "\n": "\\n", "\t": "\\t"}


try:
    import msvcrt as _msvcrt
except ImportError:
    _msvcrt = None


def _write(line):
    data = (line + "\n").encode("utf-8")
    path = os.environ.get("STOIC_RESULTS") or "results.txt"
    # O_BINARY (Windows): write "\n" as is, not as "\r\n".
    flags = os.O_WRONLY | os.O_APPEND | os.O_CREAT | getattr(os, "O_BINARY", 0)
    fd = os.open(path, flags, 0o666)
    try:
        if _msvcrt:
            # Windows appends by seeking to the end, then writing, so two
            # processes can write over each other's line: a lock on the first
            # byte makes the append one at a time.
            os.lseek(fd, 0, os.SEEK_SET)
            _msvcrt.locking(fd, _msvcrt.LK_LOCK, 1)
        if os.write(fd, data) != len(data):
            raise OSError(f"stoic: a short write to {path}")
        if _msvcrt:
            os.lseek(fd, 0, os.SEEK_SET)
            _msvcrt.locking(fd, _msvcrt.LK_UNLCK, 1)
    finally:
        os.close(fd)


def _check(value, what="a test ID", rule=_ID, needs="no spaces, ':' or '='"):
    if not isinstance(value, str) or not rule.match(value):
        raise TypeError(f"stoic: {value!r} isn't {what} ({needs})")
    return value


def _one_line(why):
    return " | ".join(l.strip() for l in str("" if why is None else why).splitlines() if l.strip())


def _text(s, no):
    out = []
    for c in s:
        n = ord(c)
        if 0xD800 <= n <= 0xDFFF:
            no("a string with a lone surrogate")
        out.append(_ESCAPES.get(c) or ("\\" + "u%04x" % n if n < 0x20 or 0x7F <= n <= 0x9F else c))
    return "'" + "".join(out) + "'"


def _decimal(d, no):
    if not d.is_finite():
        no(str(d))
    if d.is_zero() and d.is_signed():
        no(repr(d), "report 0 if that is what it means")
    s = format(d, "f")
    return s.rstrip("0").rstrip(".") if "." in s else s


def stoic_value(v, _at="", _seen=()):
    def no(what, hint=""):
        where = f" at {_at}" if _at else ""
        raise TypeError(f"stoic: can't write {what}{where} as a Stoic value" + (f"; {hint}" if hint else ""))

    t = type(v)
    if v is None:
        return "null"
    if t is bool:
        return "true" if v else "false"
    if t is int:
        return str(v)
    if t is float:
        if math.isfinite(v) and v == 0 and math.copysign(1, v) < 0:
            no("-0.0", "report 0 if that is what it means")
        return _decimal(decimal.Decimal(repr(v)) if math.isfinite(v) else decimal.Decimal(v), no)
    if t is decimal.Decimal:
        return _decimal(v, no)
    if t is str:
        return _text(v, no)
    if id(v) in _seen:
        no("a cycle")
    seen = _seen + (id(v),)
    if t in (list, tuple):
        return "[" + ", ".join(stoic_value(x, f"{_at}[{i}]", seen) for i, x in enumerate(v)) + "]"
    if t is dict:
        pairs = []
        for k, x in v.items():
            if type(k) is not str:
                no(f"the key {k!r} (of type {type(k).__name__})", "keys must be strings")
            step = "." + k if _BARE.match(k) else "[" + _text(k, no) + "]"
            pairs.append((k if _BARE.match(k) else _text(k, no)) + ": " + stoic_value(x, _at + step, seen))
        return "{ " + ", ".join(pairs) + " }" if pairs else "{}"
    no(f"{v!r} (of type {t.__name__})", "report a str, int, float, bool, None, list, tuple or dict")


def observe(test_id, *rest):
    if len(rest) not in (1, 2):
        raise TypeError("stoic: use observe(id, value) or observe(id, label, value)")
    name = _check(test_id)
    if len(rest) == 2:
        name += " " + _check(rest[0], "a label", _LABEL, "letters, digits and _")
    _write(f"pass {name} = {stoic_value(rest[-1])}")


def passed(test_id):
    _write(f"pass {_check(test_id)}")


def _report(word, test_id, why):
    line = f"{word} {_check(test_id)}"
    message = _one_line(why)
    _write(f"{line}: {message}" if message else line)


def failed(test_id, why=None):
    _report("fail", test_id, why)


def skipped(test_id, why=None):
    _report("skip", test_id, why)


def dispute(test_id, why):
    if not _one_line(why):
        raise TypeError(f"stoic: dispute {_check(test_id)} needs a reason: why the test looks wrong")
    _report("dispute", test_id, why)
