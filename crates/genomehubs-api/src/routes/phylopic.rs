//! Routes for the PhyloPic proxy: `GET /api/v3/phylopic` and `POST /api/v3/phylopic/batch`.
//!
//! Both handlers consult the shared `PhylopicCache` before making external HTTP
//! requests, and write resolved records back to the cache so subsequent requests
//! are served without network round-trips (as long as the PhyloPic build number
//! has not advanced).

use axum::{
    extract::Query,
    http::header,
    response::{IntoResponse, Response},
    Extension, Json,
};
use serde::{Deserialize, Serialize};
use std::{collections::HashMap, sync::Arc};

use crate::{
    fetch_records, index_name,
    phylopic_client::{self, LicenceFilter, PhylopicRecord, TaxonInfo, TaxonName},
    phylopic_raster,
    report::tree_phylopic,
    routes::ApiStatus,
    AppState,
};

// ── Request / response types ──────────────────────────────────────────────────

#[derive(Deserialize, utoipa::ToSchema)]
pub struct PhylopicQuery {
    /// NCBI taxon ID.
    pub taxon_id: String,
    /// Taxonomy name (e.g. `"ncbi"`).
    pub taxonomy: String,
    /// Comma-separated SPDX licence IDs the image must carry.
    pub license: Option<String>,
    /// Accept only public-domain images.
    #[serde(default)]
    pub public_domain: bool,
    /// Response format: `json` (default, returns the record), `png` (rasterised silhouette) or `svg` (recoloured silhouette markup).
    pub format: Option<String>,
    /// Longest side in pixels for `format=png`, rounded up to 64, 128, 256 or 512. Defaults to 256.
    pub size: Option<u32>,
    /// Silhouette colour as `#rgb` or `#rrggbb` for `format=png` or `format=svg`. Defaults to `#000000`, or `#ffffff` with `invert`.
    pub color: Option<String>,
    /// Invert the greyscale ramp for `format=png` or `format=svg`: solid ink keeps `color` and greys ramp to black.
    #[serde(default, deserialize_with = "deserialize_flag")]
    pub invert: bool,
}

/// Parse a boolean query flag, so a bare `invert` counts as `true`.
fn deserialize_flag<'de, D: serde::Deserializer<'de>>(deserializer: D) -> Result<bool, D::Error> {
    match <String as serde::Deserialize>::deserialize(deserializer)?.as_str() {
        "" | "true" | "1" => Ok(true),
        "false" | "0" => Ok(false),
        other => Err(serde::de::Error::custom(format!(
            "invalid flag value {other}"
        ))),
    }
}

#[derive(Serialize, utoipa::ToSchema)]
pub struct PhylopicResponse {
    pub status: ApiStatus,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub phylopic: Option<PhylopicRecord>,
}

#[derive(Deserialize, utoipa::ToSchema)]
pub struct PhylopicBatchRequest {
    /// Up to 200 NCBI taxon IDs.
    pub taxon_ids: Vec<String>,
    /// Taxonomy name (e.g. `"ncbi"`).
    pub taxonomy: String,
    /// Comma-separated SPDX licence IDs the image must carry.
    pub license: Option<String>,
    /// Accept only public-domain images.
    #[serde(default)]
    pub public_domain: bool,
}

#[derive(Serialize, utoipa::ToSchema)]
pub struct PhylopicBatchResponse {
    pub status: ApiStatus,
    pub results: HashMap<String, PhylopicResponse>,
}

// ── GET /api/v3/phylopic ──────────────────────────────────────────────────────

