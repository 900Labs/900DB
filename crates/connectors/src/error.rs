//! Stable, bounded, redacted error taxonomy.
//!
//! Each serializable error carries a stable category, optional safe engine
//! code and SQLSTATE, a short label, a redacted message, and a retry
//! classification. Text fields are length-bounded. Treat the redacted message
//! as untrusted text.
//!
//! ## No-secret structural invariant
//!
//! There is NO freeform `String`/`Value`/`serde_json::Value`/"metadata" sink on
//! this type. The only human-readable fields are:
//! - [`ContractError::label`] — a bounded short machine label ([`ShortText`]),
//! - [`ContractError::redacted_message`] — a [`RedactedMessage`] newtype whose
//!   inner `String` is private and ONLY constructible through the redactor.
//!
//! Raw driver text enters via [`ContractError::new`] as `raw_native_message` and
//! is passed through [`redact`] before storage. Deserialize re-validates the
//! ceiling and re-applies the redactor (idempotent on already-redacted input),
//! so a crafted payload cannot smuggle an oversized or secret-bearing message
//! through deserialization either. The no-secret invariant test asserts that a
//! synthetic secret in the raw message never appears in the serialized form.

use serde::{Deserialize, Deserializer, Serialize};

use crate::limits::LimitKind;

/// Maximum UTF-8 byte length of the redacted message field.
pub const MESSAGE_MAX: usize = 200;
/// Maximum UTF-8 byte length of a short label / engine code field.
pub const SHORT_TEXT_MAX: usize = 64;
/// Length of a SQLSTATE code (fixed by the SQL standard).
pub const SQLSTATE_LEN: usize = 5;

/// Stable error category. Snake_case serde tags; adding/reordering a variant is
/// a wire change.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ErrorCategory {
    /// Could not establish or maintain a connection.
    Connection,
    /// Authentication or permission denied.
    AuthPermission,
    /// Query/syntax/semantic error from the engine.
    QuerySyntax,
    /// Operation timed out.
    Timeout,
    /// Operation was cancelled.
    Cancelled,
    /// A resource limit (rows/bytes/cell/depth) was exceeded.
    ResourceLimit,
    /// Protocol mismatch or unsupported wire/contract version.
    ProtocolVersion,
    /// Unclassified engine failure.
    Unknown,
}

/// Retry guidance. Per the adapter contract, core NEVER auto-retries a
/// write/commit/DDL/unknown disconnect; this classification only advises the
/// user-facing recovery path.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RetryClassification {
    /// Do not retry (e.g. syntax error, permission denied, resource limit).
    Never,
    /// The user MAY retry explicitly (e.g. transient connection).
    UserMayRetry,
    /// Only a safe read-only operation may be retried.
    SafeReadOnlyRetryOnly,
}

/// A SQLSTATE code: exactly 5 uppercase ASCII alphanumerics, or `None`.
///
/// Constructed only through [`SqlState::new`], which validates the shape, so an
/// arbitrary/secret-bearing string cannot occupy this field.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct SqlState([u8; SQLSTATE_LEN]);

impl SqlState {
    /// Construct a SQLSTATE from a string. Returns `None` unless the string is
    /// exactly 5 ASCII alphanumerics (stored uppercase).
    pub fn new(code: &str) -> Option<Self> {
        if code.len() != SQLSTATE_LEN {
            return None;
        }
        let mut buf = [0u8; SQLSTATE_LEN];
        for (i, b) in code.bytes().enumerate() {
            if !(b.is_ascii_alphanumeric()) {
                return None;
            }
            buf[i] = b.to_ascii_uppercase();
        }
        Some(SqlState(buf))
    }

    /// View the code as a string slice.
    pub fn as_str(&self) -> &str {
        std::str::from_utf8(&self.0).expect("sqlstate is ascii alphanumeric")
    }
}

impl Serialize for SqlState {
    fn serialize<S>(&self, ser: S) -> Result<S::Ok, S::Error>
    where
        S: serde::Serializer,
    {
        ser.serialize_str(self.as_str())
    }
}

impl<'de> Deserialize<'de> for SqlState {
    fn deserialize<D>(de: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        let s = String::deserialize(de)?;
        SqlState::new(&s).ok_or_else(|| {
            serde::de::Error::custom("sqlstate must be exactly 5 ascii alphanumerics")
        })
    }
}

/// A short, bounded, redacted text field (label or engine code).
///
/// The inner string is private and only constructible through [`ShortText::new`]
/// (or deserialization, which re-applies the ceiling + redactor). This makes the
/// "no freeform sink" invariant structural rather than conventional.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct ShortText(String);

