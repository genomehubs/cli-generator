//! Shared filter-expression compiler for nested-attributes ES queries.
//!
//! Compiles one attribute condition, written in the syntax of
//! [`genomehubs_query::query::parse_attribute_expression`], into the nested `attributes[]`
//! ES clause used by the tree `status_filter`, arc `x`/`y`/`z`, ring, reference and context
//! filters, and count bands. Named-query filters use the same parser.
//!
//! # Grammar
//!
//! ```text
//! name=value[,value...]     any listed value (OR)
//! name=!value[,!value...]   excludes every listed value
//! name!=value[,value...]    same exclusion as name=!value
//! name=null                 no value for name; OR-ed with any other listed values
//! name=!null                a value exists
//! name>value                comparison (>, >=, <, <=)
//! name                      existence check
//! ```
//!
//! Numeric comparisons apply to the value field declared in the metadata cache. Keyword
//! comparisons select enum values by their position in `constraint.enum` (best-first), as
//! the legacy v2 API does.

use std::sync::Arc;

use serde_json::{json, Value};
use tokio::sync::RwLock;

use genomehubs_query::query::attributes::{Attribute, AttributeOperator, AttributeValue};
use genomehubs_query::query::{parse_attribute_expression, AttributeExpression};
use genomehubs_query::query_builder::{build_search_body, SearchBodyInput};

use crate::es_metadata::MetadataCache;
use crate::report::field::{get_attribute_enum, get_attribute_value_field};

/// Shared metadata cache used to resolve each attribute's value field and enum.
pub type CacheRef = Option<Arc<RwLock<MetadataCache>>>;

// ─── Public API ──────────────────────────────────────────────────────────────

/// Parse, compile, and AND with `base_query` in one step.
///
/// Returns the combined ES clause, or an error if the expression is invalid.
/// When the expression is empty the original `base_query` is returned unchanged.
pub fn filter_expr_to_es_query(
    expr: &str,
    base_query: &Value,
    cache: &CacheRef,
) -> Result<Value, String> {
    let trimmed = expr.trim();
    if trimmed.is_empty() {
        return Ok(base_query.clone());
    }
    let expression = parse_attribute_expression(trimmed)?;
    let filter_clause = attribute_condition_to_es_query(&expression, cache)?;
    Ok(json!({
        "bool": {
            "must": [ base_query.clone(), filter_clause ]
        }
    }))
}

/// Compile one parsed attribute expression into an ES clause.
///
/// `null` is OR-ed with the value conditions, so `chromosome,null` matches chromosome entries
/// and taxa with no value. A lone `null` matches only taxa with no value.
pub fn attribute_condition_to_es_query(
    expression: &AttributeExpression,
    cache: &CacheRef,
) -> Result<Value, String> {
    let name = expression.name.as_str();
    match (expression.conditions.is_empty(), expression.include_missing) {
        (true, true) => {
            get_attribute_value_field(name, cache)?;
            missing_clause(name)
        }
        (true, false) => Err("attribute condition is empty".to_string()),
        (false, false) => condition_clause(expression, cache),
        (false, true) => {
            let value_clause = condition_clause(expression, cache)?;
            Ok(json!({
                "bool": {
                    "should": [ value_clause, missing_clause(name)? ],
                    "minimum_should_match": 1
                }
            }))
        }
    }
}

/// Compile parsed conditions joined with AND into one ES clause.
///
/// A single condition compiles to its own clause. Several conditions are combined with
/// `bool.must`, so every condition must match.
pub fn attribute_conjunction_to_es_query(
    expressions: &[AttributeExpression],
    cache: &CacheRef,
) -> Result<Value, String> {
    if let [single] = expressions {
        return attribute_condition_to_es_query(single, cache);
    }
    let clauses = expressions
        .iter()
        .map(|expression| attribute_condition_to_es_query(expression, cache))
        .collect::<Result<Vec<Value>, String>>()?;
    Ok(json!({ "bool": { "must": clauses } }))
}

