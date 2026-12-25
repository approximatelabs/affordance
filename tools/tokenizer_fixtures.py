#!/usr/bin/env python3
"""Record what the published `tokenizers` package does, for `tests/tokenization.rs`.

    .venv/bin/python tools/tokenizer_fixtures.py
    .venv/bin/python tools/tokenizer_fixtures.py --seed 7 --cases 2000 --patterns 4000 target/tokenization

Three files are written to `tests/fixtures/tokenization/`, or to the directory given:

- `pipelines.json`: small random tokenizers with every kind of step, and what they make of random texts.
- `patterns.json`: random split patterns, and where they cut random texts. The package matches patterns
  with Oniguruma.
- `published.json`: digests of the ids and the decoded text that the tokenizers of `ref/tokenizers/` and
  the bundled GPT-2 tokenizer give. The second form leaves this one out.

The second form makes other cases, to compare many more than the checked-in ones:

    AFFORDANCE_TOKENIZATION_CASES=target/tokenization cargo test --release --test suite tokenization::
"""

import argparse
import base64
import hashlib
import itertools
import json
import multiprocessing
import random
import struct
from pathlib import Path

from tokenizers import Regex, Tokenizer, pre_tokenizers

ROOT = Path(__file__).resolve().parent.parent

BITS = [
    "a", "b", "s", "t", "S", "T", "A", "Z", "0", "1", "23", "456", "7890123", " ", " ", " ", " ", "  ", "   ",
    "\n", "\n\n", "\r\n", "\t", "\x0b", "\x0c", "'", "'s", "'LL", "'re", "n't", "’", ".", ",", "!", "?!", "(", ")",
    "[", "]", "{", "}", "<", ">", "</", "|", "_", "-", "--", "==", "/", "\\", '"', "`", "#", "the", " the", "The",
    "hello", " world", "Hello", "HELLO", "fooBar", "XMLHttp", "don't", "I'm", "we'LL", "def f(x):", "return",
    "    ", "é", "É", "e\u0301", "ß", "ẞ", "ſ", "\u212a", "İ", "ı", "Ж", "ж", "привет", "Привет мир", "中", "文字",
    "日本", "アイ", "がぎ", "か\u3099", "한국", "\u1112\u1161\u11ab", "ي", "العربية", "٣", "²", "½", "Ⅷ", "नमस्ते",
    "क\u093c", "\u0958", "ไทย", "น้ำ", "ﬁ", "ﷺ", "①", "㎒", "ａｂ", "\u212b", "Ω", "\xa0", "\u3000", "\u200b",
    "\u200d", "\ufeff", "\xad", "\x85", "\u2028", "\u1680", "\ufffd", "\0", "\x01", "\x7f", "\x9f", "😀", "👍🏽",
    "👨\u200d👩\u200d👧", "🇫🇷", "❤\ufe0f", "\u0301", "\u0316", "\u0323\u0307", "\u094d", "\U000e0001", "\U0010ffff",
    "\ue000", "𝒳", "𠀋", "▁", "▁a", " ▁", "Ġ", "Ċ", "Ã", "<0x0A>", "<unk>", "<s>", "</s>", "<|im_start|>",
    "<|im_end|>", "<think>", "</think>", "[INST]", "<tool_call>", "｜", "<｜User｜>", "—", "–", "…", "“", "”", "€",
    "°C", "x²", "10,000.50", "2026-12-25", "http://a.b/c?d=e&f=g", "user@example.com",
]
PATTERNS = [
    r"\p{L}+", r"\s+", r"\d", r"\p{N}{1,3}", r"[^\s]+", r"\w+|[^\w\s]+", r"(?=\p{Lu})",
    r"'s|'t| ?\p{L}+| ?\p{N}+| ?[^\s\p{L}\p{N}]+|\s+(?!\S)|\s+",
    r"(?i:'s|'t|'re|'ve|'m|'ll|'d)|[^\r\n\p{L}\p{N}]?\p{L}+|\p{N}{1,3}| ?[^\s\p{L}\p{N}]+[\r\n]*|\s*[\r\n]+|\s+(?!\S)"
    r"|\s+",
    "b", "$", "^", r"\b", "a*", " ", r"\p{M}+",
]
BEHAVIORS = ["Removed", "Isolated", "Isolated", "MergedWithPrevious", "MergedWithNext", "Contiguous"]
SINGLE = "▁ abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789.,!?'\"()[]{}<>|/\\-_=+*&^%$#@~`:;\n"
OTHER = "éÉßжЖ中文日本한ก\u0301\u3099\u200d😀"


