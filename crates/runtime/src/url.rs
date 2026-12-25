//! An `http` or `https` URL, read as a browser reads one (the WHATWG URL standard): what a model
//! binding and an app's `fetch` name, in the form that is sent and that the app gets back.
//!
//! What a browser repairs is repaired the same way: `HTTP:\\Host:80\a b\..\c` is `http://host/c`.
//! A host outside ASCII is refused, because its name in DNS (`xn--bcher-kva.example` for
//! `bücher.example`) takes tables of Unicode to find; the deployment writes that name.
use std::fmt::Write;
use std::net::{Ipv4Addr, Ipv6Addr};

/// Why a text is not a URL that a request can go to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BadUrl {
    /// It is not a URL.
    Syntax,
    /// Its scheme is not `http` or `https`.
    Scheme,
    /// Its host has characters outside ASCII.
    Unicode,
}

/// An absolute `http` or `https` URL.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Url {
    text: String,
    site: Site,
    path: String,
    query: Option<String>,
    fragment: Option<String>,
}

/// What stands before a URL's path.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Site {
    https: bool,
    /// `name`, `name:password` or nothing, percent-encoded.
    login: String,
    host: String,
    /// The port, unless it is the scheme's own.
    port: Option<u16>,
}

/// The characters that each part of a URL has as `%XX`, with the space, the controls and
/// everything outside ASCII.
const FRAGMENT: &[u8] = b"\"<>`";
const QUERY: &[u8] = b"\"<>#'";
const PATH: &[u8] = b"\"<>`#?{}";
const LOGIN: &[u8] = b"\"<>`#?{}/:;=@[\\]^|";
/// The characters no host has. With `%`: what is left of one is not an escape.
const NOT_HOST: &[u8] = b"%#/:<>?@[\\]^|";

impl Url {
    /// The absolute URL that `text` is.
    pub fn parse(text: &str) -> Result<Url, BadUrl> {
        read(text, None)
    }

    /// The URL that `text` names in a page at this one: a path, a query, or a whole URL.
    pub fn join(&self, text: &str) -> Result<Url, BadUrl> {
        read(text, Some(self))
    }

    /// The whole URL.
    pub fn as_str(&self) -> &str {
        &self.text
    }

    /// Whether its scheme is `https`.
    pub fn https(&self) -> bool {
        self.site.https
    }

    /// The host: a name in lower case, or an address (IPv6 in brackets).
    pub fn host(&self) -> &str {
        &self.site.host
    }

    /// The port, the scheme's own if the URL has none.
    pub fn port(&self) -> u16 {
        self.site.port.unwrap_or(if self.site.https { 443 } else { 80 })
    }

    /// The host, and the port if it is not the scheme's own: what a `Host` header says.
    pub fn authority(&self) -> String {
        match self.site.port {
            Some(port) => format!("{}:{port}", self.site.host),
            None => self.site.host.clone(),
        }
    }

    /// The path and the query: what a request line names.
    pub fn target(&self) -> String {
        match &self.query {
            Some(query) => format!("{}?{query}", self.path),
            None => self.path.clone(),
        }
    }

    /// The bytes of `name:password`, if the URL has a name or a password.
    pub fn login(&self) -> Option<Vec<u8>> {
        let login = &self.site.login;
        let colon = if login.contains(':') { "" } else { ":" };
        (!login.is_empty()).then(|| decode(&format!("{login}{colon}")))
    }

    /// Whether the URL ends in a `#fragment`.
    pub fn has_fragment(&self) -> bool {
        self.fragment.is_some()
    }

    /// Whether both have the same scheme, host and port.
    pub fn same_origin(&self, other: &Url) -> bool {
        (self.https(), self.host(), self.port()) == (other.https(), other.host(), other.port())
    }
}