/// Compile the value conditions of an expression, without the `null` branch.
fn condition_clause(expression: &AttributeExpression, cache: &CacheRef) -> Result<Value, String> {
    let field = expression.name.as_str();
    let value_field = get_attribute_value_field(field, cache)?;
    let is_keyword = value_field.starts_with("attributes.keyword_value");
    if let Some(comparison) = expression
        .conditions
        .iter()
        .find(|attribute| range_operator(&attribute.operator).is_some())
    {
        return if is_keyword {
            keyword_comparison_clause(comparison, cache)
        } else {
            numeric_comparison_clause(comparison, cache)
        };
    }
    let is_existence_only = expression
        .conditions
        .iter()
        .all(|attribute| attribute.operator == Some(AttributeOperator::Exists));
    if !is_keyword && !is_existence_only {
        return Err(format!(
            "numeric attribute '{field}' takes a comparison (>, >=, <, <=) or a bare existence check"
        ));
    }
    main_query_attribute_clause(&expression.conditions)
}

/// Map a comparison operator to its ES range key, or `None` for any other operator.
fn range_operator(operator: &Option<AttributeOperator>) -> Option<&'static str> {
    match operator {
        Some(AttributeOperator::Gt) => Some("gt"),
        Some(AttributeOperator::Ge) => Some("gte"),
        Some(AttributeOperator::Lt) => Some("lt"),
        Some(AttributeOperator::Le) => Some("lte"),
        _ => None,
    }
}

/// Compile a numeric comparison against the value field declared in the metadata cache.
fn numeric_comparison_clause(attribute: &Attribute, cache: &CacheRef) -> Result<Value, String> {
    let field = attribute.name.as_str();
    let range = range_operator(&attribute.operator)
        .ok_or_else(|| format!("'{field}' is not a comparison"))?;
    let raw = single_value(attribute)?;
    let value =
        parse_value(raw).ok_or_else(|| format!("invalid numeric value '{raw}' for '{field}'"))?;
    let value_field = get_attribute_value_field(field, cache)?;
    Ok(nested_attr_query(
        field,
        make_range(&value_field, range, value),
    ))
}

/// Compile a keyword comparison as the enum values on the requested side of the named value.
///
/// The enum is best-first: `>` selects values before the named one and `<` selects values
/// after it, as in the legacy v2 API. An empty selection matches nothing.
fn keyword_comparison_clause(attribute: &Attribute, cache: &CacheRef) -> Result<Value, String> {
    let field = attribute.name.as_str();
    let raw = single_value(attribute)?;
    let range = range_operator(&attribute.operator)
        .ok_or_else(|| format!("'{field}' is not a comparison"))?;
    let values = get_attribute_enum(field, cache)?.ok_or_else(|| {
        format!("keyword attribute '{field}' declares no enum, so its values cannot be ordered; use = or !=")
    })?;
    let position = values
        .iter()
        .position(|value| value.eq_ignore_ascii_case(raw))
        .ok_or_else(|| {
            format!(
                "'{raw}' is not a value of '{field}'; expected one of: {}",
                values.join(", ")
            )
        })?;
    let selected: &[String] = match range {
        "gt" => &values[..position],
        "gte" => &values[..=position],
        "lt" => &values[position + 1..],
        _ => &values[position..],
    };
    if selected.is_empty() {
        return Ok(json!({ "match_none": {} }));
    }
    main_query_attribute_clause(&[Attribute {
        name: field.to_string(),
        operator: Some(AttributeOperator::Eq),
        value: Some(selection_value(selected)),
        modifier: Vec::new(),
    }])
}

/// Return the single value of a comparison condition.
fn single_value(attribute: &Attribute) -> Result<&str, String> {
    match &attribute.value {
        Some(AttributeValue::Single(raw)) => Ok(raw.as_str()),
        _ => Err(format!(
            "comparison for '{}' needs one value",
            attribute.name
        )),
    }
}

/// Build an equality value for an enum selection: a scalar for one value, a list otherwise.
fn selection_value(values: &[String]) -> AttributeValue {
    match values {
        [single] => AttributeValue::Single(single.clone()),
        _ => AttributeValue::List(values.to_vec()),
    }
}

/// Match taxa with no value for `name`: either no entry for the key, or an entry without a value.
fn missing_clause(name: &str) -> Result<Value, String> {
    let no_entry = json!({
        "bool": {
            "must_not": [ {
                "nested": {
                    "path": "attributes",
                    "query": { "term": { "attributes.key": name } }
                }
            } ]
        }
    });
    let entry_without_value = main_query_attribute_clause(&[Attribute {
        name: name.to_string(),
        operator: Some(AttributeOperator::Missing),
        value: None,
        modifier: Vec::new(),
    }])?;
    Ok(json!({
        "bool": {
            "should": [ no_entry, entry_without_value ],
            "minimum_should_match": 1
        }
    }))
}

