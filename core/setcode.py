"""Settings codes: a route and its settings as "D5-1A2B3C...", and back.

A person whose game works says "use D5-8Q0V2KZ4M1T7Q" in a forum post or a
Discord message, and the next person pastes it. The settings are exactly
community.py's shared-result whitelist (SET_KEYS, the ranges in SET_INTS,
the tag rules) - nothing a shared result could not carry, so nothing a code
could slip past the checks every other setting goes through.

The code:

    "D5-" + version + payload + check

all in Crockford base 32 (0-9 and A-Z without I, L, O, U): case does not
matter, O reads as 0 and I or L as 1, and hyphens and spaces are ignored,
so a code read out loud or retyped from a screenshot still decodes. The
version is one character ("1"); a newer tool can read an older code, and an
older tool tells the person the code is newer than it.

The payload is a bit string, most significant bit first:

    route          5 bits   index in ROUTES (append only)
    present        8 bits   one per SET_KEYS key, in that order
    then, for each present key in SET_KEYS order:
      fg 1 bit, mv 4, pa 4 (value - 1), pr 6, st 4, wa 7 (value - 25)
      nr, ob       a tag: 2 bits of kind, then
                   0: 5-bit index in TAGS (append only)
                   1: a dotted version "310.8.0": 2 bits (parts - 1), then
                      per part 4 bits of bit length and the bits
                   2: 6 bits of length, then 7 bits a character (TAG_ALPHABET)
    zero bits up to a whole character

and the check is the low 15 bits of CRC-32 over the version and payload
characters (upper case), three characters: a mistyped or missing character
is caught 32767 times in 32768.

decode() never trusts the bits: every value goes through
community.clean_settings, and a code that names a value outside its range
is refused, not clipped.

The Rust twin is rust/crates/setcode (rust_diff setcode).
"""
from __future__ import annotations

import zlib

from . import community

PREFIX = "D5-"
VERSION = 1
ALPHABET = "0123456789ABCDEFGHJKMNPQRSTVWXYZ"
# Crockford's reading of the letters people mistype for digits
READ_AS = {"O": "0", "I": "1", "L": "1"}
# Frozen here, not taken from dlss.ALL_ROUTES: a code must still decode after
# the route list is reordered. Append only.
ROUTES = ("renodx", "native", "upstream", "optiscaler", "bridge", "feeder",
          "standalone", "remix", "uplift", "amd", "foveated")
# The OptiScaler builds (optiscaler.BUILDS keys), the common tags. Append only.
TAGS = ("y4my4my4m", "wilsjo2", "wilsjo2-mfg", "janblade", "jlrouzies")
TAG_ALPHABET = ("abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ"
                "0123456789._+-() ")
WIDTH = {"fg": 1, "mv": 4, "pa": 4, "pr": 6, "st": 4, "wa": 7}
LOW = {"pa": 1, "wa": 25}
CHECK_CHARS = 3
MAX_LEN = 120

NOT_A_CODE = "That is not a settings code - a code starts with D5-."
NEWER = "That code was made by a newer version of DLSS5-Autopilot - update to use it."
TYPO = "A character in the code is wrong or missing - check it against the original."
NO_ROUTE = "That code names a route this version does not have."
OUT_OF_RANGE = "That code holds a setting outside what DLSS5-Autopilot allows."


class CodeError(ValueError):
    pass


class _Bits:
    def __init__(self, bits: str = ""):
        self.bits, self.at = bits, 0

    def put(self, value: int, width: int) -> None:
        self.bits += format(value, f"0{width}b") if width else ""

    def take(self, width: int) -> int:
        if self.at + width > len(self.bits):
            raise CodeError(TYPO)
        v = int(self.bits[self.at:self.at + width] or "0", 2)
        self.at += width
        return v


def _put_tag(b: _Bits, tag: str) -> None:
    if tag in TAGS:
        b.put(0, 2)
        b.put(TAGS.index(tag), 5)
        return
    parts = tag.split(".")
    if (1 <= len(parts) <= 4 and all(p.isascii() and p.isdigit() and str(int(p)) == p
                                     and int(p) < 2 ** 15 for p in parts)):
        b.put(1, 2)
        b.put(len(parts) - 1, 2)
        for p in parts:
            n = int(p)
            b.put(n.bit_length(), 4)
            b.put(n, n.bit_length())
        return
    b.put(2, 2)
    b.put(len(tag), 6)
    for c in tag:
        b.put(TAG_ALPHABET.index(c), 7)


