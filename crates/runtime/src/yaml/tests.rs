//! The expected values are those of the serde-saphyr crate with strict booleans.

use super::{from_str, to_string};
use serde_json::json;

/// The value of a document as JSON text.
fn read(text: &str) -> String {
    from_str(text).unwrap_or_else(|e| panic!("{text:?}: {e}")).to_string()
}

/// The line, the column and the message of the error a document gives.
fn refused(text: &str) -> (usize, usize, String) {
    let e = from_str(text).expect_err(text);
    (e.line, e.column, e.message)
}

#[test]
fn a_scalar_without_quotes_has_the_type_it_looks_like() {
    assert_eq!(
        read("[1, -2, 0x1F, 0o17, 0b101, 1_000, 017, 1.5, .5, 1e3, 18446744073709551615, 18446744073709551616]"),
        "[1,-2,31,15,5,1000,17.0,1.5,0.5,1000.0,18446744073709551615,1.8446744073709552e+19]"
    );
    assert_eq!(
        read("[true, False, yes, on, null, ~, '', a b, \"1\", 2024-01-02, .5e]"),
        r#"[true,false,"yes","on",null,null,"","a b","1","2024-01-02",".5e"]"#
    );
}

#[test]
fn a_tag_decides_the_type_of_a_scalar() {
    assert_eq!(
        read("a: !!str 12\nb: !!int \"12\"\nc: !custom foo\nd: !!binary aGVsbG8=\ne:\nf: !!float 1\ng: ! true\n"),
        r#"{"a":"12","b":12,"c":"foo","d":"hello","e":null,"f":1.0,"g":"true"}"#
    );
    assert_eq!(read("h: !!null x\ni: !!str\nj: &x\n"), r#"{"h":null,"i":"","j":null}"#);
}

#[test]
fn lines_of_a_text_are_folded_into_one() {
    assert_eq!(
        read("plain: several\n  words\n\n  and a line\nsingle: 'it''s\n  folded'\n"),
        r#"{"plain":"several words\nand a line","single":"it's folded"}"#
    );
    assert_eq!(
        read("\"a\\tb\\x41\\u00e9\\ud83d\\ude00\\\n   joined\"\n"),
        "\"a\\tbA\u{e9}\u{1f600}joined\""
    );
}

#[test]
fn a_block_of_text_keeps_or_folds_its_lines() {
    assert_eq!(
        read("a: |\n  one\n   two\n\n  three\nb: >-\n  fold\n  ed\n\n  x\nc: |+\n  kept\n\nd: >2\n   deep\ne: |\n"),
        r#"{"a":"one\n two\n\nthree\n","b":"fold ed\nx","c":"kept\n\n","d":" deep\n","e":""}"#
    );
}

#[test]
fn collections_nest_in_block_and_flow_style() {
    assert_eq!(
        read("- a: 1\n  b:\n  - 2\n  - 3\n-\n  - 4\n- - 5\n  - 6\n-\n"),
        r#"[{"a":1,"b":[2,3]},[4],[5,6],null]"#
    );
    assert_eq!(
        read("? a\n: b\n? c\nd: {e: [f, g: h, ? i], \"j\":1, k}\n"),
        r#"{"a":"b","c":null,"d":{"e":["f",{"g":"h"},{"i":null}],"j":1,"k":null}}"#
    );
}

#[test]
fn an_alias_repeats_its_node_and_a_merge_key_adds_what_a_mapping_lacks() {
    assert_eq!(
        read("base: &b {a: 1, z: 2}\nd:\n  <<: *b\n  a: 3\ne: *b\nf: {<<: [{q: 1}, *b], a: 0}\n"),
        r#"{"base":{"a":1,"z":2},"d":{"a":3,"z":2},"e":{"a":1,"z":2},"f":{"a":0,"q":1,"z":2}}"#
    );
}

/// `1` and `"1"` are two keys in YAML and one in JSON.
#[test]
fn a_merge_key_never_replaces_a_key_with_the_same_text_in_json() {
    for (text, json) in [
        ("{\"1\": own, <<: {1: merged, 2: new}}", r#"{"1":"own","2":"new"}"#),
        ("{<<: {1: merged, 2: new}, \"1\": own}", r#"{"1":"own","2":"new"}"#),
        ("{1: own, <<: {\"1\": merged}}", r#"{"1":"own"}"#),
        (
            "{!!binary MQ==: own, <<: [{1: merged}, {\"1\": later}]}",
            r#"{"1":"own"}"#,
        ),
        ("{<<: [{1: first}, {\"1\": later}]}", r#"{"1":"first"}"#),
        ("{\"1\": own, <<: {<<: {1: deeper}}}", r#"{"1":"own"}"#),
        // The same whole number, whose text differs.
        ("{0x1: own, <<: {1: merged}}", r#"{"0x1":"own"}"#),
    ] {
        assert_eq!(read(text), json, "{text}");
    }
}

/// Every pair of keys that YAML tells apart and JSON does not, and pairs that both tell apart, each merged into a mapping
/// that has the other: before its own entries and after them, by one `<<` and through several.
#[test]
fn a_mappings_own_entry_stays_whatever_is_merged_into_it() {
    /// Each key as it is written, and its text in JSON.
    const KEYS: [(&str, &str); 26] = [
        ("1", "1"),
        ("\"1\"", "1"),
        ("'1'", "1"),
        ("!!str 1", "1"),
        ("!!binary MQ==", "1"),
        ("0x1", "0x1"),
        ("+1", "+1"),
        ("01", "01"),
        ("1.0", "1.0"),
        ("true", "true"),
        ("\"true\"", "true"),
        ("!!str true", "true"),
        ("false", "false"),
        ("\"false\"", "false"),
        ("!own false", "false"),
        ("\"null\"", "null"),
        ("!!str null", "null"),
        ("!!binary bnVsbA==", "null"),
        ("-0", "-0"),
        ("\"-0\"", "-0"),
        ("0", "0"),
        ("-0.0", "-0.0"),
        ("\"-0.0\"", "-0.0"),
        ("0.0", "0.0"),
        ("\"<<\"", "<<"),
        ("a", "a"),
    ];
    // Whole numbers are the same key when they are the same number.
    let number = |key: &str| match key {
        "1" | "0x1" | "+1" => Some(1),
        "-0" | "0" => Some(0),
        _ => None,
    };
    for ((own, name), (merged, other)) in KEYS.iter().flat_map(|own| KEYS.iter().map(move |merged| (own, merged))) {
        for text in [
            format!("{{{own}: own, <<: {{{merged}: merged}}}}"),
            format!("{{<<: {{{merged}: merged}}, {own}: own}}"),
            format!("{{<<: [{{}}, {{{merged}: merged}}, {{{merged}: later}}], {own}: own}}"),
            format!("{{{own}: own, <<: {{<<: {{{merged}: merged}}}}}}"),
            format!("<<: &base\n  {merged}: merged\n{own}: own\n"),
        ] {
            let value = from_str(&text).unwrap_or_else(|e| panic!("{text:?}: {e}"));
            assert_eq!(value[name], "own", "{text:?}: {value}");
            let same = name == other || number(own).is_some() && number(own) == number(merged);
            let entries = if same {
                json!({*name: "own"})
            } else {
                json!({*name: "own", *other: "merged"})
            };
            assert_eq!(value, entries, "{text:?}");
        }
    }
    // Two explicit entries are never one in the other's place: the second is refused.
    for (first, second) in [
        ("\"1\"", "1"),
        ("\"true\"", "true"),
        ("\"false\"", "false"),
        ("\"-0\"", "-0"),
        ("0", "-0"),
    ] {
        for text in [
            format!("{{{first}: a, {second}: b}}"),
            format!("{{{second}: a, {first}: b}}"),
        ] {
            assert!(refused(&text).2.starts_with("duplicate mapping key"), "{text}");
        }
    }
    // A null is no key, merged or not.
    for text in [
        "{\"null\": own, <<: {null: merged}}",
        "{<<: {~: merged}, \"null\": own}",
    ] {
        assert!(refused(text).2.starts_with("a key cannot be null"), "{text}");
    }
}

#[test]
fn a_document_may_have_directives_and_markers_around_it() {
    assert_eq!(
        read("%YAML 1.2\n%TAG !y! tag:yaml.org,2002:\n---\n!y!str 1\n...\n"),
        "\"1\""
    );
    assert_eq!(read("\u{feff}# only a comment\n"), "null");
    assert_eq!(read(""), "null");
}

#[test]
fn an_error_shows_the_lines_around_its_place() {
    assert_eq!(
        from_str("x: 1\na: b: c\ny: 2\n").unwrap_err().to_string(),
        "line 2 column 5: mapping values are not allowed in this context
  |
1 | x: 1
2 | a: b: c
  |     ^
3 | y: 2"
    );
    let long = format!("a: {}\nb: [{}, @]\n", "x".repeat(300), "y".repeat(300));
    assert_eq!(
        from_str(&long).unwrap_err().to_string(),
        format!(
            "line 2 column 307: a text cannot start with `@` unless it is quoted\n  |\n1 | {}\n2 | {}, @]\n  | {}^",
            "x".repeat(57),
            "y".repeat(58),
            " ".repeat(60)
        )
    );
}

#[test]
fn a_document_that_has_no_value_is_refused_at_its_mistake() {
    for (text, line, column, message) in [
        ("a: 1\na: 2", 2, 1, "duplicate mapping key: a"),
        ("0x1: a\n1: b\n", 2, 1, "duplicate mapping key: 1"),
        ("\"1\": a\n1: b\n", 2, 1, "duplicate mapping key: 1"),
        ("<<: {1: a, \"1\": b}\n", 1, 12, "duplicate mapping key: 1"),
        ("a: [1, 2\nb: 3\n", 2, 2, "the '[' from line 1 is still open here"),
        ("a: [1, 2\n", 1, 4, "nothing closes this '['"),
        ("a: [1, 2}\n", 1, 4, "'[' closed by '}'"),
        ("a: 'x\n", 1, 4, "nothing closes this quote"),
        ("a: 'x\nb: y'\n", 2, 1, "the quote from line 1 is still open here"),
        (
            "a: \"\\q\"\n",
            1,
            5,
            "a backslash in double quotes starts no escape here",
        ),
        ("a:\n\t- 1\n", 2, 2, "a tab cannot indent a block"),
        (
            "a: .inf\n",
            1,
            4,
            "JSON has no number for this value; quote it if it is text",
        ),
        ("d: &x [1, *x]\n", 1, 11, "this alias stands inside the value it names"),
        (
            "a: *y\n",
            1,
            4,
            "nothing before this alias has its anchor; quote it if it is text",
        ),
        ("a: 1\n---\nb: 2\n", 2, 1, "this starts a second document"),
        ("~: 1\n", 1, 1, "a key cannot be null"),
        ("[a]: 1\n", 1, 1, "a key has to be text"),
        ("<<: 1\n", 1, 5, "the value of << has to be a mapping"),
        ("a: !!int x\n", 1, 10, "this is not an integer"),
        ("a: !!bool yes\n", 1, 11, "a boolean is `true` or `false`"),
        ("a: !!timestamp 2024-01-02\n", 1, 16, "JSON has no value for a date"),
        ("a: !!seq {}\n", 1, 4, "the tag `!!seq` does not fit this value"),
        ("- 1\nb: 2\n", 2, 1, "did not find the next '-'"),
        ("a: 1\n b: 2\n", 2, 3, "mapping values are not allowed in this context"),
        ("a: \u{1}\n", 1, 4, "the character U+0001 is not allowed"),
        (
            "a: text # note\n  more\n",
            1,
            9,
            "a comment cannot stand between the lines of a text",
        ),
    ] {
        let (l, c, m) = refused(text);
        assert!(
            (l, c) == (line, column) && m.starts_with(message),
            "{text:?}: {l}:{c}: {m}"
        );
    }
}

#[test]
fn a_document_made_to_exhaust_the_reader_is_refused() {
    let nested = |n: usize| format!("{}{}", "[".repeat(n), "]".repeat(n));
    assert_eq!(read(&nested(64)), nested(64));
    assert!(refused(&nested(65)).2.contains("64 collections in each other"));
    // Each line has ten times the values of the line before it.
    let mut bomb = String::from("a: &a0 [1, 1, 1, 1, 1, 1, 1, 1, 1, 1]\n");
    for i in 1..9 {
        let aliases = vec![format!("*a{}", i - 1); 10].join(", ");
        bomb += &format!("b{i}: &a{i} [{aliases}]\n");
    }
    assert!(refused(&bomb).2.contains("250000 values"));
    let text = format!("a: &a {}\nb: [{}]\n", "x".repeat(1 << 20), vec!["*a"; 100].join(", "));
    assert!(refused(&text).2.contains("64 MiB of text"));
}

#[test]
fn a_document_can_have_ten_aliases_for_each_anchor_once_it_has_a_hundred() {
    let document = |anchors: usize, aliases: usize| {
        let anchors: String = (0..anchors).map(|i| format!("&a{i} 1, ")).collect();
        format!("[{anchors}{}]", "*a0, ".repeat(aliases))
    };
    for (anchors, aliases) in [(1, 99), (10, 100), (11, 110)] {
        let value = from_str(&document(anchors, aliases)).unwrap();
        assert_eq!(value.as_array().unwrap().len(), anchors + aliases);
    }
    for (anchors, aliases) in [(1, 100), (9, 100), (11, 111)] {
        let (_, _, message) = refused(&document(anchors, aliases));
        assert!(message.contains("10 aliases for each anchor"), "{message}");
    }
}

#[test]
fn a_value_is_written_in_block_style() {
    let value = json!({
        "a": 1, "b": [1, {"c": true, "d": null}, [2, 3]], "e": {"f": 1.5, "g": {}}, "h": [], "i": 1e300,
    });
    assert_eq!(
        to_string(&value),
        "a: 1
b:
- 1
- c: true
  d: null
- - 2
  - 3
e:
  f: 1.5
  g: {}
h: []
i: 1.0e+300
"
    );
    assert_eq!(from_str(&to_string(&value)).unwrap(), value);
}

#[test]
fn a_text_is_quoted_if_a_reader_could_take_it_for_something_else() {
    let texts = json!([
        "yes",
        "1",
        "1:30",
        "2024-01-02",
        "0x1F",
        "null",
        "",
        "a: b",
        "a #b",
        "- a",
        "-",
        " a",
        "a:",
        "tab\there",
        "plain text",
        "a:b",
        "-a",
    ]);
    assert_eq!(
        to_string(&texts),
        r#"- "yes"
- "1"
- "1:30"
- "2024-01-02"
- "0x1F"
- "null"
- ""
- "a: b"
- "a #b"
- "- a"
- '-'
- " a"
- "a:"
- "tab\there"
- plain text
- a:b
- -a
"#
    );
    assert_eq!(
        to_string(&json!({"a:b": 1, "a,b": 2, "y": 3, "a b": 4})),
        "\"a:b\": 1\n\"a,b\": 2\n\"y\": 3\na b: 4\n"
    );
}

#[test]
fn several_lines_are_a_block_of_text_and_a_long_line_is_folded() {
    assert_eq!(
        to_string(&json!({"a": "one\n\ntwo\n", "b": " x\ny", "c": "z\n\n"})),
        "a: |\n  one\n\n  two\nb: |2-\n   x\n  y\nc: |+\n  z\n\n"
    );
    let long = "one two three four five six seven eight nine ten eleven twelve thirteen fourteen fifteen sixteen";
    let folded = to_string(&json!([long]));
    assert_eq!(
        folded,
        "- >-\n  one two three four five six seven eight nine ten eleven twelve thirteen\n  fourteen fifteen sixteen\n"
    );
    assert_eq!(from_str(&folded).unwrap()[0], long);
}
