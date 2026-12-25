#!/usr/bin/env python3
"""Write the Unicode tables of the splitter and the tokenizer.

    python crates/tok/tools/unicode_tables.py ONIGURUMA NORMALIZATION CATEGORIES SEGMENTATION

ONIGURUMA is `oniguruma/src` of the onig_sys 69.9.3 crate (Unicode 16.0): the properties and the
case folding a split pattern sees. NORMALIZATION is the unicode-normalization-alignments 0.1.12
crate and CATEGORIES the unicode_categories 0.1.1 crate (Unicode 9.0 and older): what the published
tokenizers normalize with and which characters they call punctuation. SEGMENTATION is the
unicode-segmentation 1.13.3 crate (Unicode 17.0): the grapheme clusters that a `Precompiled`
normalizer looks up. The four are what the `tokenizers` crate 0.23.2 is built on, so tables from
other Unicode versions would give other ids.

The results are `src/onig/data.rs` and `src/unicode_data.rs` of this crate.

A table is a string of numbers. A number is its base-32 digits, lowest first, each written as one
character from `0` on, with 32 added when another digit follows.
"""

import re
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
WIDTH = 112


def number(n):
    out = ""
    while True:
        digit, n = n & 31, n >> 5
        out += chr(48 + digit + (32 if n else 0))
        if not n:
            return out


def numbers(values):
    return "".join(number(v) for v in values)


def ranges(codes):
    """Sorted code points as (first, last) pairs."""
    out = []
    for c in sorted(codes):
        if out and out[-1][1] == c - 1:
            out[-1][1] = c
        else:
            out.append([c, c])
    return out


def gaps(spans):
    """Ranges as their number and then, for each, the gap before it and its length less one."""
    out, end = [len(spans)], 0
    for lo, hi in spans:
        out += [lo - end, hi - lo]
        end = hi + 1
    return out


def constant(name, doc, text):
    lines = [text[i : i + WIDTH] for i in range(0, len(text), WIDTH)]
    body = "\\\n".join(("    " if i else "") + line.replace("\\", "\\\\") for i, line in enumerate(lines))
    return f"/// {doc}\npub(super) const {name}: &str = \"\\\n    {body}\";\n"


# Oniguruma's properties and case folding.


def onig_ranges(source):
    tables = {}
    for name, body in re.findall(r"^CR_(\w+)\[\] = \{(.*?)^\};", source, re.S | re.M):
        body = re.sub(r"/\*.*?\*/", "", body, flags=re.S)
        n, *flat = [int(x, 0) for x in body.replace("\n", " ").split(",") if x.strip()]
        assert len(flat) == 2 * n, name
        tables[name] = list(zip(flat[::2], flat[1::2]))
    for name, other in re.findall(r"^#define CR_(\w+) CR_(\w+)", source, re.M):
        tables[name] = tables[other]
    order = re.search(r"CodeRanges\[\] = \{(.*?)\};", source, re.S).group(1)
    return [tables[name] for name in re.findall(r"CR_(\w+)", order)]


def onig_names(source):
    pool = dict(re.findall(r'unicode_prop_name_pool_str(\d+)\[sizeof\("(\w+)"\)\]', source))
    return {pool[at]: int(i) for at, i in re.findall(r"\{pool_offset\((\d+)\),\s*(\d+)\}", source)}


def onig_folds(source, n):
    """The entries for characters that fold to `n` characters. Those a Turkish locale would change come last."""
    body = re.search(rf"OnigUnicodeFolds{n}\[\] = \{{(.*?)#define FOLDS{n}_END_INDEX\s+(\d+)", source, re.S)
    text = re.sub(r"/\*.*?\*/|#define.*", "", body.group(1))
    flat = [int(x, 0) for x in text.split(",") if x.strip()]
    assert len(flat) == int(body.group(2))
    entries, at = 0, 0
    while at < len(flat):
        at += n + 1 + flat[at + n]
        entries += 1
    return [entries] + flat