def byte_chars():
    """The character that byte-level tokenizers write for each byte."""
    plain = [*range(33, 127), *range(161, 173), *range(174, 256)]
    rest = [b for b in range(256) if b not in plain]
    return {**{b: chr(b) for b in plain}, **{b: chr(256 + i) for i, b in enumerate(rest)}}


BYTES = byte_chars()


def compiled_map(texts):
    """A map from texts to what they become as SentencePiece compiles it into a model: the units of a double
    array, how many bytes they are, and the texts that the leaves point to."""
    root, forms = {}, b""
    for text, form in texts.items():
        node = root
        for byte in text.encode():
            node = node.setdefault(byte, {})
        node[0] = len(forms)
        forms += form.encode() + b"\0"
    units, bases, nodes = {0: 0}, {0}, [(0, root)]
    for at, node in nodes:
        base = next(b for b in itertools.count(1) if b not in bases and not any(b ^ byte in units for byte in node))
        bases.add(base)
        units[at] |= (at ^ base) << 10 | (0 in node) << 8
        for byte, below in node.items():
            units[base ^ byte] = byte or below | 1 << 31
            if byte:
                nodes.append((base ^ byte, below))
    units = [units.get(at, 0) for at in range((max(*bases, *units) | 255) + 1)]
    return base64.b64encode(struct.pack(f"<{len(units) + 1}I", 4 * len(units), *units) + forms).decode()


def official(f):
    """What the package gives, or None where it refuses or panics (which is a BaseException, and says so on
    the standard error)."""
    try:
        return f()
    except BaseException as e:
        if isinstance(e, KeyboardInterrupt):
            raise
        return None