fn read(text: &str, base: Option<&Url>) -> Result<Url, BadUrl> {
    // Spaces and controls around a URL do not count, nor do tabs and line ends anywhere in it.
    let text: String = text
        .trim_matches(|c| c <= ' ')
        .chars()
        .filter(|c| !matches!(c, '\t' | '\n' | '\r'))
        .collect();
    let (scheme, rest) = scheme(&text);
    let https = match (scheme, base) {
        (Some(s), _) if s.eq_ignore_ascii_case("http") => false,
        (Some(s), _) if s.eq_ignore_ascii_case("https") => true,
        (Some(_), _) => return Err(BadUrl::Scheme),
        (None, Some(base)) => base.site.https,
        (None, None) => return Err(BadUrl::Syntax),
    };
    let after = rest.trim_start_matches(['/', '\\']);
    // Two slashes start a site. With fewer, what follows stands under a base of the same scheme.
    let base = base.filter(|b| rest.len() - after.len() < 2 && b.site.https == https);
    let (site, mut path, rest) = match base {
        Some(base) => {
            let path = match rest.chars().next() {
                None | Some('?' | '#') => base.path.as_str(),
                Some('/' | '\\') => "/",
                Some(_) => &base.path[..=base.path.rfind('/').unwrap_or(0)],
            };
            (base.site.clone(), path.to_string(), rest)
        }
        None => {
            let (site, rest) = after.split_at(after.find(['/', '\\', '?', '#']).unwrap_or(after.len()));
            (self::site(https, site)?, "/".to_string(), rest)
        }
    };
    let inherited = match base {
        Some(base) if rest.is_empty() || rest.starts_with('#') => base.query.clone(),
        _ => None,
    };
    // `path` has the slash that `rest` may start with.
    let rest = rest.strip_prefix(['/', '\\']).unwrap_or(rest);
    let (steps, rest) = rest.split_at(rest.find(['?', '#']).unwrap_or(rest.len()));
    walk(&mut path, steps);
    let (query, fragment) = match rest.split_once('#') {
        Some((query, fragment)) => (query, Some(encoded(fragment, FRAGMENT))),
        None => (rest, None),
    };
    let query = query.strip_prefix('?').map(|q| encoded(q, QUERY)).or(inherited);
    let mut url = Url {
        text: String::new(),
        site,
        path,
        query,
        fragment,
    };
    let at = if url.site.login.is_empty() { "" } else { "@" };
    let scheme = if https { "https" } else { "http" };
    url.text = format!("{scheme}://{}{at}{}{}", url.site.login, url.authority(), url.target());
    if let Some(fragment) = &url.fragment {
        let _ = write!(url.text, "#{fragment}");
    }
    Ok(url)
}

/// The scheme of `text`, if it has one, and what follows its colon.
fn scheme(text: &str) -> (Option<&str>, &str) {
    match text.split_once(':') {
        Some((scheme, rest))
            if scheme.starts_with(|c: char| c.is_ascii_alphabetic())
                && scheme
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '-' | '.')) =>
        {
            (Some(scheme), rest)
        }
        _ => (None, text),
    }
}

/// `name:password@host:port`, read.
fn site(https: bool, text: &str) -> Result<Site, BadUrl> {
    let (login, server) = text.rsplit_once('@').unwrap_or(("", text));
    let (name, password) = login.split_once(':').unwrap_or((login, ""));
    let mut login = encoded(name, LOGIN);
    if !password.is_empty() {
        login.push(':');
        login += &encoded(password, LOGIN);
    }
    // The colon before the port is the first one outside brackets.
    let mut in_brackets = false;
    let colon = server.find(|c| {
        in_brackets = c == '[' || (in_brackets && c != ']');
        c == ':' && !in_brackets
    });
    let (host, port) = server.split_at(colon.unwrap_or(server.len()));
    let port = match port.strip_prefix(':').unwrap_or("") {
        "" => None,
        digits if digits.bytes().all(|b| b.is_ascii_digit()) => Some(digits.parse().map_err(|_| BadUrl::Syntax)?),
        _ => return Err(BadUrl::Syntax),
    };
    Ok(Site {
        https,
        login,
        host: self::host(host)?,
        port: port.filter(|port| *port != if https { 443 } else { 80 }),
    })
}

/// A host in its one form.
fn host(text: &str) -> Result<String, BadUrl> {
    if let Some(address) = text.strip_prefix('[') {
        let address = address.strip_suffix(']').ok_or(BadUrl::Syntax)?;
        let address: Ipv6Addr = address.parse().map_err(|_| BadUrl::Syntax)?;
        return Ok(format!("[{}]", ipv6(address)));
    }
    let name = String::from_utf8(decode(text)).map_err(|_| BadUrl::Unicode)?;
    if !name.is_ascii() {
        return Err(BadUrl::Unicode);
    }
    let name = name.to_ascii_lowercase();
    let refused = |b: u8| b <= b' ' || b == 0x7f || NOT_HOST.contains(&b);
    if name.is_empty() || name.bytes().any(refused) {
        return Err(BadUrl::Syntax);
    }
    // A name whose last label is a number is an address, in one of the forms `inet_aton` reads.
    let labels = name.strip_suffix('.').unwrap_or(&name);
    let last = labels.rsplit('.').next().unwrap_or("");
    let is_address = (!last.is_empty() && last.bytes().all(|b| b.is_ascii_digit())) || number(last).is_some();
    if is_address {
        return Ok(ipv4(labels).ok_or(BadUrl::Syntax)?.to_string());
    }
    Ok(name)
}

