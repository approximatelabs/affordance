//! Reading a `tokenizer.json` in one pass. The vocabulary and the merges go straight into their tables.

use super::Added;
use super::bpe::{MAX_ENTRIES, MAX_MERGES, Merges};
use super::config::{Decoder, Normalizer, PostProcessor, PreTokenizer};
use super::json::Reader;
use super::model::{Bpe, Kind, Model, Unigram};
use super::vocab::Vocab;

/// What the file says about the tokenizer. How it was cut or padded in training does not matter here.
pub struct File {
    pub added_tokens: Vec<Added>,
    pub normalizer: Option<Normalizer>,
    pub pre_tokenizer: Option<PreTokenizer>,
    pub post_processor: Option<PostProcessor>,
    pub decoder: Option<Decoder>,
    pub model: Model,
}

pub fn parse(json: &str) -> Result<File, String> {
    // Places in the tables are numbers of 32 bits.
    if i32::try_from(json.len()).is_err() {
        let len = json.len();
        return Err(format!(
            "a tokenizer file of {len} bytes is too long to read: it has to be shorter than 2 GiB"
        ));
    }
    let mut r = Reader::new(json);
    let (mut added_tokens, mut model) = (Vec::new(), None);
    let (mut normalizer, mut pre_tokenizer, mut post_processor, mut decoder) = (None, None, None, None);
    let mut open = r.object()?;
    let mut key = String::new();
    while r.more(&mut open)? {
        key.clear();
        r.key(&mut key)?;
        match &*key {
            "version" => {
                let version = r.optional(Reader::string)?;
                if let Some(version) = version.filter(|v| v != "1.0") {
                    return Err(format!("version {version:?} of the format is not known; 1.0 is"));
                }
            }
            "added_tokens" => added_tokens = added(&mut r)?,
            "normalizer" => normalizer = part(&mut r, &key, Normalizer::read)?,
            "pre_tokenizer" => pre_tokenizer = part(&mut r, &key, PreTokenizer::read)?,
            "post_processor" => post_processor = part(&mut r, &key, PostProcessor::read)?,
            "decoder" => decoder = part(&mut r, &key, Decoder::read)?,
            "model" => model = Some(read_model(&mut r)?),
            _ => drop(r.value()?),
        }
    }
    r.end()?;
    Ok(File {
        added_tokens,
        normalizer,
        pre_tokenizer,
        post_processor,
        decoder,
        model: model.ok_or("missing field `model`")?,
    })
}

/// One of the small parts, which may be null.
fn part<T>(
    r: &mut Reader,
    name: &str,
    read: fn(&super::json::Value) -> Result<T, String>,
) -> Result<Option<T>, String> {
    let value = r.optional(Reader::value)?;
    value
        .map(|v| read(&v).map_err(|e| format!("the {name}: {e}")))
        .transpose()
}

fn added(r: &mut Reader) -> Result<Vec<Added>, String> {
    let (mut open, mut all) = (r.list()?, Vec::new());
    while r.more(&mut open)? {
        all.push(Added::read(&r.value()?).map_err(|e| r.error(format_args!("an added token: {e}")))?);
    }
    Ok(all)
}

/// A vocabulary as it is listed: an object of texts and ids, or for Unigram a list of texts and scores.
struct Listed {
    text: String,
    start: Vec<u32>,
    /// The ids, once they are not the numbers from 0 on.
    ids: Vec<u32>,
    scores: Vec<f64>,
}

impl Listed {
    fn read(r: &mut Reader) -> Result<Listed, String> {
        let mut all = Listed {
            text: String::new(),
            start: vec![0],
            ids: Vec::new(),
            scores: Vec::new(),
        };
        if r.peek() == Some(b'[') {
            let mut open = r.list()?;
            while r.more(&mut open)? {
                pair(
                    r,
                    "a token's text and score",
                    |r| r.push(&mut all.text),
                    |r| {
                        all.scores.push(r.real()?);
                        Ok(())
                    },
                )?;
                all.start.push(all.text.len() as u32);
            }
            return Ok(all);
        }
        let mut open = r.object()?;
        while r.more(&mut open)? {
            r.key(&mut all.text)?;
            let id = r.whole()?;
            let entry = all.start.len() as u32 - 1;
            if all.ids.is_empty() && id != entry {
                all.ids.extend(0..entry);
            }
            if !all.ids.is_empty() || id != entry {
                all.ids.push(id);
            }
            all.start.push(all.text.len() as u32);
        }
        Ok(all)
    }
}

/// A list of two.
fn pair(
    r: &mut Reader,
    what: &str,
    first: impl FnOnce(&mut Reader) -> Result<(), String>,
    second: impl FnOnce(&mut Reader) -> Result<(), String>,
) -> Result<(), String> {
    let mut open = r.list()?;
    let two = r.more(&mut open)? && first(r).map(|()| true)? && r.more(&mut open)? && second(r).map(|()| true)?;
    if two && !r.more(&mut open)? {
        Ok(())
    } else {
        Err(r.error(format_args!("expected {what}")))
    }
}

