use std::collections::{BTreeMap, HashMap};
use std::fs;
use std::io::ErrorKind;
use std::path::PathBuf;

use crate::owner::{Owner, OwnerName, Webhook, WebhookChange};
use crate::secure_file;
use crate::subnet::Subnet;
use crate::tag::{self, Tag};

#[derive(Clone, Default)]
pub struct Notes {
    tags: HashMap<Subnet, Vec<Tag>>,
    owners: Vec<Owner>,
    assigned: HashMap<Subnet, OwnerName>,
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
            self.assigned.remove(subnet);
        }
    }

    pub fn owners(&self) -> &[Owner] {
        &self.owners
    }

    pub fn owner_of(&self, subnet: Subnet) -> Option<&OwnerName> {
        self.assigned.get(&subnet)
    }

    pub fn subnets_of(&self, name: &OwnerName) -> usize {
        self.assigned
            .values()
            .filter(|owner| *owner == name)
            .count()
    }

    pub fn add_owner(&mut self, name: OwnerName, webhook: Option<Webhook>) -> Result<(), String> {
        if self.position(&name).is_some() {
            return Err(taken(&name));
        }
        self.owners.push(Owner { name, webhook });
        self.owners
            .sort_by_key(|owner| owner.name.as_str().to_lowercase());
        Ok(())
    }

    pub fn edit_owner(
        &mut self,
        current: &OwnerName,
        name: OwnerName,
        webhook: WebhookChange,
    ) -> Result<(), String> {
        let index = self.position(current).ok_or_else(unknown)?;
        if self.position(&name).is_some_and(|other| other != index) {
            return Err(taken(&name));
        }
        for owner in self.assigned.values_mut() {
            if owner == current {
                *owner = name.clone();
            }
        }
        let owner = &mut self.owners[index];
        owner.name = name;
        match webhook {
            WebhookChange::Keep => {}
            WebhookChange::Clear => owner.webhook = None,
            WebhookChange::Set(hook) => owner.webhook = Some(hook),
        }
        self.owners
            .sort_by_key(|owner| owner.name.as_str().to_lowercase());
        Ok(())
    }

    pub fn delete_owner(&mut self, name: &OwnerName) -> Result<(), String> {
        let index = self.position(name).ok_or_else(unknown)?;
        self.owners.remove(index);
        self.assigned.retain(|_, owner| owner != name);
        Ok(())
    }

    pub fn assign(&mut self, subnets: &[Subnet], owner: Option<&OwnerName>) -> Result<(), String> {
        let owner = match owner {
            Some(name) => Some(
                self.owners[self.position(name).ok_or_else(unknown)?]
                    .name
                    .clone(),
            ),
            None => None,
        };
        for subnet in subnets {
            match &owner {
                Some(name) => self.assigned.insert(*subnet, name.clone()),
                None => self.assigned.remove(subnet),
            };
        }
        Ok(())
    }

    fn position(&self, name: &OwnerName) -> Option<usize> {
        self.owners.iter().position(|owner| owner.name == *name)
    }
}

fn taken(name: &OwnerName) -> String {
    format!("An owner named {} already exists.", name.as_str())
}

fn unknown() -> String {
    "That owner no longer exists.".into()
}

#[derive(Default, serde::Serialize, serde::Deserialize)]
struct Disk {
    #[serde(default)]
    tags: BTreeMap<String, Vec<String>>,
    #[serde(default)]
    owners: Vec<DiskOwner>,
    #[serde(default)]
    assigned: BTreeMap<String, String>,
}

#[derive(serde::Serialize, serde::Deserialize)]
struct DiskOwner {
    name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    webhook: Option<String>,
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
        let mut notes = Notes {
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
            ..Notes::default()
        };
        for stored in disk.owners {
            if let Ok(name) = OwnerName::parse(&stored.name) {
                let webhook = stored.webhook.and_then(|raw| Webhook::parse(&raw).ok());
                let _ = notes.add_owner(name, webhook);
            }
        }
        for (cidr, owner) in disk.assigned {
            if let (Some(subnet), Ok(name)) = (Subnet::parse_cidr(&cidr), OwnerName::parse(&owner))
            {
                let _ = notes.assign(&[subnet], Some(&name));
            }
        }
        Ok(notes)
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
            owners: notes
                .owners
                .iter()
                .map(|owner| DiskOwner {
                    name: owner.name.as_str().to_string(),
                    webhook: owner.webhook.as_ref().map(|hook| hook.stored().to_string()),
                })
                .collect(),
            assigned: notes
                .assigned
                .iter()
                .map(|(subnet, owner)| (subnet.cidr(), owner.as_str().to_string()))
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

    fn name(raw: &str) -> OwnerName {
        OwnerName::parse(raw).unwrap()
    }

    fn hook() -> Webhook {
        Webhook::parse("https://hooks.example.com/api/webhooks/1/token").unwrap()
    }

