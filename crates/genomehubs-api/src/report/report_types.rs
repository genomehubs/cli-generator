//! Per-report-type handler functions.
//!
//! Each handler issues ES queries, applies bounds/aggregation/pipeline logic,
//! and returns structured report data.

use crate::report::tree_fetch::{
    fetch_collapse_plan, fetch_lean_tree, leaf_rank_of, validate_collapse_rank, FetchedTree,
    PlanScope,
};
use chrono::Datelike;
use std::collections::HashSet;

/// Maximum number of tree nodes drawn in a single tree report (server-side hard limit).
const MAX_TREE_NODES: usize = 100_000;

/// Largest raw point set fetched for scatter; matches the ES `index.max_result_window` default.
const RAW_POINT_WINDOW: usize = 10_000;
use crate::report::scatter_collapsed::{
    group_stats_body, parse_extent, parse_group_stats, GroupAxes, GroupCategory, GroupStats,
    RawExtent,
};
use crate::report::scatter_outliers::{
    kite_rects, occupied_cells, outlier_body, outlier_budget, parse_outliers, plan_regions,
    CategoryFilter, OutlierAxes,
};
use genomehubs_query::query::parse_attribute_conjunction;
use genomehubs_query::query::{QueryParams, SearchQuery};
use genomehubs_query::report::axis::{
    AxisInput, AxisRole, AxisSpec, AxisSummary, SortMode, ValueType,
};
use genomehubs_query::report::cat_alias::{
    bucket_index, fold_case_groups, fold_case_labels, group_aliases, group_for,
    numeric_bucket_labels, range_labels, uniform_boundaries, CatGroup,
};
use genomehubs_query::report::cat_select::select_categories;
use genomehubs_query::report::display::ScatterOptions;
use genomehubs_query::report::scatter_collapse::groups_from_plan;
use genomehubs_query::report::tree_collapse::{
    plan_collapse, CollapseNode, CollapsePlan, CollapsedTip,
};
use genomehubs_query::report::BoundsResult;
use serde_json::{json, Value};
use std::sync::Arc;

use crate::es_client;
use crate::index_name;
use crate::report::agg::{
    agg_builder_for, build_nested_attribute_histogram_with_categories,
    build_nested_attribute_scatter_agg, extract_x_other_bucket, x_bucket_agg_name,
    X_OTHER_BUCKET_KEY,
};
use crate::report::bounds::compute_bounds;
use crate::report::field::{
    get_attribute_enum, get_attribute_type, is_attribute, is_rank, resolve_field_storage,
    with_value_presence, FieldStorage,
};
use crate::report::filter_expr::{attribute_conjunction_to_es_query, CacheRef};
use crate::report::pipeline::{Pipeline, ReportContext, ScaleStep};
use crate::report::tree_collapsed::{self, fetch_child_summaries, ChildField, ChildSummary};
use crate::AppState;
use genomehubs_query::report::plot_spec::AxisMeta;
use genomehubs_query::report::tree_track;
use genomehubs_query::report::tree_value_axis::{parse_date_ms, tree_value_axis, REPORT_KEY};

fn value_type_to_string(v: ValueType) -> &'static str {
    match v {
        ValueType::Numeric => "float",
        ValueType::Keyword => "keyword",
        ValueType::Date => "date",
        ValueType::GeoPoint => "coordinate",
        ValueType::TaxonRank => "keyword",
    }
}

/// Extract per-category per-bucket counts from a `categoryHistograms` ES response.
///
/// Uses [`FieldStorage`] to compute deterministic JSON pointer paths rather
/// than searching a candidate list.  The x-axis inner histogram container
/// is always `"by_key"` (attribute) or `"at_rank"` (lineage) — see
/// [`build_inner_x_agg_block`][crate::report::field::build_inner_x_agg_block].
///
/// Returns a JSON object mapping each category key to an array of `doc_count`
/// values, one per main-histogram bucket, aligned by key to the main buckets.
#[allow(clippy::too_many_arguments)]
fn extract_cat_histograms(
    resp: &Value,
    agg_name: &str,
    x_storage: &FieldStorage,
    cat_storage: &FieldStorage,
    x_bucket_agg: &str,
    main_bucket_count: usize,
    cat_labels: &[String],
    show_other: bool,
    cat_is_numeric: bool,
    main_counts: &[u64],
    main_buckets: &[Value],
) -> Value {
    let base = match x_storage.cat_histograms_base(agg_name, cat_storage) {
        Some(p) if resp.pointer(&p).is_some() => p,
        _ => return Value::Null,
    };

    let inner_x = x_storage.inner_x_path(x_bucket_agg);

    // Build main bucket keys list for alignment.
    let main_keys: Vec<String> = main_buckets
        .iter()
        .map(|b| {
            b.get("key")
                .and_then(|k| k.as_str().map(|s| s.to_string()))
                .or_else(|| b.get("key").map(|k| k.to_string()))
                .or_else(|| b.get("id").and_then(|i| i.as_str().map(|s| s.to_string())))
                .unwrap_or_default()
        })
        .collect();

    let mut by_cat = serde_json::Map::new();

    if cat_is_numeric {
        // by_value uses a histogram agg — buckets is an array of { key, histogram: {…} }.
        let cat_buckets = resp
            .pointer(&base)
            .and_then(|b| b.as_array())
            .cloned()
            .unwrap_or_default();
        for bucket in &cat_buckets {
            let key_val = bucket.get("key").cloned().unwrap_or(json!(0));
            let label = if let Some(kf) = key_val.as_f64() {
                kf.to_string()
            } else if let Some(ks) = key_val.as_str() {
                ks.to_string()
            } else {
                key_val.to_string()
            };
            let hist_buckets = bucket
                .pointer(&inner_x)
                .and_then(|b| b.as_array())
                .cloned()
                .unwrap_or_default();
            by_cat.insert(
                label,
                json!(align_to_keys(&hist_buckets, &main_keys, main_bucket_count)),
            );
        }
    } else {
        // by_value uses a filters agg — buckets is an object keyed by label.
        let mut named_sums: Vec<Vec<u64>> = Vec::with_capacity(cat_labels.len());

        for label in cat_labels {
            let hist_path = format!("{}/{}{}", base, label, inner_x);
            let hist_buckets = resp
                .pointer(&hist_path)
                .and_then(|b| b.as_array())
                .cloned()
                .unwrap_or_default();
            let counts = align_to_keys(&hist_buckets, &main_keys, main_bucket_count);
            named_sums.push(counts.clone());
            by_cat.insert(label.clone(), json!(counts));
        }

        if show_other {
            let other_path = format!("{}/other{}", base, inner_x);
            let other_counts: Vec<u64> =
                if let Some(buckets) = resp.pointer(&other_path).and_then(|b| b.as_array()) {
                    let mut v = align_to_keys(buckets, &main_keys, main_bucket_count);
                    v.resize(main_bucket_count, 0);
                    v
                } else {
                    (0..main_bucket_count)
                        .map(|i| {
                            let cat_sum: u64 = named_sums
                                .iter()
                                .map(|c| c.get(i).copied().unwrap_or(0))
                                .sum();
                            main_counts
                                .get(i)
                                .copied()
                                .unwrap_or(0)
                                .saturating_sub(cat_sum)
                        })
                        .collect()
                };
            by_cat.insert("other".to_string(), json!(other_counts));
        }
    }

    if by_cat.is_empty() {
        Value::Null
    } else {
        Value::Object(by_cat)
    }
}

/// Align a per-category inner histogram bucket list to the main-axis key ordering.
///
/// Returns a `Vec<u64>` of length `main_bucket_count`, each entry being the
/// `doc_count` for the corresponding main bucket key.  Missing inner keys
/// produce a zero count.
fn align_to_keys(
    inner_buckets: &[Value],
    main_keys: &[String],
    main_bucket_count: usize,
) -> Vec<u64> {
    let mut map: std::collections::HashMap<String, u64> =
        std::collections::HashMap::with_capacity(inner_buckets.len());
    for b in inner_buckets {
        let k = b.get("key").cloned().unwrap_or(json!(""));
        let kstr = if let Some(s) = k.as_str() {
            s.to_string()
        } else if let Some(n) = k.as_f64() {
            n.to_string()
        } else {
            k.to_string()
        };
        let cnt = b.get("doc_count").and_then(|c| c.as_u64()).unwrap_or(0);
        map.insert(kstr, cnt);
    }
    let mut counts: Vec<u64> = main_keys
        .iter()
        .map(|k| *map.get(k).unwrap_or(&0))
        .collect();
    counts.resize(main_bucket_count, 0);
    counts
}

/// Run a histogram (or categorised histogram) report.
///
/// Returns `(doc_count, took_ms, report_json)` or error.
pub async fn run_histogram_report(
    state: &Arc<AppState>,
    index: &str,
    _search_query: &SearchQuery,
    _params: &QueryParams,
    report_config: &serde_yaml::Value,
    base_query: &Value,
) -> Result<(u64, u64, Value), String> {
    let x_spec = resolve_axis_spec(AxisRole::X, report_config, state)
        .await
        .ok_or("report config missing 'x' axis (set 'x' field or use 'axes')")?;
    let cat_spec_opt = resolve_axis_spec(AxisRole::Cat, report_config, state).await;

    // Resolve storage types up-front so presence filters and extraction paths
    // are computed from the same source of truth.
    let x_storage = resolve_field_storage(&x_spec.field, x_spec.value_type, &state.cache)?;
    let cat_storage_opt: Option<FieldStorage> = if let Some(ref cat_spec) = cat_spec_opt {
        Some(resolve_field_storage(
            &cat_spec.field,
            cat_spec.value_type,
            &state.cache,
        )?)
    } else {
        None
    };

    // Require a value on the x axis for every counted record, so bounds, counts and raw data
    // describe only points that can be plotted.
    let presence_query = with_value_presence(base_query, &[&x_storage]);
    let base_query = &presence_query;

    // Augment the base query for bounds computation with a presence-filter
    // for the opposite axis so bounds reflect only records that will be
    // plotted.
    let cat_presence = cat_storage_opt.as_ref().map(|s| s.presence_filter());
    let x_base_query = if let Some(f) = cat_presence {
        json!({ "bool": { "must": [ base_query.clone(), f ] } })
    } else {
        base_query.clone()
    };

    let x_bounds = compute_bounds(
        &state.client,
        &state.es_base,
        index,
        &x_spec,
        &x_base_query,
        &state.cache,
    )
    .await?;

    let agg_name = "x_agg";
    let x_inner_agg = x_bucket_agg_name(x_spec.value_type);

    // Build aggregation — categorized path supports both keyword (filters) and numeric (histogram) cat.
    let (final_agg, cat_labels, show_other_cat, cat_is_numeric) =
        if let Some(ref cat_spec) = cat_spec_opt {
            // Require the x-axis presence when computing cat bounds so returned
            // categories are only those that will be plotted.
            let x_presence = x_storage.presence_filter();
            let cat_base_query = json!({ "bool": { "must": [ base_query.clone(), x_presence ] } });

            let cat_bounds = compute_bounds(
                &state.client,
                &state.es_base,
                index,
                cat_spec,
                &cat_base_query,
                &state.cache,
            )
            .await?;
            // Keyword labels fold case so `Scaffold`/`scaffold` share one category; the
            // builder receives the raw spellings so its `terms` filters match every variant.
            let is_keyword_cat = matches!(
                cat_spec.value_type,
                ValueType::Keyword | ValueType::TaxonRank
            );
            let labels = if is_keyword_cat {
                fold_case_labels(&cat_bounds.cat_labels)
            } else {
                cat_bounds.cat_labels.clone()
            };
            let show_other = cat_spec.opts.show_other;
            let is_numeric = !is_keyword_cat;
            let agg = build_nested_attribute_histogram_with_categories(
                agg_name,
                &x_spec,
                &x_bounds,
                cat_spec.field.as_str(),
                cat_spec.value_type,
                &cat_bounds,
                &cat_bounds.cat_labels,
                show_other,
                &state.cache,
            )?;
            (agg, labels, show_other, is_numeric)
        } else {
            let x_agg = agg_builder_for(&x_spec, &x_bounds, &state.cache)?;
            (x_agg.build(agg_name), vec![], false, false)
        };

    let es_body = json!({ "size": 0, "query": base_query, "aggs": final_agg });
    let resp = es_client::execute_search(&state.client, &state.es_base, index, &es_body).await?;

    let took = resp.get("took").and_then(|t| t.as_u64()).unwrap_or(0);
    let total_hits = resp
        .pointer("/hits/total/value")
        .and_then(|v| v.as_u64())
        .unwrap_or(0);

    // Extract main histogram buckets (path is the same whether categorized or not).
    let x_agg = agg_builder_for(&x_spec, &x_bounds, &state.cache)?;
    let raw_buckets = x_agg.extract(&resp, agg_name);

    let main_counts: Vec<u64> = raw_buckets
        .iter()
        .map(|b| b.get("doc_count").and_then(|c| c.as_u64()).unwrap_or(0))
        .collect();

    let by_cat = if let Some(ref cat_storage) = cat_storage_opt {
        if !cat_labels.is_empty() || cat_is_numeric {
            extract_cat_histograms(
                &resp,
                agg_name,
                &x_storage,
                cat_storage,
                x_inner_agg,
                raw_buckets.len(),
                &cat_labels,
                show_other_cat,
                cat_is_numeric,
                &main_counts,
                &raw_buckets,
            )
        } else {
            Value::Null
        }
    } else {
        Value::Null
    };

    let pipeline = Pipeline::new().add(ScaleStep);
    let ctx = ReportContext {
        scale: x_spec.opts.scale,
        cat_labels: x_bounds.cat_labels.clone(),
        show_other: x_spec.opts.show_other,
    };
    let processed_raw = pipeline.run(raw_buckets.clone(), &ctx);

    // Align and label processed buckets. When the bounds provide an
    // authoritative `fixed_terms` list, use that ordering and drop any
    // unexpected buckets. Otherwise, for keyword axes drop zero-count
    // placeholder buckets and ensure each bucket has a label.
    let processed_buckets = if !x_bounds.fixed_terms.is_empty() {
        align_and_label_processed_buckets(
            processed_raw,
            &x_bounds.fixed_terms,
            &x_bounds.cat_labels,
        )
    } else {
        let mut pb = processed_raw;
        if matches!(x_spec.value_type, ValueType::Keyword) {
            pb.retain(|b| b.get("doc_count").and_then(|c| c.as_u64()).unwrap_or(0) > 0);
        }
        for b in pb.iter_mut() {
            if b.get("label").is_none() {
                let id_str = b
                    .get("key")
                    .and_then(|k| k.as_str().map(|s| s.to_string()))
                    .unwrap_or_else(|| b.get("key").map(|k| k.to_string()).unwrap_or_default());
                b["label"] = json!(id_str);
            }
        }
        pb
    };

    // allValues: flat array of doc_counts parallel to buckets.
    let all_values: Vec<u64> = raw_buckets
        .iter()
        .map(|b| b.get("doc_count").and_then(|c| c.as_u64()).unwrap_or(0))
        .collect();

    let mut report_data = json!({
        "type": "histogram",
        "x": {
            "field": x_spec.field.as_str(),
            "scale": format!("{:?}", x_spec.opts.scale).to_lowercase(),
            "domain": x_bounds.domain,
            "tickCount": x_bounds.tick_count,
            "value_type": value_type_to_string(x_spec.value_type)
        },
        "buckets": processed_buckets,
        "allValues": all_values
    });

    if !by_cat.is_null() {
        report_data["by_cat"] = by_cat.clone();
        if let Some(ref cat_spec) = cat_spec_opt {
            report_data["cat"] = json!({
                "field": cat_spec.field,
                "value_type": value_type_to_string(cat_spec.value_type),
                "scale": format!("{:?}", cat_spec.opts.scale).to_lowercase()
            });
        }

        // Determine the final `cats` labels. Prefer the pre-computed
        // `cat_labels` (from bounds) when present; otherwise derive
        // readable labels from the `by_cat` histogram keys. This covers
        // numeric/date category histograms where `cat_labels` is empty.
        // Also compute numeric `tick_values` (boundaries) when applicable
        // and attach them to `report_data["cat"]["tick_values"]` so the
        // plot-spec builder can use them for binned encodings.
        let mut final_cat_labels = cat_labels.clone();
        let mut cat_tick_values: Option<Vec<f64>> = None;
        // Keep canonical raw category keys (object keys) for `report.cats`
        // so downstream converters can look up `by_cat[cat_key]`. We'll add
        // human-readable labels into `report.cat.tick_labels`.
        let mut cat_keys: Vec<String> = Vec::new();
        if final_cat_labels.is_empty() {
            if let Some(obj) = by_cat.as_object() {
                if !obj.is_empty() {
                    // Preserve insertion order of the buckets as returned by ES.
                    let keys: Vec<String> = obj.keys().cloned().collect();
                    cat_keys = keys.clone();
                    if let Some(ref cat_spec) = cat_spec_opt {
                        match cat_spec.value_type {
                            ValueType::Date => {
                                // Parse numeric keys and compute adjacent boundaries
                                // to present human-friendly date ranges.
                                let nums: Vec<f64> = keys
                                    .iter()
                                    .map(|k| k.parse::<f64>().unwrap_or_default())
                                    .collect();
                                if nums.is_empty() {
                                    final_cat_labels = keys;
                                } else {
                                    // estimate interval from first two keys, fallback to 1
                                    let width = if nums.len() >= 2 {
                                        nums[1] - nums[0]
                                    } else {
                                        1.0
                                    };
                                    let mut boundaries = nums.clone();
                                    boundaries.push(nums.last().copied().unwrap_or(0.0) + width);
                                    // Attach numeric boundaries for the axis
                                    cat_tick_values = Some(boundaries.clone());
                                    let mut labels: Vec<String> = Vec::with_capacity(nums.len());
                                    for i in 0..nums.len() {
                                        let left = nums[i];
                                        let right = boundaries[i + 1];
                                        // Heuristic: treat large values as milliseconds,
                                        // otherwise seconds since epoch.
                                        let left_i = left as i64;
                                        let right_i = right as i64;
                                        let left_dt = if left_i.abs() > 1_000_000_000_000 {
                                            // milliseconds -> seconds + nanos
                                            let s = left_i / 1000;
                                            #[allow(clippy::cast_abs_to_unsigned)]
                                            let ns = ((left_i % 1000).abs() as u32) * 1_000_000;
                                            #[allow(deprecated)]
                                            chrono::NaiveDateTime::from_timestamp_opt(s, ns)
                                        } else {
                                            #[allow(deprecated)]
                                            chrono::NaiveDateTime::from_timestamp_opt(left_i, 0)
                                        };
                                        let right_dt = if right_i.abs() > 1_000_000_000_000 {
                                            let s = right_i / 1000;
                                            #[allow(clippy::cast_abs_to_unsigned)]
                                            let ns = ((right_i % 1000).abs() as u32) * 1_000_000;
                                            #[allow(deprecated)]
                                            chrono::NaiveDateTime::from_timestamp_opt(s, ns)
                                        } else {
                                            #[allow(deprecated)]
                                            chrono::NaiveDateTime::from_timestamp_opt(right_i, 0)
                                        };
                                        if let (Some(ldt), Some(rdt)) = (left_dt, right_dt) {
                                            #[allow(deprecated)]
                                            let ldt = chrono::DateTime::<chrono::Utc>::from_utc(
                                                ldt,
                                                chrono::Utc,
                                            );
                                            #[allow(deprecated)]
                                            let rdt = chrono::DateTime::<chrono::Utc>::from_utc(
                                                rdt,
                                                chrono::Utc,
                                            );
                                            // Format as %Y-%m if day is 1, else %Y-%m-%d; collapse to %Y if month and day are both 1
                                            let fmt_date = |dt: &chrono::DateTime<chrono::Utc>| {
                                                let y = dt.year();
                                                let m = dt.month();
                                                let d = dt.day();
                                                if m == 1 && d == 1 {
                                                    format!("{:04}", y)
                                                } else if d == 1 {
                                                    format!("{:04}-{:02}", y, m)
                                                } else {
                                                    format!("{:04}-{:02}-{:02}", y, m, d)
                                                }
                                            };
                                            labels.push(format!(
                                                "{} to {}",
                                                fmt_date(&ldt),
                                                fmt_date(&rdt)
                                            ));
                                        } else if let Some(ldt) = left_dt {
                                            #[allow(deprecated)]
                                            let ldt = chrono::DateTime::<chrono::Utc>::from_utc(
                                                ldt,
                                                chrono::Utc,
                                            );
                                            labels.push(format!("{}", ldt.format("%Y-%m-%d")));
                                        } else {
                                            labels.push(keys[i].clone());
                                        }
                                    }
                                    final_cat_labels = labels;
                                }
                            }
                            _ => {
                                // Numeric buckets: produce readable range labels
                                let nums: Vec<f64> = keys
                                    .iter()
                                    .map(|k| k.parse::<f64>().unwrap_or_default())
                                    .collect();
                                if nums.is_empty() {
                                    final_cat_labels = keys;
                                } else {
                                    let (labels, boundaries) = numeric_bucket_labels(&nums);
                                    // Attach numeric boundaries for the axis
                                    cat_tick_values = Some(boundaries);
                                    final_cat_labels = labels;
                                }
                            }
                        }
                    } else {
                        final_cat_labels = keys.clone();
                        cat_keys = keys;
                    }
                }
            }
        }
        if let Some(tvals) = cat_tick_values {
            report_data["cat"]["tick_values"] = json!(tvals);
        }

        // Use raw category keys for `report.cats` (these are the keys used
        // to index `by_cat`). Provide human-readable labels under
        // `report.cat.tick_labels` so the plot-spec builder can use them for
        // legend/axis labeling while converters still match counts by key.
        if cat_keys.is_empty() {
            // Fallback: when we didn't capture keys earlier, attempt to
            // populate from final_cat_labels (they may already be raw keys).
            report_data["cats"] = json!(final_cat_labels.clone());
        } else {
            report_data["cats"] = json!(cat_keys);
        }
        if !final_cat_labels.is_empty() {
            let display_labels = match cat_spec_opt.as_ref() {
                Some(cat_spec) => rank_display_labels(state, cat_spec, &final_cat_labels).await,
                None => final_cat_labels.clone(),
            };
            report_data["cat"]["tick_labels"] = json!(display_labels);
        }
    }

    Ok((total_hits, took, report_data))
}

/// Display labels for a category: taxon-rank IDs become scientific names.
///
/// Keys stay as taxon IDs elsewhere, so only the labels shown to the user change. Labels that
/// are not taxon IDs (for example `other`) are returned unchanged.
async fn rank_display_labels(
    state: &Arc<AppState>,
    cat_spec: &AxisSpec,
    labels: &[String],
) -> Vec<String> {
    if !matches!(cat_spec.value_type, ValueType::TaxonRank) {
        return labels.to_vec();
    }
    let is_taxon_id = |label: &str| !label.is_empty() && label.chars().all(|c| c.is_ascii_digit());
    let ids: Vec<String> = labels
        .iter()
        .filter(|label| is_taxon_id(label))
        .cloned()
        .collect();
    let names = fetch_taxon_labels(state, &ids, &cat_spec.field)
        .await
        .unwrap_or_else(|_| ids.clone());
    let mut names = names.into_iter();
    labels
        .iter()
        .map(|label| {
            if is_taxon_id(label) {
                names.next().unwrap_or_else(|| label.clone())
            } else {
                label.clone()
            }
        })
        .collect()
}

/// Run a countPerRank report (counts per taxonomic rank).
pub async fn run_count_per_rank_report(
    state: &Arc<AppState>,
    index: &str,
    base_query: &Value,
    _report_config: &serde_yaml::Value,
) -> Result<(u64, u64, Value), String> {
    // Group by taxon_rank and return counts at each rank.
    // Response format: simplified v3 style with just rank and count per bucket.
    let es_body = json!({
        "size": 0,
        "query": base_query,
        "aggs": {
            "by_rank": {
                "terms": { "field": "taxon_rank", "size": 100 }
            }
        }
    });

    let resp = es_client::execute_search(&state.client, &state.es_base, index, &es_body).await?;
    let took = resp.get("took").and_then(|t| t.as_u64()).unwrap_or(0);
    let total_hits = resp
        .pointer("/hits/total/value")
        .and_then(|v| v.as_u64())
        .unwrap_or(0);

    // Transform ES buckets to v3 format: simplify to just rank + count.
    let es_buckets = resp
        .pointer("/aggregations/by_rank/buckets")
        .and_then(|b| b.as_array())
        .cloned()
        .unwrap_or_default();

    let buckets: Vec<Value> = es_buckets
        .iter()
        .map(|bucket| {
            let rank = bucket
                .get("key")
                .and_then(|k| k.as_str())
                .unwrap_or("unknown");
            let count = bucket
                .get("doc_count")
                .and_then(|c| c.as_u64())
                .unwrap_or(0);
            json!({
                "rank": rank,
                "count": count
            })
        })
        .collect();

    let report_data = json!({
        "buckets": buckets
    });

    Ok((total_hits, took, report_data))
}