/// The list of merges over a vocabulary. The text of a right part starts with `prefix` bytes that are not in
/// the token the two make.
fn merges(r: &mut Reader, vocab: &Vocab, prefix: usize) -> Result<Merges, String> {
    let (mut pairs, mut made) = (Vec::new(), Vec::new());
    let find = |text: &str| {
        let entry = vocab.find(text);
        entry.ok_or_else(|| format!("Token `{text}` out of vocabulary: a merge uses it"))
    };
    // The two texts, one after the other, and what the merge before made: the next one often makes it
    // again, or the entry after it.
    let (mut both, mut last) = (String::new(), 0);
    let mut open = r.list()?;
    while r.more(&mut open)? {
        let Some(cut) = merge(r, &mut both)? else { continue };
        pairs.push((find(&both[..cut])?, find(&both[cut..])?));
        if prefix > 0 {
            if !both.is_char_boundary(cut + prefix) {
                let (left, right) = both.split_at(cut);
                return Err(format!(
                    "the merge of {left:?} with {right:?}: the second lacks the prefix of the model"
                ));
            }
            both.replace_range(cut..cut + prefix, "");
        }
        let near = last..vocab.len().min(last as usize + 2) as u32;
        last = match near.into_iter().find(|&e| vocab.name(e) == both) {
            Some(entry) => entry,
            None => find(&both)?,
        };
        made.push(last);
    }
    if pairs.len() > MAX_MERGES {
        let len = pairs.len();
        return Err(format!("the model has {len} merges; up to {MAX_MERGES} are read"));
    }
    Ok(Merges::new(&pairs, made))
}

/// One merge: two texts, or in older files one with a space between the two. They are written one after the
/// other, and the answer is where the second starts, or `None` for a comment.
fn merge(r: &mut Reader, both: &mut String) -> Result<Option<usize>, String> {
    both.clear();
    if r.peek() == Some(b'[') {
        let mut open = r.list()?;
        let (mut cut, mut count) = (0, 0);
        while r.more(&mut open)? {
            cut = both.len();
            r.push(both)?;
            count += 1;
        }
        return if count == 2 {
            Ok(Some(cut))
        } else {
            Err(r.error("expected a merge of two texts"))
        };
    }
    r.push(both)?;
    if both.starts_with("#version") {
        return Ok(None);
    }
    match both.split_once(' ') {
        Some((a, b)) if !b.contains(' ') => {
            let cut = a.len();
            both.remove(cut);
            Ok(Some(cut))
        }
        _ => Err(r.error(format_args!(
            "the merge {both:?} is not two texts with one space between them"
        ))),
    }
}

fn read_model(r: &mut Reader) -> Result<Model, String> {
    let mut bpe = Bpe::default();
    let (mut kind, mut unk_token, mut unk_id) = (None, None, None);
    let (mut prefix, mut most_chars) = (String::new(), None);
    let (mut vocab, mut scores): (Option<Vocab>, _) = (None, Vec::new());
    // Where the merges are, and what was read there once the vocabulary was known, with which prefix.
    let (mut listed, mut read): (Option<Reader>, Option<(Merges, usize)>) = (None, None);
    let mut open = r.object()?;
    let mut key = String::new();
    while r.more(&mut open)? {
        key.clear();
        r.key(&mut key)?;
        let flag = |r: &mut Reader| r.optional(Reader::flag).map(Option::unwrap_or_default);
        match &*key {
            "type" => kind = Some(r.string()?),
            "unk_token" => unk_token = r.optional(Reader::string)?,
            "unk_id" => unk_id = r.optional(Reader::whole::<u32>)?,
            "continuing_subword_prefix" => prefix = r.optional(Reader::string)?.unwrap_or_default(),
            "end_of_word_suffix" => bpe.suffix = r.optional(Reader::string)?.unwrap_or_default(),
            "fuse_unk" => bpe.fuse_unk = flag(r)?,
            "byte_fallback" => bpe.byte_fallback = flag(r)?,
            "ignore_merges" => bpe.ignore_merges = flag(r)?,
            "max_input_chars_per_word" => most_chars = Some(r.whole::<usize>()?),
            "dropout" => {
                if r.optional(Reader::real)?.is_some_and(|p| p != 0.0) {
                    return Err(
                        "tokenizer dropout is nondeterministic; exact rendering requires dropout 0 or null".into(),
                    );
                }
            }
            "vocab" => {
                let all = Listed::read(r)?;
                scores = all.scores;
                vocab = Some(Vocab::new(all.text, all.start, all.ids)?);
            }
            "merges" => {
                listed = Some(*r);
                match &vocab {
                    Some(vocab) => read = Some((merges(r, vocab, prefix.len())?, prefix.len())),
                    None => drop(r.value()?),
                }
            }
            _ => drop(r.value()?),
        }
    }
    let vocab = vocab.ok_or("missing field `vocab`")?;
    let merges = match (read, listed) {
        (Some((merges, with)), _) if with == prefix.len() => Some(merges),
        (_, Some(mut r)) => Some(merges(&mut r, &vocab, prefix.len())?),
        _ => None,
    };
    // Older files do not say what model it is.
    let kind = kind.unwrap_or_else(|| {
        let kind = match () {
            _ if merges.is_some() => "BPE",
            _ if !scores.is_empty() => "Unigram",
            _ if most_chars.is_some() => "WordPiece",
            _ => "WordLevel",
        };
        kind.to_string()
    });
    let kind = match &*kind {
        "BPE" => {
            if vocab.len() > MAX_ENTRIES {
                let len = vocab.len();
                return Err(format!("the vocabulary has {len} tokens; up to {MAX_ENTRIES} are read"));
            }
            let merges = merges.ok_or("missing field `merges`")?;
            Kind::Bpe(Bpe { merges, prefix, ..bpe })
        }
        "Unigram" => {
            if unk_id.is_some_and(|id| id as usize >= vocab.len()) || scores.len() != vocab.len() {
                return Err("the Unigram model needs a score for each token and an `unk_id` among them".into());
            }
            Kind::Unigram(Unigram::new(&vocab, scores, bpe.byte_fallback)?)
        }
        "WordPiece" => Kind::WordPiece {
            prefix,
            most_chars: most_chars.unwrap_or(100),
        },
        "WordLevel" => Kind::WordLevel,
        _ => {
            return Err(format!(
                "the model type {kind:?} is not known: BPE, Unigram, WordPiece and WordLevel are"
            ));
        }
    };
    Ok(Model::new(kind, vocab, unk_token, unk_id))
}