impl ShortText {
    /// Construct a bounded short text. The input is treated as UNTRUSTED: it is
    /// passed through [`redact`] and clamped to [`SHORT_TEXT_MAX`] bytes.
    pub fn new(raw: &str) -> Self {
        let mut s = redact(raw);
        clamp_utf8(&mut s, SHORT_TEXT_MAX);
        ShortText(s)
    }

    /// Construct a short text WITHOUT redaction, but still length-clamped.
    ///
    /// Used internally for stable machine labels that are produced by this crate
    /// (not engine-supplied), e.g. `LimitKind::label()`. Kept `pub(crate)` so it
    /// cannot be used to launder untrusted text.
    pub(crate) fn machine(label: &'static str) -> Self {
        debug_assert!(
            label.len() <= SHORT_TEXT_MAX,
            "machine label must fit SHORT_TEXT_MAX"
        );
        ShortText(label.to_string())
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl Serialize for ShortText {
    fn serialize<S>(&self, ser: S) -> Result<S::Ok, S::Error>
    where
        S: serde::Serializer,
    {
        ser.serialize_str(&self.0)
    }
}

impl<'de> Deserialize<'de> for ShortText {
    fn deserialize<D>(de: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        let s = String::deserialize(de)?;
        let mut s = redact(&s);
        clamp_utf8(&mut s, SHORT_TEXT_MAX);
        Ok(ShortText(s))
    }
}

/// The redacted, bounded message field of a [`ContractError`].
///
/// Inner string is private; the ONLY constructor is [`RedactedMessage::redact`],
/// which applies [`redact`] and clamps to [`MESSAGE_MAX`] bytes. Deserialize
/// re-applies the redactor + ceiling so a payload cannot smuggle raw text in.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct RedactedMessage(String);

impl RedactedMessage {
    /// Build a redacted message from UNTRUSTED raw driver text.
    pub fn redact(raw: &str) -> Self {
        let mut s = redact(raw);
        clamp_utf8(&mut s, MESSAGE_MAX);
        RedactedMessage(s)
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl Serialize for RedactedMessage {
    fn serialize<S>(&self, ser: S) -> Result<S::Ok, S::Error>
    where
        S: serde::Serializer,
    {
        ser.serialize_str(&self.0)
    }
}

impl<'de> Deserialize<'de> for RedactedMessage {
    fn deserialize<D>(de: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        let s = String::deserialize(de)?;
        // Re-apply redaction + ceiling. `redact` is idempotent on already-redacted
        // input (it has no marker token to match), so round-trip is stable.
        let mut s = redact(&s);
        clamp_utf8(&mut s, MESSAGE_MAX);
        Ok(RedactedMessage(s))
    }
}

/// The stable, bounded, redacted contract error.
///
/// Construct via [`ContractError::new`]; fields are not directly writable from
/// outside the crate. `label` and `redacted_message` are bounded newtypes.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ContractError {
    pub category: ErrorCategory,
    pub retry: RetryClassification,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sqlstate: Option<SqlState>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub engine_code: Option<ShortText>,
    pub label: ShortText,
    pub redacted_message: RedactedMessage,
}

impl ContractError {
    /// Construct an error from UNTRUSTED engine output.
    ///
    /// `raw_native_message` is the raw driver text (untrusted, may contain
    /// secrets/URIs). It is passed through [`redact`] and clamped before being
    /// stored in [`redacted_message`][Self::redacted_message]. The original raw
    /// text is NEVER retained in any field.
    pub fn new(
        category: ErrorCategory,
        retry: RetryClassification,
        raw_native_message: &str,
        sqlstate: Option<&str>,
        engine_code: Option<&str>,
        label: &str,
    ) -> Self {
        ContractError {
            category,
            retry,
            sqlstate: sqlstate.and_then(SqlState::new),
            engine_code: engine_code.map(ShortText::new),
            label: ShortText::new(label),
            redacted_message: RedactedMessage::redact(raw_native_message),
        }
    }

    /// Construct an error from a [`LimitKind`] (resource-limit violation). The
    /// raw detail is still redacted; the label is a crate-produced machine label
    /// (so it bypasses the untrusted-text redactor via [`ShortText::machine`]).
    pub(crate) fn limit(kind: LimitKind, raw_detail: &str) -> Self {
        ContractError {
            category: ErrorCategory::ResourceLimit,
            retry: RetryClassification::Never,
            sqlstate: None,
            engine_code: None,
            label: ShortText::machine(kind.label()),
            redacted_message: RedactedMessage::redact(raw_detail),
        }
    }
}

/// Redaction placeholder substituted for detected secret-bearing substrings.
pub const REDACTED_TOKEN: &str = "[REDACTED]";

/// Redact likely secret-bearing substrings from untrusted text.
///
/// Keep credentials out of public fields. This helper scrubs common credential
/// patterns from driver messages and URIs as a second layer of protection.
///
/// - URI authority userinfo: `scheme://user:pass@host` → `scheme://[REDACTED]@host`.
/// - Case-insensitive assignments to `password`, `passwd`, `pwd`, `secret`,
///   `token`, `api_key`, `apikey`, `credential`, and `passphrase`. Keys and values
///   can be quoted, with optional whitespace around `=` or `:`. Double-quoted
///   keys can spell ASCII characters with JSON Unicode escapes.
///
/// Idempotent: the replacement token `[REDACTED]` is itself not matched by any
/// pattern, so re-running [`redact`] on its output is a fixed point.
pub fn redact(input: &str) -> String {
    redact_kv_secrets(&redact_uri_userinfo(input))
}

/// Replace the userinfo segment of `scheme://user:pass@host` with the redaction
/// token, preserving the scheme and host (host is not a secret, but values that
/// include credentials are neutralized).
fn redact_uri_userinfo(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut rest = input;
    while let Some((before, after_scheme)) = rest.split_once("://") {
        out.push_str(before);
        out.push_str("://");
        let authority_end = after_scheme
            .find(|c: char| c.is_whitespace() || matches!(c, '/' | '?' | '#' | '"' | '<' | '>'))
            .unwrap_or(after_scheme.len());
        rest = after_scheme;
        // A raw driver diagnostic can carry unescaped '@' inside userinfo.
        if let Some(at) = after_scheme[..authority_end]
            .rfind('@')
            .filter(|&at| at > 0)
        {
            out.push_str(REDACTED_TOKEN);
            out.push('@');
            rest = &after_scheme[at + 1..];
        }
    }
    out.push_str(rest);
    out
}

fn redact_kv_secrets(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let bytes = input.as_bytes();
    let mut copied = 0;
    let mut scan = 0;
    while scan < bytes.len() {
        let Some(key_end) = secret_key_end(bytes, scan) else {
            scan += 1;
            continue;
        };
        scan = key_end;
        let Some(value) = input[key_end..].trim_start().strip_prefix(['=', ':']) else {
            continue;
        };
        let value = value.trim_start();
        let start = input.len() - value.len();
        let (len, quote) = value_span(value);
        out.push_str(&input[copied..start]);
        if let Some(quote) = quote {
            out.push(quote);
            out.push_str(REDACTED_TOKEN);
            out.push(quote);
        } else {
            out.push_str(REDACTED_TOKEN);
        }
        copied = start + len;
        scan = copied;
    }
    out.push_str(&input[copied..]);
    out
}

const SECRET_KEYS: &[&[u8]] = &[
    b"password",
    b"passwd",
    b"pwd",
    b"secret",
    b"token",
    b"api_key",
    b"apikey",
    b"credential",
    b"passphrase",
];

/// End of a case-insensitive key at `start`, including a closing key quote.
fn secret_key_end(bytes: &[u8], start: usize) -> Option<usize> {
    let before_key = start.checked_sub(1).map(|pos| bytes[pos]);
    if before_key == Some(b'"') && (start < 2 || bytes[start - 2] != b'\\') {
        if let Some(end) = json_secret_key_end(bytes, start) {
            return Some(end);
        }
    }
    if !bytes[start].is_ascii_alphabetic()
        || before_key.is_some_and(|byte| byte.is_ascii_alphanumeric())
    {
        return None;
    }
    SECRET_KEYS.iter().find_map(|key| {
        let end = start + key.len();
        let candidate = bytes.get(start..end)?;
        let after_key = bytes.get(end);
        if !candidate.eq_ignore_ascii_case(key) || after_key.is_some_and(u8::is_ascii_alphanumeric)
        {
            return None;
        }
        let quoted = before_key == Some(b'\'') && after_key == Some(&b'\'');
        Some(end + usize::from(quoted))
    })
}

fn json_secret_key_end(bytes: &[u8], start: usize) -> Option<usize> {
    // The longest supported names, `credential` and `passphrase`, are 10 bytes.
    let mut decoded = [0; 10];
    let mut len = 0;
    let mut end = start;
    while bytes.get(end) != Some(&b'"') {
        let next = decoded.get_mut(len)?;
        let byte = *bytes.get(end)?;
        if byte == b'\\' {
            let [b'\\', b'u', b'0', b'0', high, low] = bytes.get(end..end + 6)? else {
                return None;
            };
            let high = char::from(*high).to_digit(16)? as u8;
            let low = char::from(*low).to_digit(16)? as u8;
            *next = (high << 4) | low;
            end += 6;
        } else {
            *next = byte;
            end += 1;
        }
        if !next.is_ascii() {
            return None;
        }
        len += 1;
    }
    SECRET_KEYS
        .iter()
        .any(|key| decoded[..len].eq_ignore_ascii_case(key))
        .then_some(end + 1)
}

/// Return the byte length to consume and a quote to preserve when paired.
fn value_span(value: &str) -> (usize, Option<char>) {
    if let Some(quote) = value.chars().next().filter(|&c| matches!(c, '"' | '\'')) {
        let mut chars = value.char_indices().skip(1).peekable();
        while let Some((idx, c)) = chars.next() {
            if c == '\\' {
                chars.next();
            } else if c == quote && chars.next_if(|&(_, next)| next == quote).is_none() {
                return (idx + 1, Some(quote));
            }
        }
        return (value.len(), None);
    }
    let end = value
        .find(|c: char| c.is_whitespace() || matches!(c, ';' | ',' | ')'))
        .unwrap_or(value.len());
    (end, None)
}

/// Clamp `s` to at most `max_bytes`, truncating on a UTF-8 char boundary so the
/// result is always valid UTF-8.
fn clamp_utf8(s: &mut String, max_bytes: usize) {
    if s.len() <= max_bytes {
        return;
    }
    let mut cut = max_bytes;
    while cut > 0 && !s.is_char_boundary(cut) {
        cut -= 1;
    }
    s.truncate(cut);
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Synthetic secret value shared by the redaction tests (not a real credential).
    const SYNTHETIC_SECRET: &str = "hunter2-synthetic";

    #[test]
    fn redact_neutralizes_uri_userinfo() {
        let raw = format!(
            "connect failed: postgres://user-synthetic:{pw}@host.invalid/db",
            pw = SYNTHETIC_SECRET
        );
        let r = redact(&raw);
        assert!(!r.contains(SYNTHETIC_SECRET), "secret leaked: {r}");
        assert!(
            !r.contains(&format!("user-synthetic:{SYNTHETIC_SECRET}")),
            "userinfo leaked: {r}"
        );
        assert!(r.contains(REDACTED_TOKEN), "missing token: {r}");
    }

    #[test]
    fn redact_neutralizes_kv_password() {
        let raw = "FATAL: password=hunter2-synthetic (auth)";
        let r = redact(raw);
        assert!(!r.contains("hunter2-synthetic"));
        assert!(r.contains("password="));
        assert!(r.contains(REDACTED_TOKEN));
    }

    #[test]
    fn redact_is_idempotent() {
        let raw = "token=abc-123-synthetic and password=x";
        let once = redact(raw);
        let twice = redact(&once);
        assert_eq!(once, twice, "redact must be idempotent on its own output");
    }

    #[test]
    fn redact_quoted_value_and_idempotent() {
        let raw = r#"password="hunter2-synthetic" x"#;
        let once = redact(raw);
        assert!(!once.contains("hunter2-synthetic"), "{once}");
        // Quoted form preserved, inner redacted.
        assert!(once.contains(r#""[REDACTED]""#), "{once}");
        let twice = redact(&once);
        assert_eq!(once, twice, "quoted redact must be idempotent");
    }

    #[test]
    fn redact_spaced_assignments_and_quoted_values() {
        let cases = [
            (
                "auth failed: PASSWORD \t= synthetic-one; token\n :\t synthetic-two (retry)",
                "auth failed: PASSWORD \t= [REDACTED]; token\n :\t [REDACTED] (retry)",
            ),
            (
                r#"{"Password": "synthetic a \"quoted\" b", "api_key" : "synthetic c \\"}"#,
                r#"{"Password": "[REDACTED]", "api_key" : "[REDACTED]"}"#,
            ),
            (
                r#"{"\u0050assw\u006frd": "synthetic text", "api\u005fkey": "synthetic key"}"#,
                r#"{"\u0050assw\u006frd": "[REDACTED]", "api\u005fkey": "[REDACTED]"}"#,
            ),
            (
                r"passwd = 'synthetic with an escaped \' quote', pwd: synthetic-two",
                &format!("passwd = '{REDACTED_TOKEN}', pwd: {REDACTED_TOKEN}"),
            ),
            (
                r#"password = 'synthetic'' tail', token: "synthetic"" end""#,
                r#"password = '[REDACTED]', token: "[REDACTED]""#,
            ),
            (
                r#"credential = "unterminated synthetic value"#,
                "credential = [REDACTED]",
            ),
        ];
        for (raw, expected) in cases {
            assert_eq!(redact(raw), expected);
            assert_eq!(redact(expected), expected);
        }
    }

    #[test]
    fn redact_uses_the_last_at_sign_in_each_uri_authority() {
        let raw =
            "driver postgres://synthetic-user:synthetic@part@host.invalid:5432/path@file?x=y@z; \
                   next postgres://synthetic-user:synthetic@part@[::1]:5432/db";
        let expected = "driver postgres://[REDACTED]@host.invalid:5432/path@file?x=y@z; \
                        next postgres://[REDACTED]@[::1]:5432/db";
        assert_eq!(redact(raw), expected);
        assert_eq!(redact(expected), expected);
    }

    #[test]
    fn redact_preserves_ordinary_text_and_at_signs_outside_uri_authorities() {
        let raw = "Ordinary password prompt, tokenizer=ok and passwdCount: 1. \
                   postgres://host.invalid then user@example.invalid; \
                   postgres://host.invalid/path@file postgres://host.invalid?x=y@z \
                   postgres://host.invalid#fragment@name";
        assert_eq!(redact(raw), raw);
    }

    #[test]
    fn redact_preserves_escaped_nonsecret_json_keys() {
        let raw = r#"{"passw\u006frdHint": "ordinary text", "prefixed\"password": "kept"}"#;
        assert_eq!(redact(raw), raw);
    }

    #[test]
    fn deserialize_redacts_untrusted_error_fields_with_utf8_bounds() {
        let tail = "é".repeat(MESSAGE_MAX);
        let error: ContractError = serde_json::from_value(serde_json::json!({
            "category": "auth_permission",
            "retry": "never",
            "label": format!("password = synthetic-label {tail}"),
            "engine_code": format!("pwd: 'synthetic code' {tail}"),
            "redacted_message": format!(r#"note {{"token": "synthetic message"}} {tail}"#),
        }))
        .unwrap();
        assert_eq!(
            error.label.as_str(),
            format!("password = {REDACTED_TOKEN} {}", "é".repeat(21))
        );
        assert_eq!(
            error.engine_code.as_ref().unwrap().as_str(),
            format!("pwd: '[REDACTED]' {}", "é".repeat(23))
        );
        assert!(error
            .redacted_message
            .as_str()
            .starts_with(r#"note {"token": "[REDACTED]"} "#));
        assert_eq!(error.redacted_message.as_str().len(), MESSAGE_MAX - 1);
        let wire = serde_json::to_string(&error).unwrap();
        assert_eq!(serde_json::from_str::<ContractError>(&wire).unwrap(), error);
    }

    #[test]
    fn sqlstate_validates_shape() {
        assert!(SqlState::new("08001").is_some());
        assert!(SqlState::new("42P01").is_some());
        assert!(SqlState::new("42p01").is_some()); // upper-cased
        assert!(SqlState::new("4201").is_none()); // too short
        assert!(SqlState::new("42010X").is_none()); // too long / non-alnum
        assert!(SqlState::new("4201!").is_none());
    }

    #[test]
    fn short_text_clamps_length() {
        let big = "x".repeat(SHORT_TEXT_MAX + 50);
        let s = ShortText::new(&big);
        assert!(s.as_str().len() <= SHORT_TEXT_MAX);
    }

    #[test]
    fn message_clamps_length() {
        let big = "a".repeat(MESSAGE_MAX + 1000);
        let m = RedactedMessage::redact(&big);
        assert!(m.as_str().len() <= MESSAGE_MAX);
    }

    #[test]
    fn error_does_not_carry_raw_secret() {
        let raw = format!(
            "auth error: password={pw} uri postgres://u:{pw}@host.invalid/db",
            pw = SYNTHETIC_SECRET
        );
        let e = ContractError::new(
            ErrorCategory::AuthPermission,
            RetryClassification::Never,
            &raw,
            Some("28P01"),
            Some("E2801"),
            "auth_failed",
        );
        assert!(!e.redacted_message.as_str().contains(SYNTHETIC_SECRET));
        assert_eq!(e.sqlstate.as_ref().unwrap().as_str(), "28P01");
        assert_eq!(e.engine_code.as_ref().unwrap().as_str(), "E2801");
        assert_eq!(e.label.as_str(), "auth_failed");
    }
}
