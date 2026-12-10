//! [`ActivitySettings`]: the activity listener.

use super::*;

/// `ACTIVITY_LISTEN_ADDR` and `ACTIVITY_BEARER_TOKENS`: `GET /internal/activity` on a listener of
/// its own, with tokens of its own (ADR 0083).
///
/// The caller of the route (an operator that scales the service) then holds no A2A token and needs
/// no path to the A2A port: a token of this list is refused on the A2A listener, and an A2A token
/// is refused here. The listener serves that one route; every other path is a 404.
#[derive(Clone)]
pub struct ActivitySettings {
    /// `ACTIVITY_LISTEN_ADDR`: where the route is served. Never [`ServiceConfig::listen_addr`].
    pub listen_addr: SocketAddr,
    /// `ACTIVITY_BEARER_TOKENS`: the tokens it accepts. Never empty, and none of them is one of
    /// [`ServiceConfig::a2a_bearer_tokens`].
    pub bearer_tokens: Vec<SecretString>,
}

impl std::fmt::Debug for ActivitySettings {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ActivitySettings")
            .field("listen_addr", &self.listen_addr)
            .field("bearer_tokens", &self.bearer_tokens.len())
            .finish()
    }
}

impl ActivitySettings {
    /// Read the two variables. `None` when `ACTIVITY_LISTEN_ADDR` is unset or blank (the route
    /// stays on `listen_addr`). Each of these adds a problem, so the process exits 78 before
    /// anything binds: an address with no usable token (fail closed), tokens with no address, an
    /// address that is not one or that `listen_addr` already takes, and a token that is also in
    /// `a2a_tokens`. No message carries a token.
    pub fn parse(
        lookup: &impl Fn(&str) -> Option<String>,
        listen_addr: SocketAddr,
        a2a_tokens: &[SecretString],
        problems: &mut Vec<String>,
    ) -> Option<Self> {
        use secrecy::ExposeSecret as _;
        let get = |name: &str| not_blank(lookup, name);
        let tokens_raw = get("ACTIVITY_BEARER_TOKENS");
        let Some(addr_raw) = get("ACTIVITY_LISTEN_ADDR") else {
            if tokens_raw.is_some() {
                problems.push(
                    "ACTIVITY_BEARER_TOKENS is set and ACTIVITY_LISTEN_ADDR is not: the tokens are \
                     read only by the activity listener. Set ACTIVITY_LISTEN_ADDR, or unset the tokens"
                        .into(),
                );
            }
            return None;
        };
        let addr = match addr_raw.trim().parse::<SocketAddr>() {
            Ok(addr) => Some(addr),
            Err(e) => {
                problems.push(format!(
                    "ACTIVITY_LISTEN_ADDR is invalid ({addr_raw:?}): {e}"
                ));
                None
            }
        };
        let tokens: Vec<SecretString> = tokens_raw
            .as_deref()
            .unwrap_or_default()
            .split(',')
            .map(str::trim)
            .filter(|t| !t.is_empty())
            .map(|t| SecretString::from(t.to_owned()))
            .collect();
        match &tokens_raw {
            None => problems.push(
                "ACTIVITY_BEARER_TOKENS is required when ACTIVITY_LISTEN_ADDR is set: the activity \
                 listener has tokens of its own and accepts no other (fail closed)"
                    .into(),
            ),
            Some(_) if tokens.is_empty() => {
                problems.push("ACTIVITY_BEARER_TOKENS has no usable token".into());
            }
            Some(_) => {}
        }
        let shared = tokens.iter().any(|token| {
            a2a_tokens
                .iter()
                .any(|a2a| a2a.expose_secret() == token.expose_secret())
        });
        if shared {
            problems.push(
                "ACTIVITY_BEARER_TOKENS and A2A_BEARER_TOKENS share a token: each listener needs \
                 tokens of its own, so that a caller of the activity route cannot reach A2A"
                    .into(),
            );
        }
        let addr = addr?;
        if same_port(addr, listen_addr) {
            problems.push(format!(
                "ACTIVITY_LISTEN_ADDR ({addr}) takes the port of LISTEN_ADDR ({listen_addr}): the \
                 activity route has a listener of its own, on another port"
            ));
        }
        Some(Self {
            listen_addr: addr,
            bearer_tokens: tokens,
        })
    }
}

/// Whether two bind addresses would take the same port: the same non-zero port, on the same
/// address or with either one unspecified (`0.0.0.0`, `::`). Port 0 picks a free port each time.
pub(super) fn same_port(a: SocketAddr, b: SocketAddr) -> bool {
    a.port() != 0
        && a.port() == b.port()
        && (a.ip() == b.ip() || a.ip().is_unspecified() || b.ip().is_unspecified())
}
