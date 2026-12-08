//! PhyloPic silhouettes as a tip track for tree reports, listed under `tracks`.
//!
//! A `"phylopic"` track names a `rank`, the rank of the nodes that receive an image. An internal
//! rank such as `"genus"` on a species tree is allowed. `size_px` sets the edge of the square box
//! each image fits inside, and defaults to [`DEFAULT_PHYLOPIC_SIZE_PX`]. The track takes one band
//! of `size_px` beside the tips, and each image is centred in that band on its leaf edge. The
//! `credits` key chooses how contributors are shown: `"footer"` (default) draws them in a strip below
//! the tree, `"required"` draws only images whose licence asks for credit, `"legend"` writes them to
//! the `phylopicCredits` data for a legend the caller draws, and `"none"` omits them.
//!
//! With `"rotate": true` on a `"circ"`, `"radial"`, or `"ring"` tree, each image is turned so its top
//! points away from the centre, at a fixed size. Vega cannot turn an image, so the image's SVG markup
//! is redrawn turned. On other styles `rotate` has no effect and images stay upright.
//!
//! Only as many images as fit are wanted. [`ring_candidates`] lists the taxa of the rank with their
//! position along the outer ring, and [`PhylopicSlotPlan`] works out the slots: the ring holds
//! `extent / size_px` images, and each slot ideally sits at an even fraction of the ring. The plan
//! asks for one candidate at a time, nearest the ideal first, so dense trees do not query every tip.
//! The caller reports whether each probe found an image, and [`set_node_image`] stores the images
//! that were found on their nodes. [`add_phylopics`] then draws them, and their credits, below the tree.

use std::collections::{BTreeSet, HashMap, HashSet, VecDeque};

use percent_encoding::{utf8_percent_encode, AsciiSet, CONTROLS};
use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};

use super::tree_bars::ValueBand;
use super::tree_category::{append_to, field_color, insert_layer};
use super::tree_layout::TipAlignment;
use super::tree_rect::{layout_nodes_from_tree_nodes, spread_positions, topology};
use super::tree_theme::TreeTheme;
use super::tree_track::TrackInputs;

/// Edge length in pixels of the image box, when `size_px` is not configured.
pub const DEFAULT_PHYLOPIC_SIZE_PX: f64 = 16.0;
/// Key on a tree node that holds its [`PhylopicImage`].
const NODE_KEY: &str = "phylopic";
/// Vega data name prefix of image cells; the track's index is appended.
const DATA_IMAGES: &str = "phylopicImages";
/// Vega data name of the credit footer line.
const DATA_CREDITS: &str = "phylopicCredits";
/// Text before the list of contributors in the credit footer.
const CREDIT_PREFIX: &str = "Silhouettes via PhyloPic: ";
/// Distance in pixels of the credit footer from the left and bottom edges.
const CREDIT_INSET_PX: f64 = 4.0;
/// Font size in pixels of the credit footer before `text_scale` is applied.
const CREDIT_FONT_PX: f64 = 9.0;

/// Line spacing of wrapped credit text, as a multiple of its font size.
const CREDIT_LINE_SPACING: f64 = 1.25;

/// Estimated average glyph width of credit text, as a multiple of its font size.
const CREDIT_GLYPH_EM: f64 = 0.6;
/// Licence value used when PhyloPic gives no licence that maps to an SPDX identifier.
const UNKNOWN_LICENCE: &str = "unknown";
/// Licence that needs no credit line, as an SPDX identifier.
const PUBLIC_DOMAIN_LICENCE: &str = "CC0-1.0";

/// One `phylopic` track: the rank to illustrate, the size of each image box, and whether images turn.
#[derive(Debug, Clone, PartialEq)]
pub struct PhylopicTrack {
    /// Rank of the nodes that receive an image, such as `"genus"`.
    pub rank: String,
    /// Edge length in pixels of the square box each image fits inside.
    pub size_px: f64,
    /// Which contributors are credited, and where.
    pub credits: CreditMode,
    /// Whether each image turns with its tree, so its top points away from the centre. Radial styles only.
    pub rotate: bool,
    /// Hex color that recolours every image as a silhouette, used when its tip has no category color.
    pub color: Option<String>,
    /// Field of the category track named by `tip_color_by`, whose color recolours each tip's image.
    pub tip_color_by: Option<String>,
}

impl PhylopicTrack {
    /// Whether any image needs recolouring, so its SVG markup must be available to redraw it.
    pub fn recolours(&self) -> bool {
        self.color.is_some() || self.tip_color_by.is_some()
    }
}

/// Which credits a `phylopic` track shows, set by its `credits` key.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CreditMode {
    /// Every contributor is drawn in a strip below the tree. This is the default.
    Footer,
    /// Contributors are drawn below the tree only for images whose licence asks for credit.
    Required,
    /// Nothing is drawn. Every credit is written to the `phylopicCredits` data for a legend.
    Legend,
    /// No credit is drawn or written.
    Hidden,
}

impl CreditMode {
    /// Whether `image` is credited under this mode.
    fn includes(self, image: &PhylopicImage) -> bool {
        match self {
            Self::Footer | Self::Legend => true,
            Self::Required => image.licence != PUBLIC_DOMAIN_LICENCE,
            Self::Hidden => false,
        }
    }
}

/// A silhouette chosen for one tree node, with the credit needed to show it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PhylopicImage {
    /// URL of the silhouette image.
    pub url: String,
    /// Width divided by height of the silhouette.
    pub ratio: f64,
    /// Contributor credited under the image, when the record names one.
    pub credit: Option<String>,
    /// Licence the image is shared under, as an SPDX identifier such as `"CC0-1.0"`.
    pub licence: String,
    /// SVG markup of the silhouette, which a rotated track redraws turned. The API does not store it;
    /// [`fill_svg_markup`] sets it from `url` at render time, only when the track rotates.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub svg: Option<String>,
}

/// How leaves are spaced along the outer edge of a tree, which fixes where each candidate sits.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RingSpacing {
    /// Rectangular trees: leaves run evenly from the first row to the last.
    Linear,
    /// Circular and radial trees: leaves sit at the centre of equal arcs.
    Angular,
}

impl RingSpacing {
    /// Fraction in `0..=1` of the ring where the leaf at `row` of `leaf_count` sits.
    fn fraction(self, row: usize, leaf_count: usize) -> f64 {
        match self {
            Self::Linear if leaf_count > 1 => row as f64 / (leaf_count - 1) as f64,
            Self::Linear => 0.5,
            Self::Angular => (row as f64 + 0.5) / leaf_count as f64,
        }
    }
}

/// Read a `phylopic` track entry: a required `rank` and an optional positive `size_px`.
pub(super) fn parse_phylopic_track(entry: &Value) -> Result<PhylopicTrack, String> {
    if entry.get("palette").is_some() {
        return Err(
            "a phylopic track does not take a palette; set color, or use tip_color_by with a category track's palette".to_string(),
        );
    }
    let rank = entry
        .get("rank")
        .and_then(Value::as_str)
        .filter(|rank| !rank.is_empty())
        .ok_or("a phylopic track needs a \"rank\", such as \"genus\"")?;
    let size_px = match entry.get("size_px") {
        None | Some(Value::Null) => DEFAULT_PHYLOPIC_SIZE_PX,
        Some(value) => value
            .as_f64()
            .filter(|px| px.is_finite() && *px > 0.0)
            .ok_or_else(|| format!("phylopic size_px must be a positive number, got {value}"))?,
    };
    Ok(PhylopicTrack {
        rank: rank.to_string(),
        size_px,
        credits: parse_credit_mode(entry)?,
        rotate: parse_rotate(entry)?,
        color: parse_color(entry)?,
        tip_color_by: parse_tip_color_by(entry)?,
    })
}

/// Read the optional `color` key: a `#rgb` or `#rrggbb` color, stored in `#rrggbb`.
///
/// The legacy `silhouette_color` key is rejected rather than ignored, so an old config fails loudly.
fn parse_color(entry: &Value) -> Result<Option<String>, String> {
    if entry.get("silhouette_color").is_some() {
        return Err("phylopic silhouette_color has been renamed to color".to_string());
    }
    match entry.get("color") {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(color)) => normalise_hex_color(color).map(Some).ok_or_else(|| {
            format!("phylopic color must be a #rgb or #rrggbb hex color, got \"{color}\"")
        }),
        Some(other) => Err(format!(
            "phylopic color must be a hex color string, got {other}"
        )),
    }
}

/// Read the optional `tip_color_by` key: the id of a category track whose color recolours each tip's image.
fn parse_tip_color_by(entry: &Value) -> Result<Option<String>, String> {
    match entry.get("tip_color_by") {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(id)) if !id.is_empty() => Ok(Some(id.clone())),
        Some(other) => Err(format!(
            "phylopic tip_color_by must be the id of a category track, got {other}"
        )),
    }
}

/// Read the optional `rotate` key of a `phylopic` track: `true` turns images with the tree, `false` (default) keeps them upright.
fn parse_rotate(entry: &Value) -> Result<bool, String> {
    match entry.get("rotate") {
        None | Some(Value::Null) => Ok(false),
        Some(Value::Bool(rotate)) => Ok(*rotate),
        Some(other) => Err(format!(
            "phylopic rotate must be true or false, got {other}"
        )),
    }
}

/// Read the optional `credits` key of a `phylopic` track: `"footer"` (default), `"required"`, `"legend"` or `"none"`.
fn parse_credit_mode(entry: &Value) -> Result<CreditMode, String> {
    match entry.get("credits") {
        None | Some(Value::Null) => Ok(CreditMode::Footer),
        Some(Value::String(mode)) => match mode.as_str() {
            "footer" => Ok(CreditMode::Footer),
            "required" => Ok(CreditMode::Required),
            "legend" => Ok(CreditMode::Legend),
            "none" => Ok(CreditMode::Hidden),
            other => Err(format!(
                "phylopic credits must be \"footer\", \"required\", \"legend\" or \"none\", got \"{other}\""
            )),
        },
        Some(other) => Err(format!("phylopic credits must be a string, got {other}")),
    }
}

