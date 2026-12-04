mod aycd;
mod text;

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::inventory::Bucket;
use crate::notes::Notes;
use crate::owner::OwnerName;
use crate::proxy::ProxyLine;
use crate::secure_file;
use crate::subnet::Subnet;
use crate::tag::Tag;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ExportFormat {
    Text,
    Aycd,
}

#[derive(Debug, PartialEq, Serialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum Destination {
    Folder,
    #[serde(rename_all = "camelCase")]
    File {
        extension: &'static str,
        default_name: &'static str,
    },
}

#[derive(Debug, Serialize)]
pub struct FormatSheet {
    format: ExportFormat,
    label: &'static str,
    destination: Destination,
}

#[derive(Debug, PartialEq, Serialize)]
pub struct Exported {
    pub proxies: usize,
    pub file: String,
}

pub struct Listing<'a> {
    pub name: String,
    pub stem: Option<String>,
    pub country: Option<String>,
    pub subnet: Subnet,
    pub proxies: &'a [ProxyLine],
}

pub struct Artifact {
    pub name: String,
    pub bytes: Vec<u8>,
}

impl ExportFormat {
    const ALL: [ExportFormat; 2] = [ExportFormat::Text, ExportFormat::Aycd];

    pub fn sheets() -> Vec<FormatSheet> {
        Self::ALL
            .iter()
            .map(|format| FormatSheet {
                format: *format,
                label: format.label(),
                destination: format.destination(),
            })
            .collect()
    }

    fn label(self) -> &'static str {
        match self {
            ExportFormat::Text => "TXT files",
            ExportFormat::Aycd => "AYCD JSON",
        }
    }

    fn destination(self) -> Destination {
        match self {
            ExportFormat::Text => Destination::Folder,
            ExportFormat::Aycd => Destination::File {
                extension: "json",
                default_name: "proxybench-aycd.json",
            },
        }
    }

    fn render(self, listings: &[Listing]) -> Result<Artifact, String> {
        match self {
            ExportFormat::Text => text::render(listings),
            ExportFormat::Aycd => aycd::render(listings),
        }
    }
}

pub fn export(
    format: ExportFormat,
    path: &Path,
    buckets: &[Bucket],
    notes: &Notes,
) -> Result<Exported, String> {
    if buckets.is_empty() {
        return Err("Import proxies before exporting.".into());
    }
    let listings: Vec<Listing> = buckets
        .iter()
        .map(|bucket| {
            Listing::new(
                bucket,
                notes.owner_of(bucket.subnet),
                notes.tags(bucket.subnet),
            )
        })
        .collect();
    let artifact = format.render(&listings)?;
    let target = match format.destination() {
        Destination::Folder => {
            std::fs::create_dir_all(path).map_err(|err| io_error(path, err))?;
            path.join(&artifact.name)
        }
        Destination::File { extension, .. } => with_extension(path, extension),
    };
    secure_file::write(&target, &artifact.bytes).map_err(|err| io_error(&target, err))?;
    Ok(Exported {
        proxies: listings.iter().map(|listing| listing.proxies.len()).sum(),
        file: target
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_default(),
    })
}

impl<'a> Listing<'a> {
    fn new(bucket: &'a Bucket, owner: Option<&OwnerName>, tags: &[Tag]) -> Self {
        let stem = name_stem(owner, tags);
        let country = bucket.country.as_deref().map(str::to_owned);
        let ip = bucket.subnet.network();
        let qty = bucket.proxies.len();
        let code = country.as_deref().unwrap_or("XX");
        let name = match &stem {
            Some(stem) => format!("{stem}_{code}_{ip}_24_{qty}"),
            None => format!("{code}_{ip}_24_{qty}"),
        };
        Self {
            name,
            stem,
            country,
            subnet: bucket.subnet,
            proxies: &bucket.proxies,
        }
    }
}

fn name_stem(owner: Option<&OwnerName>, tags: &[Tag]) -> Option<String> {
    let tags: Vec<String> = tags
        .iter()
        .map(|tag| sanitize(tag.as_str()))
        .filter(|part| !part.is_empty())
        .collect();
    let parts: Vec<String> = [
        owner.map(|name| sanitize(name.as_str())),
        Some(tags.join("-")),
    ]
    .into_iter()
    .flatten()
    .filter(|part| !part.is_empty())
    .collect();
    if parts.is_empty() {
        None
    } else {
        Some(parts.join("_"))
    }
}

fn sanitize(value: &str) -> String {
    let mut out = String::new();
    for ch in value.chars() {
        if ch.is_ascii_alphanumeric() {
            out.push(ch.to_ascii_lowercase());
        } else if (ch == '-' || ch == '_' || ch.is_ascii_whitespace()) && !out.ends_with('-') {
            out.push('-');
        }
    }
    while out.ends_with('-') {
        out.pop();
    }
    out
}

fn with_extension(path: &Path, extension: &str) -> PathBuf {
    if path.extension().and_then(|value| value.to_str()) == Some(extension) {
        path.to_owned()
    } else {
        let mut value = path.as_os_str().to_owned();
        value.push(".");
        value.push(extension);
        value.into()
    }
}

