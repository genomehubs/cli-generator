//! Choose the category values shown on a categorical axis.
//!
//! User-listed values come first, in the order given. Remaining slots are filled from the
//! most frequent values, and only that filled tail is ordered by the axis sort mode.

use std::cmp::Ordering;

use super::axis::SortMode;

/// Choose the category values to show on a categorical axis.
///
/// `fixed` values are always kept, in the order given, even when they exceed `size`.
/// A fixed value that matches a ranked value ignoring case takes the ranked casing,
/// so the stored key is used. The remaining `size - fixed.len()` slots are filled
/// from `ranked`, which must be ordered by count (highest first). The filled tail is
/// then ordered by `sort`.
pub fn select_categories(
    fixed: &[String],
    ranked: &[String],
    size: usize,
    sort: SortMode,
) -> Vec<String> {
    let fixed = canonical_fixed(fixed, ranked);
    let slots = size.saturating_sub(fixed.len());
    let mut tail: Vec<String> = ranked
        .iter()
        .filter(|value| !is_listed(value, &fixed))
        .take(slots)
        .cloned()
        .collect();
    sort_tail(&mut tail, sort);

    let mut chosen = fixed;
    chosen.extend(tail);
    chosen
}

/// Replace each fixed value with the ranked value it matches ignoring case.
///
/// Fixed values with no ranked match keep the casing the user gave.
fn canonical_fixed(fixed: &[String], ranked: &[String]) -> Vec<String> {
    fixed
        .iter()
        .map(|entry| {
            let folded = entry.to_lowercase();
            ranked
                .iter()
                .find(|value| value.to_lowercase() == folded)
                .cloned()
                .unwrap_or_else(|| entry.clone())
        })
        .collect()
}

/// Whether `value` matches any of `fixed`, ignoring case.
fn is_listed(value: &str, fixed: &[String]) -> bool {
    let folded = value.to_lowercase();
    fixed.iter().any(|entry| entry.to_lowercase() == folded)
}

/// Order the filled tail. `Count` keeps the ranked order as given.
fn sort_tail(tail: &mut [String], sort: SortMode) {
    match sort {
        SortMode::Count => {}
        SortMode::Alpha => tail.sort_by_key(|value| value.to_lowercase()),
        SortMode::Key => tail.sort_by(compare_keys),
    }
}

/// Compare two values numerically when both parse as numbers.
///
/// Numbers sort before text, so the ordering stays total for mixed input.
fn compare_keys(a: &String, b: &String) -> Ordering {
    match (a.parse::<f64>(), b.parse::<f64>()) {
        (Ok(x), Ok(y)) => x.total_cmp(&y),
        (Ok(_), Err(_)) => Ordering::Less,
        (Err(_), Ok(_)) => Ordering::Greater,
        (Err(_), Err(_)) => a.cmp(b),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn values(items: &[&str]) -> Vec<String> {
        items.iter().map(|item| item.to_string()).collect()
    }

    #[test]
    fn fixed_values_come_first_in_user_order() {
        let chosen = select_categories(
            &values(&["b", "a"]),
            &values(&["x", "y", "z"]),
            4,
            SortMode::Count,
        );
        assert_eq!(chosen, values(&["b", "a", "x", "y"]));
    }

    #[test]
    fn fill_skips_fixed_values_ignoring_case() {
        let chosen = select_categories(
            &values(&["scaffold"]),
            &values(&["Chromosome", "Scaffold", "Contig"]),
            3,
            SortMode::Count,
        );
        assert_eq!(chosen, values(&["Scaffold", "Chromosome", "Contig"]));
    }

    #[test]
    fn fixed_value_without_ranked_match_keeps_user_casing() {
        let chosen = select_categories(
            &values(&["Unknown"]),
            &values(&["Chromosome"]),
            2,
            SortMode::Count,
        );
        assert_eq!(chosen, values(&["Unknown", "Chromosome"]));
    }

    #[test]
    fn fixed_values_are_not_truncated_by_size() {
        let chosen = select_categories(
            &values(&["a", "b", "c"]),
            &values(&["d"]),
            2,
            SortMode::Count,
        );
        assert_eq!(chosen, values(&["a", "b", "c"]));
    }

    #[test]
    fn size_limits_the_filled_total() {
        let chosen = select_categories(&[], &values(&["a", "b", "c"]), 2, SortMode::Count);
        assert_eq!(chosen, values(&["a", "b"]));
    }

    #[test]
    fn count_sort_keeps_ranked_order() {
        let chosen = select_categories(&[], &values(&["c", "A", "b"]), 3, SortMode::Count);
        assert_eq!(chosen, values(&["c", "A", "b"]));
    }

    #[test]
    fn alpha_sort_orders_filled_tail_only() {
        let chosen = select_categories(
            &values(&["z"]),
            &values(&["c", "A", "b"]),
            4,
            SortMode::Alpha,
        );
        assert_eq!(chosen, values(&["z", "A", "b", "c"]));
    }

    #[test]
    fn key_sort_orders_numbers_before_text() {
        let chosen = select_categories(&[], &values(&["10", "9", "x", "2"]), 4, SortMode::Key);
        assert_eq!(chosen, values(&["2", "9", "10", "x"]));
    }

    #[test]
    fn fixed_only_returns_fixed_values_when_no_ranked_terms() {
        let chosen = select_categories(&values(&["b"]), &[], 5, SortMode::Count);
        assert_eq!(chosen, values(&["b"]));
    }
}