/// Every taxon of `rank` in `tree_nodes`, and every collapsed tip with representatives, with its fraction of the outer ring from `0` to `1`.
///
/// Fractions come from the same leaf spacing the layouts use, so they match where images are drawn.
/// Candidates are sorted by taxon id.
pub fn ring_candidates(
    tree_nodes: &Map<String, Value>,
    spacing: RingSpacing,
    rank: &str,
) -> Result<Vec<(String, f64)>, String> {
    let nodes = layout_nodes_from_tree_nodes(tree_nodes);
    let topo = topology(&nodes, TipAlignment::None)?;
    let fractions = spread_positions(&topo.order, &topo.children, |row, count| {
        spacing.fraction(row, count)
    });
    let mut candidates: Vec<(String, f64)> = fractions
        .into_iter()
        .filter(|(taxon_id, _)| is_phylopic_candidate(tree_nodes, taxon_id, rank))
        .map(|(taxon_id, fraction)| (taxon_id.to_string(), fraction))
        .collect();
    candidates.sort_by(|a, b| a.0.cmp(&b.0));
    Ok(candidates)
}

/// Whether the node `taxon_id` can carry a PhyloPic: it has the rank, or it is a collapsed tip with representatives to try.
fn is_phylopic_candidate(tree_nodes: &Map<String, Value>, taxon_id: &str, rank: &str) -> bool {
    node_has_rank(tree_nodes, taxon_id, rank) || has_representatives(tree_nodes, taxon_id)
}

/// Whether the node `taxon_id` lists representative taxa to try for a PhyloPic.
fn has_representatives(tree_nodes: &Map<String, Value>, taxon_id: &str) -> bool {
    tree_nodes
        .get(taxon_id)
        .and_then(|node| node.get("representatives"))
        .and_then(Value::as_array)
        .is_some_and(|taxa| !taxa.is_empty())
}

/// Whether the node `taxon_id` in `tree_nodes` has the rank `rank`.
fn node_has_rank(tree_nodes: &Map<String, Value>, taxon_id: &str, rank: &str) -> bool {
    tree_nodes
        .get(taxon_id)
        .and_then(|node| node.get("taxon_rank"))
        .and_then(Value::as_str)
        == Some(rank)
}

/// Plans which candidates receive an image, probing as few as possible.
///
/// The ring of `extent_px` pixels holds `extent_px / size_px` images, so the plan has that many
/// slots, capped at the number of candidates. Slot `k` ideally sits at `(k + 0.5) / slots`. For each
/// slot, candidates are probed nearest that ideal first. A candidate that finds no image is never
/// probed again. A candidate closer than one image width to a chosen one is skipped. A slot whose
/// candidates run out stays empty.
///
/// Drive the plan with [`PhylopicSlotPlan::next_probe`] and [`PhylopicSlotPlan::record`] until
/// `next_probe` returns `None`.
#[derive(Debug)]
pub struct PhylopicSlotPlan {
    /// Candidate taxon ids with their ring fractions.
    candidates: Vec<(String, f64)>,
    /// Number of images the ring can hold, capped at the candidate count.
    slot_count: usize,
    /// Smallest ring fraction between two chosen images that keeps them from overlapping.
    min_gap: f64,
    /// Whether the ring closes on itself, so the first and last fractions are neighbours.
    wraps: bool,
    /// Index of the slot being filled.
    slot: usize,
    /// Candidate indices still to try for the current slot, nearest first.
    queue: Option<VecDeque<usize>>,
    /// Candidate index probed but not yet recorded.
    pending: Option<usize>,
    /// Candidate indices that were probed and found no image.
    missing: HashSet<usize>,
    /// Candidate indices that were chosen, in slot order.
    chosen: Vec<usize>,
}

impl PhylopicSlotPlan {
    /// Plan images for `candidates` on a ring of `extent_px` pixels, for images `size_px` wide.
    pub fn new(candidates: Vec<(String, f64)>, extent_px: f64, size_px: f64) -> Self {
        let fits = extent_px.is_finite() && size_px.is_finite() && extent_px > 0.0 && size_px > 0.0;
        let slot_count = if fits {
            ((extent_px / size_px).floor() as usize).min(candidates.len())
        } else {
            0
        };
        let min_gap = if fits { size_px / extent_px } else { 0.0 };
        Self {
            candidates,
            slot_count,
            min_gap,
            wraps: false,
            slot: 0,
            queue: None,
            pending: None,
            missing: HashSet::new(),
            chosen: Vec::new(),
        }
    }

    /// Number of images the ring can hold, capped at the candidate count.
    pub fn slot_count(&self) -> usize {
        self.slot_count
    }

    /// Treat the ring as closed, as a full circle is, so distances wrap past `1.0`.
    pub fn wrap_around(mut self) -> Self {
        self.wraps = true;
        self
    }

    /// The next taxon id to look up, or `None` when every slot is filled or has no candidates left.
    ///
    /// Returns the same taxon again until [`PhylopicSlotPlan::record`] is called for it.
    pub fn next_probe(&mut self) -> Option<String> {
        if let Some(index) = self.pending {
            return Some(self.candidates[index].0.clone());
        }
        while let Some(index) = self.next_candidate() {
            if self.is_blocked(index) {
                continue;
            }
            self.pending = Some(index);
            return Some(self.candidates[index].0.clone());
        }
        None
    }

    /// Taxon ids the plan is likely to probe soon, nearest need first, for fetching ahead of time.
    ///
    /// Takes up to `count` candidates from the current slot, then the best candidate of each of the
    /// next `count` slots. Missing, blocked, and pending candidates are skipped. Fetching these early
    /// never changes which images are chosen, because the plan still decides from recorded results.
    pub fn lookahead(&self, count: usize) -> Vec<String> {
        let mut seen: HashSet<usize> = HashSet::new();
        let mut ids = Vec::new();
        let last_slot = self.slot_count.min(self.slot + count);
        for slot in self.slot..last_slot {
            let take = if slot == self.slot { count } else { 1 };
            let heads = self
                .ranked_for_slot_at(slot)
                .into_iter()
                .filter(|&index| Some(index) != self.pending && !self.is_blocked(index))
                .filter(|&index| seen.insert(index))
                .take(take);
            ids.extend(heads.map(|index| self.candidates[index].0.clone()));
        }
        ids
    }

    /// Record whether the taxon from the last [`PhylopicSlotPlan::next_probe`] has an image.
    ///
    /// A found image fills the current slot. A missing image is remembered so the taxon is not probed again.
    pub fn record(&mut self, found: bool) {
        let Some(index) = self.pending.take() else {
            return;
        };
        if found {
            self.chosen.push(index);
            self.advance();
        } else {
            self.missing.insert(index);
        }
    }

    /// Taxon ids that were chosen, in ring order of their slots.
    pub fn chosen(&self) -> Vec<&str> {
        self.chosen
            .iter()
            .map(|&index| self.candidates[index].0.as_str())
            .collect()
    }

    /// The next candidate index for the current slot, moving to later slots as each one runs out.
    fn next_candidate(&mut self) -> Option<usize> {
        loop {
            if self.slot >= self.slot_count {
                return None;
            }
            if self.queue.is_none() {
                self.queue = Some(self.ranked_for_slot());
            }
            if let Some(index) = self.queue.as_mut().and_then(VecDeque::pop_front) {
                return Some(index);
            }
            self.advance();
        }
    }

    /// Candidate indices sorted by distance from the current slot's ideal fraction, nearest first.
    fn ranked_for_slot(&self) -> VecDeque<usize> {
        self.ranked_for_slot_at(self.slot)
    }

    /// Candidate indices sorted by distance from the ideal fraction of `slot`, nearest first.
    fn ranked_for_slot_at(&self, slot: usize) -> VecDeque<usize> {
        let ideal = (slot as f64 + 0.5) / self.slot_count as f64;
        let mut order: Vec<usize> = (0..self.candidates.len()).collect();
        order.sort_by(|&a, &b| {
            let distance_a = self.ring_distance(self.candidates[a].1, ideal);
            let distance_b = self.ring_distance(self.candidates[b].1, ideal);
            distance_a.total_cmp(&distance_b)
        });
        order.into()
    }

    /// Whether `index` is ruled out: it was missing, or it sits too close to a chosen image.
    fn is_blocked(&self, index: usize) -> bool {
        if self.missing.contains(&index) {
            return true;
        }
        let fraction = self.candidates[index].1;
        self.chosen
            .iter()
            .any(|&other| self.ring_distance(self.candidates[other].1, fraction) < self.min_gap)
    }

    /// Distance between two ring fractions, going the short way round when the ring wraps.
    fn ring_distance(&self, a: f64, b: f64) -> f64 {
        let direct = (a - b).abs();
        if self.wraps {
            direct.min(1.0 - direct)
        } else {
            direct
        }
    }

    /// Move on to the next slot and drop the queue for the current one.
    fn advance(&mut self) {
        self.slot += 1;
        self.queue = None;
    }
}

/// Store `image` on the tree node `taxon_id` of a tree spec, where [`add_phylopics`] reads it.
///
/// Returns `false` when the spec has no node for `taxon_id`.
pub fn set_node_image(spec: &mut Value, taxon_id: &str, image: &PhylopicImage) -> bool {
    let Some(node) = spec
        .pointer_mut("/data/treeNodes")
        .and_then(Value::as_object_mut)
        .and_then(|nodes| nodes.get_mut(taxon_id))
        .and_then(Value::as_object_mut)
    else {
        return false;
    };
    let Ok(value) = serde_json::to_value(image) else {
        return false;
    };
    node.insert(NODE_KEY.to_string(), value);
    true
}

/// Fill in each tree node's SVG markup from its image URL, so a rotating track can redraw it turned.
///
/// `fetch` is called once per distinct URL. A node whose URL `fetch` cannot supply keeps no markup,
/// and [`add_phylopics`] draws it upright.
pub fn fill_svg_markup(spec: &mut Value, mut fetch: impl FnMut(&str) -> Option<String>) {
    let Some(nodes) = spec
        .pointer_mut("/data/treeNodes")
        .and_then(Value::as_object_mut)
    else {
        return;
    };
    let mut fetched: HashMap<String, Option<String>> = HashMap::new();
    for node in nodes.values_mut() {
        let Some(image) = node.get_mut(NODE_KEY).and_then(Value::as_object_mut) else {
            continue;
        };
        let Some(url) = image.get("url").and_then(Value::as_str).map(str::to_owned) else {
            continue;
        };
        let markup = fetched.entry(url.clone()).or_insert_with(|| fetch(&url));
        if let Some(markup) = markup {
            image.insert("svg".to_string(), Value::String(markup.clone()));
        }
    }
}