class Cases(random.Random):
    """Random texts, tokenizers and patterns."""

    def one(self, *some):
        return self.choice(some)

    def yes(self, percent=50):
        return self.randrange(100) < percent

    def text(self, most, names=()):
        out = []
        for _ in range(self.randrange(most + 1)):
            kind = self.randrange(20)
            if kind < 3 and names:
                out.append(self.choice(names))
            elif kind == 3:
                out.append(chr(self.randrange(0x3000)))
            elif kind == 4 and self.yes(20):
                out.append(chr(self.one(self.randrange(0xD800), self.randrange(0xE000, 0x110000))))
            else:
                out.append(self.choice(BITS))
        return "".join(out)

    # Steps of a pipeline.

    def pattern(self):
        if self.yes(60):
            return {"Regex": self.choice(PATTERNS)}
        return {"String": self.one("a", " ", "", "ab", "é", "▁", "\n", "the", "<", "''")}

    def mark(self):
        return self.one("▁", "▁", "▁", "_", "é")

    def some_of(self, step, kinds, count):
        """Steps of a sequence, which is the last of the kinds and not among them."""
        return [step(self.choice(kinds[:-1])) for _ in range(count)]

    def normalizer(self, kind):
        match kind:
            case "Strip": return {"type": kind, "strip_left": self.yes(), "strip_right": self.yes()}
            case "Prepend": return {"type": kind, "prepend": self.one("▁", " ", "", "ab", "é")}
            case "Replace":
                return {"type": kind, "pattern": self.pattern(), "content": self.one("▁", "", " ", "x", "éa")}
            case "BertNormalizer":
                return {"type": kind, "clean_text": self.yes(), "handle_chinese_chars": self.yes(),
                        "strip_accents": self.one(None, True, False), "lowercase": self.yes()}
            case "Precompiled":
                some = {self.choice(BITS).strip("\0"): self.one("", " ", "a", "ab", "é", "▁", "e\u0301", "xyz")
                        for _ in range(self.randrange(40))}
                some.pop("", None)
                return {"type": kind, "precompiled_charsmap": compiled_map(some)}
            case "Sequence":
                return {"type": kind, "normalizers": self.some_of(self.normalizer, NORMALIZERS, self.randrange(4))}
        return {"type": kind}

    def metaspace(self):
        step = {"type": "Metaspace", "replacement": self.mark()}
        if self.yes(70): step["prepend_scheme"] = self.one("always", "first", "never")
        if self.yes(30): step["add_prefix_space"] = self.yes()
        if self.yes(): step["split"] = self.one(None, True, False)
        return step

    def byte_level(self):
        return {"type": "ByteLevel", "add_prefix_space": self.yes(), "trim_offsets": self.yes(),
                "use_regex": self.yes()}

    def pre_tokenizer(self, kind):
        match kind:
            case "ByteLevel": return self.byte_level()
            case "Metaspace": return self.metaspace()
            case "Digits": return {"type": kind, "individual_digits": self.yes()}
            case "Punctuation":
                return {"type": kind} if self.yes() else {"type": kind, "behavior": self.choice(BEHAVIORS)}
            case "FixedLength": return {"type": kind, "length": self.randint(1, 4)}
            case "Split":
                return {"type": kind, "pattern": self.pattern(), "behavior": self.choice(BEHAVIORS),
                        "invert": self.yes()}
            case "Sequence":
                steps = self.some_of(self.pre_tokenizer, PRE_TOKENIZERS, self.randint(1, 4))
                return {"type": kind, "pretokenizers": steps}
        return {"type": kind}

    def post_processor(self, kind):
        ends = {"sep": ["</s>", 2], "cls": ["<s>", 0]}
        match kind:
            case "ByteLevel": return self.byte_level()
            case "RobertaProcessing":
                return {"type": kind, **ends, "add_prefix_space": self.yes(), "trim_offsets": self.yes()}
            case "BertProcessing": return {"type": kind, **ends}
        return {"type": kind, "processors": self.some_of(self.post_processor, POST_PROCESSORS, self.randrange(3))}

    def decoder(self, kind):
        match kind:
            case "ByteLevel": return self.byte_level()
            case "Metaspace": return self.metaspace()
            case "Replace": return {"type": kind, "pattern": self.pattern(), "content": self.one("▁", "", " ", "x")}
            case "Strip":
                return {"type": kind, "content": self.one(" ", "a", "▁"), "start": self.randrange(3),
                        "stop": self.randrange(2)}
            case "BPEDecoder": return {"type": kind, "suffix": self.one("</w>", "a", "")}
            case "WordPiece": return {"type": kind, "prefix": self.one("##", "a", ""), "cleanup": self.yes()}
            case "CTC":
                return {"type": kind, "pad_token": self.one("<pad>", "a"), "word_delimiter_token": self.one("|", " "),
                        "cleanup": self.yes()}
            case "Sequence": return {"type": kind, "decoders": self.some_of(self.decoder, DECODERS, self.randrange(5))}
        return {"type": kind}

    # Models.

    def vocabulary(self, large):
        """Characters as they are and as byte-level writes them, and texts put together from those."""
        some = []
        if self.yes(85): some += ["<unk>", "<s>", "</s>"]
        if large and self.yes(40): some += [f"<0x{b:02X}>" for b in range(256) if self.yes(97)]
        if large and self.yes(70): some += [c for c in BYTES.values() if self.yes(98)]
        some += [c for c in SINGLE + OTHER if self.yes(92)]
        lead = self.one("", "", "##")
        for _ in range(self.randrange(150)):
            piece = self.text(2)[: self.randint(1, 8)]
            piece = piece.replace(" ", "▁") if self.yes() else "".join(BYTES[b] for b in piece.encode())
            some.append(lead + piece if self.yes(30) else piece)
        return [piece for piece in dict.fromkeys(some) if piece]

    def model(self, kind):
        pieces = self.vocabulary(kind in ["BPE", "Unigram"])
        unk = self.one("<unk>", "<unk>", None, "missing")
        if kind == "Unigram":
            return {"type": kind, "unk_id": None if self.yes(25) else self.randrange(4), "byte_fallback": self.yes(),
                    "vocab": [[piece, -self.randrange(1200) / 100] for piece in pieces]}
        ids, last, gaps = {}, -1, self.yes(30)
        for piece in pieces:
            last += self.randint(2, 10) if gaps and self.yes(5) else 1
            ids[piece] = last
        if kind == "WordLevel":
            return {"type": kind, "unk_token": unk or "<unk>", "vocab": ids}
        if kind == "WordPiece":
            return {"type": kind, "unk_token": unk or "<unk>", "continuing_subword_prefix": self.one("##", "", "a"),
                    "max_input_chars_per_word": self.randint(1, 20), "vocab": ids}
        prefix, suffix = self.one(None, None, None, "", "##"), self.one(None, None, None, None, "", "</w>")
        merges, cut = [], len(prefix or "")
        for _ in range(self.randrange(2000)):
            a, b = self.choice(pieces), self.choice(pieces)
            # The package takes the bytes of the prefix off the second piece, and panics where it cannot.
            if a + b[cut:] in ids and len(b) >= cut and b[:cut].isascii() and len(merges) < 100:
                merges.append([a, b])
        for piece in pieces:
            # A pair that makes the token, which two random pieces seldom do.
            if not prefix and len(piece) > 1:
                cut = self.randint(1, len(piece) - 1)
                if piece[:cut] in ids and piece[cut:] in ids:
                    merges.insert(self.randint(0, len(merges)), [piece[:cut], piece[cut:]])
        return {"type": kind, "dropout": None, "unk_token": unk, "continuing_subword_prefix": prefix,
                "end_of_word_suffix": suffix, "fuse_unk": self.yes(), "byte_fallback": self.yes(),
                "ignore_merges": self.yes(30), "vocab": ids, "merges": merges}

    def added_tokens(self, model):
        pieces = [piece[0] if isinstance(piece, list) else piece for piece in model["vocab"]]
        out = []
        for i in range(self.randrange(7)):
            usual = self.one("<s>", "</s>", "<think>", "<|im_start|>", "[INST]", "a", " a", "the", "Hello", "é",
                             "e\u0301", "\n\n", "<0x0A>", "▁", "ab ", "<", "<t")
            content = self.one(usual, self.choice(pieces), self.text(2))
            out.append({"id": i, "content": content, "special": self.yes(), "single_word": self.yes(25),
                        "lstrip": self.yes(25), "rstrip": self.yes(25), "normalized": self.yes()})
        return out

    def pipeline(self, model, **given):
        """The steps around a model. Those given are a kind of each; the others are picked."""
        def pick(name, kinds, percent):
            kind = given.get(name) or (self.choice(kinds) if self.yes(percent) else None)
            return getattr(self, name)(kind) if kind else None
        steps = {"added_tokens": self.added_tokens(model),
                 "normalizer": pick("normalizer", NORMALIZERS, 50),
                 "pre_tokenizer": pick("pre_tokenizer", PRE_TOKENIZERS, 75),
                 "post_processor": pick("post_processor", POST_PROCESSORS, 50),
                 "decoder": pick("decoder", DECODERS, 80)}
        return {**steps, **self.usual_steps()} if model["type"] == "BPE" and not given and self.yes(75) else steps

    def usual_steps(self):
        """The steps before the model as most published tokenizers have them: cuts and then a character for
        each byte, or marks for spaces."""
        def sequence(of, steps):
            return {"type": "Sequence", of: steps}

        def cut():
            match self.randrange(8):
                case 0: return self.pre_tokenizer("Digits")
                case 1: return self.pre_tokenizer("Punctuation")
                case 2: return {**self.pre_tokenizer("Split"), "behavior": "Removed", "invert": True}
                case 3: return self.pre_tokenizer("Split")
            pattern = {"Regex": self.choice(PATTERNS[5:9])}
            return {"type": "Split", "pattern": pattern, "behavior": "Isolated", "invert": False}
        cuts = [cut() for _ in range(self.randrange(4))]
        if self.yes():
            nfc = {"type": "NFC"}
            normalizer = self.one(nfc, {"type": "NFKC"}, sequence("normalizers", [nfc]), None, None)
            return {"normalizer": normalizer, "pre_tokenizer": sequence("pretokenizers", cuts + [self.byte_level()])}
        mark = self.mark()
        if self.yes(35):
            scheme = self.one("always", "first", "never")
            metaspace = {"type": "Metaspace", "replacement": mark, "prepend_scheme": scheme, "split": False}
            return {"normalizer": None, "pre_tokenizer": metaspace}
        space = {"String": " "}
        marks = [{"type": "Prepend", "prepend": mark}] * self.randrange(2)
        marks.append({"type": "Replace", "pattern": space, "content": mark})
        spaces = {"type": "Split", "pattern": space, "behavior": self.choice(BEHAVIORS), "invert": self.yes()}
        return {"normalizer": sequence("normalizers", marks),
                "pre_tokenizer": self.one(None, spaces, sequence("pretokenizers", cuts))}

    # Split patterns.

    def usual_pattern(self):
        """Alternatives like those of published patterns, in some order."""
        letters = [r"\p{L}", r"[\p{L}\p{M}]", "[A-Za-z]", "[a-z]", r"\w", r"[\p{L}&&[^\p{Han}]]", "[^ ,.]", r"\p{Ll}",
                   r"(?:\p{L}|\p{M})", "[A-Zé]"]
        leads = [r"[^\r\n\p{L}\p{N}]?", " ?", r"\s?", r"[^\p{L}\p{N}]?", r"[!-/:-@\[-`{-~]",
                 r"[^\r\n\p{L}\p{P}\p{S}]?", "", "", "[ x]?", "'", "[^a-z]?+"]
        upper = [r"[\p{Lu}\p{Lt}\p{Lm}\p{Lo}\p{M}]", "[A-Z]", r"\p{Lu}", r"[\p{Lu}\p{M}]", "[A-Zx]"]
        lower = [r"[\p{Ll}\p{Lm}\p{Lo}\p{M}]", "[a-z]", r"\p{Ll}", r"[\p{Ll}\p{M}]", "[a-zX]"]
        suffix = ["", "", "(?i:'s|'t|'re|'ve|'m|'ll|'d)?", "(?:'s)?", "(?:-[a-z]+)?", "[.]?", "'?", "(?:B|'s)?"]
        out = []
        for _ in range(self.randint(1, 6)):
            kind = self.randrange(10)
            if kind == 0:
                out.append(self.one("(?i:'s|'t|'re|'ve|'m|'ll|'d)", "'(?i:[sdmt]|ll|ve|re)",
                                    "'s|'t|'re|'ve|'m|'ll|'d", "ab", r"\r?\n", r"\p{Han}+"))
            elif kind < 4:
                out.append(f"{self.choice(leads)}{self.choice(letters)}+{self.choice(suffix)}")
            elif kind < 6:
                s, u, l, x = map(self.choice, [leads, upper, lower, suffix])
                out += [f"{s}{u}*{l}+{x}", f"{s}{u}+{l}*{x}"]
            elif kind == 6:
                out.append(self.one(r"\p{N}", r"\p{N}{1,3}", r" ?\p{N}+", r"\p{N}+", r"\d{2}"))
            elif kind < 9:
                out.append(self.one(r" ?[^\s\p{L}\p{N}]+[\r\n]*", r" ?[^\s\p{L}\p{N}]+[\r\n/]*", r" ?[\p{P}\p{S}]+",
                                    r" ?[^\s\p{L}\p{M}\p{N}]++[\r\n]?", "[^a-zA-Z]+"))
            else:
                out.append(self.one(r"\s*[\r\n]+|\s+(?!\S)|\s+", r"\s+(?!\S)|\s+", r"\s*[\r\n]|\s+(?!\S)|\s", r"\s+",
                                    " +"))
        return "|".join(out)

    def char_class(self, depth=0):
        out = "[^" if self.yes(33) and depth == 0 else "["
        for _ in range(self.randint(1, 4)):
            kind = self.randrange(12)
            if kind < 6:
                out += ["a-z", "A-Z", r"\s", r"\p{L}", r"\p{N}", r"\r\n"][kind]
            elif kind == 6:
                out += self.one("é", "中", "0-9", "'", "_", "!-/", r"\w", r"\d", r"\S", r"\W", r"\h",
                                r"\x{41 43-45}", r"\u4e2d", "[:alpha:]", "[:^space:]", "[:punct:]", r"\p{^Lu}",
                                r"\P{Ll}")
            elif kind < 9 and depth < 2:
                out += "&&" * (kind - 7) + self.char_class(depth + 1)
            else:
                out += self.one("a", "b", "s", "t", "0", "1", " ", "Ж", "ſ", "ß", "\u212a", ".")
        return out + "]"

    def any_pattern(self, groups, depth=0):
        """Everything the syntax has. `groups` counts the capturing groups so far."""
        def inner(*opens):
            return self.one(*opens) + self.any_pattern(groups, depth + 1) + ")"

        out = []
        for _ in range(self.randint(1, 4) if self.yes(33) else 1):
            branch = ""
            for _ in range(self.randrange(4) + (depth == 0)):
                kind, repeats = self.randrange(26), True
                if 12 <= kind < 18 and depth >= 3 or kind == 19 and not groups:
                    kind = 25
                if kind < 6:
                    piece = self.one("a", "b", "ab", "s", "t", "'", "'s", " ", "1", "é", "中", "ss", "\u212a", "Ж")
                elif kind < 9:
                    piece = self.char_class()
                elif kind < 12:
                    piece = self.one(r"\s", r"\S", r"\w", r"\W", r"\d", ".", r"\p{L}", r"\p{N}", r"\p{Lu}", r"\p{Ll}",
                                     r"[^\s\p{L}\p{N}]", r"\R", r"\h", r"\N", r"\O", r"\p{Han}", r"\p{M}")
                elif kind < 14:
                    piece = f"(?:{self.any_pattern(groups, depth + 1)})"
                elif kind == 14:
                    groups.append(len(groups) + 1)
                    piece = f"({self.any_pattern(groups, depth + 1)})"
                elif kind == 15:
                    piece = inner("(?>", "(?i:", "(?i-m:", "(?m:", "(?x: ", "(?W:", "(?D:", "(?S:", "(?P:")
                elif kind < 18:
                    piece, repeats = inner("(?=", "(?!", "(?!", "(?<=", "(?<!"), False
                elif kind == 18:
                    piece, repeats = self.one("^", "$", r"\b", r"\B", r"\A", r"\z", r"\Z", r"\G"), False
                elif kind == 19:
                    piece = self.one("\\{}", "\\{}", "\\{}", "(?i:\\{})").format(self.choice(groups))
                elif kind == 20 and self.yes(16):
                    piece = r"\K"
                elif kind == 21 and self.yes(33):
                    piece = self.one("(?i)", "(?-i)", "(?x)", "(?m)")
                elif kind == 22:
                    piece = self.one(r"\s+(?!\S)", r" ?\p{L}+", r"\p{N}{1,3}", r"[^\r\n\p{L}\p{N}]?\p{L}+",
                                     r"\s*[\r\n]+", r" ?[^\s\p{L}\p{N}]+[\r\n]*")
                elif kind == 23:
                    piece = self.one("{", "}", "{1", "]", "{,", r"\x41", r"\x{4e2d 6587}", r"\101", r"\é", r"\-",
                                     r"\.", r"\t", r"\cA", r"\xE4\xB8\xAD")
                else:
                    piece = self.one("a", "b", "s")
                if repeats and self.yes(33):
                    piece += self.one("*", "+", "?", "*?", "+?", "??", "*+", "++", "?+", "{2}", "{1,2}", "{0,3}",
                                      "{2,}", "{,2}", "{1,3}?", "{2}?", "{3,1}", "{2}+", "**", "+?*")
                branch += piece
            out.append(branch)
        return "|".join(out)