#[utoipa::path(
    get,
    path = "/api/v3/phylopic",
    tag = "External",
    summary = "Get PhyloPic silhouette for a taxon",
    description = "Fetches a PhyloPic silhouette image record for a given NCBI taxon ID. Results are cached per API build cycle. With `format=png` the silhouette is returned as a rasterised PNG at the requested size. With `format=svg` the silhouette is returned as recoloured SVG markup (not rasterised, `size` is ignored). Both are coloured by `color` (default black). With `invert=true`, solid ink keeps `color` and greys ramp towards black, for dark backgrounds. Rasters are cached per size and colour treatment.",
    params(
        ("taxon_id" = String, Query, description = "NCBI taxon ID"),
        ("taxonomy" = String, Query, description = "Taxonomy name (e.g. ncbi)"),
        ("license" = Option<String>, Query, description = "Comma-separated SPDX licence IDs; omit to accept any licence"),
        ("public_domain" = Option<bool>, Query, description = "Accept only public-domain images when true"),
        ("format" = Option<String>, Query, description = "`json` (default), `png` or `svg`"),
        ("size" = Option<u32>, Query, description = "Longest side in px for format=png; rounded up to 64, 128, 256 or 512"),
        ("color" = Option<String>, Query, description = "Silhouette colour for format=png or format=svg as #rgb or #rrggbb; defaults to #000000"),
        ("invert" = Option<bool>, Query, description = "With format=png or format=svg, solid ink keeps color and greys ramp to black, for dark backgrounds"),
    ),
    responses(
        (status = 200, description = "PhyloPic silhouette record, a PNG when format=png, or SVG markup when format=svg", body = PhylopicResponse)
    )
)]
pub async fn get_phylopic(
    Query(q): Query<PhylopicQuery>,
    Extension(state): Extension<Arc<AppState>>,
) -> Response {
    let filter = LicenceFilter::new(q.license.as_deref(), q.public_domain);
    let result = resolve_taxon(&state, &q.taxon_id, &q.taxonomy).await;
    match q.format.as_deref() {
        None | Some("json") => Json(phylopic_response(result, &filter)).into_response(),
        Some("png") => {
            let treatment = match phylopic_raster::Treatment::new(q.color.as_deref(), q.invert) {
                Ok(treatment) => treatment,
                Err(message) => return error_json(message),
            };
            png_response(&state, &q.taxon_id, result, &filter, q.size, &treatment).await
        }
        Some("svg") => {
            let treatment = match phylopic_raster::Treatment::new(q.color.as_deref(), q.invert) {
                Ok(treatment) => treatment,
                Err(message) => return error_json(message),
            };
            svg_response(&state, &q.taxon_id, result, &filter, &treatment).await
        }
        Some(other) => error_json(format!("unsupported format {other}; use json, png or svg")),
    }
}

/// Default longest side, in px, for `format=png` when `size` is omitted.
const DEFAULT_PNG_SIZE: u32 = 256;

/// Fetch the taxon's source SVG, or return the response to send instead.
///
/// The response is the JSON record or error when the taxon has no accepted image with an SVG.
async fn fetch_source_svg(
    state: &AppState,
    taxon_id: &str,
    result: Result<PhylopicRecord, String>,
    filter: &LicenceFilter,
) -> Result<String, Response> {
    let record = match result {
        Ok(record) if filter.accepts(&record) => record,
        other => return Err(Json(phylopic_response(other, filter)).into_response()),
    };
    let Some(svg_url) = record.vector_url else {
        return Err(error_json(format!(
            "no SVG available for taxon_id {taxon_id}"
        )));
    };
    tree_phylopic::download_text(state, &svg_url)
        .await
        .map_err(|error| error_json(format!("SVG fetch failed for taxon_id {taxon_id}: {error}")))
}

/// Serve a taxon's silhouette as recoloured SVG markup.
async fn svg_response(
    state: &AppState,
    taxon_id: &str,
    result: Result<PhylopicRecord, String>,
    filter: &LicenceFilter,
    treatment: &phylopic_raster::Treatment,
) -> Response {
    let svg = match fetch_source_svg(state, taxon_id, result, filter).await {
        Ok(svg) => svg,
        Err(response) => return response,
    };
    match phylopic_raster::recolour_silhouette(&svg, treatment) {
        Some(markup) => ([(header::CONTENT_TYPE, "image/svg+xml")], markup).into_response(),
        None => error_json(format!(
            "SVG has no drawable root element for taxon_id {taxon_id}"
        )),
    }
}

/// Serve a taxon's silhouette as PNG, rendering and caching the raster on first request.
async fn png_response(
    state: &AppState,
    taxon_id: &str,
    result: Result<PhylopicRecord, String>,
    filter: &LicenceFilter,
    size: Option<u32>,
    treatment: &phylopic_raster::Treatment,
) -> Response {
    let bucket = phylopic_raster::size_bucket(size.unwrap_or(DEFAULT_PNG_SIZE));
    let variant = treatment.cache_key();

    let cached = state
        .phylopic_cache
        .read()
        .await
        .get_raster(taxon_id, bucket, &variant)
        .map(<[u8]>::to_vec);
    if let Some(png) = cached {
        return png_bytes(png);
    }

    let svg = match fetch_source_svg(state, taxon_id, result, filter).await {
        Ok(svg) => svg,
        Err(response) => return response,
    };
    let owned_treatment = treatment.clone();
    let rendered = tokio::task::spawn_blocking(move || {
        phylopic_raster::rasterise_silhouette(&svg, &owned_treatment, bucket)
    })
    .await
    .map_err(|error| error.to_string())
    .and_then(|inner| inner);
    match rendered {
        Ok(png) => {
            state.phylopic_cache.write().await.insert_raster(
                taxon_id.to_string(),
                bucket,
                variant,
                png.clone(),
            );
            png_bytes(png)
        }
        Err(error) => error_json(format!("rasterise failed for taxon_id {taxon_id}: {error}")),
    }
}