/// Run a sources report (top sources by count).
pub async fn run_sources_report(
    state: &Arc<AppState>,
    index: &str,
    base_query: &Value,
) -> Result<(u64, u64, Value), String> {
    // Aggregate attributes (nested) -> fields -> sources, collecting metadata per source.
    // This mirrors the v2 implementation to extract field associations, URLs, and dates.
    let es_body = json!({
        "size": 0,
        "query": base_query,
        "aggs": {
            "attributes": {
                "nested": { "path": "attributes" },
                "aggs": {
                    "direct": {
                        "filter": { "match": { "attributes.aggregation_source": "direct" } },
                        "aggs": {
                            "fields": {
                                "terms": { "field": "attributes.key", "size": 200 },
                                "aggs": {
                                    "summary": {
                                        "nested": { "path": "attributes.values" },
                                        "aggs": {
                                            "terms": {
                                                "terms": { "field": "attributes.values.source.raw", "size": 200 },
                                                "aggs": {
                                                    "min_date": {
                                                        "min": { "field": "attributes.values.source_date", "format": "yyyy-MM-dd" }
                                                    },
                                                    "max_date": {
                                                        "max": { "field": "attributes.values.source_date", "format": "yyyy-MM-dd" }
                                                    },
                                                    "url": {
                                                        "terms": { "field": "attributes.values.source_url", "size": 1 }
                                                    }
                                                }
                                            }
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
    });

    let resp = es_client::execute_search(&state.client, &state.es_base, index, &es_body).await?;
    let took = resp.get("took").and_then(|t| t.as_u64()).unwrap_or(0);
    let total_hits = resp
        .pointer("/hits/total/value")
        .and_then(|v| v.as_u64())
        .unwrap_or(0);

    // Extract nested aggregation structure and build sources object.
    // For each field, iterate through sources and build: {source_name: {count, attributes, url, date}}
    let mut sources_map: std::collections::BTreeMap<String, serde_json::Map<String, Value>> =
        std::collections::BTreeMap::new();

    if let Some(fields_agg) = resp.pointer("/aggregations/attributes/direct/fields/buckets") {
        if let Some(field_buckets) = fields_agg.as_array() {
            for field_bucket in field_buckets {
                let field_name = field_bucket
                    .get("key")
                    .and_then(|k| k.as_str())
                    .unwrap_or("unknown");

                // Navigate into summary -> terms buckets
                if let Some(source_buckets) = field_bucket.pointer("/summary/terms/buckets") {
                    if let Some(sources) = source_buckets.as_array() {
                        for source_bucket in sources {
                            let source_name = source_bucket
                                .get("key")
                                .and_then(|k| k.as_str())
                                .unwrap_or("unknown")
                                .to_string();
                            let count = source_bucket
                                .get("doc_count")
                                .and_then(|c| c.as_u64())
                                .unwrap_or(0);

                            // Get or create source entry
                            let entry = sources_map.entry(source_name.clone()).or_default();

                            // Update count
                            if let Some(existing_count) =
                                entry.get("count").and_then(|c| c.as_u64())
                            {
                                entry.insert("count".to_string(), json!(existing_count + count));
                            } else {
                                entry.insert("count".to_string(), json!(count));
                            }

                            // Add field to attributes list
                            let attrs = entry
                                .entry("attributes".to_string())
                                .or_insert_with(|| json!(Vec::<String>::new()));
                            if let Some(arr) = attrs.as_array_mut() {
                                if !arr.iter().any(|v| v.as_str() == Some(field_name)) {
                                    arr.push(json!(field_name));
                                }
                            }

                            // Extract and set URL if present
                            if let Some(url_agg) = source_bucket.pointer("/url/buckets") {
                                if let Some(url_buckets) = url_agg.as_array() {
                                    if let Some(first_url) = url_buckets.first() {
                                        if let Some(url) = first_url.get("key") {
                                            entry.insert("url".to_string(), url.clone());
                                        }
                                    }
                                }
                            }

                            // Extract date range (use min as date if available)
                            if let Some(min_date) = source_bucket
                                .pointer("/min_date/value_as_string")
                                .and_then(|v| v.as_str())
                            {
                                entry.insert("date".to_string(), json!(min_date));
                            }
                        }
                    }
                }
            }
        }
    }

    // Convert BTreeMap to regular JSON object
    let mut sources_obj = serde_json::Map::new();
    for (source_name, mut source_data) in sources_map {
        // Ensure attributes is sorted for consistency
        if let Some(attrs) = source_data.get_mut("attributes") {
            if let Some(arr) = attrs.as_array_mut() {
                arr.sort_by(|a, b| a.as_str().unwrap_or("").cmp(b.as_str().unwrap_or("")));
            }
        }
        sources_obj.insert(source_name, Value::Object(source_data));
    }

    let report_data = json!({
        "sources": sources_obj
    });

    Ok((total_hits, took, report_data))
}

/// Run a tree report (hierarchical taxonomy).
///
/// Builds a taxon tree from the matched set with full v2 parity:
/// 1. Finding the LCA via nested lineage aggregation
/// 2. Using search_after pagination to fetch all matching taxa
/// 3. Walking each result's lineage to build parent-child relationships
/// 4. Extracting per-node attribute fields and cat label
/// 5. Running a second paginated search when `status_filter` is set
/// 6. Propagating cat labels up to `cat_rank` ancestors
/// 7. Collapsing monotypic nodes when `collapse_monotypic` is set
/// 8. Computing subtree counts and depth statistics
///
/// The tree is capped at 100 000 nodes to match v2 behaviour.
pub async fn run_tree_report(
    state: &Arc<AppState>,
    index: &str,
    base_query: &Value,
    report_config: &serde_yaml::Value,
    tracks: Option<&Value>,
) -> Result<(u64, u64, Value), String> {
    use std::collections::{BTreeMap, HashSet};

    const PAGE_SIZE: usize = 500;

    if report_config.get("rank").is_some() {
        return Err(
            "report type 'tree' does not accept 'rank'; set the rank in the query".to_string(),
        );
    }

    // --- Collect metric field specs from `axes` entries with position: y ---
    // Optional: count descendants of a specific rank per tree node (e.g. count_rank: species).
    let count_rank: Option<String> = report_config
        .get("count_rank")
        .and_then(|v| v.as_str())
        .map(str::to_string);
    let count_bands = parse_count_bands(tracks, &state.cache)?;
    let band_ranks = band_count_ranks(&count_bands, count_rank.as_deref())?;
    let descendant_ranks = parse_descendant_count_ranks(tracks, count_rank.as_deref())?;
    let fetch_ranks = count_fetch_ranks(count_rank.as_deref(), &band_ranks, &descendant_ranks);

    let y_inputs = parse_tree_y_axes(report_config)?;
    let y_field: Option<String> = y_inputs.first().map(|input| input.field.clone());
    let tree_inputs = add_track_inputs(y_inputs, tracks)?;
    let tree_field_specs = resolve_tree_field_specs(tree_inputs, state, &count_bands).await;

    // --- Cat axis: resolve full AxisSpec + bounds (same pipeline as histogram) ---
    let cat_spec_opt = resolve_axis_spec(AxisRole::Cat, report_config, state).await;
    // Rank categories are labelled from tree node names, so they skip attribute bounds.
    let cat_is_rank = cat_spec_opt
        .as_ref()
        .is_some_and(|spec| matches!(spec.value_type, ValueType::TaxonRank));
    let cat_bounds_opt = match cat_spec_opt.as_ref() {
        Some(cat_spec) if !cat_is_rank => Some(
            compute_bounds(
                &state.client,
                &state.es_base,
                index,
                cat_spec,
                base_query,
                &state.cache,
            )
            .await?,
        ),
        _ => None,
    };
    let cat_field: Option<String> = cat_spec_opt.as_ref().map(|s| s.field.clone());
    // Alias groups merge several raw values under one shared label (v2 `val@alias`).
    let cat_groups: Vec<CatGroup> = cat_spec_opt
        .as_ref()
        .map(|spec| group_aliases(&spec.opts.fixed_values))
        .unwrap_or_default();
    let cat_edges: Vec<f64> = cat_bounds_opt
        .as_ref()
        .map(numeric_category_edges)
        .unwrap_or_default();
    let cat_labels: Vec<String> = if !cat_groups.is_empty() {
        group_labels(&cat_groups)
    } else {
        cat_bounds_opt
            .as_ref()
            .map(|b| ungrouped_cat_labels(b, &cat_edges))
            .unwrap_or_default()
    };
    let attr_cat_field: Option<&str> = if cat_is_rank {
        None
    } else {
        cat_field.as_deref()
    };
    let axis_binning = attr_cat_field.map(|field| CatBinning {
        field: field.to_string(),
        labels: cat_labels.clone(),
        groups: cat_groups.clone(),
        boundaries: cat_edges,
        show_other: false,
    });
    let cats = CatBindings {
        tracks: track_cat_binnings(state, index, base_query, tracks, axis_binning.as_ref()).await?,
        axis: axis_binning,
    };
    let rank_fields = rank_track_fields(state, tracks);

    // --- Optional propagation rank for cat labels ---
    let cat_rank: Option<String> = report_config
        .get("cat_rank")
        .and_then(|v| v.as_str())
        .map(str::to_string);

    // --- Status filter: compile query-string fragment into ES clause ---
    let status_filter_str: Option<String> = report_config
        .get("status_filter")
        .and_then(|v| v.as_str())
        .map(str::to_string);

    // --- Collapse monotypic ---
    let collapse_monotypic = report_config
        .get("collapse_monotypic")
        .and_then(|v| v.as_bool())
        .unwrap_or(false);
    let leaf_target = tree_leaf_target(report_config, MAX_TREE_NODES);
    let include_ancestral = show_ancestral_values(report_config);

    // --- Step 1: Find LCA ---
    let (lca_id, lca_name, lca_rank, lca_parent, total_hits, lca_took) =
        find_tree_lca(state, index, base_query).await?;

    if total_hits == 0 {
        return Ok((0, lca_took, json!({ "lca": null, "treeNodes": {} })));
    }

    // The status filter needs every hit, so it keeps the full-fetch path. Otherwise the tree is
    // planned: from one lean lineage scan when the result is small, and from batched top-down
    // fetches when it is large. Monotypic collapse runs afterwards on the planned subset.
    let can_plan = status_filter_str.is_none();
    let use_lean = can_plan && total_hits <= state.tree_lean_max_hits;

    if !can_plan && total_hits > MAX_TREE_NODES as u64 {
        return Err(format!(
            "Tree limited to {MAX_TREE_NODES} nodes; query returns {total_hits} taxa. \
             Add filters to reduce the result set."
        ));
    }

    // --- Step 2: Build the tree, from a planned fetch or from every hit ---
    let mut tree_nodes: BTreeMap<String, serde_json::Map<String, Value>> = BTreeMap::new();
    let mut direct_results: HashSet<String> = HashSet::new();
    let mut search_after: Option<Value> = None;
    let mut took_total = lca_took;
    let mut fetched = 0usize;

    let planned: Option<CollapsePlan> = if can_plan {
        let leaf_rank = leaf_rank_of(base_query);
        let scope = PlanScope {
            base_query,
            root_id: &lca_id,
            root_rank: &lca_rank,
            leaf_rank: &leaf_rank,
        };
        let plan_source = if use_lean {
            fetch_lean_tree(&state.client, &state.es_base, index, &scope, leaf_target).await?
        } else {
            fetch_collapse_plan(&state.client, &state.es_base, index, &scope, leaf_target).await?
        };
        let (planned_nodes, plan, took) = fetch_planned_tree(
            state,
            index,
            &lca_id,
            plan_source,
            &tree_field_specs,
            &cats,
            include_ancestral,
        )
        .await?;
        took_total += took;
        tree_nodes = planned_nodes;
        Some(plan)
    } else {
        None
    };

    if planned.is_none() {
        loop {
            let mut es_body = json!({
                "size": PAGE_SIZE,
                "query": base_query,
                "_source": ["taxon_id", "scientific_name", "taxon_rank", "parent", "lineage", "attributes"],
                "sort": [{ "taxon_id": "asc" }]
            });
            if let Some(ref cursor) = search_after {
                es_body["search_after"] = cursor.clone();
            }

            let resp =
                es_client::execute_search(&state.client, &state.es_base, index, &es_body).await?;
            took_total += resp.get("took").and_then(|t| t.as_u64()).unwrap_or(0);

            let hits = resp
                .pointer("/hits/hits")
                .and_then(|h| h.as_array())
                .cloned()
                .unwrap_or_default();

            if hits.is_empty() {
                break;
            }

            for hit in &hits {
                if let Some(src) = hit.get("_source") {
                    process_tree_hit(
                        src,
                        &lca_id,
                        &tree_field_specs,
                        &cats,
                        include_ancestral,
                        &mut tree_nodes,
                        &mut direct_results,
                    );
                    fetched += 1;
                    if fetched >= MAX_TREE_NODES {
                        break;
                    }
                }
            }

            search_after = hits.last().and_then(|h| h.get("sort")).cloned();
            if hits.len() < PAGE_SIZE || fetched >= MAX_TREE_NODES {
                break;
            }
        }
    }

    // --- Step 3: Status filter — run second paginated search, collect matching IDs ---
    let status_node_ids: Option<HashSet<String>> = if let Some(ref filter_str) = status_filter_str {
        let filter_clause = crate::report::filter_expr::filter_expr_to_es_query(
            filter_str,
            base_query,
            &state.cache,
        )
        .map_err(|message| format!("invalid status_filter '{filter_str}': {message}"))?;
        let mut ids: HashSet<String> = HashSet::new();
        let mut sa: Option<Value> = None;
        loop {
            let mut body = json!({
                "size": PAGE_SIZE,
                "query": filter_clause,
                "_source": ["taxon_id"],
                "sort": [{ "taxon_id": "asc" }]
            });
            if let Some(ref cursor) = sa {
                body["search_after"] = cursor.clone();
            }
            let resp =
                es_client::execute_search(&state.client, &state.es_base, index, &body).await?;
            took_total += resp.get("took").and_then(|t| t.as_u64()).unwrap_or(0);
            let hits = resp
                .pointer("/hits/hits")
                .and_then(|h| h.as_array())
                .cloned()
                .unwrap_or_default();
            if hits.is_empty() {
                break;
            }
            for hit in &hits {
                if let Some(id) = hit.pointer("/_source/taxon_id").and_then(|v| v.as_str()) {
                    ids.insert(id.to_string());
                }
            }
            sa = hits.last().and_then(|h| h.get("sort")).cloned();
            if hits.len() < PAGE_SIZE {
                break;
            }
        }
        Some(ids)
    } else {
        None
    };

    // --- Step 3b: Subtree tip counts, read by rank-track binning ---
    // A planned fetch already carries every node's species count, so it is not recomputed.
    if planned.is_none() {
        compute_subtree_counts(&mut tree_nodes, &lca_id, &direct_results);
    }

    // --- Step 4: Key rank categories by taxon ID, then propagate cat labels up to cat_rank ancestors ---
    let rank_cat: Option<(String, RankCats)> =
        cat_field.as_deref().filter(|_| cat_is_rank).map(|rank| {
            (
                rank.to_string(),
                rank_categories(&tree_nodes, rank, &cat_groups),
            )
        });
    if let Some((rank, rank_cats)) = &rank_cat {
        apply_rank_categories(&mut tree_nodes, &lca_id, rank, rank_cats);
    }
    if let Some(ref rank) = cat_rank {
        propagate_cat_to_rank(&mut tree_nodes, &lca_id, rank);
    }
    let mut rank_track_cats: Vec<(String, RankCats)> = Vec::new();
    for field in &rank_fields {
        let entry = track_entry(tracks, field);
        let groups = alias_groups(field, entry)?;
        let mut cats = rank_categories(&tree_nodes, field, &groups);
        let input = category_axis_input(field, entry)?;
        if let Some(bin_count) = input.bin_count {
            let show_other = input.show_other.unwrap_or(false);
            cats = bin_rank_categories(cats, &tree_nodes, bin_count, show_other);
        }
        rank_track_cats.push((field.clone(), cats));
    }
    for (field, rank_cats) in &rank_track_cats {
        apply_rank_track_labels(&mut tree_nodes, &lca_id, field, rank_cats);
    }

    // --- Step 5: Collapse monotypic nodes ---
    if collapse_monotypic {
        let cat_rank_field = cat_field.as_deref().filter(|_| cat_is_rank);
        let preserve_ranks =
            monotypic_preserve_ranks(report_config, cat_rank_field, &rank_fields, tracks);
        collapse_monotypic_nodes(&mut tree_nodes, &lca_id, &preserve_ranks);
    }

    // --- Step 6: Descendant rank counts (optional) ---
    // One ES query per distinct rank: the report-level rank plus any track-level ranks.
    // Each query counts, for every tree node, the taxa at that rank beneath it.
    if !fetch_ranks.is_empty() {
        // Speed-up: restrict descendant count aggregation to the set of tree
        // node IDs we've already collected so ES only computes counts for
        // those ancestors. Fall back to the composite path when the set is large.
        let candidate_ids: Vec<String> = tree_nodes.keys().cloned().collect();
        let candidate_slice: Option<&[String]> = if candidate_ids.len() <= 10_000 {
            Some(candidate_ids.as_slice())
        } else {
            None
        };
        for rank in &fetch_ranks {
            let bands_for_rank = bands_at_rank(&count_bands, &band_ranks, rank);
            let descendant_counts = fetch_descendant_counts(
                &state.client,
                &state.es_base,
                index,
                &lca_id,
                &CountScope {
                    rank,
                    base_query: None,
                },
                candidate_slice,
                &bands_for_rank,
            )
            .await?;
            took_total += descendant_counts.took;
            let node_field = descendant_count_field(rank, count_rank.as_deref());
            apply_rank_counts(
                &mut tree_nodes,
                &node_field,
                descendant_counts,
                &bands_for_rank,
            );
        }
    }

    apply_tree_status(
        &mut tree_nodes,
        status_node_ids.as_ref(),
        !tree_field_specs.is_empty(),
    );
    insert_descendant_count_fields(&mut tree_nodes);

    // --- Step 8: Compute tree depths from LCA (full tree, before any collapse) ---
    let (max_depth, min_depth) = compute_tree_depths(&tree_nodes, &lca_id);

    // --- Step 9: Build response ---
    // Value axes: one per value-track field plus the y field; taxon indexes only.
    // Axes are computed on the full tree so collapsing does not change their range.
    let value_axes = if is_taxon_index(index) {
        value_track_axes(tracks, y_field.as_deref(), &tree_field_specs, &tree_nodes)?
    } else {
        std::collections::BTreeMap::new()
    };
    let value_axis = y_field.as_deref().and_then(|field| value_axes.get(field));

    // --- Step 9b: Collapse to the requested leaf target (only when tree_threshold is set) ---
    let plan = match planned {
        Some(plan) => plan,
        None => plan_tree_collapse(&tree_nodes, &lca_id, leaf_target)?,
    };
    let attribute_specs = attribute_field_specs(&tree_field_specs, &count_bands);
    took_total += apply_collapsed_summaries(
        state,
        index,
        &mut tree_nodes,
        &plan,
        &attribute_specs,
        &cats,
    )
    .await?;
    if phylopic_track_rank(tracks).is_some() {
        took_total += apply_representatives(state, index, &mut tree_nodes, &plan).await?;
    }
    let collapsed_groups = apply_collapse_plan(&mut tree_nodes, &plan);
    let lca = json!({
        "taxon_id": lca_id,
        "scientific_name": lca_name,
        "taxon_rank": lca_rank,
        "count": total_hits,
        "maxDepth": max_depth,
        "minDepth": min_depth,
        "parent": lca_parent
    });

    let tree_nodes_json: serde_json::Map<String, Value> = tree_nodes
        .into_iter()
        .map(|(id, node)| (id, Value::Object(node)))
        .collect();

    let mut report_data = json!({
        "lca": lca,
        "treeNodes": tree_nodes_json
    });
    report_data["collapsedGroups"] = Value::Array(collapsed_groups);

    // Include catBounds in the response when a cat axis was resolved.
    // `labels` are color keys (taxon IDs for ranks); `names` maps each key to its display name.
    if let (Some(cat_spec), Some((_, rank_cats))) = (&cat_spec_opt, &rank_cat) {
        let keys = rank_cats.ordered_keys();
        report_data["catBounds"] = json!({
            "field": cat_spec.field,
            "domain": keys,
            "labels": keys,
            "names": rank_cats.names_json(),
            "scale": "ordinal"
        });
    } else if let (Some(cat_spec), Some(cat_bounds)) = (&cat_spec_opt, &cat_bounds_opt) {
        let domain = if cat_groups.is_empty() {
            json!(cat_bounds.domain)
        } else {
            json!(cat_labels)
        };
        report_data["catBounds"] = json!({
            "field": cat_spec.field,
            "domain": domain,
            "labels": cat_labels,
            "scale": format!("{:?}", cat_spec.opts.scale).to_lowercase()
        });
    }

    // Advertise which rank was used for descendant_count so the UI knows how to label it
    if let Some(ref rank) = count_rank {
        report_data["countRank"] = json!(rank);
    }

    if let Some(axis) = value_axis {
        report_data[REPORT_KEY] = json!(axis);
    }
    report_data["valueAxes"] = json!(value_axes);
    let mut cat_track_labels = track_cat_labels_json(&cats.tracks);
    let mut cat_track_names = serde_json::Map::new();
    for (field, rank_cats) in &rank_track_cats {
        cat_track_labels[field.as_str()] = json!(rank_cats.ordered_keys());
        cat_track_names.insert(field.clone(), rank_cats.names_json());
    }
    report_data["treeCatLabels"] = cat_track_labels;
    report_data["treeCatNames"] = Value::Object(cat_track_names);

    Ok((total_hits, took_total, report_data))
}

/// Run a map report (geohash grid).
/// Run a map report.
///
/// Produces two complementary data shapes, mirroring v2:
///
/// - **`rawData`**: individual point records `{scientific_name, taxonId, coords, aggregation_source, cat}`
///   grouped by cat label (or `"all taxa"` when no cat is set). Only populated when the
///   count of taxa with location data is ≤ `map_threshold`.
///
/// - **`hexBinCounts`**: `{h3_cell_id: count}` map from a `terms` aggregation on
///   `attributes.hexbin{N}` (pre-computed H3 cells stored on each location attribute entry).
///   Resolution is controlled by `hex_resolution` (1–6, default 3).
///
/// **Config keys:**
/// - `location_field` (default `"sample_location"`) — attribute key for geo-point data
/// - `hex_resolution` (1–6, default 3) — H3 resolution for hexbin aggregation
/// - `map_threshold` (default 2000) — switch from raw-point to hex-only mode
/// - `cat` / `cat_opts` — category field; uses the same resolve_axis_spec pipeline as histogram
pub async fn run_map_report(
    state: &Arc<AppState>,
    index: &str,
    base_query: &Value,
    report_config: &serde_yaml::Value,
) -> Result<(u64, u64, Value), String> {
    let location_field = report_config
        .get("location_field")
        .or_else(|| report_config.get("x"))
        .and_then(|v| v.as_str())
        .unwrap_or("sample_location");

    let hex_resolution = report_config
        .get("hex_resolution")
        .and_then(|v| v.as_u64())
        .unwrap_or(3)
        .clamp(1, 6) as u8;

    let map_threshold = report_config
        .get("map_threshold")
        .and_then(|v| v.as_u64())
        .unwrap_or(2000);

    let hexbin_field = format!("hexbin{hex_resolution}");

    // --- Cat axis (optional) ---
    let cat_spec_opt = resolve_axis_spec(AxisRole::Cat, report_config, state).await;
    let cat_bounds_opt = if let Some(ref spec) = cat_spec_opt {
        compute_bounds(
            &state.client,
            &state.es_base,
            index,
            spec,
            base_query,
            &state.cache,
        )
        .await
        .ok()
    } else {
        None
    };
    let cat_field: Option<String> = cat_spec_opt.as_ref().map(|s| s.field.clone());
    let cat_labels: Vec<String> = cat_bounds_opt
        .as_ref()
        .map(|b| fold_case_labels(&b.cat_labels))
        .unwrap_or_default();

    // --- Step 1: Count taxa that have location data ---
    let count_body = json!({
        "size": 0,
        "query": {
            "bool": {
                "must": [
                    base_query.clone(),
                    {
                        "nested": {
                            "path": "attributes",
                            "query": { "term": { "attributes.key": location_field } }
                        }
                    }
                ]
            }
        }
    });
    let count_resp =
        es_client::execute_search(&state.client, &state.es_base, index, &count_body).await?;
    let location_count = count_resp
        .pointer("/hits/total/value")
        .and_then(|v| v.as_u64())
        .unwrap_or(0);
    let mut took_total = count_resp.get("took").and_then(|t| t.as_u64()).unwrap_or(0);

    // --- Step 2: Hexbin aggregation (always) ---
    let hex_body = json!({
        "size": 0,
        "query": base_query,
        "aggs": {
            "location_attr": {
                "nested": { "path": "attributes" },
                "aggs": {
                    "by_key": {
                        "filter": { "term": { "attributes.key": location_field } },
                        "aggs": {
                            "hexbins": {
                                "terms": {
                                    "field": format!("attributes.{hexbin_field}"),
                                    "size": 50000
                                }
                            }
                        }
                    }
                }
            }
        }
    });
    let hex_resp =
        es_client::execute_search(&state.client, &state.es_base, index, &hex_body).await?;
    took_total += hex_resp.get("took").and_then(|t| t.as_u64()).unwrap_or(0);

    let mut hex_bin_counts: serde_json::Map<String, Value> = serde_json::Map::new();
    if let Some(buckets) = hex_resp
        .pointer("/aggregations/location_attr/by_key/hexbins/buckets")
        .and_then(|v| v.as_array())
    {
        for bucket in buckets {
            if let (Some(key), Some(count)) = (
                bucket.get("key").and_then(|k| k.as_str()),
                bucket.get("doc_count").and_then(|c| c.as_u64()),
            ) {
                hex_bin_counts.insert(key.to_string(), json!(count));
            }
        }
    }

    // --- Step 3: Raw point data (when below threshold) ---
    let mut raw_data: serde_json::Map<String, Value> = serde_json::Map::new();

    if location_count > 0 && location_count <= map_threshold {
        let raw_body = json!({
            "size": location_count.min(10_000),
            "query": {
                "bool": {
                    "must": [
                        base_query.clone(),
                        {
                            "nested": {
                                "path": "attributes",
                                "query": { "term": { "attributes.key": location_field } }
                            }
                        }
                    ]
                }
            },
            "_source": ["taxon_id", "scientific_name", "attributes"]
        });
        let raw_resp =
            es_client::execute_search(&state.client, &state.es_base, index, &raw_body).await?;
        took_total += raw_resp.get("took").and_then(|t| t.as_u64()).unwrap_or(0);

        let hits = raw_resp
            .pointer("/hits/hits")
            .and_then(|h| h.as_array())
            .cloned()
            .unwrap_or_default();

        let empty_attrs: Vec<Value> = vec![];
        for hit in &hits {
            let src = match hit.get("_source") {
                Some(s) => s,
                None => continue,
            };
            let taxon_id = src
                .get("taxon_id")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string();
            let sci_name = src
                .get("scientific_name")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string();
            let attrs = src
                .get("attributes")
                .and_then(|v| v.as_array())
                .unwrap_or(&empty_attrs);

            // Find the location attribute entry
            let loc_attr = attrs
                .iter()
                .find(|a| a.get("key").and_then(|k| k.as_str()) == Some(location_field));
            let Some(loc) = loc_attr else {
                continue;
            };

            // Collect all coords from the attribute (may be a list or single value)
            let coords_list: Vec<String> =
                if let Some(arr) = loc.get("geo_point_value").and_then(|v| v.as_array()) {
                    arr.iter()
                        .filter_map(|v| v.as_str().map(str::to_string))
                        .collect()
                } else if let Some(s) = loc.get("geo_point_value").and_then(|v| v.as_str()) {
                    vec![s.to_string()]
                } else {
                    continue;
                };

            let aggregation_source = loc
                .get("aggregation_source")
                .and_then(|v| v.as_str())
                .unwrap_or("direct");

            // Resolve cat label for this taxon
            let cat_label: String = if let Some(ref cf) = cat_field {
                resolve_cat_label(src, cf, &cat_labels).unwrap_or_else(|| "other".to_string())
            } else {
                "all taxa".to_string()
            };

            let points = raw_data
                .entry(cat_label.clone())
                .or_insert_with(|| json!([]))
                .as_array_mut()
                .expect("cat entry is always an array");

            for coords in coords_list {
                points.push(json!({
                    "scientific_name": sci_name,
                    "taxonId": taxon_id,
                    "coords": coords,
                    "aggregation_source": aggregation_source,
                    "cat": cat_label,
                }));
            }
        }
    }

    // --- Assemble response ---
    let total_hits = location_count;
    let mut report_data = json!({
        "type": "map",
        "locationField": location_field,
        "hexResolution": hex_resolution,
        "rawData": raw_data,
        "hexBinCounts": hex_bin_counts
    });

    if let (Some(ref spec), Some(ref bounds)) = (cat_spec_opt, cat_bounds_opt) {
        report_data["catBounds"] = json!({
            "field": spec.field,
            "labels": fold_case_labels(&bounds.cat_labels),
            "domain": bounds.domain,
            "scale": "linear"
        });
    }

    Ok((total_hits, took_total, report_data))
}

// ============================================================================
// Helper functions
// ============================================================================

/// Async variant of `infer_value_type` that acquires the cache read lock
/// via `read().await` so callers in async handlers can reliably observe
/// populated metadata without falling back on the non-blocking `try_read`.
async fn infer_value_type_async(
    field: &str,
    cache: &Option<Arc<tokio::sync::RwLock<crate::es_metadata::MetadataCache>>>,
) -> ValueType {
    if let Some(cache_lock) = cache {
        let guard = cache_lock.read().await;
        if guard.taxonomic_ranks.contains(&field.to_string()) {
            return ValueType::TaxonRank;
        }
        if let serde_json::Value::Object(groups) = &guard.attr_types {
            for (_, group) in groups {
                if let serde_json::Value::Object(fields) = group {
                    if let Some(serde_json::Value::Object(meta_obj)) = fields.get(field) {
                        if let Some(type_str) = meta_obj.get("type").and_then(|v| v.as_str()) {
                            return value_type_for_es_type(type_str);
                        }
                    }
                }
            }
        }
    }
    ValueType::Numeric
}

/// Map an Elasticsearch attribute `type` string to a [`ValueType`].
///
/// Covers every ES numeric type (including `half_float`, used by `c_value`);
/// unrecognised types fall back to keyword.
fn value_type_for_es_type(type_str: &str) -> ValueType {
    match type_str {
        "date" => ValueType::Date,
        "keyword" => ValueType::Keyword,
        "geo_point" => ValueType::GeoPoint,
        "long" | "integer" | "short" | "byte" | "double" | "float" | "half_float"
        | "scaled_float" | "unsigned_long" => ValueType::Numeric,
        _ => ValueType::Keyword,
    }
}

/// Resolve an [`AxisSpec`] for the given role from a report config.
///
/// Checks the structured `axes` array first. Falls back to legacy flat keys
/// (`x`/`x_opts`, `y`/`y_opts`, `cat`/`cat_opts`) so existing request bodies
/// continue to work unchanged.
async fn resolve_axis_spec(
    role: AxisRole,
    report_config: &serde_yaml::Value,
    state: &Arc<AppState>,
) -> Option<AxisSpec> {
    let role_str = match role {
        AxisRole::X => "x",
        AxisRole::Y => "y",
        AxisRole::Z => "z",
        AxisRole::Cat => "cat",
    };

    // Structured `axes` array (preferred v3 format)
    if let Some(axes) = report_config.get("axes").and_then(|a| a.as_sequence()) {
        for entry in axes {
            if entry.get("position").and_then(|p| p.as_str()) != Some(role_str) {
                continue;
            }
            if let Ok(input) = serde_yaml::from_value::<AxisInput>(entry.clone()) {
                let inferred = infer_value_type_async(&input.field, &state.cache).await;
                return Some(input.into_spec(inferred));
            }
        }
    }

    // Legacy flat keys fallback (`x`, `x_opts`, `cat`, `cat_opts`, …)
    let field = report_config.get(role_str).and_then(|v| v.as_str())?;
    let opts_key = if role == AxisRole::Cat {
        "cat_opts".to_string()
    } else {
        format!("{}_opts", role_str)
    };
    let opts_str = report_config
        .get(&opts_key)
        .and_then(|v| v.as_str())
        .unwrap_or("");
    let value_type = infer_value_type_async(field, &state.cache).await;
    Some(AxisSpec {
        field: field.to_string(),
        role,
        summary: AxisSummary::default(),
        value_type,
        opts: opts_str.parse().unwrap_or_default(),
        show_ancestral_values: None,
    })
}

// ============================================================================
// Tree helpers
// ============================================================================

/// Parse the metric fields for a tree report from `axes` entries with `position: y`.
///
/// Returns an empty vec when no `axes` list is present. Malformed entries are errors.
fn parse_tree_y_axes(report_config: &serde_yaml::Value) -> Result<Vec<AxisInput>, String> {
    let Some(entries) = report_config.get("axes").and_then(|a| a.as_sequence()) else {
        return Ok(vec![]);
    };
    let mut inputs = Vec::new();
    for entry in entries {
        let input: AxisInput = serde_yaml::from_value(entry.clone())
            .map_err(|e| format!("invalid 'axes' entry: {e}"))?;
        if matches!(input.position, AxisRole::Y) {
            inputs.push(input);
        }
    }
    Ok(inputs)
}

/// Append an input for each tip-track field not already listed in `inputs`.
///
/// Track fields are fetched like metric fields so their values reach the node `fields`.
/// A value track's `scale` is carried onto its input so its axis is built on that scale.
fn add_track_inputs(
    mut inputs: Vec<AxisInput>,
    tracks: Option<&Value>,
) -> Result<Vec<AxisInput>, String> {
    let Some(tracks) = tracks else {
        return Ok(inputs);
    };
    for field in genomehubs_query::report::tree_track::track_field_names(tracks) {
        if inputs.iter().any(|input| input.field == field) {
            continue;
        }
        let mut json_input = json!({"field": field, "position": "y"});
        if let Some(scale) = value_track_scale(tracks, &field) {
            json_input["scale"] = scale;
        }
        if let Some(flag) = value_track_ancestral(tracks, &field) {
            json_input["show_ancestral_values"] = flag;
        }
        let input = serde_json::from_value(json_input)
            .map_err(|e| format!("invalid track field '{field}': {e}"))?;
        inputs.push(input);
    }
    Ok(inputs)
}

/// The `show_ancestral_values` set on the value track for `field`, when it sets one.
fn value_track_ancestral(tracks: &Value, field: &str) -> Option<Value> {
    value_track_entry(tracks, field)?
        .get("show_ancestral_values")
        .cloned()
}

/// The `scale` set on the value track for `field`, when it sets one.
fn value_track_scale(tracks: &Value, field: &str) -> Option<Value> {
    value_track_entry(tracks, field)?.get("scale").cloned()
}

/// The `kind: value` track entry for `field`.
fn value_track_entry<'a>(tracks: &'a Value, field: &str) -> Option<&'a Value> {
    tracks.as_array()?.iter().find(|entry| {
        entry.get("kind").and_then(Value::as_str) == Some("value")
            && entry.get("field").and_then(Value::as_str) == Some(field)
    })
}

/// Resolve each tree metric entry into a full [`AxisSpec`], inferring its value type from metadata.
///
/// Descendant counts and count band labels are numeric and are not metadata attributes.
async fn resolve_tree_field_specs(
    inputs: Vec<AxisInput>,
    state: &Arc<AppState>,
    count_bands: &[CountBand],
) -> Vec<AxisSpec> {
    let mut specs = Vec::with_capacity(inputs.len());
    for input in inputs {
        let is_count_field = is_descendant_count_field(&input.field)
            || count_bands.iter().any(|band| band.field == input.field);
        let inferred = if is_count_field {
            ValueType::Numeric
        } else {
            infer_value_type_async(&input.field, &state.cache).await
        };
        specs.push(input.into_spec(inferred));
    }
    specs
}

/// Whether `index` is the taxon index, the only index whose tree gets tip bars.
fn is_taxon_index(index: &str) -> bool {
    index.starts_with("taxon")
}

/// Find the LCA (lowest common ancestor) of the query result set.
///
/// Uses a nested lineage aggregation sorted by doc_count desc + min_depth asc
/// (same strategy as v2) to pick the deepest ancestor common to all results.
/// The first result's lineage is then scanned to resolve name, rank, and parent.
///
/// Returns `(lca_id, scientific_name, taxon_rank, parent, total_hits, took_ms)`.
async fn find_tree_lca(
    state: &Arc<AppState>,
    index: &str,
    base_query: &Value,
) -> Result<(String, String, String, Option<String>, u64, u64), String> {
    let es_body = json!({
        "size": 1,
        "track_total_hits": true,
        "query": base_query,
        "_source": ["taxon_id", "scientific_name", "taxon_rank", "lineage"],
        "aggs": {
            "by_lineage": {
                "nested": { "path": "lineage" },
                "aggs": {
                    "ancestors": {
                        "terms": { "field": "lineage.taxon_id", "size": 100 },
                        "aggs": {
                            "types_count": { "value_count": { "field": "lineage.taxon_id" } },
                            "min_depth": { "min": { "field": "lineage.node_depth" } },
                            "ancestor_sort": {
                                "bucket_sort": {
                                    "sort": [
                                        { "types_count": { "order": "desc" } },
                                        { "min_depth": { "order": "asc" } }
                                    ],
                                    "size": 2
                                }
                            }
                        }
                    }
                }
            }
        }
    });

    let resp = es_client::execute_search(&state.client, &state.es_base, index, &es_body).await?;
    let took = resp.get("took").and_then(|t| t.as_u64()).unwrap_or(0);
    let total_hits = resp
        .pointer("/hits/total/value")
        .and_then(|v| v.as_u64())
        .unwrap_or(0);

    // LCA candidate = highest-count + shallowest ancestor
    let lca_id = resp
        .pointer("/aggregations/by_lineage/ancestors/buckets/0/key")
        .and_then(|k| k.as_str())
        .ok_or_else(|| "no ancestor buckets — empty result set".to_string())?
        .to_string();

    // Walk first result's lineage to resolve name, rank, parent
    let first_lineage = resp
        .pointer("/hits/hits/0/_source/lineage")
        .and_then(|l| l.as_array())
        .ok_or_else(|| "lineage missing from first result".to_string())?;

    let mut scientific_name = lca_id.clone();
    let mut taxon_rank = String::new();
    let mut parent: Option<String> = None;
    let mut found = false;

    for entry in first_lineage {
        let entry_id = entry.get("taxon_id").and_then(|v| v.as_str()).unwrap_or("");
        if entry_id == lca_id {
            scientific_name = entry
                .get("scientific_name")
                .and_then(|v| v.as_str())
                .unwrap_or(&lca_id)
                .to_string();
            taxon_rank = entry
                .get("taxon_rank")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string();
            found = true;
        } else if found {
            parent = Some(entry_id.to_string());
            break;
        }
    }

    // Fallback: use first result itself when LCA is absent from lineage
    if !found {
        if let Some(src) = resp.pointer("/hits/hits/0/_source") {
            scientific_name = src
                .get("scientific_name")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string();
            taxon_rank = src
                .get("taxon_rank")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string();
        }
    }

    Ok((
        lca_id,
        scientific_name,
        taxon_rank,
        parent,
        total_hits,
        took,
    ))
}

/// Category labels for one field, used to bin tree nodes into categories.
///
/// When `groups` is set, raw values are mapped to their group's label; `labels` lists those labels.
/// When `boundaries` is set, numeric values are mapped to the bucket `labels[i]` spanning
/// `boundaries[i]..boundaries[i + 1]`.
/// When `show_other` is set, values that match no label fall into the `other` bucket.
#[derive(Clone)]
struct CatBinning {
    field: String,
    labels: Vec<String>,
    groups: Vec<CatGroup>,
    boundaries: Vec<f64>,
    show_other: bool,
}

/// Label of the bucket that collects values outside the binned labels.
const OTHER_LABEL: &str = "other";

/// Category-track entry keys that set the bins of a category track.
const CATEGORY_BIN_KEYS: [&str; 3] = ["values", "bin_count", "show_other"];

/// Uniform bucket edges for a numeric category field, or none for other value types.
fn numeric_category_edges(bounds: &BoundsResult) -> Vec<f64> {
    match bounds.domain {
        Some(domain) if matches!(bounds.value_type, ValueType::Numeric) => {
            uniform_boundaries(domain, bounds.tick_count)
        }
        _ => vec![],
    }
}

/// Labels for a category field with no declared groups: range labels when bucketed by `edges`,
/// otherwise the case-folded labels from the bounds.
fn ungrouped_cat_labels(bounds: &BoundsResult, edges: &[f64]) -> Vec<String> {
    if edges.is_empty() {
        fold_case_labels(&bounds.cat_labels)
    } else {
        range_labels(edges)
    }
}

/// Category binnings for the tree: the report cat axis and each category-track field.
#[derive(Default)]
struct CatBindings {
    axis: Option<CatBinning>,
    tracks: Vec<CatBinning>,
}

/// Value axes for the y field and every value-track field, each bounded by its own spec.
fn value_track_axes(
    tracks: Option<&Value>,
    y_field: Option<&str>,
    specs: &[AxisSpec],
    tree_nodes: &std::collections::BTreeMap<String, serde_json::Map<String, Value>>,
) -> Result<std::collections::BTreeMap<String, AxisMeta>, String> {
    let mut fields: Vec<String> = y_field.map(str::to_string).into_iter().collect();
    if let Some(tracks) = tracks {
        fields.extend(tree_track::track_field_names_of_kind(tracks, "value"));
    }
    let mut axes = std::collections::BTreeMap::new();
    for field in fields {
        let Some(spec) = specs.iter().find(|spec| spec.field == field) else {
            continue;
        };
        if let Some(axis) = tree_value_axis(spec, tree_nodes)? {
            axes.insert(field, axis);
        }
    }
    Ok(axes)
}

/// Category binnings for each category-track field, bounded the same way as the report cat axis.
///
/// A track on the axis field reuses the axis binning, so both use the same labels and aliases.
async fn track_cat_binnings(
    state: &Arc<AppState>,
    index: &str,
    base_query: &Value,
    tracks: Option<&Value>,
    axis: Option<&CatBinning>,
) -> Result<Vec<CatBinning>, String> {
    let Some(tracks) = tracks else {
        return Ok(vec![]);
    };
    let mut binnings = Vec::new();
    for field in tree_track::track_field_names_of_kind(tracks, "category") {
        // Rank fields are labelled by taxon ID from the tree itself (see `rank_track_fields`).
        if is_rank(&field, &state.cache) {
            continue;
        }
        let entry = track_entry(Some(tracks), &field);
        if let Some(shared) = shared_axis_binning(axis, &field, declares_own_binning(entry)) {
            binnings.push(shared.clone());
            continue;
        }
        let input = category_axis_input(&field, entry)?;
        let has_bin_count = input.bin_count.is_some();
        let show_other = input.show_other.unwrap_or(false);
        let inferred = infer_value_type_async(&field, &state.cache).await;
        let spec = input.into_spec(inferred);
        let declared = group_aliases(&spec.opts.fixed_values);
        let bounds = compute_bounds(
            &state.client,
            &state.es_base,
            index,
            &spec,
            base_query,
            &state.cache,
        )
        .await?;
        // `bin_count` on a track with declared values fills the bins left after those values.
        let groups = if has_bin_count && !declared.is_empty() {
            fill_track_groups(declared, &bounds)
        } else {
            declared
        };
        let edges = numeric_category_edges(&bounds);
        let labels = if groups.is_empty() {
            ungrouped_cat_labels(&bounds, &edges)
        } else {
            group_labels(&groups)
        };
        binnings.push(CatBinning {
            field,
            labels: labels_with_other(labels, show_other),
            groups,
            boundaries: edges,
            show_other,
        });
    }
    Ok(binnings)
}

/// The axis binning a category track reuses: the axis itself when it draws `field` and the track declares no `values`.
fn shared_axis_binning<'a>(
    axis: Option<&'a CatBinning>,
    field: &str,
    has_own_values: bool,
) -> Option<&'a CatBinning> {
    axis.filter(|axis| axis.field == field && !has_own_values)
}

/// The category-track entry for `field` in the `tracks` config, when it has one.
fn track_entry<'a>(tracks: Option<&'a Value>, field: &str) -> Option<&'a Value> {
    tracks?.as_array()?.iter().find(|entry| {
        entry.get("kind").and_then(Value::as_str) == Some("category")
            && entry.get("field").and_then(Value::as_str) == Some(field)
    })
}

/// Whether a category-track entry sets its own bins, which stops it sharing the axis binning.
fn declares_own_binning(entry: Option<&Value>) -> bool {
    entry.is_some_and(|entry| CATEGORY_BIN_KEYS.iter().any(|key| entry.get(key).is_some()))
}

/// Parse a category field and its optional `values`, `bin_count`, and `show_other` into an axis input.
fn category_axis_input(field: &str, entry: Option<&Value>) -> Result<AxisInput, String> {
    let mut input = json!({"field": field, "position": "cat"});
    for key in CATEGORY_BIN_KEYS {
        if let Some(value) = entry.and_then(|entry| entry.get(key)) {
            input[key] = value.clone();
        }
    }
    serde_json::from_value(input)
        .map_err(|e| format!("invalid category field options for '{field}': {e}"))
}

/// Alias groups declared by a category field's `values`; empty when none are declared.
fn alias_groups(field: &str, entry: Option<&Value>) -> Result<Vec<CatGroup>, String> {
    let input = category_axis_input(field, entry)?;
    let spec = input.into_spec(ValueType::Keyword);
    Ok(group_aliases(&spec.opts.fixed_values))
}

/// The labels of `groups`, in order.
fn group_labels(groups: &[CatGroup]) -> Vec<String> {
    groups.iter().map(|group| group.label.clone()).collect()
}

/// Extend a track's declared `groups` with one single-term group per bounds term that no declared group lists.
fn fill_track_groups(mut groups: Vec<CatGroup>, bounds: &BoundsResult) -> Vec<CatGroup> {
    let fill: Vec<CatGroup> = bounds
        .fixed_terms
        .iter()
        .zip(&bounds.cat_labels)
        .filter(|(term, _)| group_for(term, &groups).is_none())
        .map(|(term, label)| CatGroup {
            key: term.clone(),
            label: label.clone(),
            members: vec![term.clone()],
        })
        .collect();
    groups.extend(fill);
    groups
}

/// `labels` with the `other` bucket appended when `show_other` is set and not already listed.
fn labels_with_other(mut labels: Vec<String>, show_other: bool) -> Vec<String> {
    if show_other && !labels.iter().any(|label| label == OTHER_LABEL) {
        labels.push(OTHER_LABEL.to_string());
    }
    labels
}

/// The `treeCatLabels` object: each category-track field mapped to its ordered labels.
fn track_cat_labels_json(binnings: &[CatBinning]) -> Value {
    let labels: serde_json::Map<String, Value> = binnings
        .iter()
        .map(|binning| (binning.field.clone(), json!(binning.labels)))
        .collect();
    Value::Object(labels)
}

/// Category label of one hit for each category-track field that resolves to a label.
fn track_cat_label_map(src: &Value, binnings: &[CatBinning]) -> serde_json::Map<String, Value> {
    binnings
        .iter()
        .filter_map(|binning| {
            let label = resolve_binned_cat_label(src, binning)?;
            Some((binning.field.clone(), json!(label)))
        })
        .collect()
}

/// Category-track fields that name a taxonomic rank; their labels are taxon IDs.
fn rank_track_fields(state: &Arc<AppState>, tracks: Option<&Value>) -> Vec<String> {
    tracks
        .map(|tracks| tree_track::track_field_names_of_kind(tracks, "category"))
        .unwrap_or_default()
        .into_iter()
        .filter(|field| is_rank(field, &state.cache))
        .collect()
}

/// Label each node under `lca_id` with the color key of its `rank` ancestor, as `catLabels[rank]`.
///
/// A node at `rank` takes its key from `cats` (the taxon ID, or the first member of its alias
/// group). Its descendants inherit that key. Nodes above `rank` get no label, and so do nodes
/// binned out of `cats` along with their descendants.
fn apply_rank_track_labels(
    tree_nodes: &mut std::collections::BTreeMap<String, serde_json::Map<String, Value>>,
    lca_id: &str,
    rank: &str,
    cats: &RankCats,
) {
    let mut stack: Vec<(String, Option<String>)> = vec![(lca_id.to_string(), None)];
    while let Some((taxon_id, inherited)) = stack.pop() {
        let Some(node) = tree_nodes.get_mut(&taxon_id) else {
            continue;
        };
        let at_rank = node.get("taxon_rank").and_then(Value::as_str) == Some(rank);
        let label = if !at_rank {
            inherited
        } else if cats.is_hidden(&taxon_id) {
            None
        } else {
            Some(
                cats.key_of(&taxon_id)
                    .map_or_else(|| taxon_id.clone(), str::to_string),
            )
        };
        let children: Vec<String> = node
            .get("children")
            .and_then(Value::as_object)
            .map(|children| children.keys().cloned().collect())
            .unwrap_or_default();
        if let Some(label) = &label {
            set_cat_label(node, rank, label);
        }
        stack.extend(children.into_iter().map(|child| (child, label.clone())));
    }
}

/// Store `label` as the node's `catLabels[field]`.
fn set_cat_label(node: &mut serde_json::Map<String, Value>, field: &str, label: &str) {
    let labels = node.entry("catLabels").or_insert_with(|| json!({}));
    if let Some(labels) = labels.as_object_mut() {
        labels.insert(field.to_string(), json!(label));
    }
}

/// Process one ES hit and update the tree node map.
///
/// - Marks the taxon as a direct result.
/// - Walks its lineage to create intermediate ancestor nodes and link children
///   up to (but not above) the LCA.
/// - Extracts attribute values for each `(field, summary)` spec; each field entry
///   gains a `display_value` key set to the sub-field selected by its `AxisSummary`.
/// - Assigns a cat label from `cats.axis` when set, and a `catLabels` object from `cats.tracks`.
fn process_tree_hit(
    src: &Value,
    lca_id: &str,
    tree_field_specs: &[AxisSpec],
    cats: &CatBindings,
    include_ancestral: bool,
    tree_nodes: &mut std::collections::BTreeMap<String, serde_json::Map<String, Value>>,
    direct_results: &mut std::collections::HashSet<String>,
) {
    let taxon_id = match src.get("taxon_id").and_then(|v| v.as_str()) {
        Some(id) => id.to_string(),
        None => return,
    };
    let scientific_name = src
        .get("scientific_name")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_string();
    let taxon_rank = src
        .get("taxon_rank")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_string();

    direct_results.insert(taxon_id.clone());

    // Collect all requested field data
    let mut merged_fields = serde_json::Map::new();
    for spec in tree_field_specs {
        merged_fields.extend(extract_tree_field(src, spec, include_ancestral));
    }

    // Determine cat label from the report cat axis and each category track's field
    let cat_label: Option<String> = cats
        .axis
        .as_ref()
        .and_then(|axis| resolve_binned_cat_label(src, axis));
    let track_labels = track_cat_label_map(src, &cats.tracks);

    // Insert or update the node for this taxon
    {
        let node = tree_nodes.entry(taxon_id.clone()).or_insert_with(|| {
            let mut n = serde_json::Map::new();
            n.insert("taxon_id".to_string(), json!(&taxon_id));
            n.insert("scientific_name".to_string(), json!(&scientific_name));
            n.insert("taxon_rank".to_string(), json!(&taxon_rank));
            n.insert("count".to_string(), json!(0u64));
            n.insert("children".to_string(), json!({}));
            n
        });
        // Overwrite name/rank in case node was created as a placeholder from lineage
        node.insert("scientific_name".to_string(), json!(&scientific_name));
        node.insert("taxon_rank".to_string(), json!(&taxon_rank));
        if !merged_fields.is_empty() {
            node.insert("fields".to_string(), Value::Object(merged_fields));
        }
        if let Some(ref label) = cat_label {
            node.insert("cat".to_string(), json!(label));
        }
        if !track_labels.is_empty() {
            node.insert("catLabels".to_string(), Value::Object(track_labels));
        }
    }

    // Walk lineage (depth 0 = self, depth 1 = parent, ...) to build parent-child links
    let lineage = match src.get("lineage").and_then(|l| l.as_array()) {
        Some(l) => l.clone(),
        None => return,
    };

    for i in 0..lineage.len() {
        let entry_id = lineage[i]
            .get("taxon_id")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string();

        // Stop at LCA — don't add a link from LCA to its parent
        if entry_id == lca_id {
            break;
        }

        if i + 1 >= lineage.len() {
            break;
        }

        let parent_id = lineage[i + 1]
            .get("taxon_id")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string();
        if parent_id.is_empty() {
            continue;
        }
        let parent_name = lineage[i + 1]
            .get("scientific_name")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string();
        let parent_rank = lineage[i + 1]
            .get("taxon_rank")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string();

        // Create parent node if absent
        {
            let parent_node = tree_nodes.entry(parent_id.clone()).or_insert_with(|| {
                let mut n = serde_json::Map::new();
                n.insert("taxon_id".to_string(), json!(&parent_id));
                n.insert("scientific_name".to_string(), json!(&parent_name));
                n.insert("taxon_rank".to_string(), json!(&parent_rank));
                n.insert("count".to_string(), json!(0u64));
                n.insert("children".to_string(), json!({}));
                n
            });
            // Register current entry as a child of this parent
            if let Some(children) = parent_node
                .get_mut("children")
                .and_then(|c| c.as_object_mut())
            {
                children.insert(entry_id.clone(), json!(true));
            }
        }
    }
}

/// Read `show_ancestral_values` from the report config; defaults to `false`.
///
/// When `false`, tree fields whose `aggregation_source` is `ancestor` are ignored.
fn show_ancestral_values(report_config: &serde_yaml::Value) -> bool {
    report_config
        .get("show_ancestral_values")
        .and_then(serde_yaml::Value::as_bool)
        .unwrap_or(false)
}

/// Extract field metadata for `field_name` from a document's `attributes` array.
///
/// Returns a map `{field_name: {source, value, min, max, display_value}}` or empty
/// if the field is not present.  `display_value` is the sub-field selected by
/// `summary`; `value`, `min`, and `max` are always included when available.
/// Ancestrally filled attributes are skipped unless `include_ancestral` is set.
fn extract_tree_field(
    src: &Value,
    spec: &AxisSpec,
    include_ancestral: bool,
) -> serde_json::Map<String, Value> {
    let field_name = spec.field.as_str();
    let summary = spec.summary;
    let mut fields_map = serde_json::Map::new();
    let attrs = match src.get("attributes").and_then(|a| a.as_array()) {
        Some(a) => a,
        None => return fields_map,
    };

    for attr in attrs {
        if attr.get("key").and_then(|k| k.as_str()) != Some(field_name) {
            continue;
        }
        let source = attr.get("aggregation_source");
        let include = spec.show_ancestral_values.unwrap_or(include_ancestral);
        if !include && source.and_then(Value::as_str) == Some("ancestor") {
            continue;
        }
        let mut field_data = serde_json::Map::new();

        if let Some(source) = source {
            field_data.insert("source".to_string(), source.clone());
        }
        let raw_value = raw_attr_value(attr, spec.value_type);
        if let Some(v) = &raw_value {
            field_data.insert("value".to_string(), v.clone());
        }
        for key in ["min", "max", "median", "mean", "count", "length"] {
            if let Some(v) = attr_stat(attr, key, spec.value_type) {
                field_data.insert(key.to_string(), v);
            }
        }
        // display_value: the summary sub-field the UI should use for coloring/sizing
        let display_value = match summary {
            AxisSummary::Value => raw_value.clone(),
            AxisSummary::Min => attr_stat(attr, "min", spec.value_type),
            AxisSummary::Max => attr_stat(attr, "max", spec.value_type),
            AxisSummary::Median => attr_stat(attr, "median", spec.value_type),
            AxisSummary::Mean => attr_stat(attr, "mean", spec.value_type),
            AxisSummary::Count => attr_stat(attr, "count", spec.value_type),
            AxisSummary::Length => attr_stat(attr, "length", spec.value_type),
        };
        if let Some(dv) = display_value {
            field_data.insert("display_value".to_string(), dv);
        }

        fields_map.insert(field_name.to_string(), Value::Object(field_data));
        break; // use first matching attribute
    }
    fields_map
}

/// One summary statistic (`min`, `max`, ...) of an attribute as JSON, or `None` when absent.
///
/// For date fields, the date-valued statistics (`min`, `max`, `median`, `mean`) convert date
/// strings to milliseconds since the epoch, matching the `value` of a date attribute. Counts
/// and other fields are copied unchanged.
fn attr_stat(attr: &Value, key: &str, value_type: ValueType) -> Option<Value> {
    let stat = attr.get(key)?;
    let is_date_stat = matches!(key, "min" | "max" | "median" | "mean");
    if !(is_date_stat && matches!(value_type, ValueType::Date)) {
        return Some(stat.clone());
    }
    stat.as_f64()
        .or_else(|| stat.as_str().and_then(parse_date_ms))
        .map(|ms| json!(ms))
}

/// The stored value of one attribute as JSON, or `None` when it has none.
///
/// Date fields return milliseconds since the epoch from `date_value`. Other fields
/// prefer `long_value`, then `float_value`, `half_float_value`, and `keyword_value`.
fn raw_attr_value(attr: &Value, value_type: ValueType) -> Option<Value> {
    if matches!(value_type, ValueType::Date) {
        return attr_date_ms(attr).map(|ms| json!(ms));
    }
    attr.get("long_value")
        .or_else(|| attr.get("float_value"))
        .or_else(|| attr.get("half_float_value"))
        .or_else(|| attr.get("keyword_value"))
        .cloned()
}

/// Node field that carries each node's `count_rank` descendant count for value tracks.
const DESCENDANT_COUNT_FIELD: &str = "descendant_count";

/// Whether `field` names a node descendant count: the report rank's field or one for another rank.
fn is_descendant_count_field(field: &str) -> bool {
    field == DESCENDANT_COUNT_FIELD || field.starts_with("descendant_count_")
}

/// Node field holding the descendant counts at `rank`. The report-level rank keeps the bare name.
fn descendant_count_field(rank: &str, report_rank: Option<&str>) -> String {
    if report_rank == Some(rank) {
        DESCENDANT_COUNT_FIELD.to_string()
    } else {
        format!("{DESCENDANT_COUNT_FIELD}_{rank}")
    }
}

/// Track key that turns a value track into a count band (one attribute condition or existence check).
const COUNT_FILTER_KEY: &str = "count_filter";

/// Track or stacked field key that sets the rank a count is taken at, overriding the report-level rank.
const COUNT_RANK_KEY: &str = "count_rank";

/// Node key holding each node's count band totals until they are copied into `fields`.
const COUNT_BANDS_KEY: &str = "count_bands";

/// A count band: descendants at a rank that match one filter.
#[derive(Clone)]
pub(crate) struct CountBand {
    /// Track field the band is drawn from; also the node field name.
    pub(crate) field: String,
    /// Root-level ES clause for the band filter.
    pub(crate) clause: Value,
    /// Rank set on the track or stacked field, or `None` to use the report-level `count_rank`.
    pub(crate) own_rank: Option<String>,
}

/// Read a track's or stacked field's own `count_rank`, if it sets one.
fn parse_own_count_rank(entry: &Value) -> Result<Option<String>, String> {
    let Some(value) = entry.get(COUNT_RANK_KEY) else {
        return Ok(None);
    };
    value
        .as_str()
        .filter(|rank| !rank.is_empty())
        .map(|rank| Some(rank.to_string()))
        .ok_or_else(|| format!("'{COUNT_RANK_KEY}' must be a non-empty string"))
}

/// The rank a count is taken at: the track's own `count_rank`, else the report-level one.
fn effective_count_rank(
    own_rank: Option<&str>,
    report_rank: Option<&str>,
    label: &str,
) -> Result<String, String> {
    own_rank.or(report_rank).map(str::to_string).ok_or_else(|| {
        format!("'{label}' needs '{COUNT_RANK_KEY}' on the track or in the report config")
    })
}

/// The effective rank of each band, in `bands` order.
fn band_count_ranks(bands: &[CountBand], report_rank: Option<&str>) -> Result<Vec<String>, String> {
    bands
        .iter()
        .map(|band| effective_count_rank(band.own_rank.as_deref(), report_rank, &band.field))
        .collect()
}

/// Ranks of the value tracks that draw a descendant count field, one per such track.
///
/// A track's field must be the node field its rank produces, so the name always matches the data.
fn parse_descendant_count_ranks(
    tracks: Option<&Value>,
    report_rank: Option<&str>,
) -> Result<Vec<String>, String> {
    let Some(entries) = tracks.and_then(Value::as_array) else {
        return Ok(Vec::new());
    };
    let mut ranks = Vec::new();
    for entry in entries {
        let field = entry.get("field").and_then(Value::as_str).unwrap_or("");
        let draws_count = entry.get("kind").and_then(Value::as_str) == Some("value")
            && is_descendant_count_field(field)
            && entry.get(COUNT_FILTER_KEY).is_none();
        if !draws_count {
            continue;
        }
        let own_rank = parse_own_count_rank(entry)?;
        let rank = effective_count_rank(own_rank.as_deref(), report_rank, field)?;
        let expected = descendant_count_field(&rank, report_rank);
        if field != expected {
            return Err(format!(
                "track field '{field}' counts '{rank}' descendants, so name it '{expected}'"
            ));
        }
        ranks.push(rank);
    }
    Ok(ranks)
}

/// Distinct ranks to count, in first-seen order: the report-level rank first, then each track's rank.
fn count_fetch_ranks(
    report_rank: Option<&str>,
    band_ranks: &[String],
    descendant_ranks: &[String],
) -> Vec<String> {
    let mut ranks: Vec<String> = report_rank.map(str::to_string).into_iter().collect();
    for rank in band_ranks.iter().chain(descendant_ranks) {
        if !ranks.contains(rank) {
            ranks.push(rank.clone());
        }
    }
    ranks
}

/// The bands counted at `rank`, in `bands` order.
fn bands_at_rank(bands: &[CountBand], band_ranks: &[String], rank: &str) -> Vec<CountBand> {
    bands
        .iter()
        .zip(band_ranks)
        .filter(|(_, band_rank)| band_rank.as_str() == rank)
        .map(|(band, _)| band.clone())
        .collect()
}

/// Write one rank's node counts and band totals onto the tree nodes.
fn apply_rank_counts(
    tree_nodes: &mut std::collections::BTreeMap<String, serde_json::Map<String, Value>>,
    node_field: &str,
    counts: DescendantCounts,
    bands: &[CountBand],
) {
    for (taxon_id, count) in counts.counts {
        if let Some(node) = tree_nodes.get_mut(&taxon_id) {
            node.insert(node_field.to_string(), json!(count));
        }
    }
    for (taxon_id, band_totals) in counts.band_counts {
        let Some(node) = tree_nodes.get_mut(&taxon_id) else {
            continue;
        };
        let node_bands = node.entry(COUNT_BANDS_KEY).or_insert_with(|| json!({}));
        if let Some(totals) = node_bands.as_object_mut() {
            for (band, total) in bands.iter().zip(band_totals) {
                totals.insert(band.field.clone(), json!(total));
            }
        }
    }
}

/// Compile each `count_filter` in `tracks` into a count band, in track order.
///
/// Bands count descendants across the whole index, not only the base query, so a band
/// can be compared with the unfiltered `descendant_count`.
fn parse_count_bands(tracks: Option<&Value>, cache: &CacheRef) -> Result<Vec<CountBand>, String> {
    let Some(entries) = tracks.and_then(Value::as_array) else {
        return Ok(Vec::new());
    };
    let mut bands: Vec<CountBand> = Vec::new();
    for entry in entries {
        for band in parse_track_count_bands(entry, cache)? {
            if bands.iter().any(|existing| existing.field == band.field) {
                return Err(format!(
                    "count band field '{}' is used by more than one track",
                    band.field
                ));
            }
            bands.push(band);
        }
    }
    Ok(bands)
}

/// Compile the count bands of one track: its own `count_filter` for a value track, or one per stacked field.
fn parse_track_count_bands(entry: &Value, cache: &CacheRef) -> Result<Vec<CountBand>, String> {
    let kind = entry.get("kind").and_then(Value::as_str).unwrap_or("");
    match kind {
        "value" => Ok(parse_count_band(entry, cache)?.into_iter().collect()),
        "stacked" => parse_stacked_count_bands(entry, cache),
        _ if entry.get(COUNT_FILTER_KEY).is_some() => Err(format!(
            "'{COUNT_FILTER_KEY}' applies only to value tracks and stacked fields, not '{kind}' tracks"
        )),
        _ if entry.get(COUNT_RANK_KEY).is_some() => Err(format!(
            "'{COUNT_RANK_KEY}' applies only to value tracks and stacked fields, not '{kind}' tracks"
        )),
        _ => Ok(Vec::new()),
    }
}

/// Compile the `count_filter` of each stacked field. A filter on the stacked track itself is an error.
fn parse_stacked_count_bands(entry: &Value, cache: &CacheRef) -> Result<Vec<CountBand>, String> {
    if entry.get(COUNT_FILTER_KEY).is_some() {
        return Err(format!(
            "'{COUNT_FILTER_KEY}' goes on each stacked field, not on the stacked track"
        ));
    }
    let track_rank = parse_own_count_rank(entry)?;
    let Some(fields) = entry.get("fields").and_then(Value::as_array) else {
        return Ok(Vec::new());
    };
    let mut bands = Vec::new();
    for field in fields {
        let segment = inherit_count_rank(field, track_rank.as_deref());
        if let Some(band) = parse_count_band(&segment, cache)? {
            bands.push(band);
        }
    }
    Ok(bands)
}

/// Give a stacked segment with a `count_filter` the track's `count_rank`, unless it sets its own.
fn inherit_count_rank(segment: &Value, track_rank: Option<&str>) -> Value {
    let needs_rank =
        segment.get(COUNT_FILTER_KEY).is_some() && segment.get(COUNT_RANK_KEY).is_none();
    match (track_rank, needs_rank) {
        (Some(rank), true) => {
            let mut inherited = segment.clone();
            inherited[COUNT_RANK_KEY] = json!(rank);
            inherited
        }
        _ => segment.clone(),
    }
}

/// Compile one `count_filter` into a band named by the entry's `field`, or `None` when it has no filter.
///
/// The filter may join conditions with AND. Each condition becomes one clause, and the clauses are combined.
fn parse_count_band(entry: &Value, cache: &CacheRef) -> Result<Option<CountBand>, String> {
    let field = entry
        .get("field")
        .or_else(|| entry.get("name"))
        .and_then(Value::as_str)
        .unwrap_or("");
    let own_rank = parse_own_count_rank(entry)?;
    let Some(filter) = entry.get(COUNT_FILTER_KEY) else {
        if own_rank.is_some() && !is_descendant_count_field(field) {
            return Err(format!(
                "'{COUNT_RANK_KEY}' for '{field}' needs a '{COUNT_FILTER_KEY}' or a descendant count field"
            ));
        }
        return Ok(None);
    };
    validate_count_band_field(field, cache)?;
    let expr = filter
        .as_str()
        .ok_or_else(|| format!("'{COUNT_FILTER_KEY}' for '{field}' must be a string"))?;
    let expressions = parse_attribute_conjunction(expr)
        .map_err(|message| format!("'{COUNT_FILTER_KEY}' for '{field}': {message}"))?;
    let clause = attribute_conjunction_to_es_query(&expressions, cache)
        .map_err(|message| format!("'{COUNT_FILTER_KEY}' for '{field}': {message}"))?;
    Ok(Some(CountBand {
        field: field.to_string(),
        clause,
        own_rank,
    }))
}

/// Reject a count band label that is reserved, not a plain identifier, or named like an attribute or rank.
fn validate_count_band_field(field: &str, cache: &CacheRef) -> Result<(), String> {
    if is_descendant_count_field(field) {
        return Err(format!(
            "count band field must not start with '{DESCENDANT_COUNT_FIELD}', which names the unfiltered counts"
        ));
    }
    let is_identifier = field
        .chars()
        .next()
        .is_some_and(|c| c == '_' || c.is_ascii_alphabetic())
        && field.chars().all(|c| c == '_' || c.is_ascii_alphanumeric());
    if !is_identifier {
        return Err(format!(
            "count band field '{field}' must start with a letter or underscore and contain only letters, digits, and underscores"
        ));
    }
    if is_rank(field, cache) || is_attribute(field, cache) {
        return Err(format!(
            "count band field '{field}' is already an attribute or rank name; choose another field name"
        ));
    }
    Ok(())
}

/// Name of the filter sub-aggregation for the count band at `index`.
fn band_agg_name(index: usize) -> String {
    format!("band_{index}")
}

/// Build the per-ancestor `node_count` aggregation: the unfiltered document count plus one filter per band.
fn ancestor_count_aggs(bands: &[CountBand]) -> Value {
    let mut node_count = json!({ "reverse_nested": {} });
    let band_filters: serde_json::Map<String, Value> = bands
        .iter()
        .enumerate()
        .map(|(index, band)| (band_agg_name(index), json!({ "filter": band.clause })))
        .collect();
    if !band_filters.is_empty() {
        node_count["aggs"] = Value::Object(band_filters);
    }
    node_count
}

/// Read each band's filtered document count from one ancestor bucket, in band order.
fn band_counts_from_bucket(bucket: &Value, band_total: usize) -> Vec<u64> {
    (0..band_total)
        .map(|index| {
            bucket
                .pointer(&format!("/node_count/{}/doc_count", band_agg_name(index)))
                .and_then(Value::as_u64)
                .unwrap_or(0)
        })
        .collect()
}

/// Set `status`: 1 when the node matches the status filter, or without a filter when it has field data.
fn apply_tree_status(
    tree_nodes: &mut std::collections::BTreeMap<String, serde_json::Map<String, Value>>,
    status_node_ids: Option<&std::collections::HashSet<String>>,
    has_field_specs: bool,
) {
    for (id, node) in tree_nodes.iter_mut() {
        let status: u8 = match status_node_ids {
            Some(ids) => u8::from(ids.contains(id)),
            None => u8::from(has_field_specs && node.contains_key("fields")),
        };
        node.insert("status".to_string(), json!(status));
    }
}

/// Copy each node's descendant counts and count band totals into its `fields` so value tracks can draw them.
/// Leaf target used when `tree_threshold` is not set.
const DEFAULT_TREE_LEAF_TARGET: usize = 400;

/// Leaf target for collapsing: `tree_threshold` when set, otherwise the default, capped at the hard node limit.
fn tree_leaf_target(report_config: &serde_yaml::Value, max_nodes: usize) -> usize {
    let requested = report_config
        .get("tree_threshold")
        .and_then(serde_yaml::Value::as_u64)
        .and_then(|value| usize::try_from(value).ok())
        .unwrap_or(DEFAULT_TREE_LEAF_TARGET);
    requested.min(max_nodes)
}

/// Plan which tips to draw and which to collapse, without changing the tree.
fn plan_tree_collapse(
    tree_nodes: &std::collections::BTreeMap<String, serde_json::Map<String, Value>>,
    lca_id: &str,
    leaf_target: usize,
) -> Result<CollapsePlan, String> {
    let collapse_nodes: std::collections::HashMap<String, CollapseNode> = tree_nodes
        .iter()
        .map(|(id, node)| (id.clone(), collapse_node_from_json(node, tree_nodes)))
        .collect();
    plan_collapse(&collapse_nodes, lca_id, &[], leaf_target)
}

/// The ids of the taxon tips that the plan collapses.
fn collapsed_tip_ids(plan: &CollapsePlan) -> Vec<String> {
    plan.tips
        .iter()
        .filter_map(|tip| match tip {
            CollapsedTip::Taxon {
                taxon_id,
                collapsed: true,
                ..
            } => Some(taxon_id.clone()),
            _ => None,
        })
        .collect()
}

/// The attributes that collapsed tips summarise: category axis and tracks first, then numeric value fields.
///
/// Categorical fields are keyword attributes; numeric fields are those with a `<type>_value`.
fn child_summary_fields(
    cats: &CatBindings,
    tree_field_specs: &[AxisSpec],
    cache: &CacheRef,
) -> Vec<ChildField> {
    let mut fields: std::collections::BTreeMap<String, ChildField> =
        std::collections::BTreeMap::new();
    for binning in cats.axis.iter().chain(cats.tracks.iter()) {
        if get_attribute_type(&binning.field, cache).as_deref() != Some("keyword") {
            continue;
        }
        let entry = fields
            .entry(binning.field.clone())
            .or_insert_with(|| ChildField::new(&binning.field));
        entry.categorical = true;
        entry.enum_order = get_attribute_enum(&binning.field, cache).ok().flatten();
    }
    for spec in tree_field_specs {
        let attribute_type = get_attribute_type(&spec.field, cache);
        let numeric_path = attribute_type
            .as_deref()
            .and_then(tree_collapsed::numeric_value_path);
        let categorical = attribute_type.as_deref() == Some("keyword");
        if numeric_path.is_none() && !categorical {
            continue;
        }
        let entry = fields
            .entry(spec.field.clone())
            .or_insert_with(|| ChildField::new(&spec.field));
        if categorical {
            entry.categorical = true;
            entry.enum_order = get_attribute_enum(&spec.field, cache).ok().flatten();
        }
        entry.numeric_path = numeric_path;
    }
    fields.into_values().collect()
}

/// Fetch the child summaries of every collapsed tip and apply them. Returns the ES time in ms.
async fn apply_collapsed_summaries(
    state: &AppState,
    index: &str,
    tree_nodes: &mut std::collections::BTreeMap<String, serde_json::Map<String, Value>>,
    plan: &CollapsePlan,
    tree_field_specs: &[AxisSpec],
    cats: &CatBindings,
) -> Result<u64, String> {
    let collapsed_ids = collapsed_tip_ids(plan);
    let fields = child_summary_fields(cats, tree_field_specs, &state.cache);
    let (summaries, took) = fetch_child_summaries(state, index, &collapsed_ids, &fields).await?;
    for tip_id in &collapsed_ids {
        let Some(tip) = tree_nodes.get_mut(tip_id) else {
            continue;
        };
        let tip_summaries = summaries.get(tip_id).cloned().unwrap_or_default();
        set_collapsed_summary(tip, &tip_summaries, cats, tree_field_specs);
    }
    Ok(took)
}

/// Give each collapsed tip with children a few representative taxa for PhyloPic lookup. Returns the ES time in ms.
async fn apply_representatives(
    state: &AppState,
    index: &str,
    tree_nodes: &mut std::collections::BTreeMap<String, serde_json::Map<String, Value>>,
    plan: &CollapsePlan,
) -> Result<u64, String> {
    let collapsed_ids = collapsed_tip_ids(plan);
    let (representatives, took) =
        tree_collapsed::fetch_representatives(state, index, &collapsed_ids).await?;
    for tip_id in &collapsed_ids {
        let Some(taxa) = representatives.get(tip_id) else {
            continue;
        };
        if let Some(tip) = tree_nodes.get_mut(tip_id) {
            tip.insert("representatives".to_string(), json!(taxa));
        }
    }
    Ok(took)
}

/// Replace a collapsed tip's own category and values with those summarised from its children.
///
/// Its own `cat`, `catLabels` and value fields describe one species, not the clade, so they are
/// dropped. Count band fields are kept. Categorical attributes take the dominant child label, and
/// `catMixed` flags those whose children disagree. Numeric attributes become `{value_min, value_max,
/// display_value, min, max}`: `value_min`/`value_max` span the children's `_value`s, `display_value`
/// is their midpoint, and `min`/`max` span the children's own attribute extents.
fn set_collapsed_summary(
    tip: &mut serde_json::Map<String, Value>,
    summaries: &std::collections::HashMap<String, ChildSummary>,
    cats: &CatBindings,
    tree_field_specs: &[AxisSpec],
) {
    tip.remove("cat");
    tip.remove("catMixed");
    let mut labels = retained_rank_labels(tip, cats);
    tip.remove("catLabels");
    let child_doc = json!({
        "attributes": summaries
            .iter()
            .filter_map(|(field, summary)| {
                let category = summary.category.as_ref()?;
                Some(json!({ "key": field, "keyword_value": category.value }))
            })
            .collect::<Vec<Value>>()
    });
    if let Some(label) = cats
        .axis
        .as_ref()
        .and_then(|axis| resolve_binned_cat_label(&child_doc, axis))
    {
        tip.insert("cat".to_string(), json!(label));
    }
    for binning in &cats.tracks {
        if let Some(label) = resolve_binned_cat_label(&child_doc, binning) {
            labels.insert(binning.field.clone(), json!(label));
        }
    }
    if !labels.is_empty() {
        tip.insert("catLabels".to_string(), Value::Object(labels));
    }
    let mixed = mixed_category_fields(cats, summaries);
    if !mixed.is_empty() {
        tip.insert("catMixed".to_string(), Value::Object(mixed));
    }

    let fields = tip.entry("fields").or_insert_with(|| json!({}));
    if let Value::Object(fields) = fields {
        for spec in tree_field_specs {
            fields.remove(&spec.field);
        }
        for (field, summary) in summaries {
            if let Some(entry) = collapsed_field_entry(summary) {
                fields.insert(field.clone(), entry);
            }
        }
    }
}

/// The collapsed field object for one summary, or `None` when it has nothing to show.
///
/// A categorical summary gives `display_value` the child value, so a binary track marks the tip
/// present. A numeric summary gives the value range and extent.
fn collapsed_field_entry(summary: &ChildSummary) -> Option<Value> {
    let category_value = summary
        .category
        .as_ref()
        .map(|category| category.value.clone());
    if summary.value_range.is_none() && summary.extent.is_none() && category_value.is_none() {
        return None;
    }
    let mut entry = serde_json::Map::new();
    if let Some(value) = category_value {
        entry.insert("display_value".to_string(), json!(value));
    }
    if let Some((value_min, value_max)) = summary.value_range {
        entry.insert("value_min".to_string(), json!(value_min));
        entry.insert("value_max".to_string(), json!(value_max));
        entry.insert(
            "display_value".to_string(),
            json!((value_min + value_max) / 2.0),
        );
    }
    if let Some((min, max)) = summary.extent {
        entry.insert("min".to_string(), json!(min));
        entry.insert("max".to_string(), json!(max));
    }
    Some(Value::Object(entry))
}

/// The tip's `catLabels` entries for rank fields, which monotypic and tip collapse must keep.
///
/// Attribute-bound labels are dropped because they are rebuilt from the children's summaries.
fn retained_rank_labels(
    tip: &serde_json::Map<String, Value>,
    cats: &CatBindings,
) -> serde_json::Map<String, Value> {
    let attribute_fields: Vec<&str> = cats.tracks.iter().map(|b| b.field.as_str()).collect();
    tip.get("catLabels")
        .and_then(Value::as_object)
        .map(|labels| {
            labels
                .iter()
                .filter(|(field, _)| !attribute_fields.contains(&field.as_str()))
                .map(|(field, label)| (field.clone(), label.clone()))
                .collect()
        })
        .unwrap_or_default()
}

/// The `catMixed` flags of a collapsed tip: each categorical binning whose children hold several values.
fn mixed_category_fields(
    cats: &CatBindings,
    summaries: &std::collections::HashMap<String, ChildSummary>,
) -> serde_json::Map<String, Value> {
    cats.axis
        .iter()
        .chain(cats.tracks.iter())
        .filter(|binning| {
            summaries
                .get(&binning.field)
                .and_then(|summary| summary.category.as_ref())
                .is_some_and(|category| category.mixed)
        })
        .map(|binning| (binning.field.clone(), json!(true)))
        .collect()
}

/// Fetch only the taxa the planner needs, then the drawn tips as full documents.
///
/// Takes a tree already planned from `fetched` (lean or batched), reads the drawn tips as full
/// documents, and returns the drawn tree, the plan, and the summed ES time in ms. Species counts
/// are stored as `count` on every fetched taxon.
async fn fetch_planned_tree(
    state: &AppState,
    index: &str,
    root_id: &str,
    fetched: FetchedTree,
    tree_field_specs: &[AxisSpec],
    cats: &CatBindings,
    include_ancestral: bool,
) -> Result<
    (
        std::collections::BTreeMap<String, serde_json::Map<String, Value>>,
        CollapsePlan,
        u64,
    ),
    String,
> {
    const TIP_CHUNK: usize = 1_000;
    let tip_ids: Vec<String> = fetched
        .plan
        .tips
        .iter()
        .filter_map(|tip| match tip {
            CollapsedTip::Taxon { taxon_id, .. } => Some(taxon_id.clone()),
            CollapsedTip::Group { .. } => None,
        })
        .collect();

    let mut tree_nodes = std::collections::BTreeMap::new();
    let mut direct_results = HashSet::new();
    let mut took = fetched.took_ms;
    for chunk in tip_ids.chunks(TIP_CHUNK) {
        let body = json!({
            "size": chunk.len(),
            "query": { "terms": { "taxon_id": chunk } },
            "_source": ["taxon_id", "scientific_name", "taxon_rank", "parent", "lineage", "attributes"],
        });
        let resp = es_client::execute_search(&state.client, &state.es_base, index, &body).await?;
        took += resp.get("took").and_then(Value::as_u64).unwrap_or(0);
        let hits = resp
            .pointer("/hits/hits")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        for src in hits.iter().filter_map(|hit| hit.get("_source")) {
            process_tree_hit(
                src,
                root_id,
                tree_field_specs,
                cats,
                include_ancestral,
                &mut tree_nodes,
                &mut direct_results,
            );
        }
    }

    for (taxon_id, node) in tree_nodes.iter_mut() {
        if let Some(fetched_node) = fetched.nodes.get(taxon_id) {
            node.insert("count".to_string(), json!(fetched_node.match_count));
        }
    }
    if tree_nodes.len() > MAX_TREE_NODES {
        return Err(format!(
            "Tree drawing limited to {MAX_TREE_NODES} nodes; the plan draws {} nodes. \
             Lower tree_threshold.",
            tree_nodes.len()
        ));
    }
    Ok((tree_nodes, fetched.plan, took))
}

/// Apply a finished plan: keep only the drawn tips and expanded clades, and return the group tips.
///
/// Drawn taxon tips gain `collapsed`, `directDescendantCount` and `matchCount`. Children
/// that are not drawn are removed from each node's `children` map.
fn apply_collapse_plan(
    tree_nodes: &mut std::collections::BTreeMap<String, serde_json::Map<String, Value>>,
    plan: &CollapsePlan,
) -> Vec<Value> {
    let mut retained: std::collections::HashSet<String> = plan.expanded.iter().cloned().collect();
    let mut groups = Vec::new();
    for tip in &plan.tips {
        match tip {
            CollapsedTip::Taxon {
                taxon_id,
                collapsed,
                direct_descendant_count,
                match_count,
            } => {
                retained.insert(taxon_id.clone());
                if let Some(node) = tree_nodes.get_mut(taxon_id) {
                    node.insert("collapsed".to_string(), json!(collapsed));
                    node.insert(
                        "directDescendantCount".to_string(),
                        json!(direct_descendant_count),
                    );
                    node.insert("matchCount".to_string(), json!(match_count));
                }
            }
            CollapsedTip::Group {
                parent_id,
                direct_descendant_count,
                match_count,
            } => groups.push(json!({
                "parentId": parent_id,
                "directDescendantCount": direct_descendant_count,
                "matchCount": match_count,
            })),
        }
    }

    tree_nodes.retain(|id, _| retained.contains(id));
    for node in tree_nodes.values_mut() {
        if let Some(Value::Object(children)) = node.get_mut("children") {
            children.retain(|child_id, _| retained.contains(child_id));
        }
    }
    groups
}

/// Build a planner node from a tree node's `count` and the children that are present in the tree.
fn collapse_node_from_json(
    node: &serde_json::Map<String, Value>,
    tree_nodes: &std::collections::BTreeMap<String, serde_json::Map<String, Value>>,
) -> CollapseNode {
    let children = match node.get("children") {
        Some(Value::Object(children)) => children
            .keys()
            .filter(|child_id| tree_nodes.contains_key(*child_id))
            .cloned()
            .collect(),
        _ => Vec::new(),
    };
    CollapseNode {
        match_count: node.get("count").and_then(Value::as_u64).unwrap_or(0),
        children,
    }
}

/// The tree field specs that name node attributes, excluding descendant and count band fields.
///
/// Count fields come from descendant counts, not attributes, so collapsing must keep them.
fn attribute_field_specs(specs: &[AxisSpec], count_bands: &[CountBand]) -> Vec<AxisSpec> {
    specs
        .iter()
        .filter(|spec| {
            !is_descendant_count_field(&spec.field)
                && !count_bands.iter().any(|band| band.field == spec.field)
        })
        .cloned()
        .collect()
}

fn insert_descendant_count_fields(
    tree_nodes: &mut std::collections::BTreeMap<String, serde_json::Map<String, Value>>,
) {
    for node in tree_nodes.values_mut() {
        let mut counts: Vec<(String, Value)> = node
            .iter()
            .filter(|(key, _)| is_descendant_count_field(key))
            .map(|(key, value)| (key.clone(), value.clone()))
            .collect();
        if let Some(Value::Object(band_values)) = node.remove(COUNT_BANDS_KEY) {
            counts.extend(band_values);
        }
        if counts.is_empty() {
            continue;
        }
        if let Some(fields) = node
            .entry("fields")
            .or_insert_with(|| json!({}))
            .as_object_mut()
        {
            for (field, count) in counts {
                fields.insert(field, json!({ "value": count, "display_value": count }));
            }
        }
    }
}

/// Result of `fetch_descendant_counts`.
pub(crate) struct DescendantCounts {
    /// Per-node counts: taxon_id → number of descendants at the requested rank.
    pub(crate) counts: std::collections::HashMap<String, u64>,
    /// Per-node band totals: taxon_id → one count per band, in `count_bands` order.
    band_counts: std::collections::HashMap<String, Vec<u64>>,
    /// ES `took` value for the query, in ms.
    pub(crate) took: u64,
}

/// What `fetch_descendant_counts` counts: the rank of the counted taxa, and optionally the
/// base query whose matches are counted instead.
pub(crate) struct CountScope<'a> {
    /// Rank of the counted taxa, used when no base query is given.
    pub(crate) rank: &'a str,
    /// Base query whose matches are counted; takes precedence over `rank`.
    pub(crate) base_query: Option<&'a Value>,
}

/// Build the ES search that counts, for each candidate in `ids`, the matching taxa beneath it.
///
/// A base query counts the matches of the report's query; otherwise every taxon at
/// `count_scope.rank` is counted. Pass the result to [`parse_candidate_counts`].
pub(crate) fn candidate_count_body(
    lca_id: &str,
    count_scope: &CountScope<'_>,
    ids: &[String],
    bands: &[CountBand],
) -> Value {
    let rank_clause = match count_scope.base_query {
        Some(query) => query.clone(),
        None => json!({ "term": { "taxon_rank": count_scope.rank } }),
    };
    json!({
        "size": 0,
        "query": {
            "bool": {
                "must": [
                    rank_clause,
                    {
                        "nested": {
                            "path": "lineage",
                            "query": { "term": { "lineage.taxon_id": lca_id } }
                        }
                    }
                ]
            }
        },
        "aggs": {
            "by_ancestor": {
                "nested": { "path": "lineage" },
                "aggs": {
                    "filtered": {
                        "filter": { "terms": { "lineage.taxon_id": ids } },
                        "aggs": {
                            "ancestors": {
                                "terms": { "field": "lineage.taxon_id", "size": 10000 },
                                "aggs": { "node_count": ancestor_count_aggs(bands) }
                            }
                        }
                    }
                }
            }
        }
    })
}

/// Read the per-candidate counts from a response to [`candidate_count_body`].
pub(crate) fn parse_candidate_counts(
    resp: &Value,
    ids: &[String],
    bands: &[CountBand],
) -> DescendantCounts {
    let took = resp.get("took").and_then(|t| t.as_u64()).unwrap_or(0);
    let buckets = resp
        .pointer("/aggregations/by_ancestor/filtered/ancestors/buckets")
        .and_then(|b| b.as_array())
        .cloned()
        .unwrap_or_default();
    let mut counts = std::collections::HashMap::with_capacity(buckets.len());
    let mut band_counts = std::collections::HashMap::with_capacity(buckets.len());
    // `lineage.taxon_id` is normalised to lowercase, so bucket keys can differ in case from the requested IDs (e.g. `anc_` placeholder genera).
    let requested_by_lower: std::collections::HashMap<String, &String> =
        ids.iter().map(|id| (id.to_lowercase(), id)).collect();
    for bucket in &buckets {
        let Some(key) = bucket.get("key").and_then(|k| k.as_str()) else {
            continue;
        };
        let taxon_id = requested_by_lower
            .get(&key.to_lowercase())
            .map_or_else(|| key.to_string(), |id| (*id).clone());
        let count = bucket
            .pointer("/node_count/doc_count")
            .and_then(|c| c.as_u64())
            .unwrap_or(0);
        counts.insert(taxon_id.clone(), count);
        band_counts.insert(taxon_id, band_counts_from_bucket(bucket, bands.len()));
    }
    DescendantCounts {
        counts,
        band_counts,
        took,
    }
}

/// Count, for every ancestor node that is in scope under `lca_id`, how many taxa
/// at `count_rank` descend from it.
///
/// Runs a single ES aggregation:
/// - Filter to documents at `count_rank` whose lineage contains `lca_id`
/// - Nest into `lineage`, group by `lineage.taxon_id` (all ancestors)
/// - `reverse_nested` to count distinct parent documents per ancestor bucket
///
/// This gives the number of `count_rank` taxa beneath every ancestor in one round-trip.
///
/// Each band adds a filter sub-aggregation under the same `node_count`, so all bands
/// come back from the same request.
pub(crate) async fn fetch_descendant_counts(
    client: &reqwest::Client,
    es_base: &str,
    index: &str,
    lca_id: &str,
    count_scope: &CountScope<'_>,
    candidate_ids: Option<&[String]>,
    bands: &[CountBand],
) -> Result<DescendantCounts, String> {
    let count_rank = count_scope.rank;
    // If caller provides a candidate ID set, restrict to those IDs using a
    // nested `filter` + `terms` agg. This avoids paging and is much faster
    // when the ID set is small relative to the full space.
    if let Some(ids) = candidate_ids {
        if ids.is_empty() {
            return Ok(DescendantCounts {
                counts: std::collections::HashMap::new(),
                band_counts: std::collections::HashMap::new(),
                took: 0,
            });
        }
        let body = candidate_count_body(lca_id, count_scope, ids, bands);
        let resp = crate::es_client::execute_search(client, es_base, index, &body).await?;
        return Ok(parse_candidate_counts(&resp, ids, bands));
    }

    // Use a composite aggregation inside the nested `lineage` agg so we can
    // page through ancestor buckets without materialising them all at once.
    // Loop until `after_key` is absent.
    let mut counts: std::collections::HashMap<String, u64> = std::collections::HashMap::new();
    let mut band_counts: std::collections::HashMap<String, Vec<u64>> =
        std::collections::HashMap::new();
    let mut took_total: u64 = 0;
    let mut after_key: Option<serde_json::Value> = None;

    loop {
        // Build composite aggregation block, including `after` when present.
        let mut composite_obj = json!({
            "size": 1000,
            "sources": [{ "ancestor_id": { "terms": { "field": "lineage.taxon_id" } } }]
        });
        if let Some(ref ak) = after_key {
            composite_obj["after"] = ak.clone();
        }

        let body = json!({
            "size": 0,
            "query": {
                "bool": {
                    "must": [
                        { "term": { "taxon_rank": count_rank } },
                        {
                            "nested": {
                                "path": "lineage",
                                "query": { "term": { "lineage.taxon_id": lca_id } }
                            }
                        }
                    ]
                }
            },
            "aggs": {
                "by_ancestor": {
                    "nested": { "path": "lineage" },
                    "aggs": {
                        "ancestors": {
                            "composite": composite_obj,
                            "aggs": {
                                "node_count": ancestor_count_aggs(bands)
                            }
                        }
                    }
                }
            }
        });

        let resp = crate::es_client::execute_search(client, es_base, index, &body).await?;
        took_total += resp.get("took").and_then(|t| t.as_u64()).unwrap_or(0);

        let buckets = resp
            .pointer("/aggregations/by_ancestor/ancestors/buckets")
            .and_then(|b| b.as_array())
            .cloned()
            .unwrap_or_default();

        for bucket in &buckets {
            // Composite bucket keys are objects like { "ancestor_id": "123" }
            let taxon_id = if let Some(obj) = bucket.get("key").and_then(|k| k.as_object()) {
                if let Some(v) = obj.get("ancestor_id") {
                    if let Some(s) = v.as_str() {
                        s.to_string()
                    } else if let Some(n) = v.as_f64() {
                        n.to_string()
                    } else {
                        continue;
                    }
                } else {
                    continue;
                }
            } else if let Some(s) = bucket.get("key").and_then(|k| k.as_str()) {
                s.to_string()
            } else if let Some(n) = bucket.get("key").and_then(|k| k.as_f64()) {
                n.to_string()
            } else {
                continue;
            };

            let count = bucket
                .pointer("/node_count/doc_count")
                .and_then(|c| c.as_u64())
                .unwrap_or(0);
            counts.insert(taxon_id.clone(), count);
            band_counts.insert(taxon_id, band_counts_from_bucket(bucket, bands.len()));
        }

        // Check for pagination `after_key`
        after_key = resp
            .pointer("/aggregations/by_ancestor/ancestors/after_key")
            .cloned();
        if after_key.is_none() {
            break;
        }
    }

    Ok(DescendantCounts {
        counts,
        band_counts,
        took: took_total,
    })
}

/// Compute subtree counts via iterative post-order DFS.
///
/// Each leaf node that is a direct result contributes 1; each internal node
/// receives the sum of its children's counts.
fn compute_subtree_counts(
    tree_nodes: &mut std::collections::BTreeMap<String, serde_json::Map<String, Value>>,
    lca_id: &str,
    direct_results: &std::collections::HashSet<String>,
) {
    use std::collections::HashMap;

    // Snapshot the structure so we can mutate tree_nodes afterwards
    let structure: HashMap<String, Vec<String>> = tree_nodes
        .iter()
        .map(|(id, node)| {
            let children: Vec<String> = node
                .get("children")
                .and_then(|c| c.as_object())
                .map(|obj| obj.keys().cloned().collect())
                .unwrap_or_default();
            (id.clone(), children)
        })
        .collect();

    let mut counts: HashMap<String, u64> = HashMap::new();
    // Stack items: (id, children_processed)
    let mut stack: Vec<(String, bool)> = vec![(lca_id.to_string(), false)];

    while let Some((id, processed)) = stack.pop() {
        if processed {
            let children = structure.get(&id).map(|c| c.as_slice()).unwrap_or(&[]);
            let count = if children.is_empty() {
                u64::from(direct_results.contains(&id))
            } else {
                children
                    .iter()
                    .map(|c| counts.get(c).copied().unwrap_or(0))
                    .sum()
            };
            counts.insert(id, count);
        } else {
            stack.push((id.clone(), true));
            if let Some(children) = structure.get(&id) {
                for child in children {
                    if !counts.contains_key(child.as_str()) {
                        stack.push((child.clone(), false));
                    }
                }
            }
        }
    }

    for (id, count) in &counts {
        if let Some(node) = tree_nodes.get_mut(id) {
            node.insert("count".to_string(), json!(count));
        }
    }
}

/// Compute max and min leaf depth from the LCA via BFS.
///
/// Returns `(max_depth, min_leaf_depth)` where depth 0 is the LCA itself.
fn compute_tree_depths(
    tree_nodes: &std::collections::BTreeMap<String, serde_json::Map<String, Value>>,
    lca_id: &str,
) -> (usize, usize) {
    use std::collections::{HashSet, VecDeque};

    let mut max_depth = 0usize;
    let mut min_leaf_depth: Option<usize> = None;
    let mut visited: HashSet<String> = HashSet::new();
    let mut queue: VecDeque<(String, usize)> = VecDeque::new();
    queue.push_back((lca_id.to_string(), 0));

    while let Some((id, depth)) = queue.pop_front() {
        if visited.contains(&id) {
            continue;
        }
        visited.insert(id.clone());
        max_depth = max_depth.max(depth);

        let children: Vec<String> = tree_nodes
            .get(&id)
            .and_then(|n| n.get("children"))
            .and_then(|c| c.as_object())
            .map(|obj| obj.keys().cloned().collect())
            .unwrap_or_default();

        if children.is_empty() {
            min_leaf_depth = Some(min_leaf_depth.map_or(depth, |m| m.min(depth)));
        } else {
            for child in children {
                queue.push_back((child, depth + 1));
            }
        }
    }

    (max_depth, min_leaf_depth.unwrap_or(0))
}

/// Resolve a hit's category label for a binned field.
///
/// Without alias groups this is `resolve_cat_label`. With groups, the raw keyword is mapped to
/// the label of the group that lists it, so `chromosome` and `complete genome` share a label.
/// A keyword that no group lists falls into `other` when `show_other` is set.
fn resolve_binned_cat_label(src: &Value, binning: &CatBinning) -> Option<String> {
    if !binning.boundaries.is_empty() {
        return resolve_numeric_cat_label(src, binning);
    }
    if binning.groups.is_empty() {
        return resolve_cat_label(src, &binning.field, &binning.labels);
    }
    let raw = keyword_attr(src, &binning.field)?;
    group_for(raw, &binning.groups)
        .map(|group| group.label.clone())
        .or_else(|| binning.show_other.then(|| OTHER_LABEL.to_string()))
}

/// The label of the numeric bucket holding a document's value for `binning`'s field.
///
/// Values outside the bucket boundaries fall into `other` when `show_other` is set.
fn resolve_numeric_cat_label(src: &Value, binning: &CatBinning) -> Option<String> {
    let value = numeric_attr(src, &binning.field)?;
    bucket_index(value, &binning.boundaries)
        .and_then(|index| binning.labels.get(index).cloned())
        .or_else(|| binning.show_other.then(|| OTHER_LABEL.to_string()))
}

/// The numeric value of the attribute `field` on a document, from its first populated value column.
fn numeric_attr(src: &Value, field: &str) -> Option<f64> {
    let attr = src
        .get("attributes")?
        .as_array()?
        .iter()
        .find(|attr| attr.get("key").and_then(Value::as_str) == Some(field))?;
    ["long_value", "float_value", "half_float_value"]
        .iter()
        .find_map(|column| attr.get(*column)?.as_f64())
}

/// The `keyword_value` of the attribute `field` on a document, when it has one.
fn keyword_attr<'a>(src: &'a Value, field: &str) -> Option<&'a str> {
    src.get("attributes")?
        .as_array()?
        .iter()
        .find(|attr| attr.get("key").and_then(Value::as_str) == Some(field))?
        .get("keyword_value")?
        .as_str()
}