def onig(directory):
    properties = (directory / "unicode_property_data.c").read_text()
    folds = (directory / "unicode_fold_data.c").read_text()
    tables = onig_ranges(properties)
    text, starts, seen = "", [], {}
    for spans in tables:
        encoded = numbers(gaps(spans))
        if encoded not in seen:
            seen[encoded] = len(text)
            text += encoded
        starts.append(seen[encoded])
    names = "".join(f"|{name}={starts[i]}" for name, i in sorted(onig_names(properties).items())) + "|"
    out = [
        "//! Unicode 16.0 as Oniguruma 6.9.10 knows it. `tools/unicode_tables.py` wrote this file from\n"
        "//! `unicode_property_data.c` and `unicode_fold_data.c`, Copyright (c) 2016-2024 K.Kosako,\n"
        "//! under the BSD license in THIRD_PARTY_NOTICES.md. It also says how the numbers are written.\n",
        constant(
            "NAMES",
            "Every property name, in lower case without blanks, hyphens and underscores, and where it starts in "
            "`RANGES`.",
            names,
        ),
    ]
    kinds = "alpha blank cntrl digit graph lower print punct space upper xdigit word alnum ascii".split()
    out.append(
        "// Where the character types a pattern can name without `\\p` start in `RANGES`.\n"
        + "".join(f"pub(super) const {k.upper()}: usize = {starts[i + 1]};\n" for i, k in enumerate(kinds))
    )
    out.append(
        constant(
            "RANGES",
            "The code points of each property: how many ranges, then the gap before each and its length less one.",
            text,
        )
    )
    out.append(
        constant(
            "FOLDS",
            "For one, two and three characters: how many entries, then for each entry the characters, how many "
            "others fold\n/// to them, and those.",
            "".join(numbers(onig_folds(folds, n)) for n in (1, 2, 3)),
        )
    )
    return "\n".join(out)


# Normalization and the older character lists.


def rust_table(source, name):
    return re.search(rf"const {name}: &\[.*?\] = &\[(.*?)\n\];", source, re.S).group(1)


def characters(text):
    return [int(x, 16) for x in re.findall(r"\\u\{([0-9A-Fa-f]+)\}", text)]


def decompositions(source, name):
    entries = re.findall(r"\((0x[0-9a-fA-F]+), &\[(.*?)\]\)", rust_table(source, name))
    out, last = [len(entries)], 0
    for key, to in sorted((int(key, 16), characters(to)) for key, to in entries):
        out += [key - last, len(to)] + to
        last = key
    return out


def pairs(source):
    table = rust_table(source, "COMPOSITION_TABLE_KV")
    found = [
        (int(k, 16) >> 16, int(k, 16) & 0xFFFF, int(to, 16))
        for k, to in re.findall(r"\((0x[0-9a-fA-F]+), '\\u\{([0-9A-Fa-f]+)\}'\)", table)
    ]
    astral = re.search(r"fn composition_table_astral.*?\n\}", source, re.S).group(0)
    found += [tuple(characters(line)) for line in astral.splitlines() if "=>" in line and "\\u" in line]
    out, last = [len(found)], 0
    for a, b, made in sorted(found):
        out += [a - last, b, made]
        last = a
    return out


def classes(source):
    of = {}
    for kv in re.findall(r"0x([0-9A-Fa-f]+)", rust_table(source, "CANONICAL_COMBINING_CLASS_KV")):
        of[int(kv, 16) >> 8] = int(kv, 16) & 255
    spans = []
    for c in sorted(of):
        if spans and spans[-1][1] == c - 1 and spans[-1][2] == of[c]:
            spans[-1][1] = c
        else:
            spans.append([c, c, of[c]])
    out, end = [len(spans)], 0
    for lo, hi, k in spans:
        out += [lo - end, hi - lo, k]
        end = hi + 1
    return out


def category(source, name):
    return characters(re.search(rf"static {name} : &'static \[char\] = &\[(.*?)\];", source, re.S).group(1))


# Grapheme clusters.

CLUSTER_KINDS = (
    "Control Extend Linker Nonjoiner InCB_Consonant Prepend SpacingMark L V T Regional_Indicator ZWJ "
    "Extended_Pictographic"
).split()
SYLLABLES = range(0xAC00, 0xD7A4)


def clusters(directory):
    """Ranges with a kind: the gap before each, its length less one, and the kind. What is below U+007F and the
    Hangul syllables are left out, because their kinds follow from their numbers."""
    source = (directory / "src" / "tables.rs").read_text()
    one = r"'\\u\{([0-9a-f]+)\}'"
    kinds = {}
    for lo, hi, kind in re.findall(rf"\({one},\s+{one},\s+GC_(\w+)\)", source):
        kinds |= dict.fromkeys(range(int(lo, 16), int(hi, 16) + 1), kind)
    for c in characters(re.search(r"fn is_incb_linker.*?\n\}", source, re.S).group(0)):
        assert kinds[c] == "Extend"
        kinds[c] = "Linker"
    kinds[0x200C] = "Nonjoiner"
    # A consonant is joined to the next over whatever else extends a cluster.
    over = re.search(r"const InCB_Extend_table: .*?\];", source, re.S).group(0)
    over = {c for lo, hi in re.findall(rf"\({one},\s+{one}\)", over) for c in range(int(lo, 16), int(hi, 16) + 1)}
    assert over == {c for c, kind in kinds.items() if kind in ("Extend", "ZWJ")}
    assert all(kinds[c] == ("LVT" if (c - 0xAC00) % 28 else "LV") for c in SYLLABLES)
    spans = []
    for c in sorted(kinds):
        if c < 0x7F or c in SYLLABLES:
            continue
        if spans and spans[-1][1] == c - 1 and spans[-1][2] == kinds[c]:
            spans[-1][1] = c
        else:
            spans.append([c, c, kinds[c]])
    out, end = [len(spans)], 0
    for lo, hi, kind in spans:
        out += [lo - end, hi - lo, CLUSTER_KINDS.index(kind)]
        end = hi + 1
    return out


