//! Error classification, retry policy and backoff computation.
//!
//! Pure functions (no I/O) so the policy can be unit-tested without a network.

use std::time::Duration;

use agent_core::model::{ModelError, ModelErrorKind};
use serde_json::Value;

/// HTTP status codes that the connector retries on establishing a connection
/// or receiving the response head.
pub fn is_retryable_status(status: u16) -> bool {
    matches!(status, 429 | 500 | 502 | 503 | 504)
}

/// Map an HTTP status code to a [`ModelErrorKind`].
pub fn classify_status(status: u16) -> ModelErrorKind {
    match status {
        401 | 403 => ModelErrorKind::Auth,
        429 => ModelErrorKind::RateLimit,
        400 | 404 | 422 => ModelErrorKind::BadRequest,
        s if s >= 500 => ModelErrorKind::Server,
        _ => ModelErrorKind::Other,
    }
}

/// Parse a `Retry-After` header value (seconds as an integer; HTTP dates are
/// not supported and are treated as absent).
pub fn parse_retry_after(header: Option<&str>) -> Option<Duration> {
    let raw = header?.trim();
    let seconds: u64 = raw.parse().ok()?;
    Some(Duration::from_secs(seconds))
}

/// Extract a human-readable message from an error response body.
///
/// Tries the common `{"error": {"message": ...}}` and `{"message": ...}`
/// shapes, then falls back to a truncated plain-text body.
pub fn extract_message(body: &[u8]) -> String {
    let text = String::from_utf8_lossy(body);
    if let Ok(value) = serde_json::from_str::<Value>(&text) {
        if let Some(msg) = value.pointer("/error/message").and_then(|v| v.as_str()) {
            return msg.to_string();
        }
        if let Some(msg) = value.get("message").and_then(|v| v.as_str()) {
            return msg.to_string();
        }
        if let Some(msg) = value.pointer("/error/type").and_then(|v| v.as_str()) {
            return format!("provider error: {msg}");
        }
    }
    text.chars()
        .take(500)
        .collect::<String>()
        .trim()
        .to_string()
}

/// Build a [`ModelError`] for a non-2xx HTTP response.
pub fn error_from_response(status: u16, body: &[u8]) -> ModelError {
    let kind = classify_status(status);
    let message = extract_message(body);
    let message = if message.is_empty() {
        format!("HTTP {status}")
    } else {
        format!("HTTP {status}: {message}")
    };
    ModelError::new(kind, message).with_retryable(is_retryable_status(status))
}

/// Deterministic jitter helper (tiny xorshift, no external RNG dependency).
struct JitterRng(u64);

impl JitterRng {
    fn next_f32(&mut self) -> f32 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 >> 11) as f32 / (u32::MAX as f32)
    }
}

/// Compute the backoff delay for `attempt` (0-based).
///
/// Exponential base `base` doubled per attempt, capped at `max`; ±20% jitter
/// applied on top. A `Retry-After` value, when present, wins over the computed
/// delay (still capped at `max`).
pub fn backoff_delay(
    attempt: u32,
    base: Duration,
    max: Duration,
    retry_after: Option<Duration>,
    seed: u64,
) -> Duration {
    let exponential = std::cmp::min(max, base.saturating_mul(1u32 << attempt.min(31)));

    // A provider-supplied Retry-After wins and is honored verbatim (capped);
    // jitter applies only to the computed exponential delay.
    match retry_after {
        Some(ra) => std::cmp::min(max, ra),
        None => {
            let mut rng = JitterRng(seed.wrapping_add(attempt as u64).wrapping_add(1));
            let factor = 0.8 + 0.4 * rng.next_f32() as f64;
            exponential.mul_f64(factor.clamp(0.8, 1.2))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn status_classification() {
        assert_eq!(classify_status(401), ModelErrorKind::Auth);
        assert_eq!(classify_status(403), ModelErrorKind::Auth);
        assert_eq!(classify_status(429), ModelErrorKind::RateLimit);
        assert_eq!(classify_status(400), ModelErrorKind::BadRequest);
        assert_eq!(classify_status(404), ModelErrorKind::BadRequest);
        assert_eq!(classify_status(422), ModelErrorKind::BadRequest);
        assert_eq!(classify_status(500), ModelErrorKind::Server);
        assert_eq!(classify_status(503), ModelErrorKind::Server);
        assert!(is_retryable_status(429));
        assert!(is_retryable_status(502));
        assert!(!is_retryable_status(401));
        assert!(!is_retryable_status(400));
        assert!(!is_retryable_status(404));
    }

    #[test]
    fn retry_after_parsing() {
        assert_eq!(parse_retry_after(Some("12")), Some(Duration::from_secs(12)));
        assert_eq!(parse_retry_after(Some(" 3 ")), Some(Duration::from_secs(3)));
        assert_eq!(
            parse_retry_after(Some("Wed, 21 Oct 2015 07:28:00 GMT")),
            None
        );
        assert_eq!(parse_retry_after(None), None);
        assert_eq!(parse_retry_after(Some("")), None);
    }

    #[test]
    fn extracts_nested_error_message() {
        let body = r#"{"error":{"message":"bad key","type":"auth"}}"#.as_bytes();
        assert_eq!(extract_message(body), "bad key");
        let body = r#"{"message":"boom"}"#.as_bytes();
        assert_eq!(extract_message(body), "boom");
        let body = "plain text body".as_bytes();
        assert_eq!(extract_message(body), "plain text body");
    }

    #[test]
    fn retryable_flag_follows_status() {
        let err = error_from_response(429, b"{}");
        assert!(err.retryable);
        let err = error_from_response(403, b"{}");
        assert!(!err.retryable);
        let err = error_from_response(500, b"{}");
        assert!(err.retryable);
    }

    #[test]
    fn backoff_respects_cap_and_jitter_bounds() {
        let base = Duration::from_secs(2);
        let max = Duration::from_secs(30);
        for attempt in 0..5u32 {
            let d = backoff_delay(attempt, base, max, None, 42);
            assert!(d <= max, "attempt {attempt} exceeded cap: {d:?}");
            assert!(d >= Duration::from_millis(1), "attempt {attempt} zero");
        }
        // Retry-After wins but is capped.
        let d = backoff_delay(0, base, max, Some(Duration::from_secs(60)), 1);
        assert_eq!(d, max);
    }

    #[test]
    fn backoff_grows_exponentially() {
        let base = Duration::from_secs(2);
        let max = Duration::from_secs(30);
        let d0 = backoff_delay(0, base, max, None, 7);
        let d1 = backoff_delay(1, base, max, None, 7);
        let d2 = backoff_delay(2, base, max, None, 7);
        assert!(d1 >= d0.mul_f64(1.5));
        assert!(d2 >= d1.mul_f64(1.5));
    }
}