/// The image stored on the tree node `taxon_id`, if any.
fn node_image(tree_nodes: &Map<String, Value>, taxon_id: &str) -> Option<PhylopicImage> {
    let stored = tree_nodes.get(taxon_id)?.get(NODE_KEY)?;
    serde_json::from_value(stored.clone()).ok()
}

/// Width and height of an image in a box `size_px` on its longer side, keeping the aspect ratio.
///
/// A ratio that is not finite or not positive is treated as square.
pub(super) fn fit_box(size_px: f64, ratio: f64) -> (f64, f64) {
    let ratio = if ratio.is_finite() && ratio > 0.0 {
        ratio
    } else {
        1.0
    };
    if ratio >= 1.0 {
        (size_px, size_px / ratio)
    } else {
        (size_px * ratio, size_px)
    }
}

/// Add the images stored on tree nodes to `spec`, and their credits as the track's mode says.
///
/// Each image sits on the leaf edge at its node's fraction of the leaf span, so it lands on the tips
/// in every tree style. It is centred in `band` and fits a `track.size_px` box. Nothing is added when
/// no candidate carries an image. `index` keeps the Vega names unique.
pub(super) fn add_phylopics(
    spec: &mut Value,
    inputs: &TrackInputs,
    band: ValueBand,
    track: &PhylopicTrack,
    index: usize,
) {
    let spacing = if band.is_radial() {
        RingSpacing::Angular
    } else {
        RingSpacing::Linear
    };
    // Topology errors surface when the tree layout runs, before tracks are added.
    let Ok(candidates) = ring_candidates(inputs.tree_nodes, spacing, &track.rank) else {
        return;
    };
    let placed: Vec<(PhylopicImage, (f64, f64), Option<String>)> = candidates
        .iter()
        .filter_map(|(taxon_id, fraction)| {
            let image = node_image(inputs.tree_nodes, taxon_id)?;
            let colour = tip_colour(inputs.tree_nodes, taxon_id, track);
            Some((image, band.tip_at_fraction(*fraction), colour))
        })
        .collect();
    if placed.is_empty() {
        return;
    }
    let rows: Vec<Value> = placed
        .iter()
        .map(|(image, tip, colour)| {
            image_row(
                band,
                track,
                image,
                *tip,
                colour.as_deref(),
                &inputs.options.theme,
            )
        })
        .collect();
    let data_name = format!("{DATA_IMAGES}{index}");
    insert_layer(spec, &data_name, rows, image_mark(&data_name), usize::MAX);
    let images: Vec<&PhylopicImage> = placed.iter().map(|(image, _, _)| image).collect();
    let credit_px = CREDIT_FONT_PX * inputs.options.text_ratio();
    add_credits(
        spec,
        &images,
        track.credits,
        credit_px,
        &inputs.options.theme.credit,
    );
}

/// Show the credits of `images` as `mode` says: a strip below the tree, or legend rows in data.
fn add_credits(
    spec: &mut Value,
    images: &[&PhylopicImage],
    mode: CreditMode,
    credit_px: f64,
    color: &str,
) {
    let lines: BTreeSet<String> = images
        .iter()
        .filter(|image| mode.includes(image))
        .map(|image| credit_line(image))
        .collect();
    if lines.is_empty() {
        return;
    }
    match mode {
        CreditMode::Footer | CreditMode::Required => add_footer(spec, &lines, credit_px, color),
        CreditMode::Legend => add_legend(spec, &lines),
        CreditMode::Hidden => {}
    }
}

/// Grow the canvas by a strip below the tree, and draw the credit `lines` in it.
///
/// The tree keeps its place at the top, so the strip never overlaps the tips or their labels.
/// The credits wrap to the canvas width, and each wrapped row is drawn in the strip.
fn add_footer(spec: &mut Value, lines: &BTreeSet<String>, credit_px: f64, color: &str) {
    let Some(tree_height) = spec.get("height").and_then(Value::as_f64) else {
        return;
    };
    let width_px = spec.get("width").and_then(Value::as_f64);
    let text = format!(
        "{CREDIT_PREFIX}{}",
        lines
            .iter()
            .map(String::as_str)
            .collect::<Vec<_>>()
            .join("; ")
    );
    let line_px = credit_px * CREDIT_LINE_SPACING;
    let rows = wrap_credit_text(&text, width_px, credit_px);
    spec["height"] = json!(tree_height + rows.len() as f64 * line_px + 2.0 * CREDIT_INSET_PX);
    let footer: Vec<Value> = rows
        .into_iter()
        .enumerate()
        .map(|(row, line)| {
            json!({
                "x": CREDIT_INSET_PX,
                "y": tree_height + CREDIT_INSET_PX + row as f64 * line_px,
                "text": line
            })
        })
        .collect();
    insert_layer(
        spec,
        DATA_CREDITS,
        footer,
        credit_mark(credit_px, color),
        usize::MAX,
    );
}

/// Largest number of glyphs that fit on one credit line of `width_px`, estimated from an average glyph width.
///
/// Returns `None` when there is no width to fit.
fn credit_max_glyphs(width_px: Option<f64>, font_px: f64) -> Option<usize> {
    let width = width_px?;
    let usable_px = (width - 2.0 * CREDIT_INSET_PX).max(font_px);
    Some((usable_px / (font_px * CREDIT_GLYPH_EM)).floor().max(1.0) as usize)
}

/// Split `text` into lines no wider than `width_px`, estimated from an average glyph width, breaking at spaces.
///
/// Without a width the text stays on one line. A word longer than a line is kept whole.
fn wrap_credit_text(text: &str, width_px: Option<f64>, font_px: f64) -> Vec<String> {
    let Some(max_glyphs) = credit_max_glyphs(width_px, font_px) else {
        return vec![text.to_string()];
    };
    let mut lines: Vec<String> = Vec::new();
    let mut current = String::new();
    for word in text.split_whitespace() {
        let current_glyphs = current.chars().count();
        let needed_glyphs = if current.is_empty() {
            word.chars().count()
        } else {
            current_glyphs + 1 + word.chars().count()
        };
        if !current.is_empty() && needed_glyphs > max_glyphs {
            lines.push(std::mem::take(&mut current));
        }
        if !current.is_empty() {
            current.push(' ');
        }
        current.push_str(word);
    }
    lines.push(current);
    lines
}

/// Write the credit `lines` as rows of the `phylopicCredits` data, for a legend the caller draws.
fn add_legend(spec: &mut Value, lines: &BTreeSet<String>) {
    let rows: Vec<Value> = lines.iter().map(|line| json!({"text": line})).collect();
    append_to(spec, "data", json!({"name": DATA_CREDITS, "values": rows}));
}

/// One credit entry: the contributor and licence, or `"unknown contributor"` when none is named.
/// The licence is left out when PhyloPic gave none that maps to an SPDX identifier.
fn credit_line(image: &PhylopicImage) -> String {
    let credit = image.credit.as_deref().unwrap_or("unknown contributor");
    if image.licence == UNKNOWN_LICENCE {
        return credit.to_string();
    }
    format!("{credit} ({})", image.licence)
}

/// Rotation in degrees of an image centred on `tip`, so that its top points away from the centre.
///
/// Vega turns clockwise from the positive x axis, and an upright image points along
/// [`UPRIGHT_DEGREES`], so the image turns by its outward angle less that value. Straight bands give `0`.
fn image_rotation(band: ValueBand, tip: (f64, f64)) -> f64 {
    match band.radial_degrees(tip) {
        Some(outward) => (outward - UPRIGHT_DEGREES).rem_euclid(360.0),
        None => 0.0,
    }
}

/// Vega angle in degrees at which an upright image points, which is straight up the screen.
const UPRIGHT_DEGREES: f64 = -90.0;

/// The colour of the silhouette drawn for `taxon_id`: its category colour, else `color`.
///
/// `None` when the tip has no colour, so its image keeps the source markup.
fn tip_colour(
    tree_nodes: &Map<String, Value>,
    taxon_id: &str,
    track: &PhylopicTrack,
) -> Option<String> {
    let category = track
        .tip_color_by
        .as_deref()
        .and_then(|field| field_color(tree_nodes, taxon_id, field))
        .and_then(normalise_hex_color);
    category.or_else(|| track.color.clone())
}

/// Row for one image centred on `tip`. A turned or coloured image is a square box holding its redrawn markup.
fn image_row(
    band: ValueBand,
    track: &PhylopicTrack,
    image: &PhylopicImage,
    tip: (f64, f64),
    colour: Option<&str>,
    theme: &TreeTheme,
) -> Value {
    let (x, y) = band.point_at(tip, band.band_px / 2.0);
    if let Some(url) = redrawn_url(band, tip, track, image, colour, theme) {
        return json!({"x": x, "y": y, "width": track.size_px, "height": track.size_px, "url": url});
    }
    let (width, height) = fit_box(track.size_px, image.ratio);
    json!({"x": x, "y": y, "width": width, "height": height, "url": image.url})
}

/// Data URI of `image` redrawn for its tip: recoloured as a silhouette in `colour`, and turned to face the
/// centre when the track rotates on a radial band.
///
/// Vega cannot recolour or turn an image, so the stored SVG is redrawn. Without a colour, straight bands
/// keep the image upright at its own URL. Missing markup or a `viewBox` also keep it upright.
fn redrawn_url(
    band: ValueBand,
    tip: (f64, f64),
    track: &PhylopicTrack,
    image: &PhylopicImage,
    colour: Option<&str>,
    theme: &TreeTheme,
) -> Option<String> {
    let rotating = track.rotate && band.is_radial();
    let svg = image.svg.as_deref()?;
    let degrees = if rotating {
        image_rotation(band, tip)
    } else {
        0.0
    };
    match colour {
        Some(colour) => {
            let recoloured = silhouette_svg(svg, colour, theme.invert_greyscale_paint)?;
            turned_data_uri(&recoloured, degrees, colour, &|paint: &str| {
                paint.to_string()
            })
        }
        None if rotating => rotated_svg_data_uri(svg, degrees, theme),
        None => None,
    }
}

