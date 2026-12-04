use serde::Serialize;
use uuid::Uuid;

use super::{Artifact, Listing};

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Proxy<'a> {
    id: String,
    all_index: i8,
    category_index: i8,
    category: &'a str,
    url: String,
    port: String,
    user: &'a str,
    pass: &'a str,
    #[serde(rename = "type")]
    kind: &'static str,
}

pub fn render(listings: &[Listing]) -> Result<Artifact, String> {
    let proxies: Vec<Proxy> = listings
        .iter()
        .flat_map(|listing| {
            listing.proxies.iter().map(|proxy| Proxy {
                id: Uuid::new_v4().to_string(),
                all_index: -1,
                category_index: -1,
                category: &listing.name,
                url: proxy.host.to_string(),
                port: proxy.port.to_string(),
                user: &proxy.username,
                pass: &proxy.password,
                kind: "HTTP",
            })
        })
        .collect();
    let bytes = serde_json::to_vec_pretty(&proxies).map_err(|err| err.to_string())?;
    Ok(Artifact {
        name: "proxybench-aycd.json".into(),
        bytes,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::country::Country;
    use crate::export::tests::{bucket, listings, tags};

    #[test]
    fn render_serializes_the_schema_with_categories_and_unique_v4_ids() {
        let mut first = bucket("192.0.2.10", 1);
        first.proxies[0].password = "secret:with:colons".into();
        first.country = Country::parse("fr");
        let mut second = bucket("198.51.100.10", 1);
        second.country = None;
        let buckets = [first, second];
        let mut named = listings(&buckets, &tags(&["Residential"]));
        named[1] = listings(&buckets[1..], &[]).remove(0);
        let artifact = render(&named).unwrap();
        assert!(artifact.bytes.windows(4).any(|window| window == b"\n  {"));
        let rows: Vec<serde_json::Value> = serde_json::from_slice(&artifact.bytes).unwrap();
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0]["allIndex"], -1);
        assert_eq!(rows[0]["categoryIndex"], -1);
        assert_eq!(rows[0]["category"], "residential_FR_192.0.2.0_24_1");
        assert_eq!(rows[0]["url"], "192.0.2.10");
        assert_eq!(rows[0]["port"], "8080");
        assert_eq!(rows[0]["user"], "user");
        assert_eq!(rows[0]["pass"], "secret:with:colons");
        assert_eq!(rows[0]["type"], "HTTP");
        assert_eq!(rows[1]["category"], "XX_198.51.100.0_24_1");
        let first = rows[0]["id"].as_str().unwrap();
        let second = rows[1]["id"].as_str().unwrap();
        assert_ne!(first, second);
        assert_eq!(Uuid::parse_str(first).unwrap().get_version_num(), 4);
        assert_eq!(Uuid::parse_str(second).unwrap().get_version_num(), 4);
    }
}
