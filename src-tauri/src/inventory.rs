use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::net::Ipv4Addr;

use crate::country::Country;
use crate::health::Health;
use crate::measurement::Probe;
use crate::proxy::ProxyLine;
use crate::subnet::{Group, Subnet};

#[derive(Clone)]
pub struct Bucket {
    pub subnet: Subnet,
    pub proxies: Vec<ProxyLine>,
    pub country: Option<Country>,
    pub health: Option<Health>,
    pub probe: Option<Probe>,
    pub revision: u64,
}

impl Bucket {
    pub fn new(subnet: Subnet, proxies: Vec<ProxyLine>, country: Option<Country>) -> Self {
        let mut bucket = Self {
            subnet,
            proxies: Vec::new(),
            country,
            health: None,
            probe: None,
            revision: 0,
        };
        bucket.absorb(proxies);
        bucket
    }

    fn absorb(&mut self, incoming: Vec<ProxyLine>) -> bool {
        let before = self.proxies.len();
        for proxy in incoming {
            if !self
                .proxies
                .iter()
                .any(|known| known.source == proxy.source)
            {
                self.proxies.push(proxy);
            }
        }
        self.proxies.len() > before
    }

    pub fn grow(&mut self, incoming: Vec<ProxyLine>) -> bool {
        if !self.absorb(incoming) {
            return false;
        }
        self.health = None;
        self.probe = None;
        true
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Stamp {
    pub subnet: Subnet,
    pub revision: u64,
}

impl Bucket {
    pub fn stamp(&self) -> Stamp {
        Stamp {
            subnet: self.subnet,
            revision: self.revision,
        }
    }
}

pub struct Merge {
    pub added: Vec<String>,
    pub grown: Vec<String>,
}

#[derive(Clone, Default)]
pub struct Inventory {
    buckets: BTreeMap<Subnet, Bucket>,
    revisions: u64,
}

impl Inventory {
    pub fn restore(buckets: Vec<Bucket>) -> Self {
        Self {
            buckets: buckets
                .into_iter()
                .map(|bucket| (bucket.subnet, bucket))
                .collect(),
            revisions: 0,
        }
    }

    fn next_revision(&mut self) -> u64 {
        self.revisions += 1;
        self.revisions
    }

    pub fn merge(&mut self, groups: Vec<Group>) -> Merge {
        let mut merge = Merge {
            added: Vec::new(),
            grown: Vec::new(),
        };
        for group in groups {
            let cidr = group.subnet.cidr();
            let revision = self.next_revision();
            match self.buckets.get_mut(&group.subnet) {
                Some(bucket) => {
                    if bucket.grow(group.proxies) {
                        bucket.revision = revision;
                        merge.grown.push(cidr);
                    }
                }
                None => {
                    let mut bucket = Bucket::new(group.subnet, group.proxies, None);
                    bucket.revision = revision;
                    self.buckets.insert(group.subnet, bucket);
                    merge.added.push(cidr);
                }
            }
        }
        merge
    }

    pub fn remove(&mut self, subnets: &[Subnet]) {
        for subnet in subnets {
            self.buckets.remove(subnet);
        }
    }

    pub fn record_check(&mut self, stamp: Stamp, health: Health) {
        if let Some(bucket) = self.current(stamp) {
            bucket.health = Some(health);
        }
    }

    pub fn record_probe(&mut self, stamp: Stamp, probe: Probe, health: Health) {
        if let Some(bucket) = self.current(stamp) {
            bucket.health = Some(health);
            bucket.probe = Some(probe);
        }
    }

    fn current(&mut self, stamp: Stamp) -> Option<&mut Bucket> {
        self.buckets
            .get_mut(&stamp.subnet)
            .filter(|bucket| bucket.revision == stamp.revision)
    }

    pub fn unlocated_hosts(&self) -> Vec<Ipv4Addr> {
        self.buckets
            .values()
            .filter(|bucket| bucket.country.is_none())
            .filter_map(|bucket| bucket.proxies.first().map(|proxy| proxy.host))
            .collect()
    }

    pub fn record_countries(&mut self, countries: &HashMap<Subnet, Country>) {
        for (subnet, country) in countries {
            if let Some(bucket) = self.buckets.get_mut(subnet) {
                bucket.country = Some(country.clone());
            }
        }
    }

    pub fn get(&self, subnet: Subnet) -> Option<&Bucket> {
        self.buckets.get(&subnet)
    }

    pub fn buckets(&self) -> Vec<Bucket> {
        self.buckets.values().cloned().collect()
    }

    pub fn scope(&self, cidrs: Option<Vec<String>>) -> Result<Vec<Bucket>, String> {
        let Some(cidrs) = cidrs else {
            return Ok(self.buckets());
        };
        let subnets = parse_subnets(&cidrs)?;
        subnets
            .into_iter()
            .map(|subnet| {
                self.buckets
                    .get(&subnet)
                    .cloned()
                    .ok_or_else(|| "Unknown subnet.".to_string())
            })
            .collect()
    }
}

pub fn parse_subnets(cidrs: &[String]) -> Result<BTreeSet<Subnet>, String> {
    if cidrs.is_empty() {
        return Err("Select at least one subnet.".into());
    }
    cidrs
        .iter()
        .map(|cidr| Subnet::parse_cidr(cidr).ok_or_else(|| "Unknown subnet.".to_string()))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::failure::Failures;
    use crate::subnet::by_slash24;

    fn proxy(host: &str) -> ProxyLine {
        ProxyLine {
            host: host.parse().unwrap(),
            port: 8080,
            username: "user".into(),
            password: "pass".into(),
            source: format!("{host}:8080:user:pass"),
        }
    }

    fn spaced(host: &str) -> ProxyLine {
        let mut padded = proxy(host);
        padded.source = format!("  {host}:8080:user:pass  ");
        padded
    }

    fn probe(at: u64, ok: usize, tested: usize) -> Probe {
        Probe {
            at,
            ok,
            tested,
            connect_p50: Some(10.0),
            connect_p95: Some(20.0),
            ttfb_p50: Some(30.0),
            ttfb_p95: Some(40.0),
        }
    }

    fn health(at: u64, ok: usize, tested: usize) -> Health {
        Health::new(ok, tested, Failures::default(), at)
    }

    fn stamp(inventory: &Inventory, host: &str) -> Stamp {
        inventory
            .get(subnet(host))
            .map(Bucket::stamp)
            .unwrap_or(Stamp {
                subnet: subnet(host),
                revision: 0,
            })
    }

    fn subnet(host: &str) -> Subnet {
        Subnet::from_host(host.parse().unwrap())
    }

    fn only_bucket(inventory: &Inventory) -> Bucket {
        inventory.buckets().into_iter().next().unwrap()
    }

    #[test]
    fn merge_reports_added_and_grown_subnets() {
        let mut inventory = Inventory::default();
        let first = inventory.merge(by_slash24(vec![proxy("192.0.2.10"), proxy("198.51.100.2")]));
        assert_eq!(first.added, vec!["192.0.2.0/24", "198.51.100.0/24"]);
        assert!(first.grown.is_empty());
        let second = inventory.merge(by_slash24(vec![
            proxy("192.0.2.10"),
            proxy("192.0.2.11"),
            spaced("192.0.2.10"),
            proxy("203.0.113.5"),
        ]));
        assert_eq!(second.added, vec!["203.0.113.0/24"]);
        assert_eq!(second.grown, vec!["192.0.2.0/24"]);
        let grown = inventory.get(subnet("192.0.2.10")).unwrap();
        assert_eq!(grown.proxies.len(), 3);
    }

    #[test]
    fn results_for_a_subnet_removed_and_imported_again_are_ignored() {
        let mut inventory = Inventory::default();
        inventory.merge(by_slash24(vec![proxy("192.0.2.10")]));
        let started = inventory.get(subnet("192.0.2.10")).unwrap().stamp();
        inventory.remove(&[subnet("192.0.2.10")]);
        inventory.merge(by_slash24(vec![proxy("192.0.2.10")]));
        inventory.record_check(started, health(1, 1, 1));
        assert_eq!(only_bucket(&inventory).health, None);
    }

    #[test]
    fn unlocated_hosts_list_one_host_per_subnet_without_country() {
        let mut inventory = Inventory::default();
        inventory.merge(by_slash24(vec![
            proxy("192.0.2.10"),
            proxy("192.0.2.11"),
            proxy("198.51.100.2"),
        ]));
        let mut located = HashMap::new();
        located.insert(subnet("198.51.100.2"), Country::parse("DE").unwrap());
        inventory.record_countries(&located);
        assert_eq!(
            inventory.unlocated_hosts(),
            vec!["192.0.2.10".parse::<Ipv4Addr>().unwrap()]
        );
    }

    #[test]
    fn results_for_a_subnet_that_grew_since_the_run_started_are_ignored() {
        let mut inventory = Inventory::default();
        inventory.merge(by_slash24(vec![proxy("192.0.2.10")]));
        let started = inventory.get(subnet("192.0.2.10")).unwrap().stamp();
        inventory.merge(by_slash24(vec![proxy("192.0.2.11")]));
        inventory.record_probe(started, probe(1, 1, 1), health(1, 1, 1));
        inventory.record_check(started, health(1, 1, 1));
        let bucket = only_bucket(&inventory);
        assert_eq!(bucket.health, None);
        assert_eq!(bucket.probe, None);
        assert_ne!(bucket.revision, started.revision);
        inventory.record_check(bucket.stamp(), health(2, 1, 1));
        assert_eq!(only_bucket(&inventory).health, Some(health(2, 1, 1)));
    }

    #[test]
    fn merge_clears_health_and_probe_when_a_subnet_grows() {
        let mut inventory = Inventory::default();
        inventory.merge(by_slash24(vec![proxy("192.0.2.10")]));
        inventory.record_probe(
            stamp(&inventory, "192.0.2.10"),
            probe(42, 1, 1),
            health(42, 1, 1),
        );
        assert!(only_bucket(&inventory).health.is_some());
        assert!(only_bucket(&inventory).probe.is_some());
        inventory.merge(by_slash24(vec![proxy("192.0.2.11")]));
        let bucket = only_bucket(&inventory);
        assert_eq!(bucket.health, None);
        assert_eq!(bucket.probe, None);
    }

    #[test]
    fn merge_keeps_results_when_nothing_new_arrives() {
        let mut inventory = Inventory::default();
        inventory.merge(by_slash24(vec![proxy("192.0.2.10")]));
        inventory.record_probe(
            stamp(&inventory, "192.0.2.10"),
            probe(42, 1, 1),
            health(42, 1, 1),
        );
        let merge = inventory.merge(by_slash24(vec![proxy("192.0.2.10")]));
        assert!(merge.grown.is_empty());
        assert_eq!(only_bucket(&inventory).probe, Some(probe(42, 1, 1)));
    }

    #[test]
    fn record_check_sets_health_and_leaves_probe() {
        let mut inventory = Inventory::default();
        inventory.merge(by_slash24(vec![proxy("192.0.2.10")]));
        inventory.record_probe(
            stamp(&inventory, "192.0.2.10"),
            probe(1, 1, 1),
            health(1, 1, 1),
        );
        inventory.record_check(
            stamp(&inventory, "192.0.2.10"),
            Health::new(0, 2, Failures::default(), 99),
        );
        let bucket = only_bucket(&inventory);
        assert_eq!(
            bucket.health,
            Some(Health::new(0, 2, Failures::default(), 99))
        );
        assert_eq!(bucket.probe, Some(probe(1, 1, 1)));
    }

    #[test]
    fn record_probe_also_updates_health() {
        let mut inventory = Inventory::default();
        inventory.merge(by_slash24(vec![proxy("192.0.2.10")]));
        inventory.record_probe(
            stamp(&inventory, "192.0.2.10"),
            probe(7, 3, 4),
            health(7, 3, 4),
        );
        assert_eq!(
            only_bucket(&inventory).health,
            Some(Health::new(3, 4, Failures::default(), 7))
        );
    }

    #[test]
    fn records_ignore_unknown_subnets() {
        let mut inventory = Inventory::default();
        inventory.merge(by_slash24(vec![proxy("192.0.2.10")]));
        inventory.record_probe(
            stamp(&inventory, "198.51.100.2"),
            probe(1, 1, 1),
            health(1, 1, 1),
        );
        inventory.record_check(
            stamp(&inventory, "198.51.100.2"),
            Health::new(1, 1, Failures::default(), 1),
        );
        assert_eq!(only_bucket(&inventory).probe, None);
    }

    #[test]
    fn remove_drops_the_given_subnets_only() {
        let mut inventory = Inventory::default();
        inventory.merge(by_slash24(vec![
            proxy("192.0.2.10"),
            proxy("198.51.100.2"),
            proxy("203.0.113.9"),
        ]));
        inventory.remove(&[subnet("192.0.2.10"), subnet("198.51.100.2")]);
        assert_eq!(inventory.buckets().len(), 1);
        assert_eq!(inventory.buckets()[0].subnet.cidr(), "203.0.113.0/24");
    }

    #[test]
    fn record_countries_refreshes_known_subnets_only() {
        let mut inventory = Inventory::default();
        let mut initial = HashMap::new();
        initial.insert(
            Subnet::parse_cidr("192.0.2.0/24").unwrap(),
            Country::parse("FR").unwrap(),
        );
        initial.insert(
            Subnet::parse_cidr("198.51.100.0/24").unwrap(),
            Country::parse("DE").unwrap(),
        );
        inventory.merge(by_slash24(vec![proxy("192.0.2.10"), proxy("198.51.100.2")]));
        inventory.record_countries(&initial);
        let mut refreshed = HashMap::new();
        refreshed.insert(
            Subnet::parse_cidr("192.0.2.0/24").unwrap(),
            Country::parse("US").unwrap(),
        );
        refreshed.insert(
            Subnet::parse_cidr("203.0.113.0/24").unwrap(),
            Country::parse("NL").unwrap(),
        );
        inventory.record_countries(&refreshed);
        let buckets = inventory.buckets();
        assert_eq!(buckets.len(), 2);
        assert_eq!(buckets[0].country.as_deref(), Some("US"));
        assert_eq!(buckets[1].country.as_deref(), Some("DE"));
    }

    #[test]
    fn scope_none_returns_all_sorted() {
        let mut inventory = Inventory::default();
        inventory.merge(by_slash24(vec![proxy("198.51.100.2"), proxy("192.0.2.10")]));
        let cidrs: Vec<_> = inventory
            .scope(None)
            .unwrap()
            .iter()
            .map(|bucket| bucket.subnet.cidr())
            .collect();
        assert_eq!(cidrs, vec!["192.0.2.0/24", "198.51.100.0/24"]);
    }

    #[test]
    fn scope_deduplicates_and_sorts_requested_subnets() {
        let mut inventory = Inventory::default();
        inventory.merge(by_slash24(vec![proxy("198.51.100.2"), proxy("192.0.2.10")]));
        let cidrs: Vec<_> = inventory
            .scope(Some(vec![
                "198.51.100.0/24".into(),
                "192.0.2.0/24".into(),
                "198.51.100.0/24".into(),
            ]))
            .unwrap()
            .iter()
            .map(|bucket| bucket.subnet.cidr())
            .collect();
        assert_eq!(cidrs, vec!["192.0.2.0/24", "198.51.100.0/24"]);
    }

    #[test]
    fn scope_rejects_empty_malformed_and_missing_subnets() {
        let mut inventory = Inventory::default();
        inventory.merge(by_slash24(vec![proxy("192.0.2.10")]));
        assert_eq!(
            inventory.scope(Some(Vec::new())).err().as_deref(),
            Some("Select at least one subnet.")
        );
        assert_eq!(
            inventory
                .scope(Some(vec!["192.0.2.10/24".into()]))
                .err()
                .as_deref(),
            Some("Unknown subnet.")
        );
        assert_eq!(
            inventory
                .scope(Some(vec!["198.51.100.0/24".into()]))
                .err()
                .as_deref(),
            Some("Unknown subnet.")
        );
    }
}