fn io_error(path: &Path, err: std::io::Error) -> String {
    format!("Could not write {} ({})", path.display(), err.kind())
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::country::Country;
    use std::fs;

    pub fn bucket(host: &str, n: usize) -> Bucket {
        Bucket::new(
            Subnet::from_host(host.parse().unwrap()),
            (0..n)
                .map(|i| ProxyLine {
                    host: host.parse().unwrap(),
                    port: 8080,
                    username: "user".into(),
                    password: "pass".into(),
                    source: format!("{host}:8080:user:{i}"),
                })
                .collect(),
            Country::parse("FR"),
        )
    }

    pub fn tags(values: &[&str]) -> Vec<Tag> {
        values
            .iter()
            .filter_map(|value| Tag::parse(value))
            .collect()
    }

    pub fn listings<'a>(buckets: &'a [Bucket], tags: &[Tag]) -> Vec<Listing<'a>> {
        buckets
            .iter()
            .map(|bucket| Listing::new(bucket, None, tags))
            .collect()
    }

    pub fn temp_dir() -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "proxybench-export-{}-{}",
            std::process::id(),
            uuid::Uuid::new_v4()
        ));
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn listing_name_joins_sanitized_tags_country_ip_and_qty() {
        let buckets = [bucket("203.0.113.2", 42)];
        let listing = &listings(&buckets, &tags(&["isp", "mobile"]))[0];
        assert_eq!(listing.name, "isp-mobile_FR_203.0.113.0_24_42");
    }

    #[test]
    fn listing_name_starts_with_country_when_tags_are_missing() {
        let mut unknown = bucket("192.0.2.10", 1);
        unknown.country = None;
        let buckets = [unknown, bucket("198.51.100.2", 1)];
        let named = listings(&buckets, &[]);
        assert_eq!(named[0].name, "XX_192.0.2.0_24_1");
        assert_eq!(named[1].name, "FR_198.51.100.0_24_1");
    }

    #[test]
    fn listing_name_leads_with_the_owner_before_tags() {
        let buckets = [bucket("203.0.113.2", 42)];
        let owner = OwnerName::parse("Owner A").unwrap();
        let tagged = Listing::new(&buckets[0], Some(&owner), &tags(&["isp", "mobile"]));
        assert_eq!(tagged.name, "owner-a_isp-mobile_FR_203.0.113.0_24_42");
        let untagged = Listing::new(&buckets[0], Some(&owner), &[]);
        assert_eq!(untagged.name, "owner-a_FR_203.0.113.0_24_42");
    }

    #[test]
    fn listing_name_strips_unsafe_tag_characters() {
        let mut american = bucket("198.51.100.2", 3);
        american.country = Country::parse("us");
        let buckets = [american];
        let listing = &listings(&buckets, &tags(&["ISP Mobile!", "../x"]))[0];
        assert_eq!(listing.name, "isp-mobile-x_US_198.51.100.0_24_3");
    }

    #[test]
    fn sheets_list_every_format_with_its_destination() {
        let json = serde_json::to_value(ExportFormat::sheets()).unwrap();
        assert_eq!(
            json,
            serde_json::json!([
                {"format": "text", "label": "TXT files", "destination": {"kind": "folder"}},
                {"format": "aycd", "label": "AYCD JSON", "destination": {"kind": "file", "extension": "json", "defaultName": "proxybench-aycd.json"}}
            ])
        );
    }

    #[test]
    fn export_rejects_an_empty_scope() {
        let dir = temp_dir();
        let book = Notes::default();
        assert!(export(ExportFormat::Text, &dir, &[], &book).is_err());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn export_to_a_folder_names_the_file_after_the_scope() {
        let dir = temp_dir();
        let book = Notes::default();
        let exported = export(
            ExportFormat::Text,
            &dir.join("out"),
            &[bucket("192.0.2.10", 2)],
            &book,
        )
        .unwrap();
        assert_eq!(
            exported,
            Exported {
                proxies: 2,
                file: "FR_192.0.2.0_24_2.txt".into()
            }
        );
        assert!(dir.join("out").join(&exported.file).exists());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn export_to_a_file_appends_the_format_extension() {
        let dir = temp_dir();
        let book = Notes::default();
        let exported = export(
            ExportFormat::Aycd,
            &dir.join("list.txt"),
            &[bucket("192.0.2.10", 1)],
            &book,
        )
        .unwrap();
        assert_eq!(exported.file, "list.txt.json");
        assert!(dir.join("list.txt.json").exists());
        let _ = fs::remove_dir_all(&dir);
    }

    #[cfg(unix)]
    #[test]
    fn export_overwrites_with_owner_only_permissions() {
        use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
        let dir = temp_dir();
        let path = dir.join("FR_192.0.2.0_24_1.txt");
        fs::OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(true)
            .mode(0o644)
            .open(&path)
            .unwrap();
        let book = Notes::default();
        export(ExportFormat::Text, &dir, &[bucket("192.0.2.10", 1)], &book).unwrap();
        let mode = fs::metadata(&path).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o600);
        let _ = fs::remove_dir_all(&dir);
    }
}