/// Respond with PNG bytes.
fn png_bytes(png: Vec<u8>) -> Response {
    ([(header::CONTENT_TYPE, "image/png")], png).into_response()
}

/// Respond with a JSON error in the usual `PhylopicResponse` shape.
fn error_json(message: impl Into<String>) -> Response {
    Json(PhylopicResponse {
        status: ApiStatus::error(message),
        phylopic: None,
    })
    .into_response()
}

// ── POST /api/v3/phylopic/batch ───────────────────────────────────────────────

#[utoipa::path(
    post,
    path = "/api/v3/phylopic/batch",
    tag = "External",
    summary = "Resolve PhyloPic silhouettes for up to 200 taxa",
    description = "Fetches PhyloPic silhouette image records for up to 200 NCBI taxon IDs in a single POST. Results are returned as a map keyed by taxon ID.",
    request_body = PhylopicBatchRequest,
    responses(
        (status = 200, description = "Per-taxon PhyloPic results", body = PhylopicBatchResponse)
    )
)]
pub async fn post_phylopic_batch(
    Extension(state): Extension<Arc<AppState>>,
    Json(body): Json<PhylopicBatchRequest>,
) -> Json<PhylopicBatchResponse> {
    if body.taxon_ids.is_empty() {
        return Json(PhylopicBatchResponse {
            status: ApiStatus::error("taxon_ids must not be empty"),
            results: HashMap::new(),
        });
    }
    if body.taxon_ids.len() > 200 {
        return Json(PhylopicBatchResponse {
            status: ApiStatus::error("taxon_ids must contain at most 200 entries"),
            results: HashMap::new(),
        });
    }

    let filter = LicenceFilter::new(body.license.as_deref(), body.public_domain);
    let mut results: HashMap<String, PhylopicResponse> = HashMap::new();
    for id in &body.taxon_ids {
        let result = resolve_taxon(&state, id, &body.taxonomy).await;
        results.insert(id.clone(), phylopic_response(result, &filter));
    }

    Json(PhylopicBatchResponse {
        status: ApiStatus::ok(),
        results,
    })
}

// ── Shared resolution ─────────────────────────────────────────────────────────

/// Return a taxon's record from the cache, or resolve it from PhyloPic and cache it.
async fn resolve_taxon(
    state: &AppState,
    taxon_id: &str,
    taxonomy: &str,
) -> Result<PhylopicRecord, String> {
    match lookup_taxon_image(state, taxon_id, taxonomy).await? {
        Some(record) => Ok(record),
        None => Err(format!("no image found for taxon_id {taxon_id}")),
    }
}

/// Look up a taxon's image, using the cache first.
///
/// `Ok(None)` means PhyloPic has no image for the taxon. That answer is cached, so the taxon is
/// not queried again until the PhyloPic build changes. `Err` means the lookup itself failed and
/// nothing was cached.
pub(crate) async fn lookup_taxon_image(
    state: &AppState,
    taxon_id: &str,
    taxonomy: &str,
) -> Result<Option<PhylopicRecord>, String> {
    if let Some(record) = state.phylopic_cache.read().await.get(taxon_id) {
        return Ok(Some(record.clone()));
    }
    if state.phylopic_cache.read().await.is_miss(taxon_id) {
        return Ok(None);
    }

    let build = state.phylopic_cache.read().await.current_build;
    let fetch_started = std::time::Instant::now();
    let info = fetch_taxon_info(state, taxon_id, taxonomy).await?;
    let fetch_ms = fetch_started.elapsed().as_millis() as u64;
    let resolve_started = std::time::Instant::now();
    let resolved = phylopic_client::resolve(&state.client, &info, build).await;
    tracing::debug!(
        taxon_id,
        fetch_ms,
        resolve_ms = resolve_started.elapsed().as_millis() as u64,
        "PhyloPic taxon lookup timings"
    );
    match resolved {
        Ok(mut record) => {
            record.image_name = info.scientific_name.clone();
            state
                .phylopic_cache
                .write()
                .await
                .insert(taxon_id.to_string(), record.clone());
            Ok(Some(record))
        }
        Err(phylopic_client::PhylopicError::NotFound) => {
            state
                .phylopic_cache
                .write()
                .await
                .record_miss(taxon_id.to_string());
            Ok(None)
        }
        Err(e) => Err(e.to_string()),
    }
}

