use serde::{Deserialize, Serialize};

use crate::country::Country;
use crate::health::Health;
use crate::inventory::Bucket;
use crate::measurement::Probe;
use crate::notes::Notes;
use crate::owner::{Webhook, WebhookChange};

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SubnetRow {
    pub cidr: String,
    pub country: Option<Country>,
    pub quantity: usize,
    pub owner: Option<String>,
    pub tags: Vec<String>,
    pub health: Option<Health>,
    pub probe: Option<Probe>,
}

impl SubnetRow {
    pub fn new(bucket: &Bucket, notes: &Notes) -> Self {
        let cidr = bucket.subnet.cidr();
        Self {
            country: bucket.country.clone(),
            quantity: bucket.proxies.len(),
            owner: notes
                .owner_of(bucket.subnet)
                .map(|name| name.as_str().to_string()),
            tags: notes
                .tags(bucket.subnet)
                .iter()
                .map(|tag| tag.as_str().to_string())
                .collect(),
            cidr,
            health: bucket.health,
            probe: bucket.probe.clone(),
        }
    }

    pub fn list(buckets: &[Bucket], notes: &Notes) -> Vec<Self> {
        buckets
            .iter()
            .map(|bucket| Self::new(bucket, notes))
            .collect()
    }
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct OwnerView {
    pub name: String,
    pub webhook_host: Option<String>,
    pub subnets: usize,
}

impl OwnerView {
    pub fn list(notes: &Notes) -> Vec<Self> {
        notes
            .owners()
            .iter()
            .map(|owner| Self {
                name: owner.name.as_str().to_string(),
                webhook_host: owner.webhook.as_ref().map(|hook| hook.host().to_string()),
                subnets: notes.subnets_of(&owner.name),
            })
            .collect()
    }
}

#[derive(Serialize)]
pub struct OwnerBook {
    pub owners: Vec<OwnerView>,
    pub rows: Vec<SubnetRow>,
}

#[derive(Deserialize)]
#[serde(tag = "kind", rename_all = "lowercase")]
pub enum WebhookEdit {
    Keep,
    Clear,
    Set { url: String },
}

impl WebhookEdit {
    pub fn parse(self) -> Result<WebhookChange, String> {
        Ok(match self {
            Self::Keep => WebhookChange::Keep,
            Self::Clear => WebhookChange::Clear,
            Self::Set { url } => WebhookChange::Set(Webhook::parse(&url)?),
        })
    }
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ImportReport {
    pub rows: Vec<SubnetRow>,
    pub added: Vec<String>,
    pub grown: Vec<String>,
    pub skipped: usize,
    pub locating: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum RunKind {
    Check,
    Probe,
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RunProgress {
    pub kind: RunKind,
    pub done: usize,
    pub total: usize,
    pub eta_seconds: Option<u64>,
    pub rows: Vec<SubnetRow>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RunSummary {
    pub kind: RunKind,
    pub stopped: bool,
    pub rows: Vec<SubnetRow>,
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::health::Health;
    use crate::proxy::ProxyLine;
    use crate::subnet::Subnet;
    use crate::tag::Tag;

    fn bucket() -> Bucket {
        let subnet = Subnet::from_host("192.0.2.10".parse().unwrap());
        let proxy = ProxyLine {
            host: "192.0.2.10".parse().unwrap(),
            port: 8080,
            username: "user".into(),
            password: "pass".into(),
            source: "192.0.2.10:8080:user:pass".into(),
        };
        Bucket::new(subnet, vec![proxy], Country::parse("FR"))
    }

    #[test]
    fn row_serializes_camel_case_with_nullable_results() {
        let mut notes = Notes::default();
        notes.set_tags(
            Subnet::parse_cidr("192.0.2.0/24").unwrap(),
            vec![Tag::parse("isp").unwrap()],
        );
        let row = SubnetRow::new(&bucket(), &notes);
        let json = serde_json::to_value(&row).unwrap();
        assert_eq!(
            json,
            serde_json::json!({
                "cidr": "192.0.2.0/24",
                "country": "FR",
                "quantity": 1,
                "owner": null,
                "tags": ["isp"],
                "health": null,
                "probe": null
            })
        );
    }

    #[test]
    fn row_carries_health_and_probe() {
        let mut checked = bucket();
        checked.health = Some(Health::new(1, 1, crate::failure::Failures::default(), 9));
        let json = serde_json::to_value(SubnetRow::new(&checked, &Notes::default())).unwrap();
        assert_eq!(json["health"]["status"], "alive");
        assert_eq!(json["health"]["at"], 9);
    }

    #[test]
    fn owner_views_carry_the_webhook_host_but_never_its_url() {
        let mut notes = Notes::default();
        let name = crate::owner::OwnerName::parse("owner-a").unwrap();
        let hook = Webhook::parse("https://hooks.example.com/api/webhooks/1/secret-token").unwrap();
        notes.add_owner(name.clone(), Some(hook)).unwrap();
        notes.assign(&[bucket().subnet], Some(&name)).unwrap();
        let owners = serde_json::to_string(&OwnerView::list(&notes)).unwrap();
        let row = serde_json::to_string(&SubnetRow::new(&bucket(), &notes)).unwrap();
        assert_eq!(
            owners,
            r#"[{"name":"owner-a","webhookHost":"hooks.example.com","subnets":1}]"#
        );
        assert!(row.contains(r#""owner":"owner-a""#));
        assert!(!owners.contains("secret-token") && !row.contains("secret-token"));
    }

    #[test]
    fn webhook_edits_parse_from_their_kind() {
        let edit = |json: &str| serde_json::from_str::<WebhookEdit>(json).unwrap().parse();
        assert!(matches!(
            edit(r#"{"kind":"keep"}"#),
            Ok(WebhookChange::Keep)
        ));
        assert!(matches!(
            edit(r#"{"kind":"clear"}"#),
            Ok(WebhookChange::Clear)
        ));
        assert!(matches!(
            edit(r#"{"kind":"set","url":"https://hooks.example.com/x"}"#),
            Ok(WebhookChange::Set(_))
        ));
        assert!(edit(r#"{"kind":"set","url":"http://hooks.example.com/x"}"#).is_err());
    }

    #[test]
    fn run_kinds_serialize_lowercase() {
        assert_eq!(serde_json::to_value(RunKind::Check).unwrap(), "check");
        assert_eq!(serde_json::to_value(RunKind::Probe).unwrap(), "probe");
    }
}