/// An address of one to four numbers, the last of which fills what the others leave.
fn ipv4(text: &str) -> Option<Ipv4Addr> {
    let mut numbers = text.split('.').map(number).collect::<Option<Vec<u64>>>()?;
    let last = numbers.pop()?;
    if numbers.len() > 3 || numbers.iter().any(|n| *n > 255) || last > u64::from(u32::MAX >> (8 * numbers.len())) {
        return None;
    }
    let high = (0..).zip(&numbers).map(|(i, n)| n << (24 - 8 * i)).sum::<u64>();
    Some(Ipv4Addr::from((high + last) as u32))
}

/// A number of an IPv4 address: `0x` starts hexadecimal digits, and `0` octal ones. One past 32
/// bits is any number past them.
fn number(text: &str) -> Option<u64> {
    let (digits, radix) = match text.strip_prefix("0x") {
        Some(digits) => (digits, 16),
        None if text.len() > 1 && text.starts_with('0') => (&text[1..], 8),
        None => (text, 10),
    };
    let add = |n: u64, c: char| Some((n * u64::from(radix) + u64::from(c.to_digit(radix)?)).min(1 << 32));
    (!text.is_empty()).then(|| digits.chars().try_fold(0, add))?
}

/// The address with its longest run of zeros, if one is longer than a number, as `::`.
fn ipv6(address: Ipv6Addr) -> String {
    let numbers = address.segments();
    let zeros = |at: usize| numbers[at..].iter().take_while(|n| **n == 0).count();
    let start = (0..8).rev().max_by_key(|at| zeros(*at)).unwrap_or(0);
    let hex = |numbers: &[u16]| {
        let numbers: Vec<String> = numbers.iter().map(|n| format!("{n:x}")).collect();
        numbers.join(":")
    };
    match zeros(start) {
        0 | 1 => hex(&numbers),
        run => format!("{}::{}", hex(&numbers[..start]), hex(&numbers[start + run..])),
    }
}

/// Goes from the directory `path` through the names of `steps`: `.` stays, `..` goes up.
fn walk(path: &mut String, steps: &str) {
    let mut names = steps.split(['/', '\\']).peekable();
    while let Some(name) = names.next() {
        let dots = match name.len() {
            1..=6 => name.to_ascii_lowercase().replace("%2e", "."),
            _ => String::new(),
        };
        match dots.as_str() {
            "." => {}
            ".." => {
                path.pop();
                path.truncate(path.rfind('/').unwrap_or(0));
                path.push('/');
            }
            _ => {
                path.push_str(&encoded(name, PATH));
                if names.peek().is_some() {
                    path.push('/');
                }
            }
        }
    }
}

/// `text` with the characters of `set`, and those no part of a URL has, as `%XX`.
fn encoded(text: &str, set: &[u8]) -> String {
    let mut out = String::with_capacity(text.len());
    for b in text.bytes() {
        if b <= b' ' || b >= 0x7f || set.contains(&b) {
            let _ = write!(out, "%{b:02X}");
        } else {
            out.push(b as char);
        }
    }
    out
}