NORMALIZERS = [
    "NFC", "NFD", "NFKC", "NFKD", "Lowercase", "StripAccents", "Nmt", "ByteLevel", "Strip", "Prepend", "Replace",
    "BertNormalizer", "Precompiled", "Sequence",
]
PRE_TOKENIZERS = [
    "ByteLevel", "Metaspace", "Digits", "Punctuation", "Whitespace", "WhitespaceSplit", "BertPreTokenizer",
    "FixedLength", "Split", "Sequence",
]
POST_PROCESSORS = ["ByteLevel", "RobertaProcessing", "BertProcessing", "Sequence"]
DECODERS = [
    "ByteLevel", "ByteFallback", "Fuse", "Replace", "Strip", "Metaspace", "BPEDecoder", "WordPiece", "CTC", "Sequence",
]
MODELS = ["BPE", "BPE", "BPE", "BPE", "Unigram", "Unigram", "WordPiece", "WordLevel"]


def byte_offsets(text):
    """Where each character of a text starts in its UTF-8, and where the text ends."""
    at = [0]
    for c in text:
        at.append(at[-1] + len(c.encode()))
    return at


def load(model, steps={}):
    source = json.dumps({"version": "1.0", "truncation": None, "padding": None, **steps, "model": model})
    return load_file(source)


