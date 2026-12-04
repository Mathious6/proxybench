use std::fmt;

use url::Url;

const NAME_LIMIT: usize = 32;

#[derive(Clone, Debug)]
pub struct OwnerName(String);

impl OwnerName {
    pub fn parse(raw: &str) -> Result<Self, String> {
        let value = raw.trim();
        if value.is_empty() {
            return Err("Enter an owner name.".into());
        }
        if value.chars().count() > NAME_LIMIT || value.chars().any(char::is_control) {
            return Err(format!(
                "Owner names are at most {NAME_LIMIT} printable characters."
            ));
        }
        Ok(Self(value.to_string()))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl PartialEq for OwnerName {
    fn eq(&self, other: &Self) -> bool {
        self.0.to_lowercase() == other.0.to_lowercase()
    }
}

impl Eq for OwnerName {}

#[derive(Clone, PartialEq, Eq)]
pub struct Webhook {
    url: String,
    host: String,
}

impl Webhook {
    pub fn parse(raw: &str) -> Result<Self, String> {
        let invalid = || "Enter an HTTPS webhook URL.".to_string();
        let url = Url::parse(raw.trim()).map_err(|_| invalid())?;
        if url.scheme() != "https" || url.authority().contains('@') {
            return Err(invalid());
        }
        let host = url
            .host_str()
            .filter(|host| !host.is_empty())
            .ok_or_else(invalid)?
            .to_string();
        Ok(Self {
            url: url.to_string(),
            host,
        })
    }

    pub fn host(&self) -> &str {
        &self.host
    }

    pub fn stored(&self) -> &str {
        &self.url
    }
}

impl fmt::Debug for Webhook {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "Webhook({})", self.host)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Owner {
    pub name: OwnerName,
    pub webhook: Option<Webhook>,
}

#[derive(Debug)]
pub enum WebhookChange {
    Keep,
    Clear,
    Set(Webhook),
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_are_trimmed_bounded_and_equal_ignoring_case() {
        assert_eq!(OwnerName::parse("  owner-a ").unwrap().as_str(), "owner-a");
        assert!(OwnerName::parse("   ").is_err());
        assert!(OwnerName::parse(&"x".repeat(33)).is_err());
        assert!(OwnerName::parse("owner\u{7}").is_err());
        assert!(OwnerName::parse(&"é".repeat(32)).is_ok());
        assert_eq!(
            OwnerName::parse("Owner-A").unwrap(),
            OwnerName::parse("owner-a").unwrap()
        );
    }

    #[test]
    fn webhooks_accept_https_urls_with_a_host_only() {
        let hook = Webhook::parse(" https://hooks.example.com/api/webhooks/1/token ").unwrap();
        assert_eq!(hook.host(), "hooks.example.com");
        assert_eq!(
            hook.stored(),
            "https://hooks.example.com/api/webhooks/1/token"
        );
        for raw in [
            "http://hooks.example.com/x",
            "https://user:pass@hooks.example.com/x",
            "hooks.example.com/x",
            "",
        ] {
            assert!(Webhook::parse(raw).is_err(), "{raw}");
        }
    }

    #[test]
    fn webhook_debug_shows_the_host_only() {
        let hook = Webhook::parse("https://hooks.example.com/api/webhooks/1/secret-token").unwrap();
        let shown = format!("{hook:?}");
        assert_eq!(shown, "Webhook(hooks.example.com)");
        assert!(!shown.contains("secret-token"));
    }
}
