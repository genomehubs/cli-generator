//! Alias groups for categorical axes and tracks.
//!
//! Several raw values can share one display label, for example `"chromosome"` and
//! `"complete genome"` both shown as `"complete"`. Each group takes its first raw value
//! as its key, mirroring the v2 API's `val@alias` grouping.

/// One display label and the raw values that map to it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CatGroup {
    /// The first raw value listed for this label; a stable identifier for the group.
    pub key: String,
    /// The display label shown in legends and on the axis.
    pub label: String,
    /// Every raw value that maps to `label`, in config order.
    pub members: Vec<String>,
}

/// Group `(value, label)` pairs by label, keeping the order of first appearance.
///
/// Pairs that share a label merge into one group. A repeated value is listed once.
pub fn group_aliases(entries: &[(String, String)]) -> Vec<CatGroup> {
    let mut groups: Vec<CatGroup> = Vec::new();
    for (value, label) in entries {
        match groups.iter_mut().find(|group| group.label == *label) {
            Some(group) if !group.members.contains(value) => group.members.push(value.clone()),
            Some(_) => {}
            None => groups.push(CatGroup {
                key: value.clone(),
                label: label.clone(),
                members: vec![value.clone()],
            }),
        }
    }
    groups
}

/// The group that lists `raw` as a member, matched ignoring case.
pub fn group_for<'a>(raw: &str, groups: &'a [CatGroup]) -> Option<&'a CatGroup> {
    let folded = raw.to_lowercase();
    groups.iter().find(|group| {
        group
            .members
            .iter()
            .any(|member| member.to_lowercase() == folded)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pair(value: &str, label: &str) -> (String, String) {
        (value.to_string(), label.to_string())
    }

    #[test]
    fn shared_label_merges_into_one_group_keyed_by_first_value() {
        let groups = group_aliases(&[
            pair("chromosome", "complete"),
            pair("complete genome", "complete"),
            pair("scaffold", "scaffold"),
        ]);
        assert_eq!(groups.len(), 2);
        assert_eq!(groups[0].key, "chromosome");
        assert_eq!(groups[0].label, "complete");
        assert_eq!(groups[0].members, vec!["chromosome", "complete genome"]);
        assert_eq!(groups[1].key, "scaffold");
    }

    #[test]
    fn groups_keep_first_appearance_order() {
        let groups = group_aliases(&[pair("b", "B"), pair("a", "A"), pair("c", "B")]);
        let labels: Vec<&str> = groups.iter().map(|group| group.label.as_str()).collect();
        assert_eq!(labels, vec!["B", "A"]);
    }

    #[test]
    fn repeated_value_is_listed_once() {
        let groups = group_aliases(&[pair("vulpes", "dog"), pair("vulpes", "dog")]);
        assert_eq!(groups[0].members, vec!["vulpes"]);
    }

    #[test]
    fn group_for_matches_members_ignoring_case() {
        let groups = group_aliases(&[pair("Vulpes", "dog"), pair("Canis", "dog")]);
        let found = group_for("CANIS", &groups).map(|group| group.label.as_str());
        assert_eq!(found, Some("dog"));
    }

    #[test]
    fn group_for_returns_none_for_unlisted_value() {
        let groups = group_aliases(&[pair("Vulpes", "dog")]);
        assert!(group_for("Felis", &groups).is_none());
    }

    #[test]
    fn group_aliases_of_no_entries_is_empty() {
        assert!(group_aliases(&[]).is_empty());
    }
}
