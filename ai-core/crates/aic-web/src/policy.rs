//! Which domains the agent may search / fetch.

/// `deny` wins over `allow`; an empty `allow` list means "any domain not denied".
#[derive(Debug, Clone, Default)]
pub struct DomainPolicy {
    pub allow: Vec<String>,
    pub deny: Vec<String>,
}

impl DomainPolicy {
    pub fn is_allowed(&self, url: &str) -> bool {
        let Some(host) = host_of(url) else { return false };
        let matches = |d: &String| host == *d || host.ends_with(&format!(".{d}"));
        if self.deny.iter().any(matches) {
            return false;
        }
        self.allow.is_empty() || self.allow.iter().any(matches)
    }
}

fn host_of(url: &str) -> Option<String> {
    let (_, rest) = url.split_once("://")?;
    let authority = rest.split(['/', '?', '#']).next()?;
    let host = authority.rsplit('@').next()?.split(':').next()?.to_ascii_lowercase();
    (!host.is_empty()).then_some(host)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn deny_wins_and_subdomains_match() {
        let p = DomainPolicy { allow: vec!["gov.vn".into()], deny: vec!["bad.gov.vn".into()] };
        assert!(p.is_allowed("https://thuvienphapluat.gov.vn/van-ban"));
        assert!(p.is_allowed("https://gov.vn"));
        assert!(!p.is_allowed("https://x.bad.gov.vn/"));
        assert!(!p.is_allowed("https://example.com/"));
        assert!(!p.is_allowed("not a url"));
    }
}
