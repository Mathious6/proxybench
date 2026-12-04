use std::collections::{BTreeMap, HashMap};
use std::fs;
use std::io::ErrorKind;
use std::path::PathBuf;

use crate::secure_file;
use crate::subnet::Subnet;
use crate::tag::{self, Tag};

#[derive(Clone, Default)]
pub struct Notes {
    tags: HashMap<Subnet, Vec<Tag>>,
}

impl Notes {
    pub fn tags(&self, subnet: Subnet) -> &[Tag] {
        self.tags
            .get(&subnet)
            .map(Vec::as_slice)
            .unwrap_or_default()
    }

    pub fn set_tags(&mut self, subnet: Subnet, tags: Vec<Tag>) {
        if tags.is_empty() {
            self.tags.remove(&subnet);
        } else {
            self.tags.insert(subnet, tag::unique(tags));
        }
    }

    pub fn forget(&mut self, subnets: &[Subnet]) {
        for subnet in subnets {
            self.tags.remove(subnet);
        }
    }
}

#[derive(Default, serde::Serialize, serde::Deserialize)]
struct Disk {
    #[serde(default)]
    tags: BTreeMap<String, Vec<String>>,
}

pub struct NotesFile {
    path: PathBuf,
}

impl NotesFile {
    pub fn new(path: PathBuf) -> Self {
        Self { path }
    }

    pub fn load(&self) -> Result<Notes, String> {
        let bytes = match fs::read(&self.path) {
            Ok(bytes) => bytes,
            Err(err) if err.kind() == ErrorKind::NotFound => return Ok(Notes::default()),
            Err(err) => return Err(err.to_string()),
        };
        let disk: Disk = serde_json::from_slice(&bytes).map_err(|err| err.to_string())?;
        Ok(Notes {
            tags: disk
                .tags
                .into_iter()
                .filter_map(|(cidr, values)| {
                    let tags: Vec<Tag> = values
                        .iter()
                        .filter_map(|value| Tag::parse(value))
                        .collect();
                    Some((Subnet::parse_cidr(&cidr)?, tags))
                })
                .filter(|(_, tags)| !tags.is_empty())
                .collect(),
        })
    }

    pub fn save(&self, notes: &Notes) -> Result<(), String> {
        let disk = Disk {
            tags: notes
                .tags
                .iter()
                .map(|(subnet, tags)| {
                    (
                        subnet.cidr(),
                        tags.iter().map(|tag| tag.as_str().to_string()).collect(),
                    )
                })
                .collect(),
        };
        let bytes = serde_json::to_vec_pretty(&disk).map_err(|err| err.to_string())?;
        secure_file::write_atomic(&self.path, &bytes)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_file() -> (PathBuf, NotesFile) {
        let dir = std::env::temp_dir().join(format!(
            "proxybench-notes-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let file = NotesFile::new(dir.join("tags.json"));
        (dir, file)
    }

    fn subnet(cidr: &str) -> Subnet {
        Subnet::parse_cidr(cidr).unwrap()
    }

    fn tag_names(notes: &Notes, cidr: &str) -> Vec<String> {
        notes
            .tags(subnet(cidr))
            .iter()
            .map(|tag| tag.as_str().to_string())
            .collect()
    }

    #[test]
    fn set_tags_dedupes_and_clears_when_empty() {
        let mut notes = Notes::default();
        let tags = ["isp", "ISP", "mobile"].map(|raw| Tag::parse(raw).unwrap());
        notes.set_tags(subnet("192.0.2.0/24"), tags.to_vec());
        assert_eq!(tag_names(&notes, "192.0.2.0/24"), ["isp", "mobile"]);
        notes.set_tags(subnet("192.0.2.0/24"), Vec::new());
        assert!(notes.tags.is_empty());
    }

    #[test]
    fn forget_drops_the_notes_of_removed_subnets_only() {
        let mut notes = Notes::default();
        notes.set_tags(subnet("192.0.2.0/24"), vec![Tag::parse("isp").unwrap()]);
        notes.set_tags(subnet("198.51.100.0/24"), vec![Tag::parse("eu").unwrap()]);
        notes.forget(&[subnet("192.0.2.0/24")]);
        assert!(tag_names(&notes, "192.0.2.0/24").is_empty());
        assert_eq!(tag_names(&notes, "198.51.100.0/24"), ["eu"]);
    }

    #[test]
    fn file_roundtrips_and_a_missing_file_is_empty() {
        let (dir, file) = temp_file();
        assert!(file.load().unwrap().tags.is_empty());
        let mut notes = Notes::default();
        notes.set_tags(subnet("192.0.2.0/24"), vec![Tag::parse("isp").unwrap()]);
        file.save(&notes).unwrap();
        assert_eq!(tag_names(&file.load().unwrap(), "192.0.2.0/24"), ["isp"]);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn load_reads_the_current_tags_file_and_skips_what_does_not_parse() {
        let (dir, file) = temp_file();
        fs::create_dir_all(&dir).unwrap();
        fs::write(
            &file.path,
            r#"{"tags":{"192.0.2.0/24":["isp"," ","eu"],"nope":["x"],"198.51.100.0/24":[" "]},"later":1}"#,
        )
        .unwrap();
        let notes = file.load().unwrap();
        assert_eq!(tag_names(&notes, "192.0.2.0/24"), ["isp", "eu"]);
        assert_eq!(notes.tags.len(), 1);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn load_rejects_corrupt_json() {
        let (dir, file) = temp_file();
        fs::create_dir_all(&dir).unwrap();
        fs::write(&file.path, "{not json").unwrap();
        assert!(file.load().is_err());
        let _ = fs::remove_dir_all(&dir);
    }
}
