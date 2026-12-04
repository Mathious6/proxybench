#[derive(Clone, PartialEq, Eq)]
pub struct Tag(String);

impl Tag {
    pub fn parse(raw: &str) -> Option<Self> {
        let value = raw.trim();
        if value.is_empty() {
            return None;
        }
        Some(Self(value.to_string()))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

pub fn unique(tags: Vec<Tag>) -> Vec<Tag> {
    let mut seen = Vec::new();
    for tag in tags {
        if !seen
            .iter()
            .any(|existing: &Tag| existing.0.eq_ignore_ascii_case(&tag.0))
        {
            seen.push(tag);
        }
    }
    seen
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_trims_and_rejects_empty() {
        assert_eq!(Tag::parse(" isp ").unwrap().as_str(), "isp");
        assert!(Tag::parse("  ").is_none());
    }

    #[test]
    fn unique_drops_case_insensitive_duplicates() {
        let tags = unique(vec![
            Tag::parse("isp").unwrap(),
            Tag::parse("ISP").unwrap(),
            Tag::parse("mobile").unwrap(),
        ]);
        assert_eq!(tags.len(), 2);
        assert_eq!(tags[0].as_str(), "isp");
        assert_eq!(tags[1].as_str(), "mobile");
    }
}