/// Resolve a keyword cat label for `cat_field` from a document's `attributes` array.
///
/// A keyword matches a label ignoring case; a keyword that matches no label falls into `other`
/// when `other` is the last label. Numeric categories are bucketed by `resolve_numeric_cat_label`.
///
/// Returns `None` when the field is absent or the value cannot be mapped.
fn resolve_cat_label(src: &Value, cat_field: &str, cat_labels: &[String]) -> Option<String> {
    if cat_labels.is_empty() {
        return None;
    }
    let kw = keyword_attr(src, cat_field)?;
    cat_labels
        .iter()
        .find(|label| label.to_lowercase() == kw.to_lowercase())
        .cloned()
        .or_else(|| {
            cat_labels
                .last()
                .filter(|label| label.as_str() == "other")
                .cloned()
        })
}

/// Propagate cat labels from ancestors at `cat_rank` down to unlabelled descendants.
///
/// BFS from LCA. When a node whose `taxon_rank == cat_rank` is visited, all
/// of its descendants that still lack a `cat` value inherit that node's `cat`
/// (or the node's own `taxon_id` if it has no cat label of its own, mirroring v2).
fn propagate_cat_to_rank(
    tree_nodes: &mut std::collections::BTreeMap<String, serde_json::Map<String, Value>>,
    lca_id: &str,
    cat_rank: &str,
) {
    use std::collections::VecDeque;

    // BFS; carry the "inherited cat" label down from ancestors at cat_rank.
    let mut queue: VecDeque<(String, Option<String>)> = VecDeque::new();
    // Determine initial inherited cat for LCA
    let lca_cat = tree_nodes
        .get(lca_id)
        .and_then(|n| n.get("cat"))
        .and_then(|v| v.as_str())
        .map(str::to_string);
    queue.push_back((lca_id.to_string(), lca_cat));

    while let Some((id, inherited)) = queue.pop_front() {
        // Snapshot children before borrowing mutably
        let children: Vec<String> = tree_nodes
            .get(&id)
            .and_then(|n| n.get("children"))
            .and_then(|c| c.as_object())
            .map(|obj| obj.keys().cloned().collect())
            .unwrap_or_default();

        // Determine the cat to propagate to children
        let node_rank = tree_nodes
            .get(&id)
            .and_then(|n| n.get("taxon_rank"))
            .and_then(|v| v.as_str())
            .map(str::to_string)
            .unwrap_or_default();

        let propagate = if node_rank == cat_rank {
            // This node is at the target rank; only propagate if it has real cat data.
            // Nodes without cat data at the target rank are not given a fallback label —
            // descendants remain uncategorised rather than inheriting a meaningless id.
            tree_nodes
                .get(&id)
                .and_then(|n| n.get("cat"))
                .and_then(|v| v.as_str())
                .map(str::to_string)
        } else {
            inherited.clone()
        };

        // Apply inherited label to this node if it has none yet
        if let Some(ref label) = propagate {
            if let Some(node) = tree_nodes.get_mut(&id) {
                if !node.contains_key("cat") {
                    node.insert("cat".to_string(), json!(label));
                }
            }
        }

        for child in children {
            queue.push_back((child, propagate.clone()));
        }
    }
}

