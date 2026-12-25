//! The environment's proxies, as curl reads them, never for a loopback address.
use crate::url::{BadUrl, Url};
use std::net::IpAddr;

/// A proxy: where it is, and the `Basic` login it wants.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Proxy {
    pub(super) https: bool,
    pub(super) host: String,
    pub(super) port: u16,
    pub(super) login: Option<String>,
}

/// Which proxy a request goes through: one for each scheme, and the hosts that need none.
pub(super) struct Proxies {
    http: Option<Result<Proxy, String>>,
    https: Option<Result<Proxy, String>>,
    direct: Vec<Direct>,
}

/// An entry of `NO_PROXY`.
#[derive(Debug, PartialEq)]
enum Direct {
    Everything,
    /// The addresses that start with this many bits of this one.
    Network(IpAddr, u8),
    /// A name in lower case, and every name under it.
    Domain(String),
}

/// `name:password` as an `Authorization` header has it.
pub(super) fn basic(login: &[u8]) -> String {
    format!("Basic {}", crate::media::base64_encode(login))
}

impl Proxies {
    /// The proxies that `var` names, given the name of an environment variable.
    pub(super) fn from(var: impl Fn(&str) -> Option<String>) -> Proxies {
        let var = |names: [&str; 2]| names.iter().find_map(|n| var(n).filter(|v| !v.trim().is_empty()));
        let all = var(["ALL_PROXY", "all_proxy"]).and_then(|v| proxy(&v));
        let hosts = var(["NO_PROXY", "no_proxy"]).unwrap_or_default();
        Proxies {
            // `HTTP_PROXY` in upper case is ignored, as curl ignores it: in a CGI program a client
            // sets it with a `Proxy:` header.
            http: var(["http_proxy"; 2]).and_then(|v| proxy(&v)).or_else(|| all.clone()),
            https: var(["HTTPS_PROXY", "https_proxy"]).and_then(|v| proxy(&v)).or(all),
            direct: ["localhost", "127.0.0.0/8", "::1"]
                .into_iter()
                .chain(hosts.split(','))
                .filter_map(direct)
                .collect(),
        }
    }

    /// The proxy for a request to `host` (an IPv6 address without its brackets).
    pub(super) fn of(&self, https: bool, host: &str) -> Result<Option<&Proxy>, String> {
        let proxy = if https { &self.https } else { &self.http };
        match proxy {
            Some(proxy) if !self.direct.iter().any(|d| d.covers(host)) => {
                proxy.as_ref().map(Some).map_err(String::clone)
            }
            _ => Ok(None),
        }
    }
}

/// The proxy a variable names: a URL, or `host:port` for one that speaks HTTP. One that is neither
/// is ignored. One that speaks another protocol, or whose host is not in ASCII, is an error of each
/// request it would serve.
fn proxy(value: &str) -> Option<Result<Proxy, String>> {
    let value = value.trim();
    let url = match value.split_once("://") {
        Some((scheme, _)) if scheme.to_ascii_lowercase().starts_with("socks") => {
            return Some(Err(format!(
                "a {scheme} proxy is not supported: HTTPS_PROXY, http_proxy and ALL_PROXY take an http:// or https:// one"
            )));
        }
        Some(_) => Url::parse(value),
        None => Url::parse(&format!("http://{value}")),
    };
    let url = match url {
        Err(BadUrl::Unicode) => {
            return Some(Err(
                "the host of the environment's proxy is written in ASCII, in its xn-- form".into(),
            ));
        }
        url => url.ok()?,
    };
    Some(Ok(Proxy {
        https: url.https(),
        host: url.host().to_string(),
        port: url.port(),
        login: url.login().map(|login| basic(&login)),
    }))
}

fn direct(entry: &str) -> Option<Direct> {
    let entry = entry.trim();
    let (address, bits) = entry.split_once('/').unwrap_or((entry, "128"));
    // An IPv6 address may be written in brackets, as a URL has it.
    let address = address
        .strip_prefix('[')
        .and_then(|a| a.strip_suffix(']'))
        .unwrap_or(address);
    match (address.parse::<IpAddr>(), bits.parse::<u8>()) {
        (Ok(address), Ok(bits)) => Some(Direct::Network(address, bits)),
        _ if entry == "*" => Some(Direct::Everything),
        _ => {
            let name = entry.trim_start_matches('.').to_ascii_lowercase();
            (!name.is_empty()).then_some(Direct::Domain(name))
        }
    }
}

