//! Addresses that came from an outside server are only used when they are `https` and lead to a
//! public address. A server could otherwise point zerohead at something inside the owner's
//! network. The name is looked up and checked for every connection, so a name that leads
//! somewhere else the second time is refused too.

use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};

use reqwest::dns::{Addrs, Name, Resolve, Resolving};
use reqwest::{Client, Url};

use crate::config::Limits;

const MAX_URL: usize = 2048;

/// Whether an address belongs to the public internet.
fn is_public(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(ip) => is_public_v4(ip),
        IpAddr::V6(ip) => is_public_v6(ip),
    }
}

fn is_public_v4(ip: Ipv4Addr) -> bool {
    let [a, b, c, _] = ip.octets();
    !(a == 0
        || a >= 224
        || ip.is_loopback()
        || ip.is_private()
        || ip.is_link_local()
        || ip.is_documentation()
        || (a == 100 && (64..=127).contains(&b))
        || (a == 192 && b == 0 && c == 0)
        || (a == 198 && (18..=19).contains(&b)))
}

fn is_public_v6(ip: Ipv6Addr) -> bool {
    if let Some(v4) = ip.to_ipv4_mapped() {
        return is_public_v4(v4);
    }
    let segments = ip.segments();
    let embedded = |high: u16, low: u16| {
        let [a, b] = high.to_be_bytes();
        let [c, d] = low.to_be_bytes();
        Ipv4Addr::new(a, b, c, d)
    };
    match segments {
        // A network without IPv4 reaches every IPv4 address through this prefix.
        [0x64, 0xff9b, 0, 0, 0, 0, high, low] => is_public_v4(embedded(high, low)),
        // 6to4 carries an IPv4 address.
        [0x2002, high, low, ..] => is_public_v4(embedded(high, low)),
        // Protocol assignments (Teredo among them) and documentation.
        [0x2001, 0..=0x01ff | 0x0db8, ..] => false,
        // Everything else that is public is global unicast, 2000::/3.
        [first, ..] => first & 0xe000 == 0x2000,
    }
}

/// Reads an address and checks everything that can be checked without looking its name up.
/// `loopback` also takes `http` on this computer, for the stand-ins of the tests.
pub(crate) fn public_address(text: &str, loopback: bool) -> Result<Url, ()> {
    if text.len() > MAX_URL {
        return Err(());
    }
    let url = Url::parse(text).map_err(drop)?;
    if !url.username().is_empty() || url.password().is_some() || url.fragment().is_some() {
        return Err(());
    }
    let host = url.host_str().ok_or(())?;
    if loopback && url.scheme() == "http" && matches!(host, "127.0.0.1" | "localhost") {
        return Ok(url);
    }
    // A number is no name: it is looked up nowhere, so nothing would check it later.
    let numeric = host.starts_with('[') || host.parse::<IpAddr>().is_ok();
    if url.scheme() != "https" || numeric || !host.contains('.') {
        return Err(());
    }
    Ok(url)
}

/// Looks a name up and refuses it when any of its addresses is not public.
struct PublicOnly;

impl Resolve for PublicOnly {
    fn resolve(&self, name: Name) -> Resolving {
        Box::pin(async move {
            let found: Vec<SocketAddr> =
                tokio::net::lookup_host((name.as_str(), 0)).await?.collect();
            if found.is_empty() || found.iter().any(|address| !is_public(address.ip())) {
                return Err("the name does not lead to a public address".into());
            }
            Ok(Box::new(found.into_iter()) as Addrs)
        })
    }
}

/// A client that reaches public `https` addresses only, follows no redirect and uses no proxy.
pub(crate) fn public_client(limits: &Limits, loopback: bool) -> Result<Client, reqwest::Error> {
    let _ = rustls::crypto::ring::default_provider().install_default();
    let builder = Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .no_proxy()
        // Shorter than the whole step, so that a connection that was never made is told from an
        // answer that never came.
        .connect_timeout(limits.connect_timeout * 2 / 3)
        .user_agent(concat!("zerohead/", env!("CARGO_PKG_VERSION")));
    if loopback {
        builder.build()
    } else {
        builder
            .https_only(true)
            .dns_resolver(std::sync::Arc::new(PublicOnly))
            .build()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_addresses_of_the_public_internet_count_as_public() {
        for ip in [
            "1.1.1.1",
            "104.18.32.7",
            "2606:4700::1",
            "64:ff9b::101:101",
            "::ffff:1.1.1.1",
        ] {
            assert!(is_public(ip.parse().unwrap()), "{ip}");
        }
        for ip in [
            "0.0.0.0",
            "10.1.2.3",
            "100.64.0.1",
            "127.0.0.1",
            "169.254.169.254",
            "172.16.0.1",
            "192.0.0.1",
            "192.0.2.1",
            "192.168.1.1",
            "198.18.0.1",
            "224.0.0.1",
            "255.255.255.255",
            "::",
            "::1",
            "fe80::1",
            "fc00::1",
            "ff02::1",
            "2001::1",
            "2001:db8::1",
            "::ffff:127.0.0.1",
            "64:ff9b::7f00:1",
            "64:ff9b::a00:1",
            "2002:7f00:1::",
        ] {
            assert!(!is_public(ip.parse().unwrap()), "{ip}");
        }
    }

    #[test]
    fn an_address_has_to_be_https_and_a_name() {
        for text in [
            "https://mcp.linear.app/mcp",
            "https://auth.example.com:8443/token?x=1",
        ] {
            assert!(public_address(text, false).is_ok(), "{text}");
        }
        for text in [
            "http://mcp.linear.app/mcp",
            "https://127.0.0.1/x",
            "https://2130706433/",
            "https://[::1]/",
            "https://localhost/",
            "https://user@example.com/",
            "https://example.com/#x",
            "ftp://example.com",
            "javascript:alert(1)",
            "http://127.0.0.1:1/",
            "",
        ] {
            assert!(public_address(text, false).is_err(), "{text}");
        }
        assert!(public_address("http://127.0.0.1:9/x", true).is_ok());
        assert!(public_address("http://192.168.1.1/x", true).is_err());
    }

    #[tokio::test]
    async fn a_name_that_leads_to_this_computer_is_not_connected_to() {
        let client = public_client(&Limits::default(), false).unwrap();
        // `localhost` needs no name server, and leads to loopback.
        let error = client.get("https://localhost:1/").send().await.unwrap_err();
        assert!(
            format!("{error:?}").contains("does not lead to a public address"),
            "{error:?}"
        );
    }
}