/// Category keys and display names for the named tree nodes at one rank.
///
/// Keys are taxon IDs, so two nodes that share a name still get separate colors. An alias
/// group takes the key of its first member found in the tree, so its members share one color.
#[derive(Debug, Default)]
struct RankCats {
    /// Taxon ID of each named node at the rank, mapped to its `(key, label)`.
    by_taxon: std::collections::BTreeMap<String, (String, String)>,
    /// Distinct `(key, label)` pairs: configured groups in config order, then the rest by label.
    ordered: Vec<(String, String)>,
    /// Keys of the configured groups, which a `bin_count` always keeps.
    configured: Vec<String>,
    /// Taxon IDs binned out without an `other` bucket; they get no label.
    hidden: std::collections::HashSet<String>,
}

impl RankCats {
    /// The color key of the node `taxon_id`, when it is a named node at the rank.
    fn key_of(&self, taxon_id: &str) -> Option<&str> {
        self.by_taxon.get(taxon_id).map(|(key, _)| key.as_str())
    }

    /// Whether the node `taxon_id` is binned out without a label.
    fn is_hidden(&self, taxon_id: &str) -> bool {
        self.hidden.contains(taxon_id)
    }

    /// The legend keys in display order.
    fn ordered_keys(&self) -> Vec<String> {
        self.ordered.iter().map(|(key, _)| key.clone()).collect()
    }

