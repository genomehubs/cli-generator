//! Attaches PhyloPic silhouettes to a tree `PlotSpec` before it is returned.
//!
//! The core planner in `genomehubs_query` decides which nodes to look up, so only those lookups
//! reach PhyloPic. Each image it accepts is stored on its node in the spec.

use std::collections::HashMap;

use futures_util::future::join_all;
use genomehubs_query::report::tree_phylopic::{set_node_image, PhylopicImage, PhylopicSlotPlan};
use genomehubs_query::report::{tree_phylopic_needs_markup, tree_phylopic_plan};
use serde_json::Value;

use crate::phylopic_client::PhylopicRecord;
use crate::routes::phylopic::lookup_taxon_image;
use crate::AppState;

/// How many upcoming candidates are fetched alongside the planner's next probe.
const PREFETCH_WINDOW: usize = 8;

/// Attach PhyloPic images to the nodes of a tree spec that has a `phylopic` track.
///
/// Does nothing when the spec has no `phylopic` track. A failed lookup is logged and counted as
/// no image, so one bad taxon does not fail the whole report. When the track needs markup (it recolours
/// tips, or turns images on a radial style), each image must have a readable SVG, and an image without one is skipped. The markup is not stored on the
/// spec; the renderer fetches it from each image's URL. Returns `Err` only when the track
/// options are invalid.
///
/// Lookups run ahead of the planner in concurrent batches. The planner still decides from each
/// result in order, so the chosen images match a sequential run.
pub async fn attach_tree_phylopics(state: &AppState, spec: &mut Value) -> Result<(), String> {
    let Some(mut plan) = tree_phylopic_plan(spec)? else {
        return Ok(());
    };
    let needs_markup = tree_phylopic_needs_markup(spec);
    let mut looked_up: HashMap<String, Option<PhylopicImage>> = HashMap::new();
    while let Some(taxon_id) = plan.next_probe() {
        if !looked_up.contains_key(&taxon_id) {
            prefetch(state, &plan, spec, &taxon_id, needs_markup, &mut looked_up).await;
        }
        let image = looked_up.get(&taxon_id).cloned().flatten();
        plan.record(image.is_some());
        if let Some(image) = image {
            set_node_image(spec, &taxon_id, &image);
        }
    }
    Ok(())
}

/// The taxa to try, in order, for the candidate `taxon_id`: itself, then its representatives.
fn probe_chain(spec: &Value, taxon_id: &str) -> Vec<String> {
    let mut chain = vec![taxon_id.to_string()];
    let representatives = spec
        .pointer("/data/treeNodes")
        .and_then(|nodes| nodes.get(taxon_id))
        .and_then(|node| node.get("representatives"))
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Value::as_str);
    chain.extend(representatives.map(str::to_string));
    chain
}

/// Look up `next` and the planner's upcoming candidates concurrently, storing each result in `looked_up`.
///
/// Candidates already in `looked_up` are not fetched again.
async fn prefetch(
    state: &AppState,
    plan: &PhylopicSlotPlan,
    spec: &Value,
    next: &str,
    needs_markup: bool,
    looked_up: &mut HashMap<String, Option<PhylopicImage>>,
) {
    let mut wanted = vec![next.to_string()];
    wanted.extend(plan.lookahead(PREFETCH_WINDOW));
    wanted.retain(|taxon_id| !looked_up.contains_key(taxon_id));
    let batch_size = wanted.len();
    let started = std::time::Instant::now();
    let lookups = wanted.into_iter().map(|taxon_id| async move {
        let chain = probe_chain(spec, &taxon_id);
        let image = probe_chain_image(state, &chain, needs_markup).await;
        (taxon_id, image)
    });
    for (taxon_id, image) in join_all(lookups).await {
        looked_up.insert(taxon_id, image);
    }
    tracing::debug!(
        batch_size,
        elapsed_ms = started.elapsed().as_millis() as u64,
        "PhyloPic prefetch batch finished"
    );
}

/// The first image found along `chain`, trying each taxon in turn.
async fn probe_chain_image(
    state: &AppState,
    chain: &[String],
    needs_markup: bool,
) -> Option<PhylopicImage> {
    for taxon_id in chain {
        if let Some(image) = probe_image(state, taxon_id, needs_markup).await {
            return Some(image);
        }
    }
    None
}