/// Convert a resolved record into a response, rejecting it when the licence filter excludes it.
fn phylopic_response(
    result: Result<PhylopicRecord, String>,
    filter: &LicenceFilter,
) -> PhylopicResponse {
    match result {
        Ok(record) if filter.accepts(&record) => PhylopicResponse {
            status: ApiStatus::ok(),
            phylopic: Some(record),
        },
        Ok(record) => PhylopicResponse {
            status: ApiStatus::error(format!(
                "no image matching licence filter for taxon_id {}",
                record.taxon_id
            )),
            phylopic: None,
        },
        Err(msg) => PhylopicResponse {
            status: ApiStatus::error(msg),
            phylopic: None,
        },
    }
}

// ── ES taxon info fetch ───────────────────────────────────────────────────────

/// Fetch lineage and name data for a taxon from Elasticsearch.
///
/// Queries the taxon index for the given `taxon_id` and extracts the fields
/// needed by the PhyloPic resolution pipeline.
async fn fetch_taxon_info(
    state: &AppState,
    taxon_id: &str,
    _taxonomy: &str,
) -> Result<TaxonInfo, String> {
    let idx = index_name::resolve_index_str("taxon", state);
    let doc_id = format!("taxon-{taxon_id}");

    let sources =
        fetch_records::fetch_records_by_id(&state.client, &state.es_base, &idx, &[doc_id.as_str()])
            .await
            .map_err(|e| format!("ES returned {e} for taxon_id {taxon_id}"))?;

    let source = sources
        .into_iter()
        .next()
        .ok_or_else(|| format!("taxon_id {taxon_id} not found in index {idx}"))?;

    let scientific_name = source["scientific_name"]
        .as_str()
        .unwrap_or(taxon_id)
        .to_string();

    let rank = source["taxon_rank"]
        .as_str()
        .unwrap_or("species")
        .to_string();

    let taxon_names: Vec<TaxonName> = source["taxon_names"]
        .as_array()
        .map(|arr| {
            arr.iter()
                .filter_map(|v| {
                    v["name"].as_str().map(|s| TaxonName {
                        name: s.to_string(),
                    })
                })
                .collect()
        })
        .unwrap_or_default();

    let lineage_ids: Vec<String> = source["lineage"]
        .as_array()
        .map(|arr| {
            arr.iter()
                .filter_map(|v| v["taxon_id"].as_u64().map(|id| id.to_string()))
                .collect()
        })
        .unwrap_or_default();

    let lineage_ranks: HashMap<String, String> = source["lineage"]
        .as_array()
        .map(|arr| {
            arr.iter()
                .filter_map(|v| {
                    let id = v["taxon_id"].as_u64()?.to_string();
                    Some((id, v["taxon_rank"].as_str()?.to_string()))
                })
                .collect()
        })
        .unwrap_or_default();

    let gbif_lineage_keys: Vec<String> = source["lineage"]
        .as_array()
        .map(|arr| {
            arr.iter()
                .filter_map(|v| {
                    v["gbif_id"]
                        .as_u64()
                        .or_else(|| v["gbif_id"].as_str().and_then(|s| s.parse().ok()))
                        .map(|id| id.to_string())
                })
                .collect()
        })
        .unwrap_or_default();

    Ok(TaxonInfo {
        taxon_id: taxon_id.to_string(),
        scientific_name,
        rank,
        taxon_names,
        lineage_ids,
        lineage_ranks,
        gbif_lineage_keys,
    })
}

#[cfg(test)]
mod tests {
    use super::deserialize_flag;
    use serde::de::{value::Error, IntoDeserializer};

    fn parse_flag(raw: &str) -> Result<bool, Error> {
        deserialize_flag(raw.into_deserializer())
    }

    #[test]
    fn bare_flag_counts_as_true() {
        assert!(parse_flag("").expect("bare flag"));
        assert!(parse_flag("true").expect("true"));
        assert!(!parse_flag("false").expect("false"));
        assert!(parse_flag("maybe").is_err());
    }
}