/// The bytes that `text` is, with each `%XX` as its byte.
fn decode(text: &str) -> Vec<u8> {
    let mut out = Vec::with_capacity(text.len());
    let mut rest = text.as_bytes();
    while let [first, after @ ..] = rest {
        let digit = |i: usize| after.get(i).and_then(|b| char::from(*b).to_digit(16));
        match (first, digit(0), digit(1)) {
            (b'%', Some(high), Some(low)) => {
                out.push((high * 16 + low) as u8);
                rest = &after[2..];
            }
            _ => {
                out.push(*first);
                rest = after;
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::{BadUrl, Url};

    fn parsed(text: &str) -> String {
        match Url::parse(text) {
            Ok(url) => url.as_str().to_string(),
            Err(e) => format!("{e:?}"),
        }
    }

    #[test]
    fn a_url_is_written_in_its_one_form() {
        for (text, want) in [
            ("http://example.com", "http://example.com/"),
            ("HTTPS://Example.COM:443/A/b?c=D", "https://example.com/A/b?c=D"),
            ("  http:\\\\host:80\\a b\\..\\c\n", "http://host/c"),
            ("http:example.com/x", "http://example.com/x"),
            ("http://h/a/./b/%2E%2e/c/..", "http://h/a/"),
            ("http://h/../..//x/", "http://h//x/"),
            (
                "http://h/é{\"<>`}|^'?é'\"#é`'",
                "http://h/%C3%A9%7B%22%3C%3E%60%7D|^'?%C3%A9%27%22#%C3%A9%60'",
            ),
            ("http://h?q", "http://h/?q"),
            ("http://h:08080/%zz%41", "http://h:8080/%zz%41"),
            ("http://h:/", "http://h/"),
            ("http://a@b@h/", "http://a%40b@h/"),
            ("http://me:p%40ss@h/", "http://me:p%40ss@h/"),
            ("http://me:@h/", "http://me@h/"),
            ("http://:@h/", "http://h/"),
            ("http://ex%61mple.com/", "http://example.com/"),
            ("http://a_b.c-d./", "http://a_b.c-d./"),
            ("http://0x7f.1/", "http://127.0.0.1/"),
            ("http://2130706433/", "http://127.0.0.1/"),
            ("http://010.0.0.1./", "http://8.0.0.1/"),
            ("http://[0:0:1::]:81/", "http://[0:0:1::]:81/"),
            ("http://[1:0:0:2:0:0:0:3]/", "http://[1:0:0:2::3]/"),
            ("http://[::FFFF:1.2.3.4]/", "http://[::ffff:102:304]/"),
        ] {
            assert_eq!(parsed(text), want, "{text:?}");
        }
    }

    #[test]
    fn a_text_that_is_not_an_http_url_is_refused() {
        for text in [
            "",
            "example.com/x",
            "//h/",
            "http://",
            "http:///",
            "http://:80/",
            "http://h:80a/",
            "http://h:65536/",
            "http://a b/",
            "http://a%2fb/",
            "http://%/",
            "http://1.2.3.4.5/",
            "http://1.2.3.256/",
            "http://a.0x/",
            "http://[::1/",
            "http://[::1]x/",
            "http://[1:2:3:4:5:6:7:8:9]/",
        ] {
            assert_eq!(Url::parse(text), Err(BadUrl::Syntax), "{text:?}");
        }
        for text in ["localhost:8000/v1", "ftp://h/", "mailto:x"] {
            assert_eq!(Url::parse(text), Err(BadUrl::Scheme), "{text:?}");
        }
        assert_eq!(Url::parse("http://bücher.example/"), Err(BadUrl::Unicode));
    }

    #[test]
    fn a_reference_is_resolved_against_its_base() {
        let base = Url::parse("http://me@h:81/a/b/c?q#f").unwrap();
        for (text, want) in [
            ("", "http://me@h:81/a/b/c?q"),
            ("#g", "http://me@h:81/a/b/c?q#g"),
            ("?r", "http://me@h:81/a/b/c?r"),
            ("d", "http://me@h:81/a/b/d"),
            ("../d?r", "http://me@h:81/a/d?r"),
            ("/d", "http://me@h:81/d"),
            ("\\d", "http://me@h:81/d"),
            ("http:d", "http://me@h:81/a/b/d"),
            ("//i/d", "http://i/d"),
            ("https:i/d", "https://i/d"),
            ("http://i", "http://i/"),
            ("a:b", "Scheme"),
        ] {
            let joined = base.join(text);
            let got = joined.map_or_else(|e| format!("{e:?}"), |u| u.as_str().to_string());
            assert_eq!(got, want, "{text:?}");
        }
    }

    #[test]
    fn the_parts_of_a_url_are_what_a_request_needs() {
        let url = Url::parse("https://n%C3%A9:p%3Aw@h:80/a?b#c").unwrap();
        assert_eq!((url.host(), url.port(), url.authority().as_str()), ("h", 80, "h:80"));
        assert_eq!((url.target().as_str(), url.has_fragment()), ("/a?b", true));
        assert_eq!(url.login(), Some("né:p:w".as_bytes().to_vec()));
        assert_eq!(Url::parse("http://me@h").unwrap().login(), Some(b"me:".to_vec()));
        assert_eq!(Url::parse("http://h").unwrap().login(), None);
        let same = |a: &str, b: &str| Url::parse(a).unwrap().same_origin(&Url::parse(b).unwrap());
        assert!(same("http://me@h/a", "HTTP://H:80/b"));
        assert!(!same("http://h", "https://h") && !same("http://h", "http://h:81") && !same("http://h", "http://i"));
    }
}