    /// Object mapping each legend key to its display name.
    fn names_json(&self) -> Value {
        Value::Object(
            self.ordered
                .iter()
                .map(|(key, label)| (key.clone(), json!(label)))
                .collect(),
        )
    }
}

/// Key the named tree nodes at `rank` by taxon ID, merging members of one alias group.
fn rank_categories(
    tree_nodes: &std::collections::BTreeMap<String, serde_json::Map<String, Value>>,
    rank: &str,
    groups: &[CatGroup],
) -> RankCats {
    let at_rank: Vec<(String, String)> = tree_nodes
        .iter()
        .filter(|(_, node)| node.get("taxon_rank").and_then(Value::as_str) == Some(rank))
        .filter_map(|(taxon_id, node)| {
            let name = node.get("scientific_name").and_then(Value::as_str)?;
            (!name.is_empty()).then(|| (taxon_id.clone(), name.to_string()))
        })
        .collect();
    let (member_keys, listed) = alias_group_keys(&at_rank, groups);
    let by_taxon: std::collections::BTreeMap<String, (String, String)> = at_rank
        .iter()
        .map(|(taxon_id, name)| {
            let pair = member_keys
                .get(&name.to_lowercase())
                .cloned()
                .unwrap_or_else(|| (taxon_id.clone(), name.clone()));
            (taxon_id.clone(), pair)
        })
        .collect();
    let configured: Vec<String> = listed.iter().map(|(key, _)| key.clone()).collect();
    let mut unlisted: Vec<(String, String)> = by_taxon.values().cloned().collect();
    unlisted.sort_by(|a, b| a.1.cmp(&b.1).then_with(|| a.0.cmp(&b.0)));
    let mut seen = std::collections::HashSet::new();
    let ordered = listed
        .into_iter()
        .chain(unlisted)
        .filter(|(key, _)| seen.insert(key.clone()))
        .collect();
    RankCats {
        by_taxon,
        ordered,
        configured,
        hidden: std::collections::HashSet::new(),
    }
}

/// Keep the `bin_count` rank categories with the most tips, always keeping configured groups.
///
/// Categories outside the bins merge into one `other` bucket when `show_other` is set, and
/// otherwise get no label. Tip counts are the `count` of each node at the rank.
fn bin_rank_categories(
    cats: RankCats,
    tree_nodes: &std::collections::BTreeMap<String, serde_json::Map<String, Value>>,
    bin_count: usize,
    show_other: bool,
) -> RankCats {
    let totals = key_tip_totals(&cats, tree_nodes);
    let ranked = ranked_keys(&cats.ordered, &totals);
    let chosen = select_categories(&cats.configured, &ranked, bin_count, SortMode::Count);
    let kept: std::collections::HashSet<&str> = chosen.iter().map(String::as_str).collect();
    let mut by_taxon = std::collections::BTreeMap::new();
    let mut hidden = std::collections::HashSet::new();
    let mut has_other = false;
    for (taxon_id, (key, label)) in &cats.by_taxon {
        if kept.contains(key.as_str()) {
            by_taxon.insert(taxon_id.clone(), (key.clone(), label.clone()));
        } else if show_other {
            has_other = true;
            by_taxon.insert(
                taxon_id.clone(),
                (OTHER_LABEL.to_string(), OTHER_LABEL.to_string()),
            );
        } else {
            hidden.insert(taxon_id.clone());
        }
    }
    let mut ordered: Vec<(String, String)> = chosen
        .iter()
        .filter_map(|key| {
            cats.ordered
                .iter()
                .find(|(listed, _)| listed == key)
                .cloned()
        })
        .collect();
    if has_other {
        ordered.push((OTHER_LABEL.to_string(), OTHER_LABEL.to_string()));
    }
    RankCats {
        by_taxon,
        ordered,
        configured: cats.configured,
        hidden,
    }
}

/// Total tips per color key: the `count` of each named node at the rank, summed per key.
fn key_tip_totals(
    cats: &RankCats,
    tree_nodes: &std::collections::BTreeMap<String, serde_json::Map<String, Value>>,
) -> std::collections::HashMap<String, u64> {
    let mut totals = std::collections::HashMap::new();
    for (taxon_id, (key, _)) in &cats.by_taxon {
        let count = tree_nodes
            .get(taxon_id)
            .and_then(|node| node.get("count"))
            .and_then(Value::as_u64)
            .unwrap_or(0);
        *totals.entry(key.clone()).or_insert(0) += count;
    }
    totals
}

/// Keys of `ordered` sorted by their total tips, highest first; ties keep label order.
fn ranked_keys(
    ordered: &[(String, String)],
    totals: &std::collections::HashMap<String, u64>,
) -> Vec<String> {
    let mut ranked: Vec<(String, u64, String)> = ordered
        .iter()
        .map(|(key, label)| {
            let total = totals.get(key).copied().unwrap_or(0);
            (key.clone(), total, label.clone())
        })
        .collect();
    ranked.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.2.cmp(&b.2)));
    ranked.into_iter().map(|(key, _, _)| key).collect()
}

/// `(key, label)` of a category, as used by `RankCats`.
type CatKeyLabel = (String, String);

/// Map each alias member's lowercased name to its group's `(key, label)`, and list the groups found.
///
/// A group's key is the taxon ID of its first member present in the tree. Groups with no member
/// in the tree are left out of the listing.
fn alias_group_keys(
    at_rank: &[(String, String)],
    groups: &[CatGroup],
) -> (
    std::collections::HashMap<String, CatKeyLabel>,
    Vec<CatKeyLabel>,
) {
    let mut taxon_by_name: std::collections::HashMap<String, &str> =
        std::collections::HashMap::new();
    for (taxon_id, name) in at_rank {
        taxon_by_name
            .entry(name.to_lowercase())
            .or_insert(taxon_id.as_str());
    }
    let mut member_keys = std::collections::HashMap::new();
    let mut listed = Vec::new();
    for group in groups {
        let found = group
            .members
            .iter()
            .find_map(|member| taxon_by_name.get(&member.to_lowercase()).copied());
        let Some(key) = found else {
            continue;
        };
        listed.push((key.to_string(), group.label.clone()));
        for member in &group.members {
            member_keys
                .entry(member.to_lowercase())
                .or_insert_with(|| (key.to_string(), group.label.clone()));
        }
    }
    (member_keys, listed)
}

/// Assigns each named node at `cat_rank` its color key from `cats`, then propagates it down.
///
/// Nodes above `cat_rank` and nodes without a scientific name stay uncategorised.
fn apply_rank_categories(
    tree_nodes: &mut std::collections::BTreeMap<String, serde_json::Map<String, Value>>,
    lca_id: &str,
    cat_rank: &str,
    cats: &RankCats,
) {
    for (taxon_id, node) in tree_nodes.iter_mut() {
        if let Some(key) = cats.key_of(taxon_id) {
            node.insert("cat".to_string(), json!(key));
        }
    }
    propagate_cat_to_rank(tree_nodes, lca_id, cat_rank);
}

/// Ranks that monotypic collapse must keep: species, `preserve_rank`, and every rank a category
/// or phylopic track reads, so their labels and images survive on the nodes that carry them.
fn monotypic_preserve_ranks(
    report_config: &serde_yaml::Value,
    cat_rank_field: Option<&str>,
    rank_fields: &[String],
    tracks: Option<&Value>,
) -> Vec<String> {
    let mut ranks = vec!["species".to_string()];
    if let Some(extra) = report_config.get("preserve_rank").and_then(|v| v.as_str()) {
        ranks.extend(extra.split(',').map(|s| s.trim().to_string()));
    }
    ranks.extend(cat_rank_field.map(str::to_string));
    ranks.extend(rank_fields.iter().cloned());
    ranks.extend(phylopic_track_rank(tracks));
    ranks.sort();
    ranks.dedup();
    ranks
}

/// The `rank` of the tree's phylopic track, when it has one.
fn phylopic_track_rank(tracks: Option<&Value>) -> Option<String> {
    tracks?
        .as_array()?
        .iter()
        .find(|entry| entry.get("kind").and_then(Value::as_str) == Some("phylopic"))?
        .get("rank")?
        .as_str()
        .map(str::to_string)
}

/// Remove monotypic internal nodes (nodes with exactly one child whose rank
/// is not in `preserve_ranks`) from the tree in-place.
///
/// Iterative post-order DFS. On collapse, the single child is grafted directly
/// into the collapsed node's parent's children map.
fn collapse_monotypic_nodes(
    tree_nodes: &mut std::collections::BTreeMap<String, serde_json::Map<String, Value>>,
    lca_id: &str,
    preserve_ranks: &[String],
) {
    use std::collections::HashMap;

    // Build parent map: child → parent
    let mut parent_of: HashMap<String, String> = HashMap::new();
    for (id, node) in tree_nodes.iter() {
        let children: Vec<String> = node
            .get("children")
            .and_then(|c| c.as_object())
            .map(|obj| obj.keys().cloned().collect())
            .unwrap_or_default();
        for child in children {
            parent_of.insert(child, id.clone());
        }
    }

    // Post-order traversal: collect collapse candidates bottom-up
    let mut stack: Vec<(String, bool)> = vec![(lca_id.to_string(), false)];
    let mut visit_order: Vec<String> = Vec::new();
    let mut visited = std::collections::HashSet::new();

    while let Some((id, processed)) = stack.pop() {
        if processed {
            visit_order.push(id);
        } else {
            if visited.contains(&id) {
                continue;
            }
            visited.insert(id.clone());
            stack.push((id.clone(), true));
            let children: Vec<String> = tree_nodes
                .get(&id)
                .and_then(|n| n.get("children"))
                .and_then(|c| c.as_object())
                .map(|obj| obj.keys().cloned().collect())
                .unwrap_or_default();
            for child in children {
                stack.push((child, false));
            }
        }
    }

    // Process in post-order (leaves first)
    for id in visit_order {
        if id == lca_id {
            continue;
        }
        let children: Vec<String> = tree_nodes
            .get(&id)
            .and_then(|n| n.get("children"))
            .and_then(|c| c.as_object())
            .map(|obj| obj.keys().cloned().collect())
            .unwrap_or_default();
        if children.len() != 1 {
            continue;
        }
        let rank = tree_nodes
            .get(&id)
            .and_then(|n| n.get("taxon_rank"))
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string();
        if preserve_ranks.iter().any(|r| r == &rank) {
            continue;
        }
        // Collapse: graft the single child into the parent's children map
        let only_child = children[0].clone();
        if let Some(parent_id) = parent_of.get(&id).cloned() {
            if let Some(parent_node) = tree_nodes.get_mut(&parent_id) {
                if let Some(children_map) = parent_node
                    .get_mut("children")
                    .and_then(|c| c.as_object_mut())
                {
                    children_map.remove(&id);
                    children_map.insert(only_child.clone(), json!(true));
                }
            }
        }
        // Update parent_of for the child
        if let Some(parent_id) = parent_of.get(&id).cloned() {
            parent_of.insert(only_child, parent_id);
        }
        tree_nodes.remove(&id);
    }
}

// ============================================================================
// Scatter helpers
// ============================================================================

/// Find the first numeric attribute value for `field` in an `attributes` array.
fn find_attr_numeric(attrs: &[Value], field: &str) -> Option<f64> {
    for attr in attrs {
        if attr.get("key").and_then(|k| k.as_str()) != Some(field) {
            continue;
        }
        for value_key in &[
            "long_value",
            "integer_value",
            "float_value",
            "half_float_value",
            "double_value",
        ] {
            if let Some(v) = attr.get(value_key).and_then(|v| v.as_f64()) {
                return Some(v);
            }
        }
    }
    None
}

/// Find the first date attribute value for `field` in an `attributes` array.
/// Returns milliseconds since epoch as `f64` when possible.
fn find_attr_date(attrs: &[Value], field: &str) -> Option<f64> {
    attrs
        .iter()
        .filter(|attr| attr.get("key").and_then(|k| k.as_str()) == Some(field))
        .find_map(attr_date_ms)
}

/// Milliseconds since the epoch from one attribute's `date_value`.
///
/// Accepts a numeric epoch (as ES stats return) or a date string parsed by [`parse_date_ms`].
fn attr_date_ms(attr: &Value) -> Option<f64> {
    let raw = attr.get("date_value")?;
    raw.as_f64()
        .or_else(|| raw.as_str().and_then(parse_date_ms))
}

/// Find the first keyword attribute value for `field` in an `attributes` array.
fn find_attr_keyword(attrs: &[Value], field: &str) -> Option<String> {
    attrs
        .iter()
        .find(|a| a.get("key").and_then(|k| k.as_str()) == Some(field))
        .and_then(|a| {
            a.get("keyword_value")
                .and_then(|v| v.as_str())
                .map(String::from)
        })
}

/// Set `cats`, `cat.tick_labels`, `cat.tick_values` and `cat.domain` for numeric scatter categories.
///
/// Bucket keys are read from `by_cat` (the ES histogram keys, which are the indexes used for
/// counts), sorted numerically, and labelled as ranges via the shared bucket helper.
fn apply_numeric_cat_buckets(report_data: &mut Value, by_cat: &Value) {
    let keys = numeric_cat_keys(by_cat);
    let raw_keys: Vec<String> = keys.iter().map(f64::to_string).collect();
    let (labels, boundaries) = numeric_bucket_labels(&keys);
    report_data["cats"] = json!(raw_keys);
    if let Some(cat_obj) = report_data.get_mut("cat").and_then(Value::as_object_mut) {
        if let (Some(&first), Some(&last)) = (boundaries.first(), boundaries.last()) {
            cat_obj.insert("domain".to_string(), json!([first, last]));
        }
        cat_obj.insert("tick_labels".to_string(), json!(labels));
        cat_obj.insert("tick_values".to_string(), json!(boundaries));
    }
}

/// Extract per-category per-x-bucket counts and per-x-bucket y-counts from a scatter response.
///
/// Returns `(by_cat, y_values_by_cat)`:
/// - `by_cat`: `{label: [count per x-bucket]}`
/// - `y_values_by_cat`: `{label: [[y-counts per x-bucket]]}`
#[allow(clippy::too_many_arguments)]
fn extract_scatter_by_cat(
    resp: &Value,
    agg_name: &str,
    x_storage: &FieldStorage,
    x_bucket_agg: &str,
    cat_storage: &FieldStorage,
    y_field: &str,
    y_inner_agg: &str,
    x_bucket_count: usize,
    y_bucket_count: usize,
    cat_labels: &[String],
    show_other: bool,
    cat_is_numeric: bool,
    main_counts: &[u64],
    y_fixed_terms: Option<&[String]>,
) -> (Value, Value) {
    let base = match x_storage.cat_histograms_base(agg_name, cat_storage) {
        Some(p) if resp.pointer(&p).is_some() => p,
        _ => return (Value::Null, Value::Null),
    };

    // Relative path from a per-category bucket to the inner x histogram buckets.
    let inner_x = x_storage.inner_x_path(x_bucket_agg);

    let mut by_cat = serde_json::Map::new();
    let mut y_values_by_cat = serde_json::Map::new();

    if cat_is_numeric {
        // by_value uses a histogram agg — buckets is an array of { key, histogram: {…} }.
        let cat_buckets = resp
            .pointer(&base)
            .and_then(|b| b.as_array())
            .cloned()
            .unwrap_or_default();
        for bucket in &cat_buckets {
            let key = bucket.get("key").and_then(|k| k.as_f64()).unwrap_or(0.0);
            let label = key.to_string();
            let x_buckets_inner = bucket
                .pointer(&inner_x)
                .and_then(|b| b.as_array())
                .cloned()
                .unwrap_or_default();
            let mut x_counts: Vec<u64> = Vec::with_capacity(x_bucket_count);
            let mut y_counts_per_x: Vec<Vec<u64>> = Vec::with_capacity(x_bucket_count);
            for x_bucket in &x_buckets_inner {
                x_counts.push(
                    x_bucket
                        .get("doc_count")
                        .and_then(|c| c.as_u64())
                        .unwrap_or(0),
                );
                let y_path = format!(
                    "/yHistograms/by_attribute/{}/{}/buckets",
                    y_field, y_inner_agg
                );
                let y_counts = if let Some(yb) =
                    x_bucket.pointer(&y_path).and_then(|b| b.as_array())
                {
                    if let Some(fixed) = y_fixed_terms {
                        use std::collections::HashMap;
                        let mut map: HashMap<String, u64> = HashMap::new();
                        for b in yb {
                            if let Some(k) = b.get("key").and_then(|k| k.as_str()) {
                                let c = b.get("doc_count").and_then(|c| c.as_u64()).unwrap_or(0);
                                map.insert(k.to_string(), c);
                            }
                        }
                        let mut aligned = Vec::with_capacity(fixed.len());
                        for key in fixed {
                            aligned.push(map.get(key.as_str()).copied().unwrap_or(0));
                        }
                        aligned
                    } else {
                        yb.iter()
                            .map(|b| b.get("doc_count").and_then(|c| c.as_u64()).unwrap_or(0))
                            .collect()
                    }
                } else {
                    vec![0; y_bucket_count]
                };
                y_counts_per_x.push(y_counts);
            }
            x_counts.resize(x_bucket_count, 0);
            y_counts_per_x.resize(x_bucket_count, vec![0; y_bucket_count]);
            by_cat.insert(label.clone(), json!(x_counts));
            y_values_by_cat.insert(label, json!(y_counts_per_x));
        }
    } else {
        let mut named_x_sums: Vec<Vec<u64>> = Vec::new();
        let all_labels: Vec<&str> = {
            let mut v: Vec<&str> = cat_labels.iter().map(String::as_str).collect();
            if show_other {
                v.push("other");
            }
            v
        };

        for label in &all_labels {
            let x_hist_path = format!("{}/{}{}", base, label, inner_x);
            let x_buckets = resp
                .pointer(&x_hist_path)
                .and_then(|b| b.as_array())
                .cloned()
                .unwrap_or_default();
            let mut x_counts: Vec<u64> = Vec::with_capacity(x_bucket_count);
            let mut y_counts_per_x: Vec<Vec<u64>> = Vec::with_capacity(x_bucket_count);

            for x_bucket in &x_buckets {
                x_counts.push(
                    x_bucket
                        .get("doc_count")
                        .and_then(|c| c.as_u64())
                        .unwrap_or(0),
                );
                let y_hist_path = format!(
                    "/yHistograms/by_attribute/{}/{}/buckets",
                    y_field, y_inner_agg
                );
                let y_counts = if let Some(yb) =
                    x_bucket.pointer(&y_hist_path).and_then(|b| b.as_array())
                {
                    if let Some(fixed) = y_fixed_terms {
                        use std::collections::HashMap;
                        let mut map: HashMap<String, u64> = HashMap::new();
                        for b in yb {
                            if let Some(k) = b.get("key").and_then(|k| k.as_str()) {
                                let c = b.get("doc_count").and_then(|c| c.as_u64()).unwrap_or(0);
                                map.insert(k.to_string(), c);
                            }
                        }
                        let mut aligned = Vec::with_capacity(fixed.len());
                        for key in fixed {
                            aligned.push(map.get(key.as_str()).copied().unwrap_or(0));
                        }
                        aligned
                    } else {
                        yb.iter()
                            .map(|b| b.get("doc_count").and_then(|c| c.as_u64()).unwrap_or(0))
                            .collect()
                    }
                } else {
                    vec![0; y_bucket_count]
                };
                y_counts_per_x.push(y_counts);
            }
            x_counts.resize(x_bucket_count, 0);
            y_counts_per_x.resize(x_bucket_count, vec![0; y_bucket_count]);

            if *label == "other" && x_counts.iter().all(|&c| c == 0) {
                x_counts = (0..x_bucket_count)
                    .map(|i| {
                        let cat_sum: u64 = named_x_sums
                            .iter()
                            .map(|c| c.get(i).copied().unwrap_or(0))
                            .sum();
                        main_counts
                            .get(i)
                            .copied()
                            .unwrap_or(0)
                            .saturating_sub(cat_sum)
                    })
                    .collect();
            } else {
                named_x_sums.push(x_counts.clone());
            }
            by_cat.insert(label.to_string(), json!(x_counts));
            y_values_by_cat.insert(label.to_string(), json!(y_counts_per_x));
        }
    }

    (Value::Object(by_cat), Value::Object(y_values_by_cat))
}