def _take_tag(b: _Bits) -> str:
    kind = b.take(2)
    if kind == 0:
        i = b.take(5)
        if i >= len(TAGS):
            raise CodeError(NEWER)
        return TAGS[i]
    if kind == 1:
        parts = []
        for _ in range(b.take(2) + 1):
            parts.append(str(b.take(b.take(4))))
        return ".".join(parts)
    if kind == 2:
        out = []
        for _ in range(b.take(6)):
            i = b.take(7)
            if i >= len(TAG_ALPHABET):
                raise CodeError(OUT_OF_RANGE)
            out.append(TAG_ALPHABET[i])
        return "".join(out)
    raise CodeError(NEWER)


def _chars(bits: str) -> str:
    bits += "0" * (-len(bits) % 5)
    return "".join(ALPHABET[int(bits[i:i + 5], 2)] for i in range(0, len(bits), 5))


def _check(body: str) -> str:
    n = zlib.crc32(body.encode("ascii")) & (32 ** CHECK_CHARS - 1)
    return "".join(ALPHABET[(n >> (5 * (CHECK_CHARS - 1 - i))) & 31] for i in range(CHECK_CHARS))


def encode(route: str, settings: dict) -> str:
    """The code for `route` with `settings` (community.SET_KEYS, checked by
    clean_settings: a key that does not pass is left out, as a shared result
    leaves it out). Raises CodeError for a route that has no code."""
    if route not in ROUTES:
        raise CodeError(NO_ROUTE)
    s = community.clean_settings(settings)
    b = _Bits()
    b.put(ROUTES.index(route), 5)
    for key in community.SET_KEYS:
        b.put(1 if key in s else 0, 1)
    for key in community.SET_KEYS:
        if key not in s:
            continue
        if key in community.SET_TAGS:
            _put_tag(b, s[key])
        else:
            b.put(int(s[key]) - LOW.get(key, 0), WIDTH[key])
    body = ALPHABET[VERSION] + _chars(b.bits)
    return PREFIX + body + _check(body)


def normal(code) -> str:
    """The code as the alphabet spells it: upper case, no hyphens or spaces
    after the prefix, O as 0, I and L as 1. "" for anything that is not text
    or does not start with D5."""
    if not isinstance(code, str) or len(code) > MAX_LEN:
        return ""
    # ASCII upper case only: a letter whose Unicode upper case is an ASCII
    # one (dotless i, long s) is a typo, not a character of the code
    t = "".join(chr(ord(c) - 32) if "a" <= c <= "z" else c
                for c in code if c not in "- \t\r\n")
    if not t.startswith("D5"):
        return ""
    return "".join(READ_AS.get(c, c) for c in t[2:])


def decode(code) -> tuple[str, dict]:
    """(route, settings) out of a code. Raises CodeError with the sentence
    for the person: not a code, a newer code, a typo, a route or a value
    this version does not allow."""
    t = normal(code)
    if not t:
        raise CodeError(NOT_A_CODE)
    if any(c not in ALPHABET for c in t) or len(t) < 1 + CHECK_CHARS + 3:
        raise CodeError(TYPO)
    body, check = t[:-CHECK_CHARS], t[-CHECK_CHARS:]
    if _check(body) != check:
        raise CodeError(TYPO)
    if ALPHABET.index(body[0]) != VERSION:
        raise CodeError(NEWER if ALPHABET.index(body[0]) > VERSION else TYPO)
    bits = "".join(format(ALPHABET.index(c), "05b") for c in body[1:])
    b = _Bits(bits)
    r = b.take(5)
    if r >= len(ROUTES):
        raise CodeError(NO_ROUTE)
    present = [k for k in community.SET_KEYS if b.take(1)]
    raw: dict = {}
    for key in present:
        if key in community.SET_TAGS:
            raw[key] = _take_tag(b)
        elif key == "fg":
            raw[key] = bool(b.take(1))
        else:
            raw[key] = b.take(WIDTH[key]) + LOW.get(key, 0)
    rest = bits[b.at:]
    if len(rest) >= 5 or "1" in rest:
        raise CodeError(TYPO)
    s = community.clean_settings(raw)
    if s != raw or list(s) != present:
        raise CodeError(OUT_OF_RANGE)
    return ROUTES[r], s


__all__ = ["encode", "decode", "normal", "CodeError", "PREFIX", "ROUTES", "TAGS"]
