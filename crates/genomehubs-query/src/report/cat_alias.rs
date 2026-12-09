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

/// Group raw values that differ only by case, labelled by the first spelling seen.
///
/// Elasticsearch keyword terms are case-sensitive, so `Scaffold` and `scaffold` are
/// fetched as one group whose members are both spellings.
pub fn fold_case_groups(raw: &[String]) -> Vec<CatGroup> {
    let mut groups: Vec<CatGroup> = Vec::new();
    for value in raw {
        let folded = value.to_lowercase();
        match groups
            .iter_mut()
            .find(|group| group.label.to_lowercase() == folded)
        {
            Some(group) if !group.members.contains(value) => group.members.push(value.clone()),
            Some(_) => {}
            None => groups.push(CatGroup {
                key: value.clone(),
                label: value.clone(),
                members: vec![value.clone()],
            }),
        }
    }
    groups
}

/// The labels of [`fold_case_groups`], one per case-insensitive value, in first-seen order.
pub fn fold_case_labels(raw: &[String]) -> Vec<String> {
    fold_case_groups(raw)
        .into_iter()
        .map(|group| group.label)
        .collect()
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

/// Format a bucket bound to three significant figures with a G/M/k suffix (e.g. `2.130G`).
pub fn format_bucket_bound(value: f64) -> String {
    let magnitude = value.abs();
    let (scaled, suffix) = if magnitude >= 1e9 {
        (value / 1e9, "G")
    } else if magnitude >= 1e6 {
        (value / 1e6, "M")
    } else if magnitude >= 1e3 {
        (value / 1e3, "k")
    } else {
        (value, "")
    };
    format!("{:.3}{}", scaled, suffix)
}

/// One range label per adjacent pair of `boundaries`, e.g. `1.000G to 2.000G`.
pub fn range_labels(boundaries: &[f64]) -> Vec<String> {
    boundaries
        .windows(2)
        .map(|pair| {
            format!(
                "{} to {}",
                format_bucket_bound(pair[0]),
                format_bucket_bound(pair[1])
            )
        })
        .collect()
}

/// Range labels and boundaries for numeric category buckets with ascending left edges `keys`.
///
/// The final bucket's right edge is one key-width past its key. Returns `(labels, boundaries)`
/// with one label per key and `keys.len() + 1` boundaries.
pub fn numeric_bucket_labels(keys: &[f64]) -> (Vec<String>, Vec<f64>) {
    let Some(&last) = keys.last() else {
        return (vec![], vec![]);
    };
    let width = if keys.len() >= 2 {
        keys[1] - keys[0]
    } else {
        1.0
    };
    let mut boundaries = keys.to_vec();
    boundaries.push(last + width);
    (range_labels(&boundaries), boundaries)
}

/// Split `domain` into `buckets` uniform buckets, returning the `buckets + 1` boundaries.
pub fn uniform_boundaries(domain: [f64; 2], buckets: usize) -> Vec<f64> {
    let buckets = buckets.max(1);
    let width = (domain[1] - domain[0]) / buckets as f64;
    (0..=buckets)
        .map(|step| domain[0] + width * step as f64)
        .collect()
}

/// Index of the bucket holding `value` among ascending `boundaries`.
///
/// Buckets are left-closed; the top boundary belongs to the last bucket. Returns `None` when
/// `value` is outside the boundaries or there are fewer than two boundaries.
pub fn bucket_index(value: f64, boundaries: &[f64]) -> Option<usize> {
    let (&first, &last) = (boundaries.first()?, boundaries.last()?);
    if boundaries.len() < 2 || value < first || value > last {
        return None;
    }
    let passed = boundaries.partition_point(|&edge| edge <= value);
    Some(passed.saturating_sub(1).min(boundaries.len() - 2))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numeric_bucket_labels_give_ranges_with_suffixes() {
        let (labels, boundaries) = numeric_bucket_labels(&[1e9, 2e9, 3e9]);
        assert_eq!(
            labels,
            vec!["1.000G to 2.000G", "2.000G to 3.000G", "3.000G to 4.000G"]
        );
        assert_eq!(boundaries, vec![1e9, 2e9, 3e9, 4e9]);
    }

    #[test]
    fn numeric_bucket_labels_empty_keys_give_nothing() {
        assert_eq!(numeric_bucket_labels(&[]), (vec![], vec![]));
    }

    #[test]
    fn bucket_index_is_left_closed_and_keeps_top_edge_in_last_bucket() {
        let boundaries = [0.0, 1.0, 2.0];
        assert_eq!(bucket_index(0.0, &boundaries), Some(0));
        assert_eq!(bucket_index(1.0, &boundaries), Some(1));
        assert_eq!(bucket_index(2.0, &boundaries), Some(1));
        assert_eq!(bucket_index(-0.1, &boundaries), None);
        assert_eq!(bucket_index(2.1, &boundaries), None);
        assert_eq!(bucket_index(0.5, &[0.0]), None);
    }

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
    fn case_variants_fold_into_one_group_labelled_by_first_spelling() {
        let raw = vec![
            "Scaffold".to_string(),
            "Chromosome".to_string(),
            "scaffold".to_string(),
        ];
        let groups = fold_case_groups(&raw);
        assert_eq!(groups.len(), 2);
        assert_eq!(groups[0].label, "Scaffold");
        assert_eq!(groups[0].members, vec!["Scaffold", "scaffold"]);
        assert_eq!(groups[1].members, vec!["Chromosome"]);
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