/// Compute z-domain `[min_nonzero, max]` over all y-bucket counts across all x-buckets.
fn compute_z_domain(all_y_values: &[Vec<u64>]) -> [u64; 2] {
    let mut z_min = u64::MAX;
    let mut z_max = 0u64;
    for row in all_y_values {
        for &v in row {
            if v > 0 {
                z_min = z_min.min(v);
                z_max = z_max.max(v);
            }
        }
    }
    if z_max == 0 {
        [0, 0]
    } else {
        [z_min, z_max]
    }
}

/// Fetch scientific name labels for a list of taxon ids in the configured taxon index.
/// Returns a Vec of labels aligned to the input `ids` (falls back to the id string when
/// a name is not found).
async fn fetch_taxon_labels(
    state: &Arc<AppState>,
    ids: &[String],
    rank: &str,
) -> Result<Vec<String>, String> {
    if ids.is_empty() {
        return Ok(vec![]);
    }

    let taxon_index = index_name::resolve_index_str(&state.default_result, state);

    // Build msearch body: one query per id so we can preserve order in the
    // responses.
    let mut searches: Vec<(String, Value)> = Vec::new();
    for id in ids {
        let q = json!({
            "query": {
                "bool": {
                    "filter": [
                        { "term": { "taxon_id": id } },
                        { "term": { "taxon_rank": rank } }
                    ]
                }
            },
            "_source": ["taxon_id", "scientific_name"]
        });
        searches.push((taxon_index.clone(), q));
    }

    let nd = es_client::build_msearch_body(&searches);
    let resp = es_client::execute_msearch(&state.client, &state.es_base, &nd).await?;

    let mut labels: Vec<String> = Vec::with_capacity(ids.len());
    if let Some(resps) = resp.get("responses").and_then(|r| r.as_array()) {
        for (i, r) in resps.iter().enumerate() {
            if let Some(total) = r.pointer("/hits/total/value").and_then(|v| v.as_u64()) {
                if total >= 1 {
                    if let Some(hit) = r.pointer("/hits/hits/0/_source/scientific_name") {
                        if let Some(s) = hit.as_str() {
                            labels.push(s.to_string());
                            continue;
                        }
                    }
                }
            }
            // fallback: use the id string
            labels.push(ids.get(i).cloned().unwrap_or_default());
        }
    }
    Ok(labels)
}

/// Build a canonical, labelled buckets array from raw ES buckets.
///
/// If `fixed_terms` is non-empty, produce buckets in that order and
/// include only those terms (this prevents appending unexpected buckets
/// produced by ES). If `bucket_labels` aligns with `fixed_terms`, use
/// those human-readable labels; otherwise fall back to any `label` field
/// on the bucket or the id string.
fn build_structured_buckets(
    raw_buckets: &[Value],
    fixed_terms: &[String],
    bucket_labels: &[String],
) -> Vec<Value> {
    use std::collections::HashMap;
    // Build key -> bucket map for fast lookup
    let mut map: HashMap<String, Value> = HashMap::new();
    for b in raw_buckets {
        if let Some(kv) = b.get("key") {
            let ks = if let Some(s) = kv.as_str() {
                s.to_string()
            } else {
                kv.to_string()
            };
            map.insert(ks, b.clone());
        }
    }

    let mut out: Vec<Value> = Vec::new();
    if !fixed_terms.is_empty() {
        // Use fixed_terms ordering and labels when available
        for (i, id) in fixed_terms.iter().enumerate() {
            let id_str = id.clone();
            let label = if !bucket_labels.is_empty() && bucket_labels.len() == fixed_terms.len() {
                bucket_labels.get(i).cloned().unwrap_or(id_str.clone())
            } else if let Some(b) = map.get(&id_str) {
                b.get("label")
                    .and_then(|v| v.as_str())
                    .map(|s| s.to_string())
                    .unwrap_or(id_str.clone())
            } else {
                id_str.clone()
            };
            let count = map
                .get(&id_str)
                .and_then(|b| b.get("doc_count").and_then(|c| c.as_u64()))
                .unwrap_or(0);
            out.push(json!({"id": id_str, "label": label, "count": count}));
        }
        if let Some(other) = map.get(X_OTHER_BUCKET_KEY) {
            let count = other.get("doc_count").and_then(|c| c.as_u64()).unwrap_or(0);
            out.push(
                json!({"id": X_OTHER_BUCKET_KEY, "label": X_OTHER_BUCKET_KEY, "count": count}),
            );
        }
    } else {
        // No fixed terms: preserve raw bucket order, attach label if present
        for b in raw_buckets {
            let id_val = b.get("key").cloned().unwrap_or(Value::Null);
            let id_str = if let Some(s) = id_val.as_str() {
                s.to_string()
            } else {
                id_val.to_string()
            };
            let label = b
                .get("label")
                .and_then(|v| v.as_str())
                .map(|s| s.to_string())
                .unwrap_or(id_str.clone());
            let count = b.get("doc_count").and_then(|v| v.as_u64()).unwrap_or(0);
            out.push(json!({"id": id_str, "label": label, "count": count}));
        }
    }
    out
}

/// Align processed buckets (which may include `key_scaled` etc.) to `fixed_terms` and
/// attach `label` fields. If `fixed_terms` is empty, return processed buckets with
/// labels attached where possible.
fn align_and_label_processed_buckets(
    mut processed: Vec<Value>,
    fixed_terms: &[String],
    fixed_labels: &[String],
) -> Vec<Value> {
    use std::collections::HashMap;
    if fixed_terms.is_empty() {
        // Attach labels if provided in fixed_labels (unlikely when empty)
        for (i, b) in processed.iter_mut().enumerate() {
            if let Some(_lbl) = b.get("label").and_then(|v| v.as_str()) {
                // already has label
            } else if i < fixed_labels.len() {
                b["label"] = json!(fixed_labels[i].clone());
            }
        }
        return processed;
    }

    // Map existing processed buckets by id string
    let mut map: HashMap<String, Value> = HashMap::new();
    for b in processed.into_iter() {
        let id_str = if let Some(k) = b.get("key") {
            if let Some(s) = k.as_str() {
                s.to_string()
            } else {
                k.to_string()
            }
        } else if let Some(id) = b.get("id") {
            id.as_str().map(|s| s.to_string()).unwrap_or(id.to_string())
        } else {
            continue;
        };
        map.insert(id_str, b);
    }

    let mut out: Vec<Value> = Vec::new();
    for (i, id) in fixed_terms.iter().enumerate() {
        let bucket = map.remove(id);
        let mut b = if let Some(existing) = bucket {
            existing
        } else {
            // Create empty bucket placeholder
            json!({"key": id.clone(), "doc_count": 0})
        };
        let label = if !fixed_labels.is_empty() && fixed_labels.len() == fixed_terms.len() {
            fixed_labels.get(i).cloned().unwrap_or(id.clone())
        } else if let Some(lbl) = b.get("label").and_then(|v| v.as_str()) {
            lbl.to_string()
        } else {
            id.clone()
        };
        b["label"] = json!(label);
        out.push(b);
    }
    out
}

/// Fetch raw point data for scatter when total hits are within the scatter threshold.
///
/// Returns an object mapping category name to an array of `{scientific_name, taxonId, x, y, cat}`
/// point objects. Falls back to a single "all" key when no category is specified.
#[allow(clippy::too_many_arguments)]
async fn fetch_raw_point_data(
    state: &Arc<AppState>,
    index: &str,
    base_query: &Value,
    x_field: &str,
    x_is_taxon_rank: bool,
    y_field: &str,
    y_is_taxon_rank: bool,
    cat_source: Option<&RawCatSource>,
    x_fixed_terms: Option<&[String]>,
    threshold: usize,
) -> Value {
    // Build combined query: base_query AND optional x_bucket filter when
    // `x_fixed_terms` provided. This ensures raw points align with the
    // canonical buckets used to compute axis ticks and avoid stray points
    // that fall outside those buckets.
    let mut final_query: Value = base_query.clone();
    if let Some(fixed) = x_fixed_terms {
        // Convert slice into JSON array
        let fixed_json = json!(fixed);
        if x_is_taxon_rank {
            // Nested lineage filter: require ancestor at the requested rank
            // whose taxon_id is one of the fixed terms.
            let extra_filter = json!({
                "nested": {
                    "path": "lineage",
                    "query": {
                        "bool": {
                            "must": [
                                { "term": { "lineage.taxon_rank": x_field } },
                                { "terms": { "lineage.taxon_id": fixed_json } }
                            ]
                        }
                    }
                }
            });
            final_query = json!({ "bool": { "must": [ base_query.clone(), extra_filter ] } });
        } else {
            // Non-rank: try to match either nested attributes (attributes.key)
            // or a top-level `.keyword` field. Use a SHOULD so either form
            // matching will include the document.
            let attr_filter = json!({
                "nested": {
                    "path": "attributes",
                    "query": {
                        "bool": {
                            "must": [
                                { "term": { "attributes.key": x_field } },
                                { "terms": { "attributes.keyword_value.raw": fixed_json } }
                            ]
                        }
                    }
                }
            });
            let top_filter = json!({ "terms": { format!("{}.keyword", x_field): fixed_json } });
            let should_filter = json!({ "bool": { "should": [ attr_filter, top_filter ], "minimum_should_match": 1 } });
            final_query = json!({ "bool": { "must": [ base_query.clone(), should_filter ] } });
        }
    }

    // Request `lineage` so we can resolve ancestor IDs when the axis is a taxon rank.
    let es_body = json!({
        "size": threshold,
        "query": final_query,
        "_source": ["scientific_name", "taxon_id", "attributes", "lineage"]
    });

    let resp = match es_client::execute_search(&state.client, &state.es_base, index, &es_body).await
    {
        Ok(r) => r,
        Err(error) => {
            tracing::warn!(error = %error, "raw scatter point fetch failed; omitting rawData");
            return Value::Null;
        }
    };

    let hits = resp
        .pointer("/hits/hits")
        .and_then(|h| h.as_array())
        .cloned()
        .unwrap_or_default();

    let mut raw_data: std::collections::BTreeMap<String, Vec<Value>> =
        std::collections::BTreeMap::new();

    for hit in &hits {
        let src = &hit["_source"];
        let scientific_name = src
            .get("scientific_name")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string();
        let taxon_id = src
            .get("taxon_id")
            .and_then(|v| {
                v.as_str()
                    .map(String::from)
                    .or_else(|| v.as_u64().map(|n| n.to_string()))
            })
            .unwrap_or_default();

        let attrs: Vec<Value> = src
            .get("attributes")
            .and_then(|a| a.as_array())
            .cloned()
            .unwrap_or_default();

        // Extract x and y values. When the axis is a taxon rank, prefer the
        // ancestor id found in `lineage`. Otherwise prefer numeric/date/keyword
        // attributes as before.
        let mut x_label_for_point: Option<String> = None;
        let x_json_val = if x_is_taxon_rank {
            // Try to find ancestor at the requested rank in the `lineage` array.
            let mut found: Option<Value> = None;
            if let Some(lineage_arr) = src.get("lineage").and_then(|l| l.as_array()) {
                for anc in lineage_arr {
                    if anc.get("taxon_rank").and_then(|r| r.as_str()) == Some(x_field) {
                        if let Some(idv) = anc.get("taxon_id") {
                            if let Some(s) = idv.as_str() {
                                found = Some(json!(s.to_string()));
                            } else if let Some(n) = idv.as_u64() {
                                found = Some(json!(n.to_string()));
                            }
                        }
                        // Try to capture scientific_name from the ancestor for labeling
                        if x_label_for_point.is_none() {
                            if let Some(sn) = anc.get("scientific_name").and_then(|v| v.as_str()) {
                                x_label_for_point = Some(sn.to_string());
                            } else if let Some(nm) = anc.get("name").and_then(|v| v.as_str()) {
                                x_label_for_point = Some(nm.to_string());
                            }
                        }
                        if found.is_some() {
                            break;
                        }
                    }
                }
            }
            if let Some(v) = found {
                v
            } else if let Some(v) = find_attr_numeric(&attrs, x_field) {
                json!(v)
            } else if let Some(d) = find_attr_date(&attrs, x_field) {
                json!(d)
            } else if let Some(s) = find_attr_keyword(&attrs, x_field) {
                json!(s)
            } else {
                continue;
            }
        } else if let Some(v) = find_attr_numeric(&attrs, x_field) {
            json!(v)
        } else if let Some(d) = find_attr_date(&attrs, x_field) {
            json!(d)
        } else if let Some(s) = find_attr_keyword(&attrs, x_field) {
            json!(s)
        } else {
            continue;
        };

        let mut y_label_for_point: Option<String> = None;
        let y_json_val = if y_is_taxon_rank {
            // y-axis as taxon rank — resolve ancestor id from lineage if present.
            let mut found: Option<Value> = None;
            if let Some(lineage_arr) = src.get("lineage").and_then(|l| l.as_array()) {
                for anc in lineage_arr {
                    if anc.get("taxon_rank").and_then(|r| r.as_str()) == Some(y_field) {
                        if let Some(idv) = anc.get("taxon_id") {
                            if let Some(s) = idv.as_str() {
                                found = Some(json!(s.to_string()));
                            } else if let Some(n) = idv.as_u64() {
                                found = Some(json!(n.to_string()));
                            }
                        }
                        // capture ancestor scientific name for label
                        if y_label_for_point.is_none() {
                            if let Some(sn) = anc.get("scientific_name").and_then(|v| v.as_str()) {
                                y_label_for_point = Some(sn.to_string());
                            } else if let Some(nm) = anc.get("name").and_then(|v| v.as_str()) {
                                y_label_for_point = Some(nm.to_string());
                            }
                        }
                        if found.is_some() {
                            break;
                        }
                    }
                }
            }
            if let Some(v) = found {
                v
            } else if let Some(v) = find_attr_numeric(&attrs, y_field) {
                json!(v)
            } else if let Some(d) = find_attr_date(&attrs, y_field) {
                json!(d)
            } else if let Some(s) = find_attr_keyword(&attrs, y_field) {
                json!(s)
            } else {
                continue;
            }
        } else if let Some(v) = find_attr_numeric(&attrs, y_field) {
            json!(v)
        } else if let Some(d) = find_attr_date(&attrs, y_field) {
            json!(d)
        } else if let Some(s) = find_attr_keyword(&attrs, y_field) {
            json!(s)
        } else {
            continue;
        };

        let cat_key = match cat_source {
            Some(source) => match source.point_cat(src, &attrs) {
                Some(key) => key,
                None => continue,
            },
            None => "all".to_string(),
        };

        let mut point_obj = json!({
            "scientific_name": scientific_name,
            "taxonId": taxon_id,
            "x": x_json_val,
            "y": y_json_val,
            "cat": cat_key
        });
        if let Some(lbl) = cat_source.and_then(|source| source.category_label(src)) {
            point_obj["cat_label"] = json!(lbl);
        }
        if let Some(lbl) = x_label_for_point {
            point_obj["x_label"] = json!(lbl);
        }
        if let Some(lbl) = y_label_for_point {
            point_obj["y_label"] = json!(lbl);
        }
        raw_data.entry(cat_key.clone()).or_default().push(point_obj);
    }

    let mut result = serde_json::Map::new();
    for (cat, points) in raw_data {
        result.insert(cat, json!(points));
    }
    Value::Object(result)
}

/// Category label for a scatter point's stored keyword.
///
/// Matches `cat_labels` ignoring case, so `Scaffold` and `scaffold` share one label.
/// Unlisted values become `other` when `show_other` is set, and otherwise keep their stored value.
fn scatter_point_cat(stored: &str, cat_groups: &[CatGroup], show_other: bool) -> String {
    match group_for(stored, cat_groups) {
        Some(group) => group.label.clone(),
        None if show_other => "other".to_string(),
        None => stored.to_string(),
    }
}

/// Category source for raw scatter points, built from the same labels or buckets as `by_cat`.
pub(super) enum RawCatSource {
    /// Keyword or taxon-rank category; keyword values are folded against `groups`.
    Labels {
        field: String,
        is_rank: bool,
        groups: Vec<CatGroup>,
        show_other: bool,
    },
    /// Numeric category; a value is bucketed by `boundaries` and keyed by `keys`, the `by_cat` keys.
    Numeric {
        field: String,
        boundaries: Vec<f64>,
        keys: Vec<String>,
        show_other: bool,
    },
}

impl RawCatSource {
    /// Display name of a point's category: the rank's scientific name for taxon-rank categories.
    ///
    /// Matching uses [`Self::point_cat`], which is the taxon ID for ranks; the name is only a label.
    pub(super) fn category_label(&self, src: &Value) -> Option<String> {
        match self {
            Self::Labels {
                field,
                is_rank: true,
                ..
            } => lineage_scientific_name(src, field),
            _ => None,
        }
    }

    /// Category key for one raw point, or `None` when the point is outside every category.
    pub(super) fn point_cat(&self, src: &Value, attrs: &[Value]) -> Option<String> {
        match self {
            Self::Labels {
                field,
                is_rank,
                groups,
                show_other,
            } => {
                let stored = if *is_rank {
                    lineage_taxon_id(src, field)
                } else {
                    find_attr_keyword(attrs, field)
                };
                match stored {
                    Some(value) => Some(scatter_point_cat(&value, groups, *show_other)),
                    None if *show_other => Some("other".to_string()),
                    None => None,
                }
            }
            Self::Numeric {
                field,
                boundaries,
                keys,
                show_other,
            } => {
                let index = find_attr_numeric(attrs, field)
                    .and_then(|value| bucket_index(value, boundaries));
                match index.and_then(|i| keys.get(i)) {
                    Some(key) => Some(key.clone()),
                    None if *show_other => Some("other".to_string()),
                    None => None,
                }
            }
        }
    }
}

/// Build the raw-point category source for a scatter category.
///
/// Uses the same classification as the aggregated `by_cat` path: taxon-rank and keyword
/// categories match `cat_labels`, and every other type is bucketed by the `by_cat` keys.
fn raw_cat_source(
    field: &str,
    value_type: ValueType,
    cat_labels: &[String],
    show_other: bool,
    by_cat: &Value,
) -> RawCatSource {
    if matches!(value_type, ValueType::Keyword | ValueType::TaxonRank) {
        return RawCatSource::Labels {
            field: field.to_string(),
            is_rank: matches!(value_type, ValueType::TaxonRank),
            groups: fold_case_groups(cat_labels),
            show_other,
        };
    }
    let keys = numeric_cat_keys(by_cat);
    RawCatSource::Numeric {
        field: field.to_string(),
        boundaries: numeric_bucket_labels(&keys).1,
        keys: keys.iter().map(f64::to_string).collect(),
        show_other,
    }
}

/// Numeric `by_cat` keys (ES bucket starts), parsed and sorted ascending.
fn numeric_cat_keys(by_cat: &Value) -> Vec<f64> {
    let mut keys: Vec<f64> = by_cat
        .as_object()
        .map(|map| map.keys().filter_map(|k| k.parse::<f64>().ok()).collect())
        .unwrap_or_default();
    keys.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    keys
}

/// Taxon id of the lineage ancestor at `rank`, as a string.
fn lineage_ancestor<'a>(src: &'a Value, rank: &str) -> Option<&'a Value> {
    src.get("lineage")?
        .as_array()?
        .iter()
        .find(|anc| anc.get("taxon_rank").and_then(Value::as_str) == Some(rank))
}

/// Taxon id of the lineage ancestor at `rank`, as a string.
fn lineage_taxon_id(src: &Value, rank: &str) -> Option<String> {
    let id = lineage_ancestor(src, rank)?.get("taxon_id")?;
    id.as_str()
        .map(String::from)
        .or_else(|| id.as_u64().map(|n| n.to_string()))
}

/// Scientific name of the lineage ancestor at `rank`, the name that collapsed groups carry.
fn lineage_scientific_name(src: &Value, rank: &str) -> Option<String> {
    lineage_ancestor(src, rank)?
        .get("scientific_name")?
        .as_str()
        .map(String::from)
}

/// Summarise the clades of a scatter whose points overflow `scatter_threshold`.
///
/// The clades come from the tree planner, so they match the tree's granularity. Returns
/// `Ok(None)` when either axis is not numeric, leaving the caller on the binned view.
async fn collapsed_scatter_groups(
    state: &Arc<AppState>,
    index: &str,
    base_query: &Value,
    report_config: &serde_yaml::Value,
    axes: (&AxisSpec, &AxisSpec, Option<&AxisSpec>),
    options: &ScatterOptions,
    total_hits: u64,
) -> Result<Option<Value>, String> {
    let (x_spec, y_spec, category_spec) = axes;
    if x_spec.value_type != ValueType::Numeric || y_spec.value_type != ValueType::Numeric {
        return Ok(None);
    }
    let Some(attributes) = attribute_axes(state, x_spec, y_spec)? else {
        return Ok(None);
    };

    let (lca_id, _, lca_rank, _, _, _) = find_tree_lca(state, index, base_query).await?;
    let query_rank = leaf_rank_of(base_query);
    let leaf_rank = match &options.collapse_rank {
        Some(collapse_rank) => {
            validate_collapse_rank(collapse_rank, &query_rank)?;
            collapse_rank.clone()
        }
        None => query_rank,
    };
    let scope = PlanScope {
        base_query,
        root_id: &lca_id,
        root_rank: &lca_rank,
        leaf_rank: &leaf_rank,
    };
    let leaf_target = tree_leaf_target(report_config, MAX_TREE_NODES);
    let fetched = if total_hits <= state.tree_lean_max_hits {
        fetch_lean_tree(&state.client, &state.es_base, index, &scope, leaf_target).await?
    } else {
        fetch_collapse_plan(&state.client, &state.es_base, index, &scope, leaf_target).await?
    };
    let groups = groups_from_plan(&fetched.nodes, &fetched.plan)?;

    let group_axes = GroupAxes {
        x_field: &attributes.x_key,
        x_path: &attributes.x_path,
        y_field: &attributes.y_key,
        y_path: &attributes.y_path,
        quantile_percent: options.effective_collapse_quantile(),
    };
    let category = group_category(state, category_spec)?;
    let body = group_stats_body(base_query, &groups, &group_axes, category.as_ref());
    let response = es_client::execute_search(&state.client, &state.es_base, index, &body).await?;
    let stats = parse_group_stats(&response, &groups, &group_axes, category.as_ref());

    Ok(Some(json!({
        "quantile": group_axes.quantile_percent,
        "threshold": options.effective_collapse_threshold(),
        "treeTookMs": fetched.took_ms,
        "extent": parse_extent(&response).map(RawExtent::to_json),
        "groups": stats.iter().map(GroupStats::to_json).collect::<Vec<Value>>(),
    })))
}

/// What a collapsed scatter needs to search for its dataset-wide outliers.
struct OutlierSearch<'a> {
    x_spec: &'a AxisSpec,
    y_spec: &'a AxisSpec,
    /// The binned report, whose `allYValues` and `yValuesByCat` grids locate occupied bins.
    report: &'a Value,
    collapsed: &'a Value,
    raw_cat: Option<&'a RawCatSource>,
    scatter_threshold: usize,
}

/// Dataset-wide outliers in the occupied bins that no kite covers.
///
/// Returns no points when the axes are not attribute-backed, which the caller's collapse
/// check has already ruled out.
async fn collapsed_scatter_outliers(
    state: &Arc<AppState>,
    index: &str,
    base_query: &Value,
    search: OutlierSearch<'_>,
) -> Result<Vec<Value>, String> {
    let Some(attributes) = attribute_axes(state, search.x_spec, search.y_spec)? else {
        return Ok(Vec::new());
    };
    let axes = OutlierAxes {
        x_field: &attributes.x_key,
        x_path: &attributes.x_path,
        y_field: &attributes.y_key,
        y_path: &attributes.y_path,
        x_scale: search.x_spec.opts.scale,
        y_scale: search.y_spec.opts.scale,
    };
    let (per_category, category) = match search.raw_cat {
        Some(RawCatSource::Labels {
            field,
            groups,
            is_rank: false,
            ..
        }) => (
            true,
            Some(CategoryFilter {
                field: field.as_str(),
                groups: groups.as_slice(),
            }),
        ),
        _ => (false, None),
    };
    let cells = occupied_cells(search.report, per_category);
    let kites = kite_rects(search.collapsed);
    let budget = outlier_budget(search.scatter_threshold);
    let regions = plan_regions(&cells, &kites);
    if regions.is_empty() {
        return Ok(Vec::new());
    }
    let body = outlier_body(base_query, &regions, &axes, category, budget);
    let response = es_client::execute_search(&state.client, &state.es_base, index, &body).await?;
    let point_category = |source: &Value, attrs: &[Value]| {
        search.raw_cat.and_then(|cat| {
            cat.point_cat(source, attrs)
                .map(|value| (value, cat.category_label(source)))
        })
    };
    Ok(parse_outliers(&response, &axes, &point_category))
}

/// Attribute keys and ES value paths of both axes.
struct AttributeAxes {
    x_key: String,
    x_path: String,
    y_key: String,
    y_path: String,
}

/// The attribute keys and value paths of both axes, or `None` unless both are attribute-backed.
fn attribute_axes(
    state: &AppState,
    x_spec: &AxisSpec,
    y_spec: &AxisSpec,
) -> Result<Option<AttributeAxes>, String> {
    let x_storage = resolve_field_storage(&x_spec.field, x_spec.value_type, &state.cache)?;
    let y_storage = resolve_field_storage(&y_spec.field, y_spec.value_type, &state.cache)?;
    let (
        FieldStorage::Attribute {
            key: x_key,
            es_value_field: x_path,
        },
        FieldStorage::Attribute {
            key: y_key,
            es_value_field: y_path,
        },
    ) = (x_storage, y_storage)
    else {
        return Ok(None);
    };
    Ok(Some(AttributeAxes {
        x_key,
        x_path,
        y_key,
        y_path,
    }))
}