/// Look up the image for one taxon, returning `None` when there is none or the lookup failed.
///
/// When `needs_markup` is set, the image is kept only if its SVG can be read, since a recoloured or turned image is redrawn from it.
/// The markup itself is not stored: the renderer fetches it from `url` when it draws the tree.
async fn probe_image(
    state: &AppState,
    taxon_id: &str,
    needs_markup: bool,
) -> Option<PhylopicImage> {
    let image = match lookup_taxon_image(state, taxon_id, &state.default_taxonomy).await {
        Ok(record) => record.as_ref().map(image_from_record)?,
        Err(error) => {
            tracing::warn!(taxon_id, error = %error, "PhyloPic lookup failed; skipping taxon");
            return None;
        }
    };
    if needs_markup {
        fetch_svg_markup(state, &image.url).await?;
    }
    Some(image)
}

/// Download the SVG markup behind `url`, or `None` when it is not an SVG or cannot be read.
async fn fetch_svg_markup(state: &AppState, url: &str) -> Option<String> {
    if !is_svg_url(url) {
        tracing::warn!(url, "PhyloPic image is not an SVG; skipping taxon");
        return None;
    }
    match download_text(state, url).await {
        Ok(text) => Some(text),
        Err(error) => {
            tracing::warn!(url, error = %error, "PhyloPic SVG fetch failed; skipping taxon");
            None
        }
    }
}

/// Whether `url` names an SVG file, the only form a turned silhouette can be redrawn from.
fn is_svg_url(url: &str) -> bool {
    url.ends_with(".svg")
}

/// GET `url` and return its body as text, failing on an HTTP error status.
pub(crate) async fn download_text(state: &AppState, url: &str) -> reqwest::Result<String> {
    state
        .client
        .get(url)
        .send()
        .await?
        .error_for_status()?
        .text()
        .await
}

/// Convert a PhyloPic record into the image a tree node stores.
///
/// Prefers the SVG so the silhouette scales without blurring, and falls back to the raster.
/// The credit is the contributor's name when the record has one.
pub fn image_from_record(record: &PhylopicRecord) -> PhylopicImage {
    PhylopicImage {
        url: record
            .vector_url
            .clone()
            .unwrap_or_else(|| record.raster_url.clone()),
        ratio: f64::from(record.ratio),
        credit: record.contributor.clone(),
        licence: record.license.clone(),
        svg: None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::phylopic_client::PhylopicSource;

    fn record(vector_url: Option<&str>, contributor: Option<&str>) -> PhylopicRecord {
        PhylopicRecord {
            taxon_id: "9606".to_string(),
            raster_url: "https://images.phylopic.org/r.png".to_string(),
            vector_url: vector_url.map(str::to_string),
            ratio: 1.5,
            attribution: None,
            license: "CC0-1.0".to_string(),
            license_url: "https://creativecommons.org/publicdomain/zero/1.0/".to_string(),
            contributor: contributor.map(str::to_string),
            image_name: "Homo".to_string(),
            source_url: "https://www.phylopic.org/images/abc".to_string(),
            image_rank: "genus".to_string(),
            source: PhylopicSource::Primary,
            build: 538,
        }
    }

    #[test]
    fn image_prefers_vector_url_and_keeps_credit_and_licence() {
        let image = image_from_record(&record(
            Some("https://images.phylopic.org/v.svg"),
            Some("Jane Doe"),
        ));
        assert_eq!(image.url, "https://images.phylopic.org/v.svg");
        assert!((image.ratio - 1.5).abs() < 1e-6);
        assert_eq!(image.credit.as_deref(), Some("Jane Doe"));
        assert_eq!(image.licence, "CC0-1.0");
    }

    #[test]
    fn image_falls_back_to_raster_url_without_vector() {
        let image = image_from_record(&record(None, None));
        assert_eq!(image.url, "https://images.phylopic.org/r.png");
        assert_eq!(image.credit, None);
    }

    #[test]
    fn only_svg_urls_can_be_turned() {
        assert!(is_svg_url("https://images.phylopic.org/v.svg"));
        assert!(!is_svg_url("https://images.phylopic.org/r.png"));
    }

    #[test]
    fn probe_chain_tries_the_tip_then_its_representatives() {
        let spec = serde_json::json!({
            "data": {"treeNodes": {"clade": {"representatives": ["h1", "h2"]}}}
        });
        assert_eq!(probe_chain(&spec, "clade"), vec!["clade", "h1", "h2"]);
    }

    #[test]
    fn probe_chain_is_just_the_tip_without_representatives() {
        let spec = serde_json::json!({"data": {"treeNodes": {"leaf": {}}}});
        assert_eq!(probe_chain(&spec, "leaf"), vec!["leaf"]);
        assert_eq!(probe_chain(&spec, "missing"), vec!["missing"]);
    }
}
