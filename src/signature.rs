//! Who sent a delivery: both senders sign it with a secret only they and the bridge know.

use axum::http::HeaderMap;
use hmac::{Hmac, KeyInit, Mac};
use sha2::Sha256;
use subtle::ConstantTimeEq;

/// How old a signed Buildkite delivery may be before it counts as a replay.
const MAX_SIGNATURE_AGE_SECONDS: u64 = 5 * 60;

fn hmac_sha256(key: &str) -> Hmac<Sha256> {
    Hmac::new_from_slice(key.as_bytes()).expect("HMAC takes keys of any length")
}

pub(crate) fn header<'a>(headers: &'a HeaderMap, name: &str) -> Option<&'a str> {
    headers.get(name).and_then(|value| value.to_str().ok())
}

/// Gitea signs the raw body with the webhook's secret: HMAC-SHA256, hex encoded. Forgejo sends
/// the same signature under its own header too.
pub(crate) fn verify_gitea(headers: &HeaderMap, body: &[u8], secret: &str) -> bool {
    let Some(signature) =
        header(headers, "x-gitea-signature").or_else(|| header(headers, "x-forgejo-signature"))
    else {
        return false;
    };
    let Ok(signature) = hex::decode(signature) else {
        return false;
    };
    let mut mac = hmac_sha256(secret);
    mac.update(body);
    mac.verify_slice(&signature).is_ok()
}

/// Buildkite sends the webhook's token either as it is (`X-Buildkite-Token`) or as the key of
/// an HMAC-SHA256 of `<timestamp>.<body>` (`X-Buildkite-Signature: timestamp=…,signature=…`).
/// A signature older than five minutes is refused, so a captured delivery can't be replayed.
/// `now` is in seconds since the Unix epoch.
pub(crate) fn verify_buildkite(headers: &HeaderMap, body: &[u8], token: &str, now: u64) -> bool {
    let Some(signature) = header(headers, "x-buildkite-signature") else {
        return header(headers, "x-buildkite-token")
            .is_some_and(|sent| sent.as_bytes().ct_eq(token.as_bytes()).into());
    };
    let (mut timestamp, mut expected) = (None, None);
    for field in signature.split(',') {
        match field.trim().split_once('=') {
            Some(("timestamp", value)) => timestamp = Some(value),
            Some(("signature", value)) => expected = Some(value),
            _ => {}
        }
    }
    let (Some(timestamp), Some(expected)) = (timestamp, expected) else {
        return false;
    };
    let (Ok(seconds), Ok(expected)) = (timestamp.parse::<u64>(), hex::decode(expected)) else {
        return false;
    };
    if now.abs_diff(seconds) > MAX_SIGNATURE_AGE_SECONDS {
        return false;
    }
    let mut mac = hmac_sha256(token);
    mac.update(timestamp.as_bytes());
    mac.update(b".");
    mac.update(body);
    mac.verify_slice(&expected).is_ok()
}

#[cfg(test)]
mod tests {
    use axum::http::HeaderValue;

    use super::*;

    const BODY: &[u8] = br#"{"ref":"refs/heads/main"}"#;
    const NOW: u64 = 1_766_300_000;

    fn sign(key: &str, message: &[u8]) -> String {
        let mut mac = hmac_sha256(key);
        mac.update(message);
        hex::encode(mac.finalize().into_bytes())
    }

    fn headers(name: &'static str, value: &str) -> HeaderMap {
        let mut headers = HeaderMap::new();
        headers.insert(name, HeaderValue::from_str(value).unwrap());
        headers
    }

    fn signed_by_buildkite(token: &str, at: u64) -> HeaderMap {
        let signature = sign(
            token,
            format!("{at}.{}", str::from_utf8(BODY).unwrap()).as_bytes(),
        );
        headers(
            "x-buildkite-signature",
            &format!("timestamp={at},signature={signature}"),
        )
    }

    #[test]
    fn gitea_signature_of_the_body_is_accepted() {
        let signed = headers("x-gitea-signature", &sign("secret", BODY));
        assert!(verify_gitea(&signed, BODY, "secret"));
    }

    #[test]
    fn forgejo_header_is_accepted() {
        let signed = headers("x-forgejo-signature", &sign("secret", BODY));
        assert!(verify_gitea(&signed, BODY, "secret"));
    }

    #[test]
    fn gitea_signature_with_another_secret_or_body_is_refused() {
        let signed = headers("x-gitea-signature", &sign("secret", BODY));
        assert!(!verify_gitea(&signed, BODY, "other"));
        assert!(!verify_gitea(&signed, b"{}", "secret"));
        assert!(!verify_gitea(
            &headers("x-gitea-signature", "not hex"),
            BODY,
            "secret"
        ));
        assert!(!verify_gitea(&HeaderMap::new(), BODY, "secret"));
    }

    #[test]
    fn fresh_buildkite_signature_is_accepted() {
        assert!(verify_buildkite(
            &signed_by_buildkite("token", NOW),
            BODY,
            "token",
            NOW
        ));
    }

    #[test]
    fn buildkite_signature_with_another_token_or_body_is_refused() {
        assert!(!verify_buildkite(
            &signed_by_buildkite("other", NOW),
            BODY,
            "token",
            NOW
        ));
        assert!(!verify_buildkite(
            &signed_by_buildkite("token", NOW),
            b"{}",
            "token",
            NOW
        ));
    }

    #[test]
    fn buildkite_signature_older_than_five_minutes_is_refused() {
        let stale = signed_by_buildkite("token", NOW - 301);
        assert!(!verify_buildkite(&stale, BODY, "token", NOW));
    }

    #[test]
    fn plain_buildkite_token_is_accepted_and_only_that_one() {
        let sent = |token| headers("x-buildkite-token", token);
        assert!(verify_buildkite(&sent("token"), BODY, "token", NOW));
        assert!(!verify_buildkite(&sent("other"), BODY, "token", NOW));
        assert!(!verify_buildkite(&HeaderMap::new(), BODY, "token", NOW));
    }
}