/// Prefix of a data URI that holds SVG markup.
const SVG_DATA_URI_PREFIX: &str = "data:image/svg+xml;charset=utf-8,";
/// Characters percent-encoded in a data URI. Other ASCII and UTF-8 bytes pass through unchanged.
const SVG_DATA_URI_SET: &AsciiSet = &CONTROLS
    .add(b' ')
    .add(b'"')
    .add(b'#')
    .add(b'%')
    .add(b'<')
    .add(b'>')
    .add(b'[')
    .add(b']')
    .add(b'\\')
    .add(b'^')
    .add(b'`')
    .add(b'{')
    .add(b'|')
    .add(b'}');

/// Width and height from a `viewBox` value, or `None` unless both are positive.
fn view_box_size(view_box: &str) -> Option<(f64, f64)> {
    let mut numbers = view_box
        .split(|c: char| c.is_whitespace() || c == ',')
        .filter(|part| !part.is_empty())
        .skip(2);
    let width: f64 = numbers.next()?.parse().ok()?;
    let height: f64 = numbers.next()?.parse().ok()?;
    (width > 0.0 && height > 0.0).then_some((width, height))
}

/// Data URI of the SVG `svg` turned by `degrees` about the centre of its box, or `None` without a `viewBox`.
///
/// Theme paints are recoloured as a rotated silhouette, with `theme.silhouette` as the wrapper fill.
fn rotated_svg_data_uri(svg: &str, degrees: f64, theme: &TreeTheme) -> Option<String> {
    turned_data_uri(svg, degrees, &theme.silhouette, &|paint: &str| {
        recolor_paint(paint, theme)
    })
}

/// Data URI of the SVG `svg` turned by `degrees` about the centre of its box, or `None` without a `viewBox`.
///
/// The content is drawn at a fixed size, fitted to the box when upright, so it does not shrink as it turns.
/// `fill` is the wrapper fill that unpainted parts inherit. Each `fill` and `stroke` paint is passed through `recolor`.
fn turned_data_uri(
    svg: &str,
    degrees: f64,
    fill: &str,
    recolor: &dyn Fn(&str) -> String,
) -> Option<String> {
    let open = svg.find("<svg")?;
    let open_end = open + svg[open..].find('>')?;
    let view_box = attribute(&svg[open..=open_end], "viewBox")?;
    let (view_width, view_height) = view_box_size(view_box)?;
    let close = svg.rfind("</svg>")?;
    if close <= open_end {
        return None;
    }
    let content = paint_content(&svg[open_end + 1..close], recolor);
    let scale = 1.0 / view_width.max(view_height);
    let (width, height) = (view_width * scale, view_height * scale);
    let (x, y) = ((1.0 - width) / 2.0, (1.0 - height) / 2.0);
    let wrapped = format!(
        "<svg xmlns=\"http://www.w3.org/2000/svg\" xmlns:xlink=\"http://www.w3.org/1999/xlink\" viewBox=\"0 0 1 1\">\
         <g transform=\"rotate({degrees} 0.5 0.5)\" fill=\"{fill}\">\
         <svg x=\"{x}\" y=\"{y}\" width=\"{width}\" height=\"{height}\" viewBox=\"{view_box}\">{content}</svg>\
         </g></svg>"
    );
    Some(format!(
        "{SVG_DATA_URI_PREFIX}{}",
        utf8_percent_encode(&wrapped, SVG_DATA_URI_SET)
    ))
}

/// `content` with each `fill` and `stroke` paint, attribute or inline style, passed through `recolor`.
fn paint_content(content: &str, recolor: &dyn Fn(&str) -> String) -> String {
    let mut recolored = String::with_capacity(content.len());
    let mut copied_to = 0;
    while let Some(paint) = next_paint_value(content, copied_to) {
        recolored.push_str(&content[copied_to..paint.start]);
        recolored.push_str(&recolor_value(
            paint.name,
            &content[paint.start..paint.end],
            recolor,
        ));
        copied_to = paint.end;
    }
    recolored.push_str(&content[copied_to..]);
    recolored
}

/// A quoted `fill`, `stroke` or `style` attribute value; `start..end` excludes the quotes.
struct PaintValue {
    name: &'static str,
    start: usize,
    end: usize,
}

/// The first paint attribute at or after `from` in `content`.
fn next_paint_value(content: &str, from: usize) -> Option<PaintValue> {
    content[from..]
        .match_indices('=')
        .find_map(|(offset, _)| paint_value_at(content, from + offset))
}

/// The paint attribute whose `=` is at `equals`, if it is a whole attribute name.
fn paint_value_at(content: &str, equals: usize) -> Option<PaintValue> {
    let before = &content[..equals];
    let name = ["fill", "stroke", "style"]
        .into_iter()
        .find(|name| before.ends_with(*name))?;
    let before_name = &before[..before.len() - name.len()];
    if !before_name.ends_with(char::is_whitespace) {
        return None;
    }
    let quote = content[equals + 1..]
        .chars()
        .next()
        .filter(|c| *c == '"' || *c == '\'')?;
    let start = equals + 2;
    let end = start + content[start..].find(quote)?;
    Some(PaintValue { name, start, end })
}

/// `value` with its paint passed through `recolor`; `style` values are recolored declaration by declaration.
fn recolor_value(name: &str, value: &str, recolor: &dyn Fn(&str) -> String) -> String {
    if name == "style" {
        return recolor_style(value, recolor);
    }
    recolor(value)
}

/// `paint` with its color inverted when `theme` inverts greyscale and the color is greyscale; `none` and other colors are kept.
fn recolor_paint(paint: &str, theme: &TreeTheme) -> String {
    if !theme.invert_greyscale_paint {
        return paint.to_string();
    }
    invert_greyscale(paint.trim()).unwrap_or_else(|| paint.to_string())
}

/// The inverse of a greyscale `#rgb` or `#rrggbb` color, or `None` when the color is not greyscale hex.
///
/// Greyscale means the red, green and blue channels are equal. Inversion is `255 - channel`.
fn invert_greyscale(color: &str) -> Option<String> {
    let level = greyscale_level(color)?;
    Some(hex_string([255 - level; 3]))
}

/// The shared channel value of a greyscale `#rgb` or `#rrggbb` color, or `None` for other colors.
fn greyscale_level(color: &str) -> Option<u8> {
    match hex_channels(color)? {
        [red, green, blue] if red == green && green == blue => Some(red),
        _ => None,
    }
}

/// The `[red, green, blue]` channels of a `#rgb` or `#rrggbb` color, or `None` otherwise.
fn hex_channels(color: &str) -> Option<[u8; 3]> {
    let digits = color.strip_prefix('#')?;
    if !digits.is_ascii() {
        return None;
    }
    let channels: Vec<u8> = match digits.len() {
        3 => digits
            .chars()
            .map(|digit| u8::from_str_radix(&digit.to_string().repeat(2), 16).ok())
            .collect::<Option<_>>()?,
        6 => (0..6)
            .step_by(2)
            .map(|start| u8::from_str_radix(&digits[start..start + 2], 16).ok())
            .collect::<Option<_>>()?,
        _ => return None,
    };
    channels[..].try_into().ok()
}

/// `#rrggbb` for `[red, green, blue]`.
fn hex_string([red, green, blue]: [u8; 3]) -> String {
    format!("#{red:02x}{green:02x}{blue:02x}")
}

/// The `#rrggbb` form, in lowercase, of a `#rgb` or `#rrggbb` color, or `None` when it is not hex.
pub fn normalise_hex_color(color: &str) -> Option<String> {
    hex_channels(color).map(hex_string)
}

/// `svg` recoloured as a silhouette in `color` (`#rgb` or `#rrggbb`), with unpainted content filled in that color.
///
/// Solid greyscale paints take `color`. Lighter greys ramp from `color` towards a paper color: white or black,
/// whichever contrasts with `color`. With `invert`, greys ramp towards black instead. Other paints are kept.
/// `None` when `color` is not hex or `svg` has no root element.
pub fn silhouette_svg(svg: &str, color: &str, invert: bool) -> Option<String> {
    let ink = hex_channels(color)?;
    let end = ramp_end(ink, invert);
    let ramp = |paint: &str| greyscale_ramp_paint(paint, ink, end);
    let painted = paint_content(svg, &ramp);
    let open = painted.find("<svg")?;
    let open_end = open + painted[open..].find('>')?;
    let close = painted.rfind("</svg>")?;
    if close <= open_end {
        return None;
    }
    let default_fill = ramp_color(0, ink, end);
    Some(format!(
        "{}<g fill=\"{default_fill}\">{}</g>{}",
        &painted[..=open_end],
        &painted[open_end + 1..close],
        &painted[close..]
    ))
}

/// The colour that the lightest greys ramp towards: black when inverting, otherwise the paper colour for `ink`.
///
/// The paper colour is white on dark inks and black on light ones.
fn ramp_end(ink: [u8; 3], invert: bool) -> [u8; 3] {
    if invert {
        return [0; 3];
    }
    let [red, green, blue] = ink.map(f64::from);
    let luminance = 0.2126 * red + 0.7152 * green + 0.0722 * blue;
    if luminance > 127.5 {
        [0; 3]
    } else {
        [255; 3]
    }
}

/// `paint` with a greyscale color replaced by its ramp color; other paints are kept.
fn greyscale_ramp_paint(paint: &str, ink: [u8; 3], end: [u8; 3]) -> String {
    match greyscale_level(paint.trim()) {
        Some(level) => ramp_color(level, ink, end),
        None => paint.to_string(),
    }
}

/// The color for greyscale `level` on the ramp from `ink` (level 0) to `end` (level 255).
fn ramp_color(level: u8, ink: [u8; 3], end: [u8; 3]) -> String {
    let fraction = f64::from(level) / 255.0;
    let mix = |channel: usize| {
        let (from, to) = (f64::from(ink[channel]), f64::from(end[channel]));
        (from + (to - from) * fraction).round() as u8
    };
    hex_string([mix(0), mix(1), mix(2)])
}