/// Compile attribute conditions with the main query's attribute builder and return their filter clauses.
fn main_query_attribute_clause(attributes: &[Attribute]) -> Result<Value, String> {
    let input = SearchBodyInput {
        attributes: Some(attributes.to_vec()),
        ..Default::default()
    };
    let body = build_search_body(&input).map_err(|error| error.to_string())?;
    let clauses = body
        .pointer("/query/bool/filter")
        .and_then(Value::as_array)
        .filter(|clauses| !clauses.is_empty())
        .ok_or_else(|| "attribute condition produced no ES clause".to_string())?;
    Ok(json!({ "bool": { "filter": clauses } }))
}

// ─── Private helpers ─────────────────────────────────────────────────────────

/// Try to parse a numeric value, accepting scientific notation such as `3e9`.
fn parse_value(s: &str) -> Option<f64> {
    s.trim().parse::<f64>().ok()
}

/// Build `{"range": {"<field>": {"<op>": <value>}}}` without using the `json!` key-variable
/// limitation (which cannot accept a `&&str`).
fn make_range(field: &str, op: &str, value: f64) -> Value {
    let mut op_map = serde_json::Map::new();
    op_map.insert(op.to_string(), Value::from(value));
    let mut field_map = serde_json::Map::new();
    field_map.insert(field.to_string(), Value::Object(op_map));
    json!({ "range": Value::Object(field_map) })
}

/// Wrap `inner` in the standard nested-attributes key filter.
fn nested_attr_query(field: &str, inner: Value) -> Value {
    json!({
        "nested": {
            "path": "attributes",
            "query": {
                "bool": {
                    "must": [
                        { "term": { "attributes.key": field } },
                        inner
                    ]
                }
            }
        }
    })
}

// ─── Tests ───────────────────────────────────────────────────────────────────

#[cfg(test)]
mod tests {
    use super::*;

    /// Cache where `genome_size` and `assembly_span` are `long`, `c_value` is `half_float`,
    /// `assembly_level` is a keyword with a best-first enum, and `sex` is a keyword without one.
    fn test_cache() -> CacheRef {
        let attr_types = json!({
            "taxon": {
                "genome_size": { "type": "long", "processed_summary": "long_value" },
                "assembly_span": { "type": "long", "processed_summary": "long_value" },
                "c_value": { "type": "half_float", "processed_summary": "half_float_value" },
                "assembly_level": {
                    "type": "keyword",
                    "processed_summary": "keyword_value",
                    "constraint": { "enum": ["complete genome", "chromosome", "scaffold", "contig"] }
                },
                "sex": { "type": "keyword", "processed_summary": "keyword_value" }
            }
        });
        Some(Arc::new(RwLock::new(MetadataCache {
            attr_types,
            ..Default::default()
        })))
    }

    #[test]
    fn count_condition_keyword_list_uses_main_query_terms() {
        let attributes = genomehubs_query::query::parse_attribute_expression(
            "assembly_level=chromosome,scaffold",
        )
        .unwrap();
        let clause = attribute_condition_to_es_query(&attributes, &test_cache()).unwrap();
        let text = clause.to_string();
        assert!(text.contains("\"terms\""));
        assert!(text.contains("chromosome") && text.contains("scaffold"));
    }

    #[test]
    fn conjunction_clause_combines_conditions_with_must() {
        let expressions = genomehubs_query::query::parse_attribute_conjunction(
            "assembly_level=chromosome AND sex=female",
        )
        .unwrap();
        let clause = attribute_conjunction_to_es_query(&expressions, &test_cache()).unwrap();
        let must = clause["bool"]["must"].as_array().expect("bool.must list");
        assert_eq!(must.len(), 2);
        assert!(must[0].to_string().contains("assembly_level"));
        assert!(must[1].to_string().contains("sex"));
    }

    #[test]
    fn conjunction_clause_of_one_condition_is_not_wrapped() {
        let expressions =
            genomehubs_query::query::parse_attribute_conjunction("assembly_level=chromosome")
                .unwrap();
        let clause = attribute_conjunction_to_es_query(&expressions, &test_cache()).unwrap();
        assert!(clause
            .get("bool")
            .and_then(|bool_clause| bool_clause.get("must"))
            .is_none());
    }

