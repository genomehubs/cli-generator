use axum::{extract::Json, Extension};
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::Value;
use std::collections::HashSet;
use std::sync::Arc;
use std::time::Instant;

use genomehubs_query::query::chain::{collect_chain_refs, resolve_chain_refs};
use genomehubs_query::query::{QueryParams, SearchQuery};
use genomehubs_query::report::display::ScatterOptions;

use crate::request_shape::query_to_body_input;
use crate::{index_name, report::report_types, routes::ApiStatus, AppState};

#[derive(Serialize, utoipa::ToSchema)]
pub struct ReportRequest {
    pub query_yaml: String,
    pub params_yaml: String,
    pub report_yaml: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub include_plot_spec: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub display: Option<serde_json::Value>,
}

impl<'de> Deserialize<'de> for ReportRequest {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        use serde::de;
        let map = Value::deserialize(deserializer)?;

        // Helper to convert value to YAML string
        let to_yaml = |val: &Value| -> Result<String, D::Error> {
            match val {
                Value::String(s) => Ok(s.clone()),
                _ => serde_yaml::to_string(val).map_err(de::Error::custom),
            }
        };

        // Get query from either "query" or "query_yaml" field
        let query_yaml = if let Some(query_val) = map.get("query").or_else(|| map.get("query_yaml"))
        {
            to_yaml(query_val)?
        } else {
            return Err(de::Error::missing_field("query or query_yaml"));
        };

        // Get params from either "params" or "params_yaml" field
        let params_yaml =
            if let Some(params_val) = map.get("params").or_else(|| map.get("params_yaml")) {
                to_yaml(params_val)?
            } else {
                return Err(de::Error::missing_field("params or params_yaml"));
            };

        // Get report from either "report" or "report_yaml" field
        let report_yaml =
            if let Some(report_val) = map.get("report").or_else(|| map.get("report_yaml")) {
                to_yaml(report_val)?
            } else {
                return Err(de::Error::missing_field("report or report_yaml"));
            };

        let include_plot_spec = map.get("include_plot_spec").and_then(|v| v.as_bool());
        let display = map.get("display").cloned();

        Ok(ReportRequest {
            query_yaml,
            params_yaml,
            report_yaml,
            include_plot_spec,
            display,
        })
    }
}

/// Lift the keys of a nested `report:` mapping to the top level of a report config.
///
/// Configs written as `report: {report: tree, axes: [...]}` keep their keys in a
/// section, so the report type would otherwise be missed. Flat configs are returned unchanged.
fn flatten_report_section(mut config: serde_yaml::Value) -> serde_yaml::Value {
    let Some(mapping) = config.as_mapping_mut() else {
        return config;
    };
    if !matches!(mapping.get("report"), Some(serde_yaml::Value::Mapping(_))) {
        return config;
    }
    if let Some(serde_yaml::Value::Mapping(section)) = mapping.remove("report") {
        for (key, value) in section {
            mapping.insert(key, value);
        }
    }
    config
}

#[derive(Serialize, utoipa::ToSchema)]
pub struct ReportResponse {
    pub status: ApiStatus,
    pub report: Value,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub plot_spec: Option<Value>,
}

/// Scatter options from `display.scatter`, validated. Absent options take their defaults.
fn scatter_options_from_display(display: Option<&Value>) -> Result<ScatterOptions, String> {
    let options: ScatterOptions = match display.and_then(|d| d.get("scatter")) {
        Some(value) => serde_json::from_value(value.clone())
            .map_err(|e| format!("invalid display.scatter: {e}"))?,
        None => ScatterOptions::default(),
    };
    options.validate_collapse()?;
    Ok(options)
}