/// The inline `style` declarations in `style` with each `fill` and `stroke` passed through `recolor`.
fn recolor_style(style: &str, recolor: &dyn Fn(&str) -> String) -> String {
    style
        .split(';')
        .map(|declaration| match declaration.split_once(':') {
            Some((property, value)) if matches!(property.trim(), "fill" | "stroke") => {
                format!("{}:{}", property.trim(), recolor(value))
            }
            _ => declaration.to_string(),
        })
        .collect::<Vec<_>>()
        .join(";")
}

/// Value of attribute `name` in the start tag `tag`, whichever quote mark it uses.
fn attribute<'a>(tag: &'a str, name: &str) -> Option<&'a str> {
    let after_name = tag.find(&format!("{name}="))? + name.len() + 1;
    let quoted = &tag[after_name..];
    let quote = quoted.chars().next().filter(|c| *c == '"' || *c == '\'')?;
    let value = &quoted[1..];
    Some(&value[..value.find(quote)?])
}

/// Vega mark that draws the images of `data_name`, centred on their positions.
fn image_mark(data_name: &str) -> Value {
    json!({
        "type": "image",
        "from": {"data": data_name},
        "encode": {"enter": {
            "x": {"field": "x"},
            "y": {"field": "y"},
            "width": {"field": "width"},
            "height": {"field": "height"},
            "url": {"field": "url"},
            "align": {"value": "center"},
            "baseline": {"value": "middle"}
        }}
    })
}

/// Vega mark that draws the credit footer rows.
fn credit_mark(font_px: f64, color: &str) -> Value {
    json!({
        "type": "text",
        "from": {"data": DATA_CREDITS},
        "encode": {"enter": {
            "x": {"field": "x"},
            "y": {"field": "y"},
            "text": {"field": "text"},
            "baseline": {"value": "top"},
            "fontSize": {"value": font_px},
            "fill": {"value": color}
        }}
    })
}

#[cfg(test)]
mod tests {
    use super::super::tree_bars::BandShape;
    use super::super::tree_layout::TreeRenderOptions;
    use super::*;

    #[test]
    fn credit_mark_fills_text_with_the_given_color() {
        let mark = credit_mark(9.0, "#abcdef");
        assert_eq!(mark["encode"]["enter"]["fill"]["value"], "#abcdef");
        assert!(mark["encode"]["enter"].get("lineBreak").is_none());
        assert!(mark["encode"]["enter"].get("limit").is_none());
    }

    #[test]
    fn add_footer_draws_every_wrapped_credit_row() {
        let mut spec = json!({"width": 300.0, "height": 100.0, "data": [], "marks": []});
        let lines: BTreeSet<String> = (0..20)
            .map(|n| format!("Contributor {n} (CC BY 4.0)"))
            .collect();
        add_footer(&mut spec, &lines, 9.0, "#000000");
        let rows = spec["data"]
            .as_array()
            .unwrap()
            .iter()
            .find(|set| set["name"] == DATA_CREDITS)
            .unwrap()["values"]
            .as_array()
            .unwrap()
            .clone();
        assert!(rows.len() > 1);
        let line_px = 9.0 * CREDIT_LINE_SPACING;
        for (row, value) in rows.iter().enumerate() {
            let expected_y = 100.0 + CREDIT_INSET_PX + row as f64 * line_px;
            assert!((value["y"].as_f64().unwrap() - expected_y).abs() < 1e-9);
        }
        let grown = 100.0 + rows.len() as f64 * line_px + 2.0 * CREDIT_INSET_PX;
        assert!((spec["height"].as_f64().unwrap() - grown).abs() < 1e-9);
    }

    #[test]
    fn wrap_credit_text_counts_the_rows_reserved_for_long_credits() {
        let text = format!(
            "Silhouettes via PhyloPic: {}",
            "Contributor Name (CC BY 4.0); ".repeat(20).trim_end()
        );
        assert_eq!(wrap_credit_text(&text, None, 9.0), vec![text.clone()]);
        assert_eq!(wrap_credit_text("short", Some(800.0), 9.0), vec!["short"]);
        let lines = wrap_credit_text(&text, Some(300.0), 9.0);
        assert!(lines.len() > 1);
        let max_glyphs = credit_max_glyphs(Some(300.0), 9.0).unwrap();
        assert!(lines.iter().all(|line| line.chars().count() <= max_glyphs));
        assert_eq!(lines.join(" "), text);
    }

    /// Candidates at fractions `0.0, 0.1, ..., 0.9`, named `t0`, `t1`, ...
    fn tenths() -> Vec<(String, f64)> {
        (0..10)
            .map(|step| (format!("t{step}"), step as f64 / 10.0))
            .collect()
    }

    /// Drive `plan` to completion, answering each probe with `found`, and return the probes in order.
    fn drive(plan: &mut PhylopicSlotPlan, found: impl Fn(&str) -> bool) -> Vec<String> {
        let mut probes = Vec::new();
        while let Some(probe) = plan.next_probe() {
            plan.record(found(&probe));
            probes.push(probe);
        }
        probes
    }

    #[test]
    fn parse_phylopic_track_reads_rank_and_default_size() {
        let track = parse_phylopic_track(&json!({"kind": "phylopic", "rank": "genus"})).unwrap();
        assert_eq!(track.rank, "genus");
        assert_eq!(track.size_px, DEFAULT_PHYLOPIC_SIZE_PX);
    }

    #[test]
    fn parse_phylopic_track_reads_explicit_size() {
        let track =
            parse_phylopic_track(&json!({"kind": "phylopic", "rank": "class", "size_px": 24}))
                .unwrap();
        assert_eq!(track.size_px, 24.0);
    }

    #[test]
    fn parse_phylopic_track_rejects_missing_rank_and_bad_size() {
        assert!(parse_phylopic_track(&json!({"kind": "phylopic"})).is_err());
        assert!(parse_phylopic_track(&json!({"rank": "genus", "size_px": 0})).is_err());
        assert!(parse_phylopic_track(&json!({"rank": "genus", "size_px": -4})).is_err());
    }

    #[test]
    fn parse_phylopic_track_reads_color_and_tip_color_by() {
        let track = parse_phylopic_track(&json!({
            "kind": "phylopic",
            "rank": "genus",
            "color": "#F00",
            "tip_color_by": "order"
        }))
        .unwrap();
        assert_eq!(track.color.as_deref(), Some("#ff0000"));
        assert_eq!(track.tip_color_by.as_deref(), Some("order"));
        assert!(track.recolours());
    }

    #[test]
    fn parse_phylopic_track_rejects_bad_color_and_tip_color_by() {
        let bad_color = json!({"rank": "genus", "color": "teal"});
        let bad_field = json!({"rank": "genus", "tip_color_by": ""});
        assert!(parse_phylopic_track(&bad_color).is_err());
        assert!(parse_phylopic_track(&bad_field).is_err());
    }

    #[test]
    fn parse_phylopic_track_rejects_legacy_silhouette_color_key() {
        let legacy = json!({"rank": "genus", "silhouette_color": "#F00"});
        let error = parse_phylopic_track(&legacy).unwrap_err();
        assert!(error.to_string().contains("renamed to color"));
    }

    #[test]
    fn parse_phylopic_track_rejects_palette_key() {
        let with_palette = json!({"rank": "genus", "palette": "viridis"});
        let error = parse_phylopic_track(&with_palette).unwrap_err();
        assert!(error.contains("does not take a palette"), "{error}");
    }

    #[test]
    fn tip_colour_prefers_the_category_colour_then_the_fallback() {
        let tree_nodes = json!({
            "t1": {"fieldColors": {"order": "#4e79a7"}},
            "t2": {"fieldColors": {"order": "not-a-hex"}},
            "t3": {}
        });
        let tree_nodes = tree_nodes.as_object().unwrap();
        let track = PhylopicTrack {
            rank: "genus".to_string(),
            size_px: 16.0,
            credits: CreditMode::Hidden,
            rotate: false,
            color: Some("#888888".to_string()),
            tip_color_by: Some("order".to_string()),
        };
        assert_eq!(
            tip_colour(tree_nodes, "t1", &track).as_deref(),
            Some("#4e79a7")
        );
        assert_eq!(
            tip_colour(tree_nodes, "t2", &track).as_deref(),
            Some("#888888")
        );
        assert_eq!(
            tip_colour(tree_nodes, "t3", &track).as_deref(),
            Some("#888888")
        );
    }

    #[test]
    fn tip_colour_is_none_without_a_colour_source() {
        let tree_nodes = json!({"t1": {"fieldColors": {"order": "#4e79a7"}}});
        let tree_nodes = tree_nodes.as_object().unwrap();
        let track = PhylopicTrack {
            rank: "genus".to_string(),
            size_px: 16.0,
            credits: CreditMode::Hidden,
            rotate: false,
            color: None,
            tip_color_by: None,
        };
        assert_eq!(tip_colour(tree_nodes, "t1", &track), None);
    }

    #[test]
    fn fit_box_keeps_aspect_ratio_within_square() {
        assert_eq!(fit_box(16.0, 1.0), (16.0, 16.0));
        assert_eq!(fit_box(16.0, 2.0), (16.0, 8.0));
        assert_eq!(fit_box(16.0, 0.5), (8.0, 16.0));
        assert_eq!(fit_box(16.0, f64::NAN), (16.0, 16.0));
    }

    #[test]
    fn ring_spacing_matches_layout_fractions() {
        assert_eq!(RingSpacing::Linear.fraction(0, 5), 0.0);
        assert_eq!(RingSpacing::Linear.fraction(4, 5), 1.0);
        assert_eq!(RingSpacing::Linear.fraction(0, 1), 0.5);
        assert_eq!(RingSpacing::Angular.fraction(0, 4), 0.125);
        assert_eq!(RingSpacing::Angular.fraction(3, 4), 0.875);
    }

    #[test]
    fn plan_fills_evenly_spaced_slots_without_probing_everything() {
        // Ring of 100px, images 25px wide: four slots, a fifth of the ring apart at least 0.25 apart.
        let mut plan = PhylopicSlotPlan::new(tenths(), 100.0, 25.0);
        assert_eq!(plan.slot_count(), 4);
        let probes = drive(&mut plan, |_| true);
        assert_eq!(plan.chosen(), vec!["t1", "t4", "t7"]);
        assert!(
            probes.len() < 10,
            "dense candidates should not all be probed"
        );
    }