/// The category a collapsed group takes from its points, or `None` for an uncategorised scatter.
///
/// Rank categories name the lineage ancestor at the category's rank; keyword categories read
/// the attribute and keep its declared enum order.
fn group_category<'a>(
    state: &AppState,
    category_spec: Option<&'a AxisSpec>,
) -> Result<Option<GroupCategory<'a>>, String> {
    let Some(spec) = category_spec else {
        return Ok(None);
    };
    match spec.value_type {
        ValueType::TaxonRank => Ok(Some(GroupCategory::Rank { rank: &spec.field })),
        ValueType::Keyword => {
            let enum_order = get_attribute_enum(&spec.field, &state.cache)?;
            let groups = if spec.opts.fixed_values.is_empty() {
                enum_order
                    .as_deref()
                    .map(fold_case_groups)
                    .unwrap_or_default()
            } else {
                group_aliases(&spec.opts.fixed_values)
            };
            Ok(Some(GroupCategory::Attribute {
                field: &spec.field,
                enum_order,
                groups,
            }))
        }
        _ => Ok(None),
    }
}

/// Run a scatter report.
///
/// Issues a single aggregation query that produces:
/// - `allValues`: counts per x-bucket
/// - `allYValues`: per-x-bucket arrays of y-bucket counts (2D binning)
/// - `by_cat` / `yValuesByCat`: per-category breakdowns of the above
/// - `rawData`: individual point records when total hits ≤ `scatter_threshold`
/// - `collapsed`: per-clade quantile summaries when hits overflow `scatter_threshold` and the
///   overflow mode is `collapse`
///
/// Returns `(total_hits, took_ms, report_json)` or error.
pub async fn run_scatter_report(
    state: &Arc<AppState>,
    index: &str,
    _search_query: &SearchQuery,
    _params: &QueryParams,
    report_config: &serde_yaml::Value,
    base_query: &Value,
    scatter_options: &ScatterOptions,
) -> Result<(u64, u64, Value), String> {
    let x_spec = resolve_axis_spec(AxisRole::X, report_config, state)
        .await
        .ok_or("report config missing 'x' axis (set 'x' field or use 'axes')")?;
    let y_spec = resolve_axis_spec(AxisRole::Y, report_config, state)
        .await
        .ok_or("scatter report requires 'y' axis (set 'y' field or use 'axes')")?;
    let x_field = x_spec.field.clone();
    let y_field = y_spec.field.clone();
    let cat_spec_opt = resolve_axis_spec(AxisRole::Cat, report_config, state).await;
    let scatter_threshold = report_config
        .get("scatter_threshold")
        .and_then(|v| v.as_u64())
        .unwrap_or(1000) as usize;

    let x_storage = resolve_field_storage(&x_spec.field, x_spec.value_type, &state.cache)?;
    let y_storage = resolve_field_storage(&y_spec.field, y_spec.value_type, &state.cache)?;
    // Require a value on both axes for every counted record. Points missing either value
    // cannot be plotted, and would otherwise create empty groups and inflated counts.
    let presence_query = with_value_presence(base_query, &[&x_storage, &y_storage]);
    let base_query = &presence_query;

    // Augment the base query for bounds computation with a presence-filter
    // for the opposite axis so bounds reflect only records that will appear
    // in the final plot. This avoids empty buckets caused by one axis being
    // filtered out by the other.
    let x_base_query = json!({
        "bool": { "must": [ base_query.clone(), y_storage.presence_filter() ] }
    });

    let x_bounds = compute_bounds(
        &state.client,
        &state.es_base,
        index,
        &x_spec,
        &x_base_query,
        &state.cache,
    )
    .await?;
    // If this is a taxon-rank axis and bounds provided a fixed term list (ids),
    // attempt to fetch human-readable labels (scientific names) for each id so
    // the final report can include a labelled mapping. Fall back to the
    // original bounds.cat_labels when lookup fails.
    let mut x_bucket_labels: Vec<String> = x_bounds.cat_labels.clone();
    if matches!(x_spec.value_type, ValueType::TaxonRank) && !x_bounds.fixed_terms.is_empty() {
        if let Ok(labels) = fetch_taxon_labels(state, &x_bounds.fixed_terms, &x_spec.field).await {
            if labels.len() == x_bounds.fixed_terms.len() {
                x_bucket_labels = labels;
            }
        }
    }
    let y_presence = x_storage.presence_filter();
    let y_base_query = json!({ "bool": { "must": [ base_query.clone(), y_presence ] } });

    let y_bounds = compute_bounds(
        &state.client,
        &state.es_base,
        index,
        &y_spec,
        &y_base_query,
        &state.cache,
    )
    .await?;

    let (cat_labels, show_other_cat, cat_is_numeric, cat_bounds_opt) =
        if let Some(ref cat_spec) = cat_spec_opt {
            let cat_bounds = compute_bounds(
                &state.client,
                &state.es_base,
                index,
                cat_spec,
                base_query,
                &state.cache,
            )
            .await?;
            let labels = cat_bounds.cat_labels.clone();
            let show_other = cat_spec.opts.show_other;
            let is_numeric = !matches!(
                cat_spec.value_type,
                ValueType::Keyword | ValueType::TaxonRank
            );
            (labels, show_other, is_numeric, Some(cat_bounds))
        } else {
            (vec![], false, false, None)
        };

    let x_inner_agg = x_bucket_agg_name(x_spec.value_type);

    let agg_name = "x_agg";
    let cat_field_str = cat_spec_opt.as_ref().map(|s| s.field.as_str());
    let scatter_agg = build_nested_attribute_scatter_agg(
        agg_name,
        &x_spec,
        &x_bounds,
        y_field.as_str(),
        &y_bounds,
        y_spec.opts.scale,
        cat_field_str,
        cat_spec_opt.as_ref().map(|s| s.value_type),
        cat_bounds_opt.as_ref(),
        &cat_labels,
        show_other_cat,
        &state.cache,
    )?;

    let es_body =
        json!({ "size": 0, "track_total_hits": true, "query": base_query, "aggs": scatter_agg });
    let resp = es_client::execute_search(&state.client, &state.es_base, index, &es_body).await?;

    let took = resp.get("took").and_then(|t| t.as_u64()).unwrap_or(0);
    let total_hits = resp
        .pointer("/hits/total/value")
        .and_then(|v| v.as_u64())
        .unwrap_or(0);

    // ---- Extract main x buckets (histogram or terms depending on x type) ----
    let x_hist_path = x_storage.main_bucket_path(agg_name, x_inner_agg);
    let mut x_raw_buckets = resp
        .pointer(&x_hist_path)
        .and_then(|b| b.as_array())
        .cloned()
        .unwrap_or_default();

    // Respect the definitive fixed term order calculated during bounds.
    // If `x_bounds.fixed_terms` is non-empty, reorder the returned buckets to
    // match that list. Append any unexpected buckets at the end.
    if !x_bounds.fixed_terms.is_empty() {
        let mut ordered: Vec<Value> = Vec::with_capacity(x_raw_buckets.len());
        for id in &x_bounds.fixed_terms {
            if let Some(pos) = x_raw_buckets
                .iter()
                .position(|b| b.get("key").and_then(|k| k.as_str()) == Some(id.as_str()))
            {
                ordered.push(x_raw_buckets[pos].clone());
            }
        }
        // Append any remaining buckets not present in fixed_terms
        for b in &x_raw_buckets {
            let key = b.get("key").and_then(|k| k.as_str()).unwrap_or("");
            if !x_bounds.fixed_terms.iter().any(|t| t == key) {
                ordered.push(b.clone());
            }
        }
        x_raw_buckets = ordered;
    }
    if let Some(other_bucket) = extract_x_other_bucket(&resp, &x_storage, agg_name) {
        x_raw_buckets.push(other_bucket);
    }
    let x_bucket_count = x_raw_buckets.len();

    let all_values: Vec<u64> = x_raw_buckets
        .iter()
        .map(|b| b.get("doc_count").and_then(|c| c.as_u64()).unwrap_or(0))
        .collect();

    // ---- Extract allYValues (per x-bucket y-histogram) and yBuckets ----
    let y_bucket_count = y_bounds.tick_count;
    let mut all_y_values: Vec<Vec<u64>> = Vec::with_capacity(x_bucket_count);
    let mut y_bucket_keys: Vec<Value> = Vec::new();
    let mut y_bucket_labels: Vec<String> = Vec::new();

    // If bounds provided canonical fixed terms for a keyword/rank Y axis,
    // prefer that ordering for yBuckets so keys are consistent across x buckets.
    if matches!(
        y_bounds.value_type,
        ValueType::Keyword | ValueType::TaxonRank
    ) && !y_bounds.fixed_terms.is_empty()
    {
        y_bucket_keys = y_bounds
            .fixed_terms
            .iter()
            .map(|s| Value::String(s.clone()))
            .collect();
    }

    // If this is a taxon-rank Y axis and bounds provided fixed term ids,
    // attempt to fetch human-readable labels (scientific names). Keep
    // `y_bucket_keys` as the canonical ids used for bin alignment, and
    // separately store `y_bucket_labels` for display.
    if matches!(y_spec.value_type, ValueType::TaxonRank) && !y_bounds.fixed_terms.is_empty() {
        if let Ok(labels) = fetch_taxon_labels(state, &y_bounds.fixed_terms, &y_spec.field).await {
            if labels.len() == y_bounds.fixed_terms.len() {
                y_bucket_labels = labels;
                // Ensure the canonical keys remain the ids from fixed_terms
                // (they were set earlier from `y_bounds.fixed_terms`).
            }
        }
    }

    // Determine inner agg name for y histograms so we can locate buckets
    // inside each x-bucket's `yHistograms` result.
    let y_inner_agg = if matches!(
        y_bounds.value_type,
        ValueType::Keyword | ValueType::TaxonRank
    ) {
        "top_terms"
    } else if matches!(y_bounds.value_type, ValueType::Date) {
        "date_histogram"
    } else {
        "histogram"
    };

    // If we still have no canonical y keys, scan *all* x-buckets and collect
    // the union of y bucket keys found. This avoids using a single
    // first-non-empty-bucket ordering which can produce too-small yBuckets
    // when some x-buckets yield sparse date/rank histograms.
    if y_bucket_keys.is_empty() {
        use std::collections::HashSet;
        let mut seen: HashSet<String> = HashSet::new();
        let mut ordered_keys: Vec<Value> = Vec::new();
        for x_bucket in &x_raw_buckets {
            let y_hist_path = format!(
                "/yHistograms/by_attribute/{}/{}/buckets",
                y_field, y_inner_agg
            );
            if let Some(ybuckets) = x_bucket.pointer(&y_hist_path).and_then(|b| b.as_array()) {
                for b in ybuckets {
                    if let Some(kv) = b.get("key").cloned() {
                        let ks = if let Some(s) = kv.as_str() {
                            s.to_string()
                        } else {
                            kv.to_string()
                        };
                        if seen.insert(ks) {
                            ordered_keys.push(kv);
                        }
                    }
                }
            }
        }

        if !ordered_keys.is_empty() {
            // If all keys are numeric, sort ascending numerically; otherwise
            // keep discovery order which tends to reflect term ordering.
            let all_numeric = ordered_keys.iter().all(|v| v.as_f64().is_some());
            if all_numeric {
                ordered_keys.sort_by(|a, b| {
                    a.as_f64()
                        .partial_cmp(&b.as_f64())
                        .unwrap_or(std::cmp::Ordering::Equal)
                });
            }
            y_bucket_keys = ordered_keys;
        }
    }

    for x_bucket in &x_raw_buckets {
        let y_hist_path = format!(
            "/yHistograms/by_attribute/{}/{}/buckets",
            y_field, y_inner_agg
        );
        let y_buckets_opt = x_bucket.pointer(&y_hist_path).and_then(|b| b.as_array());

        if let Some(ybuckets) = y_buckets_opt {
            // If we don't already have canonical keys, initialise from this first non-empty bucket
            if y_bucket_keys.is_empty() {
                y_bucket_keys = ybuckets
                    .iter()
                    .filter_map(|b| b.get("key").cloned())
                    .collect();
            }

            // Build counts aligned to `y_bucket_keys`. For keyword/rank keys this
            // ensures the same ordering even if some x buckets lack particular terms.
            if matches!(
                y_bounds.value_type,
                ValueType::Keyword | ValueType::TaxonRank
            ) {
                use std::collections::HashMap;
                let mut map: HashMap<String, u64> = HashMap::new();
                for b in ybuckets {
                    if let Some(kv) = b.get("key") {
                        // Normalize the bucket key to a string regardless of JSON type
                        let key_s = if let Some(s) = kv.as_str() {
                            s.to_string()
                        } else if let Some(n) = kv.as_u64() {
                            n.to_string()
                        } else if let Some(n) = kv.as_i64() {
                            n.to_string()
                        } else if let Some(f) = kv.as_f64() {
                            f.to_string()
                        } else {
                            kv.to_string()
                        };
                        let c = b.get("doc_count").and_then(|c| c.as_u64()).unwrap_or(0);
                        map.insert(key_s, c);
                    }
                }
                let mut aligned: Vec<u64> = Vec::with_capacity(y_bucket_keys.len());
                for k in &y_bucket_keys {
                    let key_s = if let Some(s) = k.as_str() {
                        s.to_string()
                    } else if let Some(n) = k.as_u64() {
                        n.to_string()
                    } else if let Some(n) = k.as_i64() {
                        n.to_string()
                    } else if let Some(f) = k.as_f64() {
                        f.to_string()
                    } else {
                        k.to_string()
                    };
                    aligned.push(map.get(&key_s).copied().unwrap_or(0));
                }
                all_y_values.push(aligned);
            } else {
                all_y_values.push(
                    ybuckets
                        .iter()
                        .map(|b| b.get("doc_count").and_then(|c| c.as_u64()).unwrap_or(0))
                        .collect(),
                );
            }
        } else if y_bucket_keys.is_empty() {
            all_y_values.push(vec![0; y_bucket_count]);
        } else {
            all_y_values.push(vec![0; y_bucket_keys.len()]);
        }
    }

    let z_domain = compute_z_domain(&all_y_values);

    // ---- Extract per-category data ----
    let (by_cat, y_values_by_cat) = if !cat_labels.is_empty() || cat_is_numeric {
        // Resolve cat_storage so extract_scatter_by_cat can build deterministic paths.
        let cat_storage_for_extract = cat_spec_opt
            .as_ref()
            .and_then(|spec| resolve_field_storage(&spec.field, spec.value_type, &state.cache).ok())
            .unwrap_or(FieldStorage::Root {
                es_field: String::new(),
            });
        extract_scatter_by_cat(
            &resp,
            agg_name,
            &x_storage,
            x_inner_agg,
            &cat_storage_for_extract,
            y_field.as_str(),
            y_inner_agg,
            x_bucket_count,
            y_bucket_count,
            &cat_labels,
            show_other_cat,
            cat_is_numeric,
            &all_values,
            if !y_bounds.fixed_terms.is_empty() {
                Some(&y_bounds.fixed_terms[..])
            } else {
                None
            },
        )
    } else {
        (Value::Null, Value::Null)
    };

    // ---- Fetch raw point data when needed ----
    // Previously we only fetched raw points when total hits <= threshold.
    // For categorical axes (keyword/taxon) we also want raw points so the
    // client/converter can jitter points within categories for visibility.
    // Only fetch rawData when the total matched hits are within the configured
    // `scatter_threshold`, capped at the ES result window so the search size is valid.
    let raw_limit = scatter_threshold.min(RAW_POINT_WINDOW);
    let should_fetch_raw = total_hits as usize <= raw_limit;
    let raw_cat = cat_spec_opt.as_ref().map(|spec| {
        raw_cat_source(
            &spec.field,
            spec.value_type,
            &cat_labels,
            show_other_cat,
            &by_cat,
        )
    });

    let raw_data = if should_fetch_raw {
        fetch_raw_point_data(
            state,
            index,
            base_query,
            x_field.as_str(),
            matches!(x_spec.value_type, ValueType::TaxonRank),
            y_field.as_str(),
            matches!(y_spec.value_type, ValueType::TaxonRank),
            raw_cat.as_ref(),
            if !x_bounds.fixed_terms.is_empty() {
                Some(&x_bounds.fixed_terms[..])
            } else {
                None
            },
            raw_limit,
        )
        .await
    } else {
        Value::Null
    };

    // Build a single structured `buckets` array where each element is an
    // object `{ id, label, count }`. Use `x_bounds.fixed_terms` (when
    // present) as the authoritative ordering to avoid appending spurious
    // buckets returned by ES.
    let buckets_struct: Vec<Value> =
        build_structured_buckets(&x_raw_buckets, &x_bounds.fixed_terms, &x_bucket_labels);

    let mut report_data = json!({
        "type": "scatter",
        "x": {
            "field": x_field,
            "scale": format!("{:?}", x_spec.opts.scale).to_lowercase(),
            "domain": x_bounds.domain,
            "value_type": value_type_to_string(x_spec.value_type)
        },
        "y": {
            "field": y_field,
            "scale": format!("{:?}", y_spec.opts.scale).to_lowercase(),
            "domain": y_bounds.domain,
            "value_type": value_type_to_string(y_spec.value_type)
        },
        "buckets": buckets_struct,
        "allValues": all_values,
        "yBuckets": y_bucket_keys,
        "yBucketLabels": y_bucket_labels,
        "allYValues": all_y_values,
        "zDomain": z_domain
    });

    // Historically we returned `bucketLabels` separately; clients should now
    // consume the structured `buckets` array. Keep `bucketLabels` absent to
    // avoid duplication.

    if !by_cat.is_null() {
        report_data["by_cat"] = by_cat.clone();
        report_data["yValuesByCat"] = y_values_by_cat;
        if let Some(ref cat_spec) = cat_spec_opt {
            report_data["cat"] = json!({
                "field": cat_spec.field,
                "value_type": value_type_to_string(cat_spec.value_type),
                "scale": format!("{:?}", cat_spec.opts.scale).to_lowercase()
            });
        }
        if cat_is_numeric {
            apply_numeric_cat_buckets(&mut report_data, &by_cat);
        } else {
            report_data["cats"] = json!(cat_labels);
            if let (Some(cat_spec), false) = (cat_spec_opt.as_ref(), cat_labels.is_empty()) {
                let display_labels = rank_display_labels(state, cat_spec, &cat_labels).await;
                report_data["cat"]["tick_labels"] = json!(display_labels);
            }
        }
    }

    if !raw_data.is_null() {
        report_data["rawData"] = raw_data;
    }

    let overflows = total_hits as usize > scatter_threshold;
    if overflows && scatter_options.overflow_mode() == "collapse" {
        let collapsed = collapsed_scatter_groups(
            state,
            index,
            base_query,
            report_config,
            (&x_spec, &y_spec, cat_spec_opt.as_ref()),
            scatter_options,
            total_hits,
        )
        .await?;
        if let Some(mut collapsed) = collapsed {
            let outliers = collapsed_scatter_outliers(
                state,
                index,
                base_query,
                OutlierSearch {
                    x_spec: &x_spec,
                    y_spec: &y_spec,
                    report: &report_data,
                    collapsed: &collapsed,
                    raw_cat: raw_cat.as_ref(),
                    scatter_threshold,
                },
            )
            .await?;
            collapsed["outliers"] = json!(outliers);
            report_data["collapsed"] = collapsed;
        }
    }

    Ok((total_hits, took, report_data))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::report::tree_collapsed::CategorySummary;

    fn config(yaml: &str) -> serde_yaml::Value {
        serde_yaml::from_str(yaml).expect("valid YAML")
    }

    #[test]
    fn show_ancestral_values_defaults_to_false() {
        assert!(!show_ancestral_values(&config("{}")));
        assert!(show_ancestral_values(&config(
            "show_ancestral_values: true"
        )));
    }

    #[test]
    fn extract_tree_field_skips_ancestor_values_unless_requested() {
        let spec = AxisSpec::new("genome_size", AxisRole::X, ValueType::Numeric);
        let src = json!({"attributes": [{
            "key": "genome_size",
            "aggregation_source": "ancestor",
            "long_value": 5
        }]});
        assert!(extract_tree_field(&src, &spec, false).is_empty());
        assert!(!extract_tree_field(&src, &spec, true).is_empty());
    }

    #[test]
    fn extract_tree_field_track_override_beats_report_default() {
        let mut spec = AxisSpec::new("genome_size", AxisRole::X, ValueType::Numeric);
        let src = json!({"attributes": [{
            "key": "genome_size",
            "aggregation_source": "ancestor",
            "long_value": 5
        }]});
        spec.show_ancestral_values = Some(true);
        assert!(!extract_tree_field(&src, &spec, false).is_empty());
        spec.show_ancestral_values = Some(false);
        assert!(extract_tree_field(&src, &spec, true).is_empty());
    }

    #[test]
    fn insert_descendant_count_fields_copies_count_into_fields() {
        let mut tree_nodes = std::collections::BTreeMap::new();
        tree_nodes.insert(
            "1".to_string(),
            json!({"descendant_count": 7})
                .as_object()
                .cloned()
                .expect("object"),
        );
        insert_descendant_count_fields(&mut tree_nodes);
        assert_eq!(
            tree_nodes["1"]["fields"][DESCENDANT_COUNT_FIELD]["display_value"],
            json!(7)
        );
    }

    #[test]
    fn insert_descendant_count_fields_skips_nodes_without_count() {
        let mut tree_nodes = std::collections::BTreeMap::new();
        tree_nodes.insert(
            "1".to_string(),
            json!({"taxon_id": "1"})
                .as_object()
                .cloned()
                .expect("object"),
        );
        insert_descendant_count_fields(&mut tree_nodes);
        assert!(!tree_nodes["1"].contains_key("fields"));
    }

    #[test]
    fn apply_tree_status_ignores_count_only_nodes() {
        let mut tree_nodes = std::collections::BTreeMap::new();
        tree_nodes.insert(
            "1".to_string(),
            json!({"descendant_count": 7})
                .as_object()
                .cloned()
                .expect("object"),
        );
        apply_tree_status(&mut tree_nodes, None, true);
        insert_descendant_count_fields(&mut tree_nodes);
        assert_eq!(tree_nodes["1"]["status"], json!(0));
    }

    /// Metadata cache with a keyword `assembly_level` and a numeric `genome_size`.
    fn count_band_cache() -> CacheRef {
        let attr_types = json!({
            "taxon": {
                "assembly_level": {
                    "type": "keyword",
                    "processed_summary": "keyword_value",
                    "constraint": { "enum": ["complete genome", "chromosome", "scaffold", "contig"] }
                },
                "genome_size": { "type": "long", "processed_summary": "long_value" }
            }
        });
        Some(Arc::new(tokio::sync::RwLock::new(
            crate::es_metadata::MetadataCache {
                attr_types,
                ..Default::default()
            },
        )))
    }

    #[test]
    fn parse_count_bands_reads_single_attribute_filter() {
        let tracks = json!([{
            "kind": "value",
            "field": "chromosome_species",
            "count_filter": "assembly_level=Chromosome"
        }]);
        let bands = parse_count_bands(Some(&tracks), &count_band_cache()).expect("parses");
        assert_eq!(bands.len(), 1);
        assert_eq!(bands[0].field, "chromosome_species");
        assert!(bands[0].clause.to_string().contains("Chromosome"));
    }

    #[test]
    fn parse_count_bands_accepts_main_query_value_conventions() {
        for expr in [
            "assembly_level=chromosome,scaffold",
            "assembly_level=!scaffold,!null",
            "assembly_level!=scaffold",
            "assembly_level=null",
            "assembly_level=chromosome,null",
            "assembly_level>chromosome",
            "assembly_level<=scaffold",
            "assembly_level",
            "genome_size>3G",
        ] {
            let tracks = json!([{
                "kind": "value",
                "field": "chromosome_species",
                "count_filter": expr
            }]);
            assert!(
                parse_count_bands(Some(&tracks), &count_band_cache()).is_ok(),
                "count_filter '{expr}' should parse"
            );
        }
    }

    #[test]
    fn parse_count_bands_rejects_unknown_enum_value_and_bad_number() {
        for expr in ["assembly_level>plasmid", "genome_size>abc"] {
            let tracks = json!([{
                "kind": "value",
                "field": "chromosome_species",
                "count_filter": expr
            }]);
            assert!(
                parse_count_bands(Some(&tracks), &count_band_cache()).is_err(),
                "count_filter '{expr}' should be rejected"
            );
        }
    }

    #[test]
    fn parse_count_bands_ignores_tracks_without_count_filter() {
        let tracks = json!([{"kind": "value", "field": "descendant_count"}]);
        let bands = parse_count_bands(Some(&tracks), &None).expect("parses");
        assert!(bands.is_empty());
    }

    #[test]
    fn parse_count_bands_joins_conditions_with_and() {
        let tracks = json!([{
            "kind": "value",
            "field": "chromosome_species",
            "count_filter": "assembly_level=Chromosome AND genome_size"
        }]);
        let bands = parse_count_bands(Some(&tracks), &count_band_cache()).expect("parses");
        assert_eq!(bands.len(), 1);
        let must = bands[0].clause["bool"]["must"]
            .as_array()
            .expect("bool.must list");
        assert_eq!(must.len(), 2);
    }

    #[test]
    fn parse_count_bands_rejects_or() {
        let tracks = json!([{
            "kind": "value",
            "field": "chromosome_species",
            "count_filter": "assembly_level=Chromosome OR assembly_level=Scaffold"
        }]);
        let error = parse_count_bands(Some(&tracks), &count_band_cache())
            .err()
            .expect("rejects");
        assert!(error.contains("OR is not supported"));
    }

    #[test]
    fn parse_count_bands_stacked_segments_inherit_track_count_rank() {
        let tracks = json!([{
            "kind": "stacked",
            "count_rank": "genus",
            "fields": [
                {"field": "chromosome_genus", "count_filter": "assembly_level=Chromosome"},
                {"field": "own_species", "count_filter": "assembly_level=Scaffold", "count_rank": "species"}
            ]
        }]);
        let bands = parse_count_bands(Some(&tracks), &count_band_cache()).expect("parses");
        assert_eq!(bands[0].own_rank.as_deref(), Some("genus"));
        assert_eq!(bands[1].own_rank.as_deref(), Some("species"));
    }

    #[test]
    fn parse_count_bands_rejects_count_rank_on_non_count_track() {
        let tracks = json!([{"kind": "category", "field": "order", "count_rank": "genus"}]);
        assert!(parse_count_bands(Some(&tracks), &count_band_cache()).is_err());
    }

    #[test]
    fn parse_count_bands_reads_stacked_field_filters() {
        let tracks = json!([{
            "kind": "stacked",
            "fields": [
                "genome_size",
                {"field": "chromosome_species", "count_filter": "assembly_level=Chromosome"}
            ]
        }]);
        let bands = parse_count_bands(Some(&tracks), &count_band_cache()).expect("parses");
        assert_eq!(bands.len(), 1);
        assert_eq!(bands[0].field, "chromosome_species");
    }

    #[test]
    fn parse_count_bands_rejects_count_filter_on_stacked_track() {
        let tracks = json!([{
            "kind": "stacked",
            "fields": ["genome_size"],
            "count_filter": "assembly_level=Chromosome"
        }]);
        let error = parse_count_bands(Some(&tracks), &count_band_cache())
            .err()
            .expect("rejects");
        assert!(error.contains("each stacked field"));
    }

    #[test]
    fn parse_count_bands_rejects_field_reused_across_stacked_and_value_tracks() {
        let tracks = json!([
            {"kind": "value", "field": "chromosome_species", "count_filter": "assembly_level=Chromosome"},
            {
                "kind": "stacked",
                "fields": [{"field": "chromosome_species", "count_filter": "assembly_level=Scaffold"}]
            }
        ]);
        let error = parse_count_bands(Some(&tracks), &count_band_cache())
            .err()
            .expect("rejects");
        assert!(error.contains("more than one track"));
    }

    #[test]
    fn parse_count_bands_rejects_count_filter_on_non_value_track() {
        let tracks = json!([{
            "kind": "binary",
            "field": "chromosome_species",
            "count_filter": "assembly_level=Chromosome"
        }]);
        let error = parse_count_bands(Some(&tracks), &None)
            .err()
            .expect("rejects");
        assert!(error.contains("value tracks"));
    }

    #[test]
    fn parse_count_bands_rejects_reserved_and_invalid_labels() {
        for field in ["descendant_count", "chromosome species", "1st"] {
            let tracks = json!([{
                "kind": "value",
                "field": field,
                "count_filter": "assembly_level=Chromosome"
            }]);
            assert!(
                parse_count_bands(Some(&tracks), &None).is_err(),
                "label '{field}' should be rejected"
            );
        }
    }

    #[test]
    fn ancestor_count_aggs_adds_one_filter_per_band() {
        let bands = vec![CountBand {
            field: "chromosome_species".to_string(),
            clause: json!({"match_all": {}}),
            own_rank: None,
        }];
        let aggs = ancestor_count_aggs(&bands);
        assert_eq!(aggs["reverse_nested"], json!({}));
        assert_eq!(aggs["aggs"]["band_0"]["filter"], json!({"match_all": {}}));
        assert!(ancestor_count_aggs(&[])["aggs"].is_null());
    }

    #[test]
    fn band_counts_from_bucket_reads_filtered_doc_counts_in_order() {
        let bucket = json!({
            "key": "1",
            "node_count": {
                "doc_count": 9,
                "band_0": {"doc_count": 4},
                "band_1": {"doc_count": 0}
            }
        });
        assert_eq!(band_counts_from_bucket(&bucket, 2), vec![4, 0]);
        assert!(band_counts_from_bucket(&bucket, 0).is_empty());
    }

    #[test]
    fn insert_descendant_count_fields_copies_band_totals_into_fields() {
        let mut tree_nodes = std::collections::BTreeMap::new();
        tree_nodes.insert(
            "1".to_string(),
            json!({"descendant_count": 7, "count_bands": {"chromosome_species": 3}})
                .as_object()
                .cloned()
                .expect("object"),
        );
        insert_descendant_count_fields(&mut tree_nodes);
        assert_eq!(
            tree_nodes["1"]["fields"]["chromosome_species"]["display_value"],
            json!(3)
        );
        assert_eq!(
            tree_nodes["1"]["fields"][DESCENDANT_COUNT_FIELD]["display_value"],
            json!(7)
        );
        assert!(!tree_nodes["1"].contains_key(COUNT_BANDS_KEY));
    }

    #[test]
    fn parse_descendant_count_ranks_reads_per_track_rank() {
        let tracks = json!([
            {"kind": "value", "field": "descendant_count", "count_rank": "species"},
            {"kind": "value", "field": "descendant_count_genus", "count_rank": "genus"}
        ]);
        assert_eq!(
            parse_descendant_count_ranks(Some(&tracks), Some("species")).expect("ranks"),
            vec!["species".to_string(), "genus".to_string()]
        );
    }

    #[test]
    fn parse_descendant_count_ranks_rejects_field_name_mismatch() {
        let tracks = json!([{"kind": "value", "field": "descendant_count", "count_rank": "genus"}]);
        let error = parse_descendant_count_ranks(Some(&tracks), Some("species")).unwrap_err();
        assert!(error.contains("descendant_count_genus"), "{error}");
    }

    #[test]
    fn parse_descendant_count_ranks_needs_a_rank_for_non_report_fields() {
        let tracks = json!([{"kind": "value", "field": "descendant_count_genus"}]);
        assert!(parse_descendant_count_ranks(Some(&tracks), None).is_err());
    }

    #[test]
    fn count_fetch_ranks_puts_report_rank_first_and_dedupes() {
        let ranks = count_fetch_ranks(
            Some("species"),
            &["genus".to_string(), "species".to_string()],
            &["genus".to_string(), "family".to_string()],
        );
        assert_eq!(ranks, vec!["species", "genus", "family"]);
    }

    #[test]
    fn insert_descendant_count_fields_copies_per_rank_count() {
        let mut tree_nodes = std::collections::BTreeMap::new();
        tree_nodes.insert(
            "1".to_string(),
            json!({"descendant_count_genus": 12})
                .as_object()
                .cloned()
                .expect("object"),
        );
        insert_descendant_count_fields(&mut tree_nodes);
        assert_eq!(
            tree_nodes["1"]["fields"]["descendant_count_genus"]["display_value"],
            json!(12)
        );
    }

    #[test]
    fn parse_tree_y_axes_keeps_every_y_entry_with_summary() {
        let report = config(
            "axes:\n  - {position: y, field: genome_size}\n  - {position: y, field: gc_percent, summary: max}\n  - {position: cat, field: assembly_level}\n",
        );
        let specs = parse_tree_y_axes(&report).expect("parses");
        assert_eq!(specs.len(), 2);
        assert_eq!(specs[0].field, "genome_size");
        assert_eq!(specs[0].summary, None);
        assert_eq!(specs[1].field, "gc_percent");
        assert_eq!(specs[1].summary, Some(AxisSummary::Max));
    }

    #[test]
    fn parse_tree_y_axes_is_empty_without_axes() {
        let specs = parse_tree_y_axes(&config("report: tree\nrank: genus\n")).expect("parses");
        assert!(specs.is_empty());
    }

    #[test]
    fn parse_tree_y_axes_rejects_entry_missing_field() {
        let report = config("axes:\n  - {position: y}\n");
        assert!(parse_tree_y_axes(&report).is_err());
    }

    #[test]
    fn attr_date_ms_accepts_epoch_and_date_string() {
        let numeric = json!({"key": "d", "date_value": 1000.0});
        let textual = json!({"key": "d", "date_value": "1970-01-02"});
        assert_eq!(attr_date_ms(&numeric), Some(1000.0));
        assert_eq!(attr_date_ms(&textual), Some(86_400_000.0));
        assert_eq!(attr_date_ms(&json!({"key": "d"})), None);
    }

    #[test]
    fn attr_stat_converts_date_bounds_to_epoch_ms() {
        let attr = json!({"key": "d", "min": "1970-01-02", "max": 2000.0, "count": 3});
        assert_eq!(
            attr_stat(&attr, "min", ValueType::Date),
            Some(json!(86_400_000.0))
        );
        assert_eq!(
            attr_stat(&attr, "max", ValueType::Date),
            Some(json!(2000.0))
        );
        assert_eq!(attr_stat(&attr, "count", ValueType::Date), Some(json!(3)));
        assert_eq!(attr_stat(&attr, "median", ValueType::Date), None);
    }

    #[test]
    fn raw_attr_value_reads_epoch_for_date_fields() {
        let attr = json!({"key": "d", "date_value": "1970-01-01T00:00:01Z", "keyword_value": "x"});
        assert_eq!(raw_attr_value(&attr, ValueType::Date), Some(json!(1000.0)));
    }

    #[test]
    fn raw_attr_value_prefers_long_over_keyword_for_numeric_fields() {
        let attr = json!({"key": "n", "long_value": 7, "keyword_value": "x"});
        assert_eq!(raw_attr_value(&attr, ValueType::Numeric), Some(json!(7)));
    }

    fn tree_from_json(
        value: Value,
    ) -> std::collections::BTreeMap<String, serde_json::Map<String, Value>> {
        serde_json::from_value(value).expect("valid tree fixture")
    }

    #[test]
    fn apply_rank_categories_keys_rank_nodes_by_taxon_id_and_propagates_down() {
        let mut tree = tree_from_json(json!({
            "root": {"taxon_rank": "order", "scientific_name": "Carnivora", "children": {"fam": {}}},
            "fam": {"taxon_rank": "family", "scientific_name": "Canidae", "children": {"gen": {}}},
            "gen": {"taxon_rank": "genus", "scientific_name": "Canis", "children": {}}
        }));
        let cats = rank_categories(&tree, "family", &[]);
        apply_rank_categories(&mut tree, "root", "family", &cats);
        assert!(!tree["root"].contains_key("cat"));
        assert_eq!(tree["fam"]["cat"], "fam");
        assert_eq!(tree["gen"]["cat"], "fam");
    }

    #[test]
    fn apply_rank_categories_skips_rank_nodes_without_name() {
        let mut tree = tree_from_json(json!({
            "root": {"taxon_rank": "family", "scientific_name": "", "children": {"gen": {}}},
            "gen": {"taxon_rank": "genus", "scientific_name": "Canis", "children": {}}
        }));
        let cats = rank_categories(&tree, "family", &[]);
        apply_rank_categories(&mut tree, "root", "family", &cats);
        assert!(!tree["root"].contains_key("cat"));
        assert!(!tree["gen"].contains_key("cat"));
    }

    #[test]
    fn rank_categories_merge_alias_members_under_first_member_key() {
        let tree = tree_from_json(json!({
            "root": {"taxon_rank": "family", "scientific_name": "Canidae", "children": {"v": {}, "c": {}, "p": {}}},
            "v": {"taxon_rank": "genus", "scientific_name": "Vulpes", "children": {}},
            "c": {"taxon_rank": "genus", "scientific_name": "Canis", "children": {}},
            "p": {"taxon_rank": "genus", "scientific_name": "Panthera", "children": {}}
        }));
        let groups = group_aliases(&[
            ("vulpes".to_string(), "dog".to_string()),
            ("canis".to_string(), "dog".to_string()),
        ]);
        let cats = rank_categories(&tree, "genus", &groups);
        assert_eq!(cats.key_of("v"), Some("v"));
        assert_eq!(cats.key_of("c"), Some("v"));
        assert_eq!(cats.key_of("p"), Some("p"));
        assert_eq!(cats.ordered_keys(), vec!["v", "p"]);
        assert_eq!(cats.names_json()["v"], "dog");
        assert_eq!(cats.names_json()["p"], "Panthera");
    }

    #[test]
    fn rank_categories_list_configured_groups_before_the_rest() {
        let tree = tree_from_json(json!({
            "c": {"taxon_rank": "genus", "scientific_name": "Canis", "children": {}},
            "f": {"taxon_rank": "genus", "scientific_name": "Felis", "children": {}}
        }));
        let groups = group_aliases(&[
            ("canis".to_string(), "wolves".to_string()),
            ("felis".to_string(), "cats".to_string()),
        ]);
        let cats = rank_categories(&tree, "genus", &groups);
        assert_eq!(cats.ordered_keys(), vec!["c", "f"]);
    }

    fn binning_tree() -> std::collections::BTreeMap<String, serde_json::Map<String, Value>> {
        tree_from_json(json!({
            "root": {"taxon_rank": "family", "scientific_name": "Canidae", "count": 6, "children": {"c": {}, "v": {}, "p": {}}},
            "c": {"taxon_rank": "genus", "scientific_name": "Canis", "count": 3, "children": {}},
            "v": {"taxon_rank": "genus", "scientific_name": "Vulpes", "count": 2, "children": {}},
            "p": {"taxon_rank": "genus", "scientific_name": "Panthera", "count": 1, "children": {}}
        }))
    }

    #[test]
    fn bin_rank_categories_keeps_most_tipped_and_merges_rest_into_other() {
        let tree = binning_tree();
        let cats = rank_categories(&tree, "genus", &[]);
        let binned = bin_rank_categories(cats, &tree, 2, true);
        assert_eq!(binned.ordered_keys(), vec!["c", "v", "other"]);
        assert_eq!(binned.key_of("c"), Some("c"));
        assert_eq!(binned.key_of("p"), Some("other"));
    }

    #[test]
    fn bin_rank_categories_without_show_other_leaves_rest_unlabelled() {
        let mut tree = binning_tree();
        let cats = rank_categories(&tree, "genus", &[]);
        let binned = bin_rank_categories(cats, &tree, 2, false);
        assert_eq!(binned.ordered_keys(), vec!["c", "v"]);
        apply_rank_track_labels(&mut tree, "root", "genus", &binned);
        assert_eq!(tree["c"]["catLabels"]["genus"], "c");
        assert!(!tree["p"].contains_key("catLabels"));
    }

    #[test]
    fn bin_rank_categories_always_keeps_configured_groups() {
        let tree = binning_tree();
        let groups = group_aliases(&[("panthera".to_string(), "cats".to_string())]);
        let cats = rank_categories(&tree, "genus", &groups);
        let binned = bin_rank_categories(cats, &tree, 1, true);
        assert_eq!(binned.ordered_keys(), vec!["p", "other"]);
        assert_eq!(binned.names_json()["p"], "cats");
    }

    #[test]
    fn apply_rank_track_labels_uses_rank_taxon_ids_and_propagates_down() {
        let mut tree = tree_from_json(json!({
            "root": {"taxon_rank": "family", "scientific_name": "Canidae", "children": {"gen1": {}, "gen2": {}}},
            "gen1": {"taxon_rank": "genus", "scientific_name": "Canis", "children": {"sp1": {}, "sp2": {}}},
            "gen2": {"taxon_rank": "genus", "scientific_name": "Vulpes", "children": {"sp3": {}}},
            "sp1": {"taxon_rank": "species", "scientific_name": "Canis lupus", "children": {}},
            "sp2": {"taxon_rank": "species", "scientific_name": "Canis aureus", "children": {}},
            "sp3": {"taxon_rank": "species", "scientific_name": "Vulpes vulpes", "children": {}}
        }));
        let cats = rank_categories(&tree, "genus", &[]);
        apply_rank_track_labels(&mut tree, "root", "genus", &cats);
        assert!(!tree["root"].contains_key("catLabels"));
        assert_eq!(tree["gen1"]["catLabels"]["genus"], "gen1");
        assert_eq!(tree["sp1"]["catLabels"]["genus"], "gen1");
        assert_eq!(tree["sp2"]["catLabels"]["genus"], "gen1");
        assert_eq!(tree["gen2"]["catLabels"]["genus"], "gen2");
        assert_eq!(tree["sp3"]["catLabels"]["genus"], "gen2");
    }

    #[test]
    fn track_entry_finds_the_category_entry_for_a_field() {
        let tracks = json!([
            {"kind": "value", "field": "genome_size"},
            {"kind": "category", "field": "genus", "values": [{"value": "vulpes", "label": "dog"}]}
        ]);
        assert_eq!(
            track_entry(Some(&tracks), "genus").and_then(|entry| entry.get("values")),
            Some(&json!([{"value": "vulpes", "label": "dog"}]))
        );
        assert_eq!(track_entry(Some(&tracks), "genome_size"), None);
    }

    #[test]
    fn category_axis_input_forwards_bin_count_and_show_other() {
        let entry = json!({"kind": "category", "field": "assembly_level", "bin_count": 4, "show_other": true});
        let spec = category_axis_input("assembly_level", Some(&entry))
            .expect("valid entry")
            .into_spec(ValueType::Keyword);
        assert_eq!(spec.opts.size, 4);
        assert!(spec.opts.show_other);
    }

    #[test]
    fn declares_own_binning_when_any_bin_key_is_set() {
        assert!(!declares_own_binning(None));
        assert!(!declares_own_binning(Some(
            &json!({"kind": "category", "field": "rank"})
        )));
        assert!(declares_own_binning(Some(&json!({"bin_count": 3}))));
        assert!(declares_own_binning(Some(&json!({"show_other": true}))));
    }

    #[test]
    fn fill_track_groups_adds_unlisted_bounds_terms_as_single_groups() {
        let declared = group_aliases(&[("chromosome".to_string(), "complete".to_string())]);
        let bounds = BoundsResult::categorical(
            vec![
                "chromosome".to_string(),
                "scaffold".to_string(),
                "contig".to_string(),
            ],
            vec![
                "complete".to_string(),
                "scaffold".to_string(),
                "contig".to_string(),
            ],
        );
        let groups = fill_track_groups(declared, &bounds);
        assert_eq!(
            group_labels(&groups),
            vec!["complete", "scaffold", "contig"]
        );
        assert_eq!(groups[2].members, vec!["contig"]);
    }

    #[test]
    fn labels_with_other_appends_other_once_when_requested() {
        let labels = vec!["scaffold".to_string()];
        assert_eq!(labels_with_other(labels.clone(), false), vec!["scaffold"]);
        let with_other = labels_with_other(labels, true);
        assert_eq!(with_other, vec!["scaffold", "other"]);
        assert_eq!(
            labels_with_other(with_other, true),
            vec!["scaffold", "other"]
        );
    }

    #[test]
    fn resolve_binned_cat_label_sends_unlisted_value_to_other_when_shown() {
        let groups = group_aliases(&[("chromosome".to_string(), "complete".to_string())]);
        let binning = CatBinning {
            field: "assembly_level".to_string(),
            labels: group_labels(&groups),
            groups,
            boundaries: vec![],
            show_other: true,
        };
        let src = json!({
            "attributes": [{"key": "assembly_level", "keyword_value": "scaffold"}]
        });
        assert_eq!(
            resolve_binned_cat_label(&src, &binning),
            Some("other".to_string())
        );
    }

    #[test]
    fn alias_groups_merge_track_values_that_share_a_label() {
        let values = json!([
            {"value": "chromosome", "label": "complete"},
            {"value": "complete genome", "label": "complete"}
        ]);
        let groups =
            alias_groups("assembly_level", Some(&json!({"values": values}))).expect("valid values");
        assert_eq!(groups.len(), 1);
        assert_eq!(groups[0].label, "complete");
        assert_eq!(groups[0].members, vec!["chromosome", "complete genome"]);
    }

    #[test]
    fn resolve_binned_cat_label_maps_aliased_keyword_to_group_label() {
        let groups = group_aliases(&[("chromosome".to_string(), "complete".to_string())]);
        let binning = CatBinning {
            field: "assembly_level".to_string(),
            labels: group_labels(&groups),
            groups,
            boundaries: vec![],
            show_other: false,
        };
        let src = json!({
            "attributes": [{"key": "assembly_level", "keyword_value": "Chromosome"}]
        });
        assert_eq!(
            resolve_binned_cat_label(&src, &binning),
            Some("complete".to_string())
        );
    }

    #[test]
    fn resolve_binned_cat_label_returns_none_for_unlisted_value() {
        let groups = group_aliases(&[("chromosome".to_string(), "complete".to_string())]);
        let binning = CatBinning {
            field: "assembly_level".to_string(),
            labels: group_labels(&groups),
            groups,
            boundaries: vec![],
            show_other: false,
        };
        let src = json!({
            "attributes": [{"key": "assembly_level", "keyword_value": "scaffold"}]
        });
        assert_eq!(resolve_binned_cat_label(&src, &binning), None);
    }

    #[test]
    fn resolve_binned_cat_label_buckets_numeric_value_by_boundaries() {
        let binning = CatBinning {
            field: "c_value".to_string(),
            labels: vec![
                "0 to 1".to_string(),
                "1 to 2".to_string(),
                "other".to_string(),
            ],
            groups: vec![],
            boundaries: vec![0.0, 1.0, 2.0],
            show_other: true,
        };
        let inside = json!({"attributes": [{"key": "c_value", "float_value": 1.5}]});
        let outside = json!({"attributes": [{"key": "c_value", "float_value": 3.0}]});
        assert_eq!(
            resolve_binned_cat_label(&inside, &binning),
            Some("1 to 2".to_string())
        );
        assert_eq!(
            resolve_binned_cat_label(&outside, &binning),
            Some("other".to_string())
        );
    }

    #[test]
    fn scatter_point_cat_folds_case_and_falls_back_to_other() {
        let groups = fold_case_groups(&["scaffold".to_string(), "contig".to_string()]);
        assert_eq!(scatter_point_cat("Scaffold", &groups, false), "scaffold");
        assert_eq!(scatter_point_cat("Chromosome", &groups, true), "other");
        assert_eq!(
            scatter_point_cat("Chromosome", &groups, false),
            "Chromosome"
        );
    }

    #[test]
    fn raw_point_rank_cat_uses_lineage_ancestor_id() {
        let src = json!({
            "lineage": [
                {"taxon_rank": "order", "taxon_id": "9989"},
                {"taxon_rank": "family", "taxon_id": "9990"}
            ]
        });
        let source = RawCatSource::Labels {
            field: "order".to_string(),
            is_rank: true,
            groups: fold_case_groups(&["9989".to_string()]),
            show_other: true,
        };
        assert_eq!(source.point_cat(&src, &[]), Some("9989".to_string()));
        let other_rank = json!({"lineage": [{"taxon_rank": "order", "taxon_id": 7}]});
        assert_eq!(
            source.point_cat(&other_rank, &[]),
            Some("other".to_string())
        );
    }

    #[test]
    fn rank_category_keys_by_taxon_id_and_labels_by_scientific_name() {
        let src = json!({
            "lineage": [
                {"taxon_rank": "order", "taxon_id": "9989", "scientific_name": "Chordata"}
            ]
        });
        let source = RawCatSource::Labels {
            field: "order".to_string(),
            is_rank: true,
            groups: fold_case_groups(&["9989".to_string()]),
            show_other: true,
        };
        assert_eq!(source.point_cat(&src, &[]), Some("9989".to_string()));
        assert_eq!(source.category_label(&src), Some("Chordata".to_string()));
    }

    #[test]
    fn raw_point_numeric_cat_buckets_value_to_by_cat_key() {
        let by_cat = json!({"1": [0], "3": [0], "5": [0]});
        let source = raw_cat_source("c_value", ValueType::Numeric, &[], false, &by_cat);
        let attrs = vec![json!({"key": "c_value", "float_value": 3.5})];
        assert_eq!(source.point_cat(&json!({}), &attrs), Some("3".to_string()));
        let top_edge = vec![json!({"key": "c_value", "float_value": 7.0})];
        assert_eq!(
            source.point_cat(&json!({}), &top_edge),
            Some("5".to_string())
        );
        let outside = vec![json!({"key": "c_value", "float_value": 99.0})];
        assert_eq!(source.point_cat(&json!({}), &outside), None);
    }

    #[test]
    fn resolve_cat_label_matches_keyword_ignoring_case() {
        let src = json!({
            "attributes": [{"key": "assembly_level", "keyword_value": "Scaffold"}]
        });
        let labels = vec!["scaffold".to_string(), "contig".to_string()];
        assert_eq!(
            resolve_cat_label(&src, "assembly_level", &labels),
            Some("scaffold".to_string())
        );
    }

    fn binning(field: &str, labels: &[&str]) -> CatBinning {
        CatBinning {
            field: field.to_string(),
            labels: labels.iter().map(|label| label.to_string()).collect(),
            groups: vec![],
            boundaries: vec![],
            show_other: false,
        }
    }

    #[test]
    fn shared_axis_binning_applies_only_to_same_field_without_own_values() {
        let axis = binning("assembly_level", &["Complete"]);
        assert!(shared_axis_binning(Some(&axis), "assembly_level", false).is_some());
        assert!(shared_axis_binning(Some(&axis), "assembly_level", true).is_none());
        assert!(shared_axis_binning(Some(&axis), "genus", false).is_none());
        assert!(shared_axis_binning(None, "assembly_level", false).is_none());
    }

    #[test]
    fn value_type_for_es_type_treats_half_float_as_numeric() {
        assert_eq!(value_type_for_es_type("half_float"), ValueType::Numeric);
        assert_eq!(value_type_for_es_type("scaled_float"), ValueType::Numeric);
        assert_eq!(value_type_for_es_type("keyword"), ValueType::Keyword);
    }

    #[test]
    fn track_cat_labels_json_maps_each_track_field_to_its_labels() {
        let binnings = vec![binning("rank", &["genus", "species"])];
        assert_eq!(
            track_cat_labels_json(&binnings),
            json!({"rank": ["genus", "species"]})
        );
    }

    #[test]
    fn track_cat_label_map_omits_fields_the_hit_does_not_resolve() {
        let src = json!({
            "attributes": [{"key": "assembly_level", "keyword_value": "Scaffold"}]
        });
        let binnings = vec![
            binning("assembly_level", &["scaffold", "contig"]),
            binning("rank", &["genus"]),
        ];
        let labels = track_cat_label_map(&src, &binnings);
        assert_eq!(labels.len(), 1);
        assert_eq!(labels["assembly_level"], json!("scaffold"));
    }

    fn leaf(genome_size: f64) -> serde_json::Map<String, Value> {
        json!({"children": {}, "fields": {"genome_size": {"display_value": genome_size}}})
            .as_object()
            .cloned()
            .expect("object")
    }

    #[test]
    fn value_track_axes_bounds_a_value_track_field_from_its_own_spec() {
        let tracks = json!([{"kind": "value", "field": "genome_size"}]);
        let input: AxisInput =
            serde_json::from_value(json!({"field": "genome_size", "position": "y"}))
                .expect("valid axis input");
        let specs = vec![input.into_spec(ValueType::Numeric)];
        let tree_nodes = std::collections::BTreeMap::from([
            ("a".to_string(), leaf(10.0)),
            ("b".to_string(), leaf(20.0)),
        ]);
        let axes = value_track_axes(Some(&tracks), None, &specs, &tree_nodes).expect("builds axes");
        assert_eq!(axes.len(), 1);
        assert_eq!(axes["genome_size"].field, "genome_size");
        assert_eq!(axes["genome_size"].domain, [9.0, 20.0]);
    }

    #[test]
    fn add_track_inputs_carries_a_value_track_scale_onto_its_axis() {
        let tracks = json!([
            {"kind": "value", "field": "samples_available", "count_filter": "sample_acquired=DTOL", "scale": "log10"}
        ]);
        let inputs = add_track_inputs(vec![], Some(&tracks)).expect("builds inputs");
        let specs: Vec<AxisSpec> = inputs
            .into_iter()
            .map(|input| input.into_spec(ValueType::Numeric))
            .collect();
        assert_eq!(
            specs[0].opts.scale,
            genomehubs_query::report::axis::Scale::Log10
        );
    }

    #[test]
    fn value_track_axes_skips_value_track_fields_without_a_spec() {
        let tracks = json!([{"kind": "value", "field": "genome_size"}]);
        let tree_nodes = std::collections::BTreeMap::from([("a".to_string(), leaf(10.0))]);
        let axes = value_track_axes(Some(&tracks), None, &[], &tree_nodes).expect("builds axes");
        assert!(axes.is_empty());
    }

    fn tree_node_json(count: u64, children: &[&str]) -> serde_json::Map<String, Value> {
        let children: serde_json::Map<String, Value> = children
            .iter()
            .map(|child| (child.to_string(), json!({})))
            .collect();
        json!({ "count": count, "children": children })
            .as_object()
            .cloned()
            .expect("object")
    }

    #[test]
    fn tree_leaf_target_is_capped_at_hard_limit() {
        let config: serde_yaml::Value = serde_yaml::from_str("tree_threshold: 5000").unwrap();
        assert_eq!(tree_leaf_target(&config, 100), 100);
        assert_eq!(tree_leaf_target(&config, 10_000), 5000);
        let unset: serde_yaml::Value = serde_yaml::from_str("report: tree").unwrap();
        assert_eq!(tree_leaf_target(&unset, 10_000), DEFAULT_TREE_LEAF_TARGET);
    }

    #[test]
    fn collapse_tree_nodes_keeps_drawn_tips_and_reports_groups() {
        let mut tree_nodes = std::collections::BTreeMap::from([
            ("R".to_string(), tree_node_json(100, &["A", "B", "C"])),
            ("A".to_string(), tree_node_json(60, &[])),
            ("B".to_string(), tree_node_json(30, &[])),
            ("C".to_string(), tree_node_json(10, &[])),
        ]);
        let plan = plan_tree_collapse(&tree_nodes, "R", 2).unwrap();
        let groups = apply_collapse_plan(&mut tree_nodes, &plan);

        assert_eq!(tree_nodes.keys().collect::<Vec<_>>(), vec!["A", "R"]);
        assert_eq!(
            tree_nodes["R"]["children"]
                .as_object()
                .unwrap()
                .keys()
                .collect::<Vec<_>>(),
            vec!["A"]
        );
        assert_eq!(groups.len(), 1);
        assert_eq!(groups[0]["parentId"], "R");
        assert_eq!(groups[0]["directDescendantCount"], 2);
        assert_eq!(groups[0]["matchCount"], 40);
        assert_eq!(tree_nodes["A"]["matchCount"], 60);
    }

    #[test]
    fn set_collapsed_summary_replaces_own_category_with_children_values() {
        let cats = CatBindings {
            axis: Some(CatBinning {
                field: "assembly_level".to_string(),
                labels: vec!["scaffold".to_string()],
                groups: vec![],
                boundaries: vec![],
                show_other: false,
            }),
            tracks: vec![],
        };
        let specs = vec![];
        let mut tip = tree_node_json(10, &[]);
        tip.insert("cat".to_string(), json!("own species"));
        tip.insert(
            "fields".to_string(),
            json!({ "genome_size": { "value": 9.0 }, "count_band": 3 }),
        );
        let summaries = std::collections::HashMap::from([(
            "assembly_level".to_string(),
            ChildSummary {
                category: Some(CategorySummary {
                    value: "scaffold".to_string(),
                    label: None,
                    mixed: true,
                }),
                value_range: None,
                extent: None,
            },
        )]);

        set_collapsed_summary(&mut tip, &summaries, &cats, &specs);

        assert_eq!(tip["cat"], "scaffold");
        assert!(tip.get("catLabels").is_none());
        assert_eq!(tip["catMixed"]["assembly_level"], true);
        assert_eq!(tip["fields"]["count_band"], 3);
    }

    #[test]
    fn set_collapsed_summary_keeps_rank_labels_and_sets_keyword_display_value() {
        let cats = CatBindings {
            axis: None,
            tracks: vec![CatBinning {
                field: "assembly_level".to_string(),
                labels: vec!["Chromosome".to_string()],
                groups: vec![],
                boundaries: vec![],
                show_other: false,
            }],
        };
        let mut tip = tree_node_json(10, &[]);
        tip.insert(
            "catLabels".to_string(),
            json!({ "genus": "Canis", "assembly_level": "stale" }),
        );
        let summaries = std::collections::HashMap::from([(
            "assembly_level".to_string(),
            ChildSummary {
                category: Some(CategorySummary {
                    value: "Chromosome".to_string(),
                    label: None,
                    mixed: false,
                }),
                value_range: None,
                extent: None,
            },
        )]);

        set_collapsed_summary(&mut tip, &summaries, &cats, &[]);

        assert_eq!(tip["catLabels"]["genus"], "Canis");
        assert_eq!(tip["catLabels"]["assembly_level"], "Chromosome");
        assert_eq!(
            tip["fields"]["assembly_level"]["display_value"],
            "Chromosome"
        );
    }

    #[test]
    fn monotypic_preserve_ranks_includes_category_phylopic_and_field_ranks() {
        let config: serde_yaml::Value =
            serde_yaml::from_str("preserve_rank: family, genus").unwrap();
        let tracks = json!([
            {"kind": "phylopic", "rank": "order"},
            {"kind": "binary", "field": "assembly_level"}
        ]);
        let ranks = monotypic_preserve_ranks(
            &config,
            Some("class"),
            &["genus".to_string(), "species".to_string()],
            Some(&tracks),
        );
        assert_eq!(ranks, vec!["class", "family", "genus", "order", "species"]);
    }
}