def load_file(source):
    tok = official(lambda: Tokenizer.from_str(source))
    if tok:
        tok.no_truncation()
        tok.no_padding()
    return tok


def encode(tok, text, plain=False):
    """The ids of a text and the ranges of its UTF-8. `plain`: special tokens in it are text.

    A post-processor that takes white space off the ranges counts characters in Python and bytes in Rust,
    so with one the ranges are given only for a text where that is the same."""
    tok.encode_special_tokens = plain
    encoding = official(lambda: tok.encode(text, add_special_tokens=False))
    if encoding is None:
        return None
    at, ranges = byte_offsets(text), [x for ends in encoding.offsets for x in ends]
    known = (text.isascii() or tok.post_processor is None) and max(ranges, default=0) < len(at)
    return encoding.ids, [at[x] for x in ranges] if known else None


def clear_forms(tok):
    """Whether the package looks for each added token by a text of its own. Of two with the same normalized
    text it finds either, by the order of a hash table."""
    tokens = [t.content for t in tok.get_added_tokens_decoder().values() if t.normalized]
    forms = [official(lambda: tok.normalizer.normalize_str(t)) if tok.normalizer else t for t in tokens]
    return all(forms) and len(set(forms)) == len(forms)


def pipelines(seed, count):
    """`models`, and `cases` that name one by its index. A case has the other parts of a `tokenizer.json`,
    `texts` of [text, ids, ranges or null, ids when special tokens are text, decoded ids] and `lists` of
    [ids, decoded]."""
    cases = Cases(seed)
    # Every kind of step once, then others.
    steps = {"normalizer": NORMALIZERS, "pre_tokenizer": PRE_TOKENIZERS, "post_processor": POST_PROCESSORS,
             "decoder": DECODERS}
    given = [{name: kind} for name, kinds in steps.items() for kind in kinds]
    models, out = [], []
    while len(out) < count:
        while len(out) >= 8 * len(models):
            model = cases.model(MODELS[len(models) % len(MODELS)])
            if load(model):
                models.append(model)
        steps = cases.pipeline(models[-1], **(given[len(out)] if len(out) < len(given) else {}))
        tok = load(models[-1], steps)
        if tok is None or not clear_forms(tok):
            continue
        case, top = {"model": len(models) - 1, **steps}, max(tok.get_vocab().values()) + 9
        names = [t.content for t in tok.get_added_tokens_decoder().values()]
        case["texts"], case["lists"] = [], []
        for _ in range(5):
            text = cases.text(9, names)
            usual, plain = encode(tok, text), encode(tok, text, plain=True)
            decoded = usual and official(lambda: tok.decode(usual[0], skip_special_tokens=False))
            if usual and plain and decoded is not None:
                case["texts"].append([text, *usual, plain[0], decoded])
        for _ in range(2):
            ids = [cases.randrange(top) for _ in range(cases.randrange(9))]
            decoded = official(lambda: tok.decode(ids, skip_special_tokens=False))
            if decoded is not None:
                case["lists"].append([ids, decoded])
        if case["texts"]:
            out.append(case)
    return {"models": models, "cases": out}