    #[test]
    fn plan_never_reprobes_a_missing_candidate() {
        let mut plan = PhylopicSlotPlan::new(tenths(), 100.0, 25.0);
        let probes = drive(&mut plan, |_| false);
        assert!(plan.chosen().is_empty());
        assert_eq!(probes.len(), 10);
        let unique: HashSet<&String> = probes.iter().collect();
        assert_eq!(unique.len(), probes.len());
    }

    #[test]
    fn plan_skips_candidates_too_close_to_a_chosen_image() {
        // Only t4 has an image, so the other slots must look further out.
        let mut plan = PhylopicSlotPlan::new(tenths(), 100.0, 25.0);
        drive(&mut plan, |taxon| taxon == "t4");
        assert_eq!(plan.chosen(), vec!["t4"]);
    }

    #[test]
    fn plan_wraps_gap_around_a_full_circle() {
        // Candidates at 0.0 and 0.95 are neighbours only when the ring closes on itself.
        let candidates = vec![("t0".to_string(), 0.0), ("t95".to_string(), 0.95)];
        let mut open = PhylopicSlotPlan::new(candidates.clone(), 100.0, 25.0);
        drive(&mut open, |_| true);
        assert_eq!(open.chosen(), vec!["t0", "t95"]);
        let mut closed = PhylopicSlotPlan::new(candidates, 100.0, 25.0).wrap_around();
        drive(&mut closed, |_| true);
        assert_eq!(closed.chosen(), vec!["t0"]);
    }

    #[test]
    fn plan_with_no_room_plans_no_slots() {
        let mut plan = PhylopicSlotPlan::new(tenths(), 10.0, 25.0);
        assert_eq!(plan.slot_count(), 0);
        assert_eq!(plan.next_probe(), None);
    }

    #[test]
    fn plan_repeats_the_pending_probe_until_recorded() {
        let mut plan = PhylopicSlotPlan::new(tenths(), 100.0, 25.0);
        let first = plan.next_probe();
        assert_eq!(plan.next_probe(), first);
        plan.record(false);
        assert_ne!(plan.next_probe(), first);
    }

    #[test]
    fn lookahead_leads_with_the_next_probe() {
        let mut plan = PhylopicSlotPlan::new(tenths(), 100.0, 25.0);
        let ahead = plan.lookahead(4);
        assert_eq!(ahead.first(), plan.next_probe().as_ref());
        assert!(ahead.len() <= 4 + plan.slot_count());
    }

    #[test]
    fn lookahead_skips_missing_and_pending_candidates() {
        let mut plan = PhylopicSlotPlan::new(tenths(), 100.0, 25.0);
        let pending = plan.next_probe().unwrap();
        assert!(!plan.lookahead(8).contains(&pending));
        plan.record(false);
        assert!(!plan.lookahead(8).contains(&pending));
    }

    #[test]
    fn prefetched_results_choose_the_same_images_as_sequential_probing() {
        let found = |id: &str| id.len() == 2 && id.ends_with(['1', '3', '4', '8']);
        let mut sequential = PhylopicSlotPlan::new(tenths(), 100.0, 25.0).wrap_around();
        drive(&mut sequential, found);

        let mut prefetched = PhylopicSlotPlan::new(tenths(), 100.0, 25.0).wrap_around();
        let mut cache: std::collections::HashMap<String, bool> = std::collections::HashMap::new();
        while let Some(probe) = prefetched.next_probe() {
            for id in prefetched.lookahead(3).into_iter().chain([probe.clone()]) {
                cache.entry(id.clone()).or_insert_with(|| found(&id));
            }
            prefetched.record(cache[&probe]);
        }
        assert_eq!(prefetched.chosen(), sequential.chosen());
    }

    #[test]
    fn set_node_image_stores_image_on_existing_node() {
        let mut spec = json!({"data": {"treeNodes": {"t1": {"taxon_rank": "genus"}}}});
        let image = PhylopicImage {
            url: "https://images.phylopic.org/x.svg".to_string(),
            ratio: 2.0,
            credit: Some("A. Artist".to_string()),
            licence: "CC0 1.0".to_string(),
            svg: None,
        };
        assert!(set_node_image(&mut spec, "t1", &image));
        assert!(!set_node_image(&mut spec, "missing", &image));
        let stored = node_image(spec["data"]["treeNodes"].as_object().unwrap(), "t1");
        assert_eq!(stored, Some(image));
    }

    #[test]
    fn ring_candidates_pick_nodes_of_the_rank_in_ring_order() {
        let tree_nodes = json!({
            "root": {"taxon_rank": "family", "scientific_name": "Canidae", "children": {"c": {}, "v": {}}},
            "c": {"taxon_rank": "genus", "scientific_name": "Canis", "children": {}},
            "v": {"taxon_rank": "genus", "scientific_name": "Vulpes", "children": {}},
        });
        let candidates = ring_candidates(
            tree_nodes.as_object().unwrap(),
            RingSpacing::Linear,
            "genus",
        )
        .unwrap();
        assert_eq!(candidates.len(), 2);
        assert_eq!(candidates[0].0, "c");
        assert_eq!(candidates[1].0, "v");
    }

    #[test]
    fn ring_candidates_include_collapsed_tips_with_representatives_above_the_rank() {
        let tree_nodes = json!({
            "root": {"taxon_rank": "order", "scientific_name": "Carnivora", "children": {"f": {}, "g": {}, "c": {}}},
            "f": {"taxon_rank": "family", "collapsed": true, "representatives": ["101"], "children": {}},
            "g": {"taxon_rank": "family", "collapsed": true, "children": {}},
            "c": {"taxon_rank": "genus", "scientific_name": "Canis", "children": {}},
        });
        let candidates = ring_candidates(
            tree_nodes.as_object().unwrap(),
            RingSpacing::Linear,
            "genus",
        )
        .unwrap();
        let ids: Vec<&str> = candidates.iter().map(|(id, _)| id.as_str()).collect();
        assert_eq!(ids, vec!["c", "f"]);
    }

    #[test]
    fn add_phylopics_draws_images_and_credit_footer() {
        let image = PhylopicImage {
            url: "https://images.phylopic.org/x.svg".to_string(),
            ratio: 1.0,
            credit: None,
            licence: "CC0 1.0".to_string(),
            svg: None,
        };
        let mut plot = json!({"data": {"treeNodes": {"t1": {"taxon_rank": "genus"}}}});
        assert!(set_node_image(&mut plot, "t1", &image));
        let tree_nodes = plot["data"]["treeNodes"].as_object().unwrap();
        let tips = [("t1", (100.0, 50.0))];
        let options = TreeRenderOptions::default();
        let inputs = TrackInputs {
            tree_nodes,
            tips: &tips,
            options: &options,
        };
        let band = ValueBand {
            shape: BandShape::Linear {
                start_x: 100.0,
                top: 0.0,
                bottom: 100.0,
            },
            band_px: 16.0,
            thickness_px: 16.0,
        };
        let track = PhylopicTrack {
            rank: "genus".to_string(),
            size_px: 16.0,
            credits: CreditMode::Footer,
            rotate: false,
            color: None,
            tip_color_by: None,
        };
        let mut spec = json!({"height": 100, "data": [], "marks": []});
        add_phylopics(&mut spec, &inputs, band, &track, 0);
        let images = &spec["data"][0]["values"];
        assert_eq!(images.as_array().unwrap().len(), 1);
        assert_eq!(images[0]["url"], "https://images.phylopic.org/x.svg");
        assert_eq!(images[0]["x"], json!(108.0));
        assert_eq!(images[0]["y"], json!(50.0));
        assert_eq!(spec["marks"].as_array().unwrap().len(), 2);
        let footer = spec["data"][1]["values"][0]["text"].as_str().unwrap();
        assert_eq!(
            footer,
            "Silhouettes via PhyloPic: unknown contributor (CC0 1.0)"
        );
        assert_eq!(spec["height"], json!(119.25));
        assert_eq!(spec["data"][1]["values"][0]["y"], json!(104.0));
    }

    #[test]
    fn credit_line_omits_unknown_licence() {
        let image = PhylopicImage {
            url: "https://images.phylopic.org/x.svg".to_string(),
            ratio: 1.0,
            credit: Some("Ada".to_string()),
            licence: UNKNOWN_LICENCE.to_string(),
            svg: None,
        };
        assert_eq!(credit_line(&image), "Ada");
    }

    #[test]
    fn add_phylopics_adds_nothing_without_images() {
        let tree_nodes = json!({"t1": {"taxon_rank": "genus"}});
        let tips = [("t1", (100.0, 50.0))];
        let options = TreeRenderOptions::default();
        let inputs = TrackInputs {
            tree_nodes: tree_nodes.as_object().unwrap(),
            tips: &tips,
            options: &options,
        };
        let band = ValueBand {
            shape: BandShape::Linear {
                start_x: 100.0,
                top: 0.0,
                bottom: 100.0,
            },
            band_px: 16.0,
            thickness_px: 16.0,
        };
        let track = PhylopicTrack {
            rank: "genus".to_string(),
            size_px: 16.0,
            credits: CreditMode::Footer,
            rotate: false,
            color: None,
            tip_color_by: None,
        };
        let mut spec = json!({"height": 100, "data": [], "marks": []});
        add_phylopics(&mut spec, &inputs, band, &track, 0);
        assert_eq!(spec, json!({"height": 100, "data": [], "marks": []}));
    }

    /// A radial band spanning a full turn from the top, with leaves on a ring of radius 200 around `(400, 300)`.
    fn radial_band() -> ValueBand {
        ValueBand {
            shape: BandShape::Radial {
                centre: (400.0, 300.0),
                start_radius: 200.0,
                leaf_radius: 200.0,
                start_angle: -std::f64::consts::FRAC_PI_2,
                sweep: std::f64::consts::TAU,
            },
            band_px: 16.0,
            thickness_px: 16.0,
        }
    }