#[cfg(test)]
mod tests {
    use super::super::Tokenizer;

    fn load(model: &str) -> Result<Tokenizer, String> {
        Tokenizer::from_json(&format!(
            r#"{{"version": "1.0", "truncation": {{"a": [1]}}, "model": {model}}}"#
        ))
    }

    #[test]
    fn the_parts_of_a_model_may_come_in_any_order() {
        let (vocab, merges) = (r#""vocab": {"a": 0, "b": 1, "ab": 2}"#, r#""merges": [["a", "b"]]"#);
        for model in [
            format!("{{{vocab}, {merges}}}"),
            format!("{{{merges}, {vocab}}}"),
            format!(r##"{{"type": "BPE", {vocab}, "merges": ["#version: 0.2", "a b"]}}"##),
        ] {
            assert_eq!(
                load(&model).unwrap().encode("abba", true, false).unwrap(),
                [2, 1, 0],
                "{model}"
            );
        }
        // The prefix is not in the token that a merge makes, wherever the file says what it is.
        let (vocab, merges) = (
            r###""vocab": {"a": 0, "##b": 1, "ab": 2}"###,
            r###""merges": ["a ##b"]"###,
        );
        let prefix = r###""continuing_subword_prefix": "##""###;
        for model in [
            format!("{{{prefix}, {vocab}, {merges}}}"),
            format!("{{{merges}, {vocab}, {prefix}}}"),
        ] {
            assert_eq!(load(&model).unwrap().encode("ab", true, false).unwrap(), [2], "{model}");
        }
    }

    #[test]
    fn a_model_that_cannot_be_used_says_why() {
        for (model, why) in [
            ("{}", "missing field `vocab`"),
            (r#"{"type": "BPE", "vocab": {}}"#, "missing field `merges`"),
            (r#"{"type": "Other", "vocab": {}}"#, "\"Other\" is not known"),
            (r#"{"vocab": {"a": 0}, "merges": ["a b"]}"#, "`b` out of vocabulary"),
            (r#"{"vocab": {"a": 0}, "merges": ["a b c"]}"#, "one space between them"),
            (r#"{"vocab": {"a": 0}, "merges": [["a"]]}"#, "a merge of two texts"),
            (r#"{"vocab": [["a", 0.5], ["b"]]}"#, "a token's text and score"),
            (r#"{"vocab": {"a": -1}}"#, "-1 is not a whole number"),
            (
                r#"{"vocab": {}, "merges": [], "dropout": 0.1}"#,
                "dropout is nondeterministic",
            ),
            (r#"{"vocab": {"a": 0}, "merges": ["#, "expected"),
        ] {
            let error = load(model).unwrap_err();
            assert!(error.contains(why), "{model}: {error}");
        }
        let newer = Tokenizer::from_json(r#"{"version": "2.0", "model": {"vocab": {}}}"#).unwrap_err();
        assert!(newer.contains("version \"2.0\""), "{newer}");
    }
}