def normalization(directory, categories, segmentation):
    source = (directory / "src" / "tables.rs").read_text()
    old = (categories / "src" / "tables.rs").read_text()
    marks = [int(x, 16) for x in re.findall(r"0x([0-9a-fA-F]+)", rust_table(source, "COMBINING_MARK_KV"))]
    kinds = "CONNECTOR DASH CLOSE FINAL_QUOTE INITIAL_QUOTE OTHER OPEN".split()
    punctuation = {c for k in kinds for c in category(old, "PUNCTUATION_" + k)}
    punctuation |= {ord(c) for c in "!\"#$%&'()*+,-./:;<=>?@[\\]^_`{|}~"}
    other = {c for k in ("CONTROL", "FORMAT", "PRIVATE_USE") for c in category(old, "OTHER_" + k)}
    rules = (categories / "src" / "lib.rs").read_text()
    private = re.search(r"fn is_other_private_use\(self\) -> bool \{(.*?)\n    \}", rules, re.S)
    for lo, hi in re.findall(r"'\\u\{(\w+)\}'\s*\.\.\.?=?\s*'\\u\{(\w+)\}'", private.group(1)):
        other |= set(range(int(lo, 16), int(hi, 16) + 1))
    tables = [
        (
            "CANONICAL",
            "How many characters have a canonical decomposition, then for each the distance from the one before, the\n"
            "/// length of its full decomposition, and that.",
            decompositions(source, "CANONICAL_DECOMPOSED_KV"),
        ),
        (
            "COMPATIBLE",
            "The compatibility decompositions, in the same form.",
            decompositions(source, "COMPATIBILITY_DECOMPOSED_KV"),
        ),
        (
            "PAIRS",
            "How many pairs compose, then for each the distance from the first character of the pair before, the "
            "second\n/// character, and the one they make.",
            pairs(source),
        ),
        (
            "CLASSES",
            "Ranges with a combining class: the gap before each, its length less one, and the class.",
            classes(source),
        ),
        (
            "MARKS",
            "Combining marks, as ranges: how many, then the gap before each and its length less one.",
            gaps(ranges(marks)),
        ),
        (
            "NONSPACING",
            "Nonspacing marks of the older lists, as ranges.",
            gaps(ranges(category(old, "MARK_NONSPACING"))),
        ),
        ("PUNCTUATION", "Punctuation of the older lists and of ASCII, as ranges.", gaps(ranges(punctuation))),
        ("OTHER", "Control, format and private use characters of the older lists, as ranges.", gaps(ranges(other))),
        (
            "CLUSTERS",
            "Characters that share a grapheme cluster with others, and controls, as ranges: how many, then the gap "
            "before\n/// each, its length less one, and what it does there, as a place in `clusters::KINDS`.",
            clusters(segmentation),
        ),
    ]
    head = (
        "//! Unicode 9.0 decomposition, composition and combining classes, and the older character lists that\n"
        "//! published tokenizers are defined with, and the grapheme clusters of Unicode 17.0.\n"
        "//! `tools/unicode_tables.py` wrote this file and says where the data is from and how the numbers are\n"
        "//! written.\n"
    )
    return "\n".join([head] + [constant(name, doc, numbers(values)) for name, doc, values in tables])


def main():
    if len(sys.argv) != 5:
        sys.exit(__doc__)
    oniguruma, normal, categories, segmentation = map(Path, sys.argv[1:])
    for path, text in (
        ("src/onig/data.rs", onig(oniguruma)),
        ("src/unicode_data.rs", normalization(normal, categories, segmentation)),
    ):
        (ROOT / path).parent.mkdir(parents=True, exist_ok=True)
        (ROOT / path).write_text(text)
        print(f"{path}: {len(text):,} bytes")


if __name__ == "__main__":
    main()