    #[test]
    fn parse_phylopic_track_reads_rotate_flag() {
        let parse =
            |rotate: Value| parse_phylopic_track(&json!({"rank": "genus", "rotate": rotate}));
        assert!(
            !parse_phylopic_track(&json!({"rank": "genus"}))
                .unwrap()
                .rotate
        );
        assert!(parse(json!(true)).unwrap().rotate);
        assert!(!parse(json!(false)).unwrap().rotate);
        assert!(parse(json!("yes")).is_err());
    }

    #[test]
    fn image_rotation_points_the_top_outward_on_radial_bands() {
        let band = radial_band();
        // Tip at 3 o'clock: the outward angle is 0, so the image turns a quarter turn clockwise.
        assert_eq!(image_rotation(band, (600.0, 300.0)), 90.0);
        // Tip at 12 o'clock: the image is already upright.
        assert_eq!(image_rotation(band, (400.0, 100.0)), 0.0);
        // Tip at 9 o'clock: the outward angle is 180, so the image turns three quarters.
        assert_eq!(image_rotation(band, (200.0, 300.0)), 270.0);
    }

    #[test]
    fn image_rotation_is_zero_on_straight_bands() {
        assert_eq!(image_rotation(linear_band(), (100.0, 50.0)), 0.0);
    }

    #[test]
    fn turned_url_needs_rotate_and_a_radial_band() {
        let image = PhylopicImage {
            url: "https://images.phylopic.org/x.svg".to_string(),
            ratio: 2.0,
            credit: None,
            licence: "CC0-1.0".to_string(),
            svg: Some(TEST_SVG.to_string()),
        };
        let track = |rotate: bool| PhylopicTrack {
            rank: "genus".to_string(),
            size_px: 16.0,
            credits: CreditMode::Hidden,
            rotate,
            color: None,
            tip_color_by: None,
        };
        assert!(redrawn_url(
            radial_band(),
            (600.0, 300.0),
            &track(true),
            &image,
            None,
            &TreeTheme::light()
        )
        .is_some());
        assert!(redrawn_url(
            radial_band(),
            (600.0, 300.0),
            &track(false),
            &image,
            None,
            &TreeTheme::light()
        )
        .is_none());
        assert!(redrawn_url(
            linear_band(),
            (100.0, 50.0),
            &track(true),
            &image,
            None,
            &TreeTheme::light()
        )
        .is_none());
    }

    /// Vector markup of a silhouette, as PhyloPic serves it, with a `viewBox`.
    const TEST_SVG: &str = r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 80 40"><path d="M0 0h80v40H0z"/></svg>"#;

    /// Draw one image on the lone leaf of a radial ring, which sits at 90 degrees, and return the spec.
    fn draw_lone_leaf(image: &PhylopicImage) -> Value {
        let mut plot = json!({"data": {"treeNodes": {"t1": {"taxon_rank": "genus"}}}});
        assert!(set_node_image(&mut plot, "t1", image));
        let tree_nodes = plot["data"]["treeNodes"].as_object().unwrap();
        let tips = [("t1", (600.0, 300.0))];
        let options = TreeRenderOptions::default();
        let inputs = TrackInputs {
            tree_nodes,
            tips: &tips,
            options: &options,
        };
        let track = PhylopicTrack {
            rank: "genus".to_string(),
            size_px: 16.0,
            credits: CreditMode::Hidden,
            rotate: true,
            color: None,
            tip_color_by: None,
        };
        let mut spec = json!({"height": 100, "data": [], "marks": []});
        add_phylopics(&mut spec, &inputs, radial_band(), &track, 0);
        spec
    }

    /// Decode the SVG markup held in a data URI made by [`rotated_svg_data_uri`].
    fn decode_svg_data_uri(uri: &str) -> String {
        let encoded = uri.strip_prefix(SVG_DATA_URI_PREFIX).unwrap();
        percent_encoding::percent_decode_str(encoded)
            .decode_utf8()
            .unwrap()
            .into_owned()
    }

    #[test]
    fn add_phylopics_draws_the_turned_markup_for_each_image() {
        let image = PhylopicImage {
            url: "https://images.phylopic.org/x.svg".to_string(),
            ratio: 2.0,
            credit: None,
            licence: "CC0-1.0".to_string(),
            svg: Some(TEST_SVG.to_string()),
        };
        let spec = draw_lone_leaf(&image);
        let row = &spec["data"][0]["values"][0];
        // The lone leaf sits halfway round the ring, at 90 degrees, so its image turns through 180.
        assert!(row.get("angle").is_none());
        assert_eq!(row["width"], json!(16.0));
        assert_eq!(row["height"], json!(16.0));
        let markup = decode_svg_data_uri(row["url"].as_str().unwrap());
        assert!(markup.contains("<g transform=\"rotate(180 0.5 0.5)\" fill=\"#000000\">"));
        assert!(markup.contains("<path d=\"M0 0h80v40H0z\"/>"));
        assert!(spec["data"][0]["values"][0]["url"]
            .as_str()
            .unwrap()
            .starts_with(SVG_DATA_URI_PREFIX));
    }

    #[test]
    fn add_phylopics_draws_upright_when_markup_is_missing() {
        let image = PhylopicImage {
            url: "https://images.phylopic.org/x.svg".to_string(),
            ratio: 2.0,
            credit: None,
            licence: "CC0-1.0".to_string(),
            svg: None,
        };
        let spec = draw_lone_leaf(&image);
        let row = &spec["data"][0]["values"][0];
        assert_eq!(row["url"], json!("https://images.phylopic.org/x.svg"));
        assert_eq!(row["width"], json!(16.0));
        assert_eq!(row["height"], json!(8.0));
    }

    #[test]
    fn fill_svg_markup_fetches_each_url_once_and_leaves_failures_upright() {
        let image = |url: &str| json!({"url": url, "ratio": 1.0, "licence": "CC0-1.0"});
        let mut spec = json!({"data": {"treeNodes": {
            "a": {"phylopic": image("https://images.phylopic.org/x.svg")},
            "b": {"phylopic": image("https://images.phylopic.org/x.svg")},
            "c": {"phylopic": image("https://images.phylopic.org/y.svg")},
            "d": {"scientific_name": "no image"}
        }}});
        let mut requested = Vec::new();
        fill_svg_markup(&mut spec, |url| {
            requested.push(url.to_string());
            (!url.ends_with("y.svg")).then(|| TEST_SVG.to_string())
        });
        let nodes = &spec["data"]["treeNodes"];
        assert_eq!(requested.len(), 2);
        assert_eq!(nodes["a"]["phylopic"]["svg"], json!(TEST_SVG));
        assert_eq!(nodes["b"]["phylopic"]["svg"], json!(TEST_SVG));
        assert!(nodes["c"]["phylopic"].get("svg").is_none());
        assert!(nodes["d"].get("phylopic").is_none());
    }

    #[test]
    fn rotated_svg_data_uri_redraws_content_turned_about_its_centre() {
        let uri = rotated_svg_data_uri(TEST_SVG, 90.0, &TreeTheme::dark()).unwrap();
        let markup = decode_svg_data_uri(&uri);
        assert!(markup.contains("<g transform=\"rotate(90 0.5 0.5)\" fill=\"#ffffff\">"));
        assert!(markup.contains("viewBox=\"0 0 80 40\""));
        assert!(markup.contains("<path d=\"M0 0h80v40H0z\"/>"));
        assert!(!uri.contains(' '));
    }

    #[test]
    fn dark_theme_inverts_greyscale_paints_and_keeps_other_colors() {
        let svg = r##"<svg viewBox="0 0 10 10"><path fill="#000000" fill-rule="evenodd" d="M0 0h10v10H0z"/><path fill="none" stroke="#333" d="M0 0l10 10"/><path style="fill:#222222;stroke:none" d="M10 0l-10 10"/><path fill="#4e79a7" d="M5 5"/></svg>"##;
        let markup =
            decode_svg_data_uri(&rotated_svg_data_uri(svg, 0.0, &TreeTheme::dark()).unwrap());
        assert!(
            markup.contains("<path fill=\"#ffffff\" fill-rule=\"evenodd\" d=\"M0 0h10v10H0z\"/>")
        );
        assert!(markup.contains("<path fill=\"none\" stroke=\"#cccccc\" d=\"M0 0l10 10\"/>"));
        assert!(markup.contains("<path style=\"fill:#dddddd;stroke:none\" d=\"M10 0l-10 10\"/>"));
        assert!(markup.contains("<path fill=\"#4e79a7\" d=\"M5 5\"/>"));
    }

    #[test]
    fn light_theme_keeps_svg_paints_as_they_are() {
        let svg = r##"<svg viewBox="0 0 10 10"><path fill="#000000" d="M0 0h10v10H0z"/><path fill="#ff7001" d="M5 5"/></svg>"##;
        let markup =
            decode_svg_data_uri(&rotated_svg_data_uri(svg, 0.0, &TreeTheme::light()).unwrap());
        assert!(markup.contains("<path fill=\"#000000\" d=\"M0 0h10v10H0z\"/>"));
        assert!(markup.contains("<path fill=\"#ff7001\" d=\"M5 5\"/>"));
    }

    #[test]
    fn invert_greyscale_inverts_equal_channel_hex_and_ignores_other_colors() {
        assert_eq!(invert_greyscale("#000000").as_deref(), Some("#ffffff"));
        assert_eq!(invert_greyscale("#808080").as_deref(), Some("#7f7f7f"));
        assert_eq!(invert_greyscale("#fff").as_deref(), Some("#000000"));
        assert_eq!(invert_greyscale("#abc"), None);
        assert_eq!(invert_greyscale("#4e79a7"), None);
        assert_eq!(invert_greyscale("black"), None);
        assert_eq!(invert_greyscale("none"), None);
    }

    #[test]
    fn normalise_hex_color_lowercases_and_expands_short_form() {
        assert_eq!(normalise_hex_color("#ABC").as_deref(), Some("#aabbcc"));
        assert_eq!(normalise_hex_color("#4E79A7").as_deref(), Some("#4e79a7"));
        assert_eq!(normalise_hex_color("red"), None);
        assert_eq!(normalise_hex_color("#éabc"), None);
    }