#[utoipa::path(
    post,
    path = "/api/v3/report",
    tag = "Data",
    summary = "Generate an aggregated report",
    description = "Returns aggregated data for reports including histograms, scatter plots, trees, and other visualisations.",
    request_body = ReportRequest,
    responses((status = 200, description = "Report data", body = ReportResponse))
)]
#[axum::debug_handler]
pub async fn post_report(
    Extension(state): Extension<Arc<AppState>>,
    Json(req): Json<ReportRequest>,
) -> Json<ReportResponse> {
    let started = Instant::now();
    macro_rules! bail {
        ($msg:expr) => {
            return Json(ReportResponse {
                status: ApiStatus::error($msg),
                report: Value::Null,
                plot_spec: None,
            })
        };
    }

    // Parse query YAML
    let mut search_query = match SearchQuery::from_yaml(&req.query_yaml) {
        Ok(q) => q,
        Err(e) => bail!(format!("invalid query_yaml: {e}")),
    };

    // Parse params YAML
    let params = match QueryParams::from_yaml(&req.params_yaml) {
        Ok(p) => p,
        Err(e) => bail!(format!("invalid params_yaml: {e}")),
    };

    // Parse report YAML
    let report_config: serde_yaml::Value = match serde_yaml::from_str(&req.report_yaml) {
        Ok(v) => flatten_report_section(v),
        Err(e) => bail!(format!("invalid report_yaml: {e}")),
    };

    if let Some(message) =
        crate::query_validation::validate_report_query(&state, &search_query, &req.query_yaml).await
    {
        bail!(format!("invalid query: {message}"));
    }

    // Resolve index name from search_query
    let idx = index_name::resolve_index(&search_query.index, &state);

    // Chain substitution: if the query has named_queries, execute them and
    // substitute values into attribute filters before building the ES query.
    if let Some(named_queries) = &search_query.named_queries.clone() {
        let chain_refs = collect_chain_refs(&search_query.attributes.attributes);
        if !chain_refs.is_empty() {
            let resolved = match crate::routes::chain_executor::execute_named_queries(
                named_queries,
                &chain_refs,
                &idx,
                &Value::Object(Default::default()),
                &state,
            )
            .await
            {
                Ok(r) => r,
                Err(e) => bail!(format!("chain query failed: {e}")),
            };
            if let Err(e) = resolve_chain_refs(
                &mut search_query.attributes.attributes,
                &resolved,
                named_queries,
            ) {
                bail!(format!("chain resolution failed: {e}"));
            }
        }
    }

    // Extract report type (default to "histogram")
    let report_type = report_config
        .get("report")
        .and_then(|v| v.as_str())
        .unwrap_or("histogram");

    // Derive a TypesMap from the startup metadata cache so build_search_body can pick
    // the single correct typed-value docvalue field per attribute.
    let mut ranks_set: Option<HashSet<String>> = None;
    let names_set: Option<HashSet<String>> = None;
    let types_map: Option<genomehubs_query::attr_types::TypesMap> =
        if let Some(ref arc) = state.cache {
            let guard = arc.read().await;
            ranks_set = Some(HashSet::from_iter(guard.taxonomic_ranks.clone()));
            // names_set = Some(HashSet::from_iter(guard.name_classes.clone()));
            Some(guard.as_types_map())
        } else {
            None
        };

    // Build base query from search parameters
    let base_query = match build_report_query(
        &search_query,
        &params,
        state.root_taxon_id().await,
        types_map,
        ranks_set,
        names_set,
    ) {
        Ok(q) => q,
        Err(e) => bail!(e),
    };

    // Dispatch to appropriate report handler
    let result = match report_type {
        "histogram" => {
            report_types::run_histogram_report(
                &state,
                &idx,
                &search_query,
                &params,
                &report_config,
                &base_query,
            )
            .await
        }
        "scatter" => {
            let scatter_options = match scatter_options_from_display(req.display.as_ref()) {
                Ok(options) => options,
                Err(e) => bail!(e),
            };
            report_types::run_scatter_report(
                &state,
                &idx,
                &search_query,
                &params,
                &report_config,
                &base_query,
                &scatter_options,
            )
            .await
        }
        "countPerRank" => {
            report_types::run_count_per_rank_report(&state, &idx, &base_query, &report_config).await
        }
        "sources" => report_types::run_sources_report(&state, &idx, &base_query).await,
        "tree" => {
            let tracks = req.display.as_ref().and_then(|d| d.pointer("/tree/tracks"));
            report_types::run_tree_report(&state, &idx, &base_query, &report_config, tracks).await
        }
        "map" => report_types::run_map_report(&state, &idx, &base_query, &report_config).await,
        "arc" => {
            use crate::report::arc::{run_arc_report, ArcConfig};
            match ArcConfig::from_yaml(&report_config) {
                Ok(cfg) => {
                    run_arc_report(
                        &state.client,
                        &state.es_base,
                        &idx,
                        &base_query,
                        &cfg,
                        &state.cache,
                    )
                    .await
                }
                Err(e) => Err(e),
            }
        }
        unknown => Err(format!("unknown report type: {unknown}")),
    };

    // Return response (optionally include a minimal PlotSpec when requested)
    match result {
        Ok((hits, took, report_data)) => {
            let data_ms = started.elapsed().as_millis();
            let mut plot_spec_value: Option<Value> =
                if req.include_plot_spec.unwrap_or(false) || req.display.is_some() {
                    match genomehubs_query::report::plot_builder::build_plot_spec(
                        report_type,
                        &report_data,
                        req.display.as_ref(),
                    ) {
                        Ok(spec) => serde_json::to_value(&spec).ok(),
                        Err(_) => None,
                    }
                } else {
                    None
                };

            let spec_ms = started.elapsed().as_millis() - data_ms;
            if let ("tree", Some(spec)) = (report_type, plot_spec_value.as_mut()) {
                let phylopic_started = Instant::now();
                if let Err(e) =
                    crate::report::tree_phylopic::attach_tree_phylopics(&state, spec).await
                {
                    return Json(ReportResponse {
                        status: ApiStatus::error(e),
                        report: Value::Null,
                        plot_spec: None,
                    });
                }
                tracing::info!(
                    data_ms,
                    spec_ms,
                    phylopic_ms = phylopic_started.elapsed().as_millis(),
                    total_ms = started.elapsed().as_millis(),
                    "tree report stage timings (ms; response serialisation not included)"
                );
            }

            Json(ReportResponse {
                status: ApiStatus::query_ok(hits, took),
                report: report_data,
                plot_spec: plot_spec_value,
            })
        }
        Err(e) => Json(ReportResponse {
            status: ApiStatus::error(e),
            report: Value::Null,
            plot_spec: None,
        }),
    }
}