def patterns(seed, count):
    """[pattern, [[text, ends], ..]] for each pattern, or [pattern, null] when Oniguruma refuses it. The ends
    are where the pieces of the text end, and negative for a piece between matches."""
    cases, out = Cases(seed), []
    while len(out) < count:
        usual = cases.yes(40)
        pattern = cases.usual_pattern() if usual else cases.any_pattern([])
        regex = official(lambda: Regex(pattern))
        if regex is None:
            # Few of them are enough: most are a brace or a bracket too many.
            if cases.yes(20):
                out.append([pattern, None])
            continue
        cut, between = pre_tokenizers.Split(regex, "isolated"), pre_tokenizers.Split(regex, "removed")
        texts = []
        for _ in range(4):
            bits = [cases.choice(pattern if cases.yes(25) else BITS) for _ in range(cases.randrange(12))]
            text = "".join(bits)
            pieces = official(lambda: cut.pre_tokenize_str(text))
            gaps = official(lambda: between.pre_tokenize_str(text))
            if pieces is None or gaps is None:
                continue
            at, gaps = byte_offsets(text), {ends for _, ends in gaps}
            texts.append([text, [-at[ends[1]] if ends in gaps else at[ends[1]] for _, ends in pieces]])
        out.append([pattern, texts])
    return out