    fn owner_of(notes: &Notes, cidr: &str) -> Option<String> {
        notes
            .owner_of(subnet(cidr))
            .map(|name| name.as_str().to_string())
    }

    fn with_owners() -> Notes {
        let mut notes = Notes::default();
        notes.add_owner(name("owner-b"), None).unwrap();
        notes.add_owner(name("owner-a"), Some(hook())).unwrap();
        notes
    }

    #[test]
    fn owners_are_unique_ignoring_case_and_kept_in_name_order() {
        let mut notes = with_owners();
        assert!(notes.add_owner(name("OWNER-A"), None).is_err());
        let names: Vec<&str> = notes
            .owners()
            .iter()
            .map(|owner| owner.name.as_str())
            .collect();
        assert_eq!(names, ["owner-a", "owner-b"]);
    }

    #[test]
    fn assign_sets_and_clears_one_owner_per_subnet() {
        let mut notes = with_owners();
        let both = [subnet("192.0.2.0/24"), subnet("198.51.100.0/24")];
        notes.assign(&both, Some(&name("Owner-A"))).unwrap();
        assert_eq!(owner_of(&notes, "192.0.2.0/24").as_deref(), Some("owner-a"));
        notes.assign(&both[..1], Some(&name("owner-b"))).unwrap();
        assert_eq!(owner_of(&notes, "192.0.2.0/24").as_deref(), Some("owner-b"));
        assert_eq!(notes.subnets_of(&name("owner-a")), 1);
        notes.assign(&both, None).unwrap();
        assert_eq!(owner_of(&notes, "198.51.100.0/24"), None);
        assert!(notes.assign(&both, Some(&name("nobody"))).is_err());
    }

    #[test]
    fn renaming_an_owner_moves_its_subnets_and_applies_the_webhook_change() {
        let mut notes = with_owners();
        notes
            .assign(&[subnet("192.0.2.0/24")], Some(&name("owner-a")))
            .unwrap();
        assert!(notes
            .edit_owner(&name("owner-a"), name("owner-b"), WebhookChange::Keep)
            .is_err());
        notes
            .edit_owner(&name("owner-a"), name("Owner-A"), WebhookChange::Keep)
            .unwrap();
        notes
            .edit_owner(&name("owner-a"), name("owner-c"), WebhookChange::Clear)
            .unwrap();
        assert_eq!(owner_of(&notes, "192.0.2.0/24").as_deref(), Some("owner-c"));
        let renamed = &notes.owners()[1];
        assert_eq!(renamed.name.as_str(), "owner-c");
        assert_eq!(renamed.webhook, None);
    }

    #[test]
    fn deleting_an_owner_unassigns_its_subnets() {
        let mut notes = with_owners();
        notes
            .assign(&[subnet("192.0.2.0/24")], Some(&name("owner-a")))
            .unwrap();
        notes.delete_owner(&name("owner-a")).unwrap();
        assert_eq!(owner_of(&notes, "192.0.2.0/24"), None);
        assert!(notes.delete_owner(&name("owner-a")).is_err());
    }

    #[test]
    fn forget_also_drops_the_owner_assignment() {
        let mut notes = with_owners();
        notes
            .assign(&[subnet("192.0.2.0/24")], Some(&name("owner-a")))
            .unwrap();
        notes.forget(&[subnet("192.0.2.0/24")]);
        assert_eq!(notes.subnets_of(&name("owner-a")), 0);
    }

    #[test]
    fn file_roundtrips_owners_webhooks_and_assignments() {
        let (dir, file) = temp_file();
        let mut notes = with_owners();
        notes
            .assign(&[subnet("192.0.2.0/24")], Some(&name("owner-a")))
            .unwrap();
        file.save(&notes).unwrap();
        let loaded = file.load().unwrap();
        assert_eq!(loaded.owners(), notes.owners());
        assert_eq!(
            owner_of(&loaded, "192.0.2.0/24").as_deref(),
            Some("owner-a")
        );
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn load_skips_bad_owners_webhooks_and_dangling_assignments() {
        let (dir, file) = temp_file();
        fs::create_dir_all(&dir).unwrap();
        fs::write(
            &file.path,
            r#"{"owners":[{"name":"owner-a","webhook":"http://hooks.example.com/x"},{"name":" "},{"name":"OWNER-A"}],
                "assigned":{"192.0.2.0/24":"owner-a","198.51.100.0/24":"gone","bad":"owner-a"}}"#,
        )
        .unwrap();
        let notes = file.load().unwrap();
        assert_eq!(notes.owners().len(), 1);
        assert_eq!(notes.owners()[0].webhook, None);
        assert_eq!(owner_of(&notes, "192.0.2.0/24").as_deref(), Some("owner-a"));
        assert_eq!(notes.assigned.len(), 1);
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