    #[test]
    fn silhouette_svg_keeps_black_ink_and_greys_unchanged_without_invert() {
        let svg = r##"<svg viewBox="0 0 10 10"><path fill="#000000" d="M0 0"/><path fill="#808080" d="M1 1"/></svg>"##;
        let markup = silhouette_svg(svg, "#000000", false).unwrap();
        assert!(markup.contains("<path fill=\"#000000\" d=\"M0 0\"/>"));
        assert!(markup.contains("<path fill=\"#808080\" d=\"M1 1\"/>"));
        assert!(markup.contains("<g fill=\"#000000\">"));
    }

    #[test]
    fn silhouette_svg_maps_greyscale_onto_a_ramp_from_the_color() {
        let svg = r##"<svg viewBox="0 0 10 10"><path fill="#000000" d="M0 0"/><path fill="#ffffff" d="M1 1"/><path fill="#ff7001" d="M2 2"/></svg>"##;
        let markup = silhouette_svg(svg, "#4e79a7", false).unwrap();
        assert!(markup.contains("<path fill=\"#4e79a7\" d=\"M0 0\"/>"));
        assert!(markup.contains("<path fill=\"#ffffff\" d=\"M1 1\"/>"));
        assert!(markup.contains("<path fill=\"#ff7001\" d=\"M2 2\"/>"));
        assert!(markup.contains("<g fill=\"#4e79a7\">"));
    }

    #[test]
    fn silhouette_svg_uses_black_paper_for_light_colors() {
        let svg = r##"<svg viewBox="0 0 10 10"><path fill="#ffffff" d="M0 0"/></svg>"##;
        let markup = silhouette_svg(svg, "#ffff00", false).unwrap();
        assert!(markup.contains("<path fill=\"#000000\" d=\"M0 0\"/>"));
    }

    #[test]
    fn silhouette_svg_keeps_solid_ink_and_ramps_greys_to_black_when_inverted() {
        let svg = r##"<svg viewBox="0 0 10 10"><path fill="#000000" d="M0 0"/><path fill="#ffffff" d="M1 1"/></svg>"##;
        let markup = silhouette_svg(svg, "#4e79a7", true).unwrap();
        assert!(markup.contains("<path fill=\"#4e79a7\" d=\"M0 0\"/>"));
        assert!(markup.contains("<path fill=\"#000000\" d=\"M1 1\"/>"));
        assert!(markup.contains("<g fill=\"#4e79a7\">"));
    }

    #[test]
    fn silhouette_svg_rejects_non_hex_color_and_missing_root() {
        let svg = r##"<svg viewBox="0 0 10 10"><path d="M0 0"/></svg>"##;
        assert!(silhouette_svg(svg, "red", false).is_none());
        assert!(silhouette_svg("not svg", "#000000", false).is_none());
    }

    #[test]
    fn rotated_svg_data_uri_needs_a_viewbox() {
        let theme = TreeTheme::light();
        assert!(rotated_svg_data_uri("<svg width=\"10\"></svg>", 0.0, &theme).is_none());
        assert!(rotated_svg_data_uri("<svg viewBox=\"0 0 0 1\"></svg>", 0.0, &theme).is_none());
        assert!(rotated_svg_data_uri("not svg", 0.0, &theme).is_none());
    }

    /// The drawn `width` and `height` of the inner `svg` of a turned silhouette.
    fn drawn_size(degrees: f64) -> String {
        let uri = rotated_svg_data_uri(TEST_SVG, degrees, &TreeTheme::light()).unwrap();
        let markup = decode_svg_data_uri(&uri);
        let start = markup.find("width=").unwrap();
        let end = markup.find(" viewBox=\"0 0 80 40\"").unwrap();
        markup[start..end].to_string()
    }

    #[test]
    fn rotated_svg_data_uri_keeps_the_same_size_at_every_angle() {
        assert_eq!(drawn_size(0.0), drawn_size(45.0));
        assert_eq!(drawn_size(0.0), drawn_size(90.0));
    }

    #[test]
    fn view_box_size_reads_width_and_height() {
        assert_eq!(view_box_size("0 0 80 40"), Some((80.0, 40.0)));
        assert_eq!(view_box_size("0,0,80,40"), Some((80.0, 40.0)));
        assert_eq!(view_box_size("0 0 80"), None);
        assert_eq!(view_box_size("0 0 0 40"), None);
    }

    #[test]
    fn attribute_reads_either_quote_style() {
        assert_eq!(
            attribute("<svg viewBox='0 0 1 1'>", "viewBox"),
            Some("0 0 1 1")
        );
        assert_eq!(attribute("<svg width=\"2\">", "viewBox"), None);
    }

    /// A linear band whose leaves run from `y = 0` to `y = 100`, with tips at `x = 100`.
    fn linear_band() -> ValueBand {
        ValueBand {
            shape: BandShape::Linear {
                start_x: 100.0,
                top: 0.0,
                bottom: 100.0,
            },
            band_px: 16.0,
            thickness_px: 16.0,
        }
    }

    /// Add one image of `licence` on a single-node tree, with its track in `mode`, and return the spec.
    fn credit_spec(licence: &str, mode: CreditMode) -> Value {
        let image = PhylopicImage {
            url: "https://images.phylopic.org/x.svg".to_string(),
            ratio: 1.0,
            credit: Some("Ada".to_string()),
            licence: licence.to_string(),
            svg: None,
        };
        let mut plot = json!({"data": {"treeNodes": {"t1": {"taxon_rank": "genus"}}}});
        assert!(set_node_image(&mut plot, "t1", &image));
        let tree_nodes = plot["data"]["treeNodes"].as_object().unwrap();
        let tips = [("t1", (100.0, 50.0))];
        let options = TreeRenderOptions::default();
        let inputs = TrackInputs {
            tree_nodes,
            tips: &tips,
            options: &options,
        };
        let track = PhylopicTrack {
            rank: "genus".to_string(),
            size_px: 16.0,
            credits: mode,
            rotate: false,
            color: None,
            tip_color_by: None,
        };
        let mut spec = json!({"height": 100.0, "data": [], "marks": []});
        add_phylopics(&mut spec, &inputs, linear_band(), &track, 0);
        spec
    }

    #[test]
    fn parse_phylopic_track_reads_credit_modes() {
        let parse =
            |credits: &str| parse_phylopic_track(&json!({"rank": "genus", "credits": credits}));
        assert_eq!(parse("footer").unwrap().credits, CreditMode::Footer);
        assert_eq!(parse("required").unwrap().credits, CreditMode::Required);
        assert_eq!(parse("legend").unwrap().credits, CreditMode::Legend);
        assert_eq!(parse("none").unwrap().credits, CreditMode::Hidden);
        assert!(parse("everything").is_err());
        assert!(parse_phylopic_track(&json!({"rank": "genus", "credits": 3})).is_err());
        let default = parse_phylopic_track(&json!({"rank": "genus"})).unwrap();
        assert_eq!(default.credits, CreditMode::Footer);
    }

    #[test]
    fn tip_at_fraction_spans_the_leaf_rows_top_to_bottom() {
        let band = linear_band();
        assert_eq!(band.tip_at_fraction(0.0), (100.0, 0.0));
        assert_eq!(band.tip_at_fraction(1.0), (100.0, 100.0));
    }

    #[test]
    fn tip_at_fraction_follows_the_leaf_arc() {
        let radial = ValueBand {
            shape: BandShape::Radial {
                centre: (400.0, 300.0),
                start_radius: 200.0,
                leaf_radius: 200.0,
                start_angle: 0.0,
                sweep: std::f64::consts::PI,
            },
            band_px: 16.0,
            thickness_px: 16.0,
        };
        // Half-way round a half-turn points straight down the screen, on the leaf radius.
        let tip = radial.tip_at_fraction(0.5);
        assert!((tip.0 - 400.0).abs() < 1e-9);
        assert!((tip.1 - 500.0).abs() < 1e-9);
        // The image sits 8px outward from the leaf edge, on the same ray.
        let image_centre = radial.point_at(tip, 8.0);
        assert!((image_centre.0 - 400.0).abs() < 1e-9);
        assert!((image_centre.1 - 508.0).abs() < 1e-9);
    }

    #[test]
    fn footer_credits_grow_the_canvas_below_the_tree() {
        let spec = credit_spec("CC0-1.0", CreditMode::Footer);
        assert_eq!(spec["height"], json!(119.25));
        assert_eq!(spec["data"][1]["values"][0]["y"], json!(104.0));
        assert_eq!(spec["marks"].as_array().unwrap().len(), 2);
    }

    #[test]
    fn required_credits_skip_public_domain_images() {
        let spec = credit_spec("CC0-1.0", CreditMode::Required);
        assert_eq!(spec["height"], json!(100.0));
        assert_eq!(spec["data"].as_array().unwrap().len(), 1);
        assert_eq!(spec["data"][0]["values"].as_array().unwrap().len(), 1);
        assert_eq!(spec["marks"].as_array().unwrap().len(), 1);
    }

    #[test]
    fn required_credits_keep_images_that_need_credit() {
        let spec = credit_spec("CC BY 4.0", CreditMode::Required);
        assert_eq!(spec["height"], json!(119.25));
        let footer = spec["data"][1]["values"][0]["text"].as_str().unwrap();
        assert_eq!(footer, "Silhouettes via PhyloPic: Ada (CC BY 4.0)");
    }

    #[test]
    fn legend_credits_write_rows_without_drawing_a_footer() {
        let spec = credit_spec("CC0-1.0", CreditMode::Legend);
        assert_eq!(spec["height"], json!(100.0));
        assert_eq!(spec["marks"].as_array().unwrap().len(), 1);
        assert_eq!(spec["data"][1]["name"], "phylopicCredits");
        assert_eq!(
            spec["data"][1]["values"],
            json!([{"text": "Ada (CC0-1.0)"}])
        );
    }

    #[test]
    fn hidden_credits_draw_images_only() {
        let spec = credit_spec("CC BY 4.0", CreditMode::Hidden);
        assert_eq!(spec["height"], json!(100.0));
        assert_eq!(spec["data"].as_array().unwrap().len(), 1);
        assert_eq!(spec["marks"].as_array().unwrap().len(), 1);
    }
}