impl Direct {
    fn covers(&self, host: &str) -> bool {
        match (self, host.parse::<IpAddr>()) {
            (Direct::Everything, _) => true,
            (Direct::Network(IpAddr::V4(net), bits), Ok(IpAddr::V4(host))) => {
                (net.to_bits() ^ host.to_bits()).leading_zeros() >= u32::from(*bits).min(32)
            }
            (Direct::Network(IpAddr::V6(net), bits), Ok(IpAddr::V6(host))) => {
                (net.to_bits() ^ host.to_bits()).leading_zeros() >= u32::from(*bits).min(128)
            }
            (Direct::Domain(name), Err(_)) => {
                let host = host.to_ascii_lowercase();
                host.strip_suffix(name.as_str())
                    .is_some_and(|sub| sub.is_empty() || sub.ends_with('.'))
            }
            _ => false,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{Proxies, Proxy};

    fn proxies(vars: &[(&str, &str)]) -> Proxies {
        Proxies::from(|name| vars.iter().find(|(k, _)| *k == name).map(|(_, v)| v.to_string()))
    }
    fn host(proxies: &Proxies, https: bool, to: &str) -> Option<String> {
        proxies.of(https, to).unwrap().map(|p| p.host.clone())
    }

    #[test]
    fn each_scheme_has_its_proxy_and_the_one_for_all_serves_the_rest() {
        let both = proxies(&[("HTTPS_PROXY", "secure"), ("ALL_PROXY", "http://any:3128")]);
        assert_eq!(host(&both, true, "example.com").as_deref(), Some("secure"));
        assert_eq!(host(&both, false, "example.com").as_deref(), Some("any"));
        // A client of a CGI program sets the upper case one.
        assert_eq!(host(&proxies(&[("HTTP_PROXY", "p")]), false, "example.com"), None);
        assert_eq!(
            host(&proxies(&[("http_proxy", "p")]), false, "example.com").as_deref(),
            Some("p")
        );
        assert_eq!(
            host(&proxies(&[("HTTPS_PROXY", " "), ("https_proxy", "p")]), true, "h").as_deref(),
            Some("p")
        );
    }

    #[test]
    fn a_proxy_is_a_url_or_a_host_and_port() {
        let one = |value: &str| proxies(&[("ALL_PROXY", value)]).of(true, "h").map(|p| p.cloned());
        let plain = |host: &str, port| Proxy {
            https: false,
            host: host.into(),
            port,
            login: None,
        };
        assert_eq!(one("proxy.corp:3128"), Ok(Some(plain("proxy.corp", 3128))));
        assert_eq!(one("http://[::1]"), Ok(Some(plain("[::1]", 80))));
        let login = Proxy {
            https: true,
            login: Some("Basic bWU6cEBzcw==".into()),
            ..plain("p", 443)
        };
        assert_eq!(one("https://me:p%40ss@p"), Ok(Some(login)));
        assert_eq!(one("http://"), Ok(None));
        assert!(
            one("socks5h://p:1080")
                .unwrap_err()
                .starts_with("a socks5h proxy is not supported")
        );
        assert!(one("http://pr\u{f6}xy.example:3128").unwrap_err().contains("xn--"));
    }

    #[test]
    fn hosts_that_need_no_proxy_are_addresses_networks_and_domains() {
        let some = proxies(&[
            ("ALL_PROXY", "p"),
            (
                "NO_PROXY",
                "corp.example, .Internal,10.0.0.0/8,192.168.1.7,172.16.0.9/99,fd00::/8,2001:db8::7/200,",
            ),
        ]);
        for direct in [
            "localhost",
            "127.8.8.8",
            "::1",
            "corp.example",
            "a.B.corp.example",
            "internal",
            "x.internal",
            "10.1.2.3",
            "192.168.1.7",
            "172.16.0.9",
            "fd12::1",
            "2001:db8::7",
        ] {
            assert_eq!(host(&some, true, direct), None, "{direct}");
        }
        for proxied in [
            "notcorp.example",
            "example",
            "11.0.0.1",
            "192.168.1.8",
            "172.16.0.8",
            "fe80::1",
            "2001:db8::6",
            "10.example",
        ] {
            assert_eq!(host(&some, true, proxied).as_deref(), Some("p"), "{proxied}");
        }
        let bracketed = proxies(&[("ALL_PROXY", "p"), ("NO_PROXY", "[fd00::]/8, [2001:db8::7]")]);
        for direct in ["fd12::1", "2001:db8::7"] {
            assert_eq!(host(&bracketed, true, direct), None, "{direct}");
        }
        for proxied in ["fe80::1", "2001:db8::6"] {
            assert_eq!(host(&bracketed, true, proxied).as_deref(), Some("p"), "{proxied}");
        }
        let none = proxies(&[("ALL_PROXY", "p"), ("NO_PROXY", "*")]);
        assert_eq!((host(&none, false, "h"), host(&none, true, "8.8.8.8")), (None, None));
    }
}
