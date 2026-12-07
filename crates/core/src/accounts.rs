//! WP-203: accounts. One-time link tokens (invites, password resets), password and token-expiry rules,
//! and the login rate limit. Pure rules only: the store applies them (`hrms_store::accounts`, `users`).
use chrono::{DateTime, Duration, Utc};
use rand::RngCore;
use serde::Serialize;
use sha2::{Digest, Sha256};
use uuid::Uuid;

use crate::{Error, FieldError, Result};

/// Shortest accepted password, in characters.
pub const PASSWORD_MIN_CHARS: usize = 10;
/// Longest accepted password, in characters.
pub const PASSWORD_MAX_CHARS: usize = 256;
/// Sessions from sign-in, invite acceptance and password reset last this many days.
pub const SESSION_DAYS: i64 = 30;
/// Longest lifetime, in days, that `expires_in_days` on `POST /tokens` may ask for.
pub const TOKEN_MAX_DAYS: i64 = 365;
/// Failed sign-ins for one email within the window that stop `login` before the password is checked.
pub const LOGIN_EMAIL_LIMIT: usize = 5;
/// Failed sign-ins from one client IP within the window that stop `login`.
pub const LOGIN_IP_LIMIT: usize = 20;
/// Length of the failed sign-in window, in minutes.
pub const LOGIN_WINDOW_MINUTES: i64 = 15;

/// What a one-time link is for. Stored as `link_tokens.purpose`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LinkPurpose {
    Invite,
    PasswordReset,
}

impl LinkPurpose {
    /// The value stored in `link_tokens.purpose`.
    pub fn as_str(self) -> &'static str {
        match self {
            LinkPurpose::Invite => "invite",
            LinkPurpose::PasswordReset => "password_reset",
        }
    }

    /// When a link of this purpose issued at `issued_at` stops working: invites 7 days, resets 1 hour.
    pub fn expires_at(self, issued_at: DateTime<Utc>) -> DateTime<Utc> {
        match self {
            LinkPurpose::Invite => issued_at + Duration::days(7),
            LinkPurpose::PasswordReset => issued_at + Duration::hours(1),
        }
    }
}

/// An invite that was issued. The plain link token is never part of this value; it goes only into the email.
#[derive(Debug, Clone, Serialize)]
pub struct Invite {
    pub user_id: Uuid,
    pub email: String,
    pub expires_at: DateTime<Utc>,
}

/// What an invitee sees before setting a password (`GET /public/invites/{token}`).
#[derive(Debug, Clone, Serialize)]
pub struct InviteView {
    pub email: String,
    pub display_name: String,
    pub organization_name: String,
    pub expires_at: DateTime<Utc>,
}

