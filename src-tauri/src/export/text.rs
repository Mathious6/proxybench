use std::hash::{DefaultHasher, Hash, Hasher};
use std::io::{Cursor, Write};

use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipWriter};

use super::{Artifact, Listing};

pub fn render(listings: &[Listing]) -> Result<Artifact, String> {
    match listings {
        [single] => Ok(Artifact {
            name: format!("{}.txt", single.name),
            bytes: body(single).into_bytes(),
        }),
        many => Ok(Artifact {
            name: bundle_name(many),
            bytes: zip(&entries(many))?,
        }),
    }
}

fn body(listing: &Listing) -> String {
    let mut text = String::new();
    for proxy in listing.proxies {
        text.push_str(&proxy.source);
        text.push('\n');
    }
    text
}

fn total(listings: &[Listing]) -> usize {
    listings.iter().map(|listing| listing.proxies.len()).sum()
}

fn entries(listings: &[Listing]) -> Vec<(String, String)> {
    let mut entries: Vec<(String, String)> = listings
        .iter()
        .map(|listing| (format!("{}.txt", listing.name), body(listing)))
        .collect();
    entries.push((
        format!("ALL_{}.txt", total(listings)),
        entries.iter().map(|(_, text)| text.as_str()).collect(),
    ));
    entries
}

fn zip(entries: &[(String, String)]) -> Result<Vec<u8>, String> {
    let mut writer = ZipWriter::new(Cursor::new(Vec::new()));
    let options = SimpleFileOptions::default()
        .compression_method(CompressionMethod::Deflated)
        .unix_permissions(0o600);
    for (name, text) in entries {
        writer
            .start_file(name.as_str(), options)
            .map_err(zip_error)?;
        writer
            .write_all(text.as_bytes())
            .map_err(|err| zip_error(err.into()))?;
    }
    Ok(writer.finish().map_err(zip_error)?.into_inner())
}

fn zip_error(err: zip::result::ZipError) -> String {
    format!("Could not build the archive ({err})")
}

fn bundle_name(listings: &[Listing]) -> String {
    format!(
        "{}_{}subnets_{}proxies_{}.zip",
        bundle_prefix(listings),
        listings.len(),
        total(listings),
        fingerprint(listings)
    )
}

fn fingerprint(listings: &[Listing]) -> String {
    let mut cidrs: Vec<String> = listings
        .iter()
        .map(|listing| listing.subnet.cidr())
        .collect();
    cidrs.sort();
    let mut hasher = DefaultHasher::new();
    cidrs.hash(&mut hasher);
    format!("{:016x}", hasher.finish())
}

fn bundle_prefix(listings: &[Listing]) -> String {
    if let Some(stem) = uniform(listings, |listing| listing.stem.clone()).flatten() {
        return stem;
    }
    match uniform(listings, |listing| listing.country.clone()) {
        Some(Some(code)) => code,
        Some(None) => "XX".into(),
        None => "MIXED".into(),
    }
}

fn uniform<T: PartialEq>(listings: &[Listing], key: impl Fn(&Listing) -> T) -> Option<T> {
    let mut keys = listings.iter().map(key);
    let first = keys.next()?;
    keys.all(|other| other == first).then_some(first)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::export::tests::{bucket, listings, tags};
    use crate::proxy::ProxyLine;
    use std::io::Read;
    use zip::ZipArchive;

    fn read_zip(bytes: Vec<u8>) -> Vec<(String, String)> {
        let mut archive = ZipArchive::new(Cursor::new(bytes)).unwrap();
        (0..archive.len())
            .map(|index| {
                let mut file = archive.by_index(index).unwrap();
                let mut body = String::new();
                file.read_to_string(&mut body).unwrap();
                (file.name().unwrap().to_string(), body)
            })
            .collect()
    }

    #[test]
    fn single_subnet_writes_verbatim_sources() {
        let mut spaced = bucket("192.0.2.10", 0);
        spaced.proxies.push(ProxyLine {
            host: "192.0.2.10".parse().unwrap(),
            port: 8080,
            username: "user".into(),
            password: "pass".into(),
            source: "  192.0.2.10:8080:user:p:ss  ".into(),
        });
        let buckets = [spaced];
        let artifact = render(&listings(&buckets, &tags(&["isp"]))).unwrap();
        assert_eq!(artifact.name, "isp_FR_192.0.2.0_24_1.txt");
        assert_eq!(artifact.bytes, b"  192.0.2.10:8080:user:p:ss  \n");
    }

    #[test]
    fn several_subnets_bundle_each_list_plus_the_combined_list() {
        let buckets = [bucket("192.0.2.10", 2), bucket("198.51.100.2", 1)];
        let artifact = render(&listings(&buckets, &[])).unwrap();
        assert!(artifact.name.starts_with("FR_2subnets_3proxies_"));
        assert!(artifact.name.ends_with(".zip"));
        let entries = read_zip(artifact.bytes);
        assert_eq!(
            entries,
            vec![
                (
                    "FR_192.0.2.0_24_2.txt".into(),
                    "192.0.2.10:8080:user:0\n192.0.2.10:8080:user:1\n".into()
                ),
                (
                    "FR_198.51.100.0_24_1.txt".into(),
                    "198.51.100.2:8080:user:0\n".into()
                ),
                (
                    "ALL_3.txt".into(),
                    "192.0.2.10:8080:user:0\n192.0.2.10:8080:user:1\n198.51.100.2:8080:user:0\n"
                        .into()
                ),
            ]
        );
    }

    #[test]
    fn bundle_names_uniform_tagged_scopes_after_the_shared_tag_stem() {
        let buckets = [bucket("192.0.2.10", 2), bucket("198.51.100.2", 3)];
        let name = bundle_name(&listings(&buckets, &tags(&["isp"])));
        assert!(name.starts_with("isp_2subnets_5proxies_"));
    }

    #[test]
    fn bundle_names_partially_known_countries_as_mixed() {
        let mut second = bucket("198.51.100.2", 1);
        second.country = None;
        let buckets = [bucket("192.0.2.10", 1), second];
        assert!(bundle_name(&listings(&buckets, &[])).starts_with("MIXED_2subnets_2proxies_"));
    }

    #[test]
    fn bundle_names_country_less_scopes_xx() {
        let mut first = bucket("192.0.2.10", 1);
        first.country = None;
        let mut second = bucket("198.51.100.2", 2);
        second.country = None;
        let buckets = [first, second];
        assert!(bundle_name(&listings(&buckets, &[])).starts_with("XX_2subnets_3proxies_"));
    }

    #[test]
    fn bundle_names_distinguish_scopes_sharing_the_same_aggregates() {
        let first = [bucket("192.0.2.10", 3), bucket("198.51.100.2", 3)];
        let second = [bucket("192.0.2.10", 1), bucket("203.0.113.10", 5)];
        let first = bundle_name(&listings(&first, &[]));
        let second = bundle_name(&listings(&second, &[]));
        assert!(first.starts_with("FR_2subnets_6proxies_"));
        assert!(second.starts_with("FR_2subnets_6proxies_"));
        assert_ne!(first, second);
    }

    #[test]
    fn bundle_names_follow_the_scope_not_the_member_content() {
        let first = [bucket("192.0.2.10", 2), bucket("198.51.100.2", 1)];
        let second = [bucket("192.0.2.10", 3), bucket("198.51.100.2", 1)];
        assert_eq!(
            fingerprint(&listings(&first, &[])),
            fingerprint(&listings(&second, &[]))
        );
    }
}