/// Build a base filter query from search parameters.
///
/// Uses the query module's query building logic to create a match-all-ish query
/// with the specified filters (taxa, filters, etc.).
fn build_report_query(
    query: &SearchQuery,
    params: &QueryParams,
    root_taxon_id: Option<String>,
    types_map: Option<genomehubs_query::attr_types::TypesMap>,
    ranks_set: Option<HashSet<String>>,
    names_set: Option<HashSet<String>>,
) -> Result<Value, String> {
    let mut search_body_input =
        query_to_body_input("report", query, params, types_map, ranks_set, names_set);
    search_body_input.root_taxon_id = root_taxon_id;

    // Build full search body using query builder
    let body = genomehubs_query::query_builder::build_search_body(&search_body_input)
        .map_err(|e| format!("query builder error: {e}"))?;

    // Extract just the query part from the full search body
    body.get("query")
        .cloned()
        .ok_or_else(|| "query builder produced no query clause".to_string())
}

#[cfg(test)]
mod tests {
    use super::flatten_report_section;

    fn parse(text: &str) -> serde_yaml::Value {
        serde_yaml::from_str(text).expect("valid yaml")
    }

    #[test]
    fn nested_report_section_is_lifted_to_top_level() {
        let config = flatten_report_section(parse(
            "report:\n  report: tree\n  axes:\n    - position: y\n      field: genome_size\n",
        ));
        assert_eq!(config.get("report").and_then(|v| v.as_str()), Some("tree"));
        assert!(config.get("axes").is_some());
    }

    #[test]
    fn flat_report_config_is_unchanged() {
        let config = flatten_report_section(parse("report: tree\ncount_rank: species\n"));
        assert_eq!(config.get("report").and_then(|v| v.as_str()), Some("tree"));
        assert_eq!(
            config.get("count_rank").and_then(|v| v.as_str()),
            Some("species")
        );
    }
}