    #[test]
    fn count_condition_negated_values_use_must_not() {
        let attributes =
            genomehubs_query::query::parse_attribute_expression("assembly_level=!scaffold,!null")
                .unwrap();
        let clause = attribute_condition_to_es_query(&attributes, &test_cache()).unwrap();
        let text = clause.to_string();
        assert!(text.contains("must_not"));
        assert!(text.contains("scaffold"));
        assert!(text.contains("assembly_level"));
    }

    #[test]
    fn count_condition_null_uses_missing_clause() {
        let attributes =
            genomehubs_query::query::parse_attribute_expression("assembly_level=null").unwrap();
        let clause = attribute_condition_to_es_query(&attributes, &test_cache()).unwrap();
        assert!(clause.to_string().contains("exists"));
    }

    #[test]
    fn count_condition_numeric_comparison_uses_declared_value_field() {
        let attributes =
            genomehubs_query::query::parse_attribute_expression("genome_size>3G").unwrap();
        let clause = attribute_condition_to_es_query(&attributes, &test_cache()).unwrap();
        let range = &clause["nested"]["query"]["bool"]["must"][1]["range"];
        assert_eq!(range["attributes.long_value"]["gt"], 3_000_000_000.0);
    }

    #[test]
    fn count_condition_numeric_existence_check_is_allowed() {
        let attributes =
            genomehubs_query::query::parse_attribute_expression("genome_size").unwrap();
        assert!(attribute_condition_to_es_query(&attributes, &test_cache()).is_ok());
    }

    #[test]
    fn count_condition_keyword_comparison_selects_values_before_named() {
        let attributes =
            genomehubs_query::query::parse_attribute_expression("assembly_level>scaffold").unwrap();
        let text = attribute_condition_to_es_query(&attributes, &test_cache())
            .unwrap()
            .to_string();
        assert!(text.contains("complete genome") && text.contains("chromosome"));
        assert!(!text.contains("scaffold") && !text.contains("contig"));
    }

    #[test]
    fn count_condition_keyword_comparison_selects_named_value_and_after() {
        let attributes =
            genomehubs_query::query::parse_attribute_expression("assembly_level<=chromosome")
                .unwrap();
        let text = attribute_condition_to_es_query(&attributes, &test_cache())
            .unwrap()
            .to_string();
        assert!(
            text.contains("chromosome") && text.contains("scaffold") && text.contains("contig")
        );
        assert!(!text.contains("complete genome"));
    }

    #[test]
    fn count_condition_keyword_comparison_past_last_value_matches_nothing() {
        let attributes =
            genomehubs_query::query::parse_attribute_expression("assembly_level<contig").unwrap();
        let clause = attribute_condition_to_es_query(&attributes, &test_cache()).unwrap();
        assert_eq!(clause, json!({ "match_none": {} }));
    }

    #[test]
    fn count_condition_keyword_comparison_rejects_value_outside_enum() {
        let attributes =
            genomehubs_query::query::parse_attribute_expression("assembly_level>plasmid").unwrap();
        let error = attribute_condition_to_es_query(&attributes, &test_cache()).unwrap_err();
        assert!(error.contains("'plasmid' is not a value of 'assembly_level'"));
    }

    #[test]
    fn count_condition_keyword_comparison_without_enum_returns_error() {
        let attributes = genomehubs_query::query::parse_attribute_expression("sex>male").unwrap();
        let error = attribute_condition_to_es_query(&attributes, &test_cache()).unwrap_err();
        assert!(error.contains("declares no enum"));
    }

    #[test]
    fn count_condition_null_or_values_matches_values_or_missing() {
        let attributes =
            genomehubs_query::query::parse_attribute_expression("assembly_level=chromosome,null")
                .unwrap();
        let clause = attribute_condition_to_es_query(&attributes, &test_cache()).unwrap();
        let should = clause["bool"]["should"].as_array().unwrap();
        assert_eq!(should.len(), 2);
        assert!(should[0].to_string().contains("chromosome"));
        assert!(should[1].to_string().contains("must_not"));
        assert_eq!(clause["bool"]["minimum_should_match"], 1);
    }

    #[test]
    fn count_condition_lone_null_matches_missing_only() {
        let attributes =
            genomehubs_query::query::parse_attribute_expression("assembly_level=null").unwrap();
        let clause = attribute_condition_to_es_query(&attributes, &test_cache()).unwrap();
        assert!(clause["bool"]["should"][0]["bool"]["must_not"].is_array());
    }