def digest(text):
    return hashlib.sha256(text.encode()).hexdigest()[:8]


def id_lists(top):
    """Random lists of ids, made in the same way by the test."""
    x = 82191
    def below(n):
        nonlocal x
        x = (x * 6364136223846793005 + 1442695040888963407) % (1 << 64)
        return (x >> 33) % n
    return [[below(top) for _ in range(below(48) + 1)] for _ in range(1000)]


GROUP = 6


def published_one(job):
    source, texts = job
    tok = load_file(source)
    contents = [t.content for _, t in sorted(tok.get_added_tokens_decoder().items())]
    groups = [texts[i:i + GROUP] for i in range(0, len(texts), GROUP)]
    groups.append(["".join(f" {content}x\n" for content in contents)])

    def ids(plain):
        given = [[i for text in group for i in encode(tok, text, plain)[0]] for group in groups]
        return "".join(digest(" ".join(map(str, ids))) for ids in given)
    top = max(tok.get_vocab(with_added_tokens=True).values()) + 3
    alone = tok.decode_batch([[i] for i in range(top)], skip_special_tokens=False)
    lists = tok.decode_batch(id_lists(top), skip_special_tokens=False)
    return {"ids": ids(False), "plain": ids(True), "top": top, "tokens": digest("\0".join(alone)),
            "lists": digest("\0".join(lists))}