fn hex_encode(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// SHA-256 of `s` as 64 lowercase hex characters. Link tokens and API tokens are stored in this form.
pub fn sha256_hex(s: &str) -> String {
    hex_encode(&Sha256::digest(s.as_bytes()))
}

/// A new one-time link token as `(plain, hash)`. The plain token is 32 random bytes as 64 hex
/// characters and goes only into the email; the hash (`sha256_hex(plain)`) is what gets stored.
pub fn new_link_token() -> (String, String) {
    let mut bytes = [0u8; 32];
    rand::rng().fill_bytes(&mut bytes);
    let plain = hex_encode(&bytes);
    let hash = sha256_hex(&plain);
    (plain, hash)
}

/// The stored form of a plain link token presented by a caller.
pub fn hash_link_token(token: &str) -> String {
    sha256_hex(token)
}

/// Checks a new password: 10 to 256 characters, and not only whitespace.
pub fn validate_password(password: &str) -> Result<()> {
    let len = password.chars().count();
    if (PASSWORD_MIN_CHARS..=PASSWORD_MAX_CHARS).contains(&len) && !password.trim().is_empty() {
        Ok(())
    } else {
        Err(Error::Validation(vec![FieldError::new(
            "password",
            "must be 10 to 256 characters and not only whitespace",
        )]))
    }
}

/// Turns the optional `expires_in_days` of `POST /tokens` into an expiry instant. `None` means the
/// token never expires. Accepts 1 to 365 days.
pub fn token_expiry(
    expires_in_days: Option<i64>,
    now: DateTime<Utc>,
) -> Result<Option<DateTime<Utc>>> {
    match expires_in_days {
        None => Ok(None),
        Some(days) if (1..=TOKEN_MAX_DAYS).contains(&days) => Ok(Some(now + Duration::days(days))),
        Some(_) => Err(Error::Validation(vec![FieldError::new(
            "expires_in_days",
            "must be between 1 and 365",
        )])),
    }
}

/// When a session token issued at `now` expires (`SESSION_DAYS` later).
pub fn session_expires_at(now: DateTime<Utc>) -> DateTime<Utc> {
    now + Duration::days(SESSION_DAYS)
}

/// True when a link can still be used: not consumed and not yet expired.
pub fn link_is_usable(
    expires_at: DateTime<Utc>,
    used_at: Option<DateTime<Utc>>,
    now: DateTime<Utc>,
) -> bool {
    used_at.is_none() && expires_at > now
}

/// The login rate limit. Given how many failures this email and this IP have in the window (each
/// count may stop at its limit), sign-in is refused before the password is checked.
pub fn login_blocked(recent_email_failures: usize, recent_ip_failures: usize) -> bool {
    recent_email_failures >= LOGIN_EMAIL_LIMIT || recent_ip_failures >= LOGIN_IP_LIMIT
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeZone;

    fn at(day: u32, hour: u32) -> DateTime<Utc> {
        Utc.with_ymd_and_hms(2026, 3, day, hour, 0, 0).unwrap()
    }

    #[test]
    fn password_table() {
        let cases = [
            ("0123456789", true),
            ("          ", false),
            ("         x", true),
            ("short", false),
            ("", false),
            (&"a".repeat(256), true),
            (&"a".repeat(257), false),
            // Multi-byte characters count once each: 10 of them is still valid.
            ("ééééééééé é", true),
        ];
        for (pw, ok) in cases {
            assert_eq!(validate_password(pw).is_ok(), ok, "{pw:?}");
        }
        match validate_password("short") {
            Err(Error::Validation(f)) => assert_eq!(f[0].field, "password"),
            other => panic!("expected validation error, got {other:?}"),
        }
    }

    #[test]
    fn link_tokens_are_64_hex_and_hash_to_their_pair() {
        let (plain, hash) = new_link_token();
        assert_eq!(plain.len(), 64);
        assert!(plain.chars().all(|c| c.is_ascii_hexdigit()));
        assert_eq!(hash.len(), 64);
        assert_eq!(hash_link_token(&plain), hash);
        assert_ne!(hash, plain);
        let (other, _) = new_link_token();
        assert_ne!(plain, other, "tokens are random");
    }

    #[test]
    fn link_lifetimes() {
        let now = at(1, 9);
        assert_eq!(LinkPurpose::Invite.expires_at(now), at(8, 9));
        assert_eq!(LinkPurpose::PasswordReset.expires_at(now), at(1, 10));
        assert_eq!(LinkPurpose::Invite.as_str(), "invite");
        assert_eq!(LinkPurpose::PasswordReset.as_str(), "password_reset");
    }

    #[test]
    fn link_usable_table() {
        let now = at(1, 9);
        let future = at(2, 9);
        let past = at(1, 8);
        let cases = [
            (future, None, true),
            (future, Some(past), false),
            (past, None, false),
            (now, None, false),
        ];
        for (expires, used, ok) in cases {
            assert_eq!(link_is_usable(expires, used, now), ok, "{expires} {used:?}");
        }
    }

    #[test]
    fn token_expiry_table() {
        let now = at(1, 9);
        assert_eq!(token_expiry(None, now).unwrap(), None);
        assert_eq!(token_expiry(Some(1), now).unwrap(), Some(at(2, 9)));
        assert_eq!(
            token_expiry(Some(365), now).unwrap(),
            Some(now + Duration::days(365))
        );
        for bad in [0, -1, 366] {
            match token_expiry(Some(bad), now) {
                Err(Error::Validation(f)) => assert_eq!(f[0].field, "expires_in_days"),
                other => panic!("{bad}: expected validation error, got {other:?}"),
            }
        }
    }

    #[test]
    fn sessions_last_thirty_days() {
        assert_eq!(session_expires_at(at(1, 9)), at(31, 9));
    }

    #[test]
    fn login_rate_limit_table() {
        let cases = [
            (0, 0, false),
            (4, 19, false),
            (5, 0, true),
            (0, 20, true),
            (9, 25, true),
        ];
        for (email, ip, blocked) in cases {
            assert_eq!(login_blocked(email, ip), blocked, "email {email}, ip {ip}");
        }
    }
}