    #[test]
    fn count_condition_null_on_unknown_attribute_returns_error() {
        let attributes =
            genomehubs_query::query::parse_attribute_expression("unknown_attr=null").unwrap();
        assert!(attribute_condition_to_es_query(&attributes, &test_cache()).is_err());
    }

    #[test]
    fn count_condition_rejects_equality_on_numeric_attribute() {
        let attributes =
            genomehubs_query::query::parse_attribute_expression("genome_size=3").unwrap();
        assert!(attribute_condition_to_es_query(&attributes, &test_cache()).is_err());
    }

    #[test]
    fn count_condition_unknown_attribute_returns_error() {
        let attributes =
            genomehubs_query::query::parse_attribute_expression("unknown_attr=x").unwrap();
        assert!(attribute_condition_to_es_query(&attributes, &test_cache()).is_err());
    }

    #[test]
    fn numeric_range_uses_only_declared_long_value_field() {
        let attributes =
            genomehubs_query::query::parse_attribute_expression("genome_size>3000000000").unwrap();
        let clause = attribute_condition_to_es_query(&attributes, &test_cache()).unwrap();
        let range = &clause["nested"]["query"]["bool"]["must"][1]["range"];
        assert_eq!(range["attributes.long_value"]["gt"], 3_000_000_000.0);
        assert!(range.get("attributes.half_float_value").is_none());
    }

    #[test]
    fn numeric_range_uses_declared_half_float_value_field() {
        let attributes = genomehubs_query::query::parse_attribute_expression("c_value>3").unwrap();
        let clause = attribute_condition_to_es_query(&attributes, &test_cache()).unwrap();
        let range = &clause["nested"]["query"]["bool"]["must"][1]["range"];
        assert_eq!(range["attributes.half_float_value"]["gt"], 3.0);
    }

    #[test]
    fn numeric_range_gte_with_scientific_notation() {
        let attributes =
            genomehubs_query::query::parse_attribute_expression("genome_size>=3e9").unwrap();
        let clause = attribute_condition_to_es_query(&attributes, &test_cache()).unwrap();
        let range = &clause["nested"]["query"]["bool"]["must"][1]["range"];
        assert!(
            (range["attributes.long_value"]["gte"].as_f64().unwrap() - 3_000_000_000.0).abs() < 1.0
        );
    }

    #[test]
    fn numeric_range_unknown_attribute_returns_error() {
        let attributes =
            genomehubs_query::query::parse_attribute_expression("unknown_attr>1").unwrap();
        assert!(attribute_condition_to_es_query(&attributes, &test_cache()).is_err());
    }

    #[test]
    fn test_build_numeric_nested_structure() {
        let attributes =
            genomehubs_query::query::parse_attribute_expression("genome_size>3e9").unwrap();
        let clause = attribute_condition_to_es_query(&attributes, &test_cache()).unwrap();
        assert_eq!(clause["nested"]["path"], "attributes");
        let must = &clause["nested"]["query"]["bool"]["must"];
        assert_eq!(must[0]["term"]["attributes.key"], "genome_size");
    }

    #[test]
    fn test_empty_expr_returns_base_query() {
        let base = json!({ "match_all": {} });
        let result = filter_expr_to_es_query("", &base, &None).unwrap();
        assert_eq!(result, base);
    }

    #[test]
    fn filter_expr_chains_conditions_onto_base() {
        let base = json!({ "term": { "taxon_rank": "species" } });
        let first = filter_expr_to_es_query("genome_size>1e9", &base, &test_cache()).unwrap();
        let chained = filter_expr_to_es_query("c_value>3", &first, &test_cache()).unwrap();
        let must = chained["bool"]["must"].as_array().unwrap();
        assert_eq!(must.len(), 2);
        assert_eq!(must[0], first);
    }

    #[test]
    fn filter_expr_rejects_combined_conditions() {
        let base = json!({ "match_all": {} });
        let result = filter_expr_to_es_query("genome_size>1e9 AND c_value>3", &base, &test_cache());
        assert!(result.is_err());
    }

    #[test]
    fn test_filter_expr_to_es_query_wraps_base() {
        let base = json!({ "term": { "taxon_rank": "species" } });
        let result = filter_expr_to_es_query("genome_size>1e9", &base, &test_cache()).unwrap();
        let must = result["bool"]["must"].as_array().unwrap();
        assert_eq!(must.len(), 2);
        assert_eq!(must[0], base);
    }
}