def published(seed):
    """`texts`, and for each tokenizer, by a digest of its file: digests of the ids of each `GROUP` texts and of
    a text that spells all added tokens, the same with special tokens read as text, and digests of the
    text of each id below `top` alone and of random lists of such ids."""
    cases = Cases(seed)
    corpus = (ROOT / "docs/DESIGN.md").read_text() + (ROOT / "src/turns.rs").read_text()
    texts = [cases.text(40) for _ in range(3 * GROUP)]
    for _ in range(GROUP):
        at = cases.randrange(len(corpus))
        texts.append(corpus[at:at + 600])
    files = [ROOT / "assets/gpt2-tokenizer.json", *sorted((ROOT / "ref/tokenizers").glob("*.json"))]
    sources = {}
    for path in files:
        if not path.name.endswith(".special.json"):
            source = path.read_text()
            sources.setdefault(hashlib.sha256(source.encode()).hexdigest()[:16], (path.stem, source))
    with multiprocessing.Pool(8) as pool:
        results = pool.map(published_one, [(source, texts) for _, source in sources.values()], chunksize=1)
    named = zip(sources.items(), results)
    return {"texts": texts, "tokenizers": {key: {"name": name, **result} for (key, (name, _)), result in named}}


def write(path, value, rows):
    """A JSON file with one line for each of its rows."""
    line = lambda x: json.dumps(x, ensure_ascii=False, separators=(",", ":"))
    if isinstance(value, list):
        text = "[\n" + ",\n".join(map(line, value)) + "\n]\n"
    else:
        text = "{\n" + ",\n".join(f"{line(key)}: {rows(line, x)}" for key, x in value.items()) + "\n}\n"
    path.write_text(text)
    print(f"{path}: {len(text.encode()) / 1000:.0f} kB")


def main():
    args = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    args.add_argument("--seed", type=int, default=1)
    args.add_argument("--cases", type=int, default=120)
    args.add_argument("--patterns", type=int, default=240)
    args.add_argument("directory", nargs="?", type=Path)
    args = args.parse_args()
    out = args.directory or ROOT / "tests/fixtures/tokenization"
    out.mkdir(parents=True, exist_ok=True)

    def rows(line, x):
        if isinstance(x, dict):
            return "{\n" + ",\n".join(f"{line(key)}:{line(y)}" for key, y in x.items()) + "\n}"
        return "[\n" + ",\n".join(map(line, x)) + "\n]"

    write(out / "pipelines.json", pipelines(args.seed, args.cases), rows)
    write(out / "patterns.json", patterns(args.seed, args.patterns), rows)
    if not args.directory:
        write(out / "published.json", published(args.seed), rows)


if __name__ == "__main__":
    main()
