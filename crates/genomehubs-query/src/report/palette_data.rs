//! Built-in palette tables for [`super::palette`].
//!
//! ColorBrewer schemes by Cynthia Brewer (colorbrewer2.org) are listed at their largest published
//! size; smaller qualitative sizes are prefixes of that list. Viridis-family ramps are nine stops
//! sampled evenly from the matplotlib colormaps.

use super::palette::PaletteKind;

/// A ColorBrewer scheme, with its colors at the largest published size.
pub(super) struct ColorBrewerScheme {
    pub name: &'static str,
    pub kind: PaletteKind,
    pub colors: &'static [&'static str],
}

/// A named ramp, given as its ordered stops from low to high.
pub(super) struct RampPalette {
    pub name: &'static str,
    pub stops: &'static [&'static str],
}

/// ColorBrewer schemes, grouped as diverging, qualitative, then sequential.
pub(super) const COLORBREWER: &[ColorBrewerScheme] = &[
    ColorBrewerScheme {
        name: "Spectral",
        kind: PaletteKind::Diverging,
        colors: &[
            "#9e0142", "#d53e4f", "#f46d43", "#fdae61", "#fee08b", "#ffffbf", "#e6f598", "#abdda4",
            "#66c2a5", "#3288bd", "#5e4fa2",
        ],
    },
    ColorBrewerScheme {
        name: "RdYlGn",
        kind: PaletteKind::Diverging,
        colors: &[
            "#a50026", "#d73027", "#f46d43", "#fdae61", "#fee08b", "#ffffbf", "#d9ef8b", "#a6d96a",
            "#66bd63", "#1a9850", "#006837",
        ],
    },
    ColorBrewerScheme {
        name: "RdBu",
        kind: PaletteKind::Diverging,
        colors: &[
            "#67001f", "#b2182b", "#d6604d", "#f4a582", "#fddbc7", "#f7f7f7", "#d1e5f0", "#92c5de",
            "#4393c3", "#2166ac", "#053061",
        ],
    },
    ColorBrewerScheme {
        name: "PiYG",
        kind: PaletteKind::Diverging,
        colors: &[
            "#8e0152", "#c51b7d", "#de77ae", "#f1b6da", "#fde0ef", "#f7f7f7", "#e6f5d0", "#b8e186",
            "#7fbc41", "#4d9221", "#276419",
        ],
    },
    ColorBrewerScheme {
        name: "PRGn",
        kind: PaletteKind::Diverging,
        colors: &[
            "#40004b", "#762a83", "#9970ab", "#c2a5cf", "#e7d4e8", "#f7f7f7", "#d9f0d3", "#a6dba0",
            "#5aae61", "#1b7837", "#00441b",
        ],
    },
    ColorBrewerScheme {
        name: "RdYlBu",
        kind: PaletteKind::Diverging,
        colors: &[
            "#a50026", "#d73027", "#f46d43", "#fdae61", "#fee090", "#ffffbf", "#e0f3f8", "#abd9e9",
            "#74add1", "#4575b4", "#313695",
        ],
    },
    ColorBrewerScheme {
        name: "BrBG",
        kind: PaletteKind::Diverging,
        colors: &[
            "#543005", "#8c510a", "#bf812d", "#dfc27d", "#f6e8c3", "#f5f5f5", "#c7eae5", "#80cdc1",
            "#35978f", "#01665e", "#003c30",
        ],
    },
    ColorBrewerScheme {
        name: "RdGy",
        kind: PaletteKind::Diverging,
        colors: &[
            "#67001f", "#b2182b", "#d6604d", "#f4a582", "#fddbc7", "#ffffff", "#e0e0e0", "#bababa",
            "#878787", "#4d4d4d", "#1a1a1a",
        ],
    },
    ColorBrewerScheme {
        name: "PuOr",
        kind: PaletteKind::Diverging,
        colors: &[
            "#7f3b08", "#b35806", "#e08214", "#fdb863", "#fee0b6", "#f7f7f7", "#d8daeb", "#b2abd2",
            "#8073ac", "#542788", "#2d004b",
        ],
    },
    ColorBrewerScheme {
        name: "Set2",
        kind: PaletteKind::Qualitative,
        colors: &[
            "#66c2a5", "#fc8d62", "#8da0cb", "#e78ac3", "#a6d854", "#ffd92f", "#e5c494", "#b3b3b3",
        ],
    },
    ColorBrewerScheme {
        name: "Accent",
        kind: PaletteKind::Qualitative,
        colors: &[
            "#7fc97f", "#beaed4", "#fdc086", "#ffff99", "#386cb0", "#f0027f", "#bf5b17", "#666666",
        ],
    },
    ColorBrewerScheme {
        name: "Set1",
        kind: PaletteKind::Qualitative,
        colors: &[
            "#e41a1c", "#377eb8", "#4daf4a", "#984ea3", "#ff7f00", "#ffff33", "#a65628", "#f781bf",
            "#999999",
        ],
    },
    ColorBrewerScheme {
        name: "Set3",
        kind: PaletteKind::Qualitative,
        colors: &[
            "#8dd3c7", "#ffffb3", "#bebada", "#fb8072", "#80b1d3", "#fdb462", "#b3de69", "#fccde5",
            "#d9d9d9", "#bc80bd", "#ccebc5", "#ffed6f",
        ],
    },
    ColorBrewerScheme {
        name: "Dark2",
        kind: PaletteKind::Qualitative,
        colors: &[
            "#1b9e77", "#d95f02", "#7570b3", "#e7298a", "#66a61e", "#e6ab02", "#a6761d", "#666666",
        ],
    },
    ColorBrewerScheme {
        name: "Paired",
        kind: PaletteKind::Qualitative,
        colors: &[
            "#a6cee3", "#1f78b4", "#b2df8a", "#33a02c", "#fb9a99", "#e31a1c", "#fdbf6f", "#ff7f00",
            "#cab2d6", "#6a3d9a", "#ffff99", "#b15928",
        ],
    },
    ColorBrewerScheme {
        name: "Pastel2",
        kind: PaletteKind::Qualitative,
        colors: &[
            "#b3e2cd", "#fdcdac", "#cbd5e8", "#f4cae4", "#e6f5c9", "#fff2ae", "#f1e2cc", "#cccccc",
        ],
    },
    ColorBrewerScheme {
        name: "Pastel1",
        kind: PaletteKind::Qualitative,
        colors: &[
            "#fbb4ae", "#b3cde3", "#ccebc5", "#decbe4", "#fed9a6", "#ffffcc", "#e5d8bd", "#fddaec",
            "#f2f2f2",
        ],
    },
    ColorBrewerScheme {
        name: "OrRd",
        kind: PaletteKind::Sequential,
        colors: &[
            "#fff7ec", "#fee8c8", "#fdd49e", "#fdbb84", "#fc8d59", "#ef6548", "#d7301f", "#b30000",
            "#7f0000",
        ],
    },
    ColorBrewerScheme {
        name: "PuBu",
        kind: PaletteKind::Sequential,
        colors: &[
            "#fff7fb", "#ece7f2", "#d0d1e6", "#a6bddb", "#74a9cf", "#3690c0", "#0570b0", "#045a8d",
            "#023858",
        ],
    },
    ColorBrewerScheme {
        name: "BuPu",
        kind: PaletteKind::Sequential,
        colors: &[
            "#f7fcfd", "#e0ecf4", "#bfd3e6", "#9ebcda", "#8c96c6", "#8c6bb1", "#88419d", "#810f7c",
            "#4d004b",
        ],
    },
    ColorBrewerScheme {
        name: "Oranges",
        kind: PaletteKind::Sequential,
        colors: &[
            "#fff5eb", "#fee6ce", "#fdd0a2", "#fdae6b", "#fd8d3c", "#f16913", "#d94801", "#a63603",
            "#7f2704",
        ],
    },
    ColorBrewerScheme {
        name: "BuGn",
        kind: PaletteKind::Sequential,
        colors: &[
            "#f7fcfd", "#e5f5f9", "#ccece6", "#99d8c9", "#66c2a4", "#41ae76", "#238b45", "#006d2c",
            "#00441b",
        ],
    },
    ColorBrewerScheme {
        name: "YlOrBr",
        kind: PaletteKind::Sequential,
        colors: &[
            "#ffffe5", "#fff7bc", "#fee391", "#fec44f", "#fe9929", "#ec7014", "#cc4c02", "#993404",
            "#662506",
        ],
    },
    ColorBrewerScheme {
        name: "YlGn",
        kind: PaletteKind::Sequential,
        colors: &[
            "#ffffe5", "#f7fcb9", "#d9f0a3", "#addd8e", "#78c679", "#41ab5d", "#238443", "#006837",
            "#004529",
        ],
    },
    ColorBrewerScheme {
        name: "Reds",
        kind: PaletteKind::Sequential,
        colors: &[
            "#fff5f0", "#fee0d2", "#fcbba1", "#fc9272", "#fb6a4a", "#ef3b2c", "#cb181d", "#a50f15",
            "#67000d",
        ],
    },
    ColorBrewerScheme {
        name: "RdPu",
        kind: PaletteKind::Sequential,
        colors: &[
            "#fff7f3", "#fde0dd", "#fcc5c0", "#fa9fb5", "#f768a1", "#dd3497", "#ae017e", "#7a0177",
            "#49006a",
        ],
    },
    ColorBrewerScheme {
        name: "Greens",
        kind: PaletteKind::Sequential,
        colors: &[
            "#f7fcf5", "#e5f5e0", "#c7e9c0", "#a1d99b", "#74c476", "#41ab5d", "#238b45", "#006d2c",
            "#00441b",
        ],
    },
    ColorBrewerScheme {
        name: "YlGnBu",
        kind: PaletteKind::Sequential,
        colors: &[
            "#ffffd9", "#edf8b1", "#c7e9b4", "#7fcdbb", "#41b6c4", "#1d91c0", "#225ea8", "#253494",
            "#081d58",
        ],
    },
    ColorBrewerScheme {
        name: "Purples",
        kind: PaletteKind::Sequential,
        colors: &[
            "#fcfbfd", "#efedf5", "#dadaeb", "#bcbddc", "#9e9ac8", "#807dba", "#6a51a3", "#54278f",
            "#3f007d",
        ],
    },
    ColorBrewerScheme {
        name: "GnBu",
        kind: PaletteKind::Sequential,
        colors: &[
            "#f7fcf0", "#e0f3db", "#ccebc5", "#a8ddb5", "#7bccc4", "#4eb3d3", "#2b8cbe", "#0868ac",
            "#084081",
        ],
    },
    ColorBrewerScheme {
        name: "Greys",
        kind: PaletteKind::Sequential,
        colors: &[
            "#ffffff", "#f0f0f0", "#d9d9d9", "#bdbdbd", "#969696", "#737373", "#525252", "#252525",
            "#000000",
        ],
    },
    ColorBrewerScheme {
        name: "YlOrRd",
        kind: PaletteKind::Sequential,
        colors: &[
            "#ffffcc", "#ffeda0", "#fed976", "#feb24c", "#fd8d3c", "#fc4e2a", "#e31a1c", "#bd0026",
            "#800026",
        ],
    },
    ColorBrewerScheme {
        name: "PuRd",
        kind: PaletteKind::Sequential,
        colors: &[
            "#f7f4f9", "#e7e1ef", "#d4b9da", "#c994c7", "#df65b0", "#e7298a", "#ce1256", "#980043",
            "#67001f",
        ],
    },
    ColorBrewerScheme {
        name: "Blues",
        kind: PaletteKind::Sequential,
        colors: &[
            "#f7fbff", "#deebf7", "#c6dbef", "#9ecae1", "#6baed6", "#4292c6", "#2171b5", "#08519c",
            "#08306b",
        ],
    },
    ColorBrewerScheme {
        name: "PuBuGn",
        kind: PaletteKind::Sequential,
        colors: &[
            "#fff7fb", "#ece2f0", "#d0d1e6", "#a6bddb", "#67a9cf", "#3690c0", "#02818a", "#016c59",
            "#014636",
        ],
    },
];

/// Viridis-family ramps, each as nine stops from low to high.
pub(super) const RAMPS: &[RampPalette] = &[
    RampPalette {
        name: "magma",
        stops: &[
            "#000004", "#1d1147", "#51127c", "#832681", "#b73779", "#e55064", "#fb8761", "#fec287",
            "#fcfdbf",
        ],
    },
    RampPalette {
        name: "inferno",
        stops: &[
            "#000004", "#210c4a", "#57106e", "#8a226a", "#bc3754", "#e35933", "#f98c0a", "#f9c932",
            "#fcffa4",
        ],
    },
    RampPalette {
        name: "plasma",
        stops: &[
            "#0d0887", "#4c02a1", "#7e03a8", "#aa2395", "#cc4778", "#e56b5d", "#f89441", "#fdc328",
            "#f0f921",
        ],
    },
    RampPalette {
        name: "viridis",
        stops: &[
            "#440154", "#472d7b", "#3b528b", "#2c728e", "#21918c", "#27ad81", "#5cc863", "#aadc32",
            "#fde725",
        ],
    },
    RampPalette {
        name: "cividis",
        stops: &[
            "#00224e", "#1a386f", "#434e6c", "#61656f", "#7d7c78", "#9a9376", "#bbad6d", "#ddc858",
            "#fee838",
        ],
    },
];

/// An R `hcl.colors` palette, given as nine stops generated by `hcl.colors(9, name)`.
pub(super) struct HclScheme {
    pub name: &'static str,
    pub kind: PaletteKind,
    pub colors: &'static [&'static str],
}

/// Every palette from R's `hcl.pals()`, grouped as qualitative, sequential, then diverging.
///
/// Names are reached with an `hcl.` prefix because several collide with ColorBrewer or ramp names.
pub(super) const HCL_SCHEMES: &[HclScheme] = &[
    HclScheme {
        name: "Pastel 1",
        kind: PaletteKind::Qualitative,
        colors: &[
            "#FFC5D0", "#F5CCB5", "#DCD6A7", "#BBDEB1", "#9FE2CA", "#9CE0E6", "#B8D8F8", "#DDCDFA",
            "#F8C5EB",
        ],
    },
    HclScheme {
        name: "Dark 2",
        kind: PaletteKind::Qualitative,
        colors: &[
            "#C87A8A", "#B9865F", "#9A9346", "#6B9D59", "#22A382", "#00A1A9", "#5F96C2", "#9E85C5",
            "#C179B0",
        ],
    },
    HclScheme {
        name: "Dark 3",
        kind: PaletteKind::Qualitative,
        colors: &[
            "#E16A86", "#CB7F2F", "#9F9400", "#50A315", "#00AC79", "#00AAB7", "#009ADE", "#A87BE4",
            "#DA65C3",
        ],
    },
    HclScheme {
        name: "Set 2",
        kind: PaletteKind::Qualitative,
        colors: &[
            "#ED90A4", "#DC9E70", "#B7AE50", "#7EBA68", "#1DC199", "#00BFC8", "#6FB1E7", "#BB9DEA",
            "#E48FD1",
        ],
    },
    HclScheme {
        name: "Set 3",
        kind: PaletteKind::Qualitative,
        colors: &[
            "#FFB3B5", "#EBBE8F", "#C6CC82", "#95D69A", "#67DAC2", "#70D5E7", "#AAC8FC", "#DFB8F9",
            "#FCAFDE",
        ],
    },
    HclScheme {
        name: "Warm",
        kind: PaletteKind::Qualitative,
        colors: &[
            "#ABB065", "#BAAC65", "#C7A76C", "#D2A277", "#DB9D85", "#E19995", "#E495A5", "#E493B4",
            "#E093C3",
        ],
    },
    HclScheme {
        name: "Cold",
        kind: PaletteKind::Qualitative,
        colors: &[
            "#ACA4E2", "#96AAE1", "#7DB0DD", "#64B5D6", "#4CB9CC", "#3BBCBF", "#39BEB1", "#47BEA2",
            "#5CBD92",
        ],
    },
    HclScheme {
        name: "Harmonic",
        kind: PaletteKind::Qualitative,
        colors: &[
            "#C7A76C", "#B3AE64", "#99B56B", "#7CBA7C", "#5CBD92", "#3FBEA9", "#3BBCBF", "#57B8D1",
            "#7DB0DD",
        ],
    },
    HclScheme {
        name: "Dynamic",
        kind: PaletteKind::Qualitative,
        colors: &[
            "#DB9D85", "#BFAA67", "#93B66E", "#5CBD92", "#38BDBB", "#6CB4D9", "#ACA4E2", "#D596D2",
            "#E494AF",
        ],
    },
    HclScheme {
        name: "Grays",
        kind: PaletteKind::Sequential,
        colors: &[
            "#1B1B1B", "#393939", "#585858", "#787878", "#969696", "#B4B4B4", "#D0D0D0", "#E8E8E8",
            "#F9F9F9",
        ],
    },
    HclScheme {
        name: "Light Grays",
        kind: PaletteKind::Sequential,
        colors: &[
            "#474747", "#606060", "#7A7A7A", "#919191", "#A8A8A8", "#BCBCBC", "#CDCDCD", "#DBDBDB",
            "#E2E2E2",
        ],
    },
    HclScheme {
        name: "Blues 2",
        kind: PaletteKind::Sequential,
        colors: &[
            "#023FA5", "#485CA8", "#6A76B2", "#878FBD", "#A1A6C8", "#B7BBD1", "#CBCDD9", "#DADBDF",
            "#E2E2E2",
        ],
    },
    HclScheme {
        name: "Blues 3",
        kind: PaletteKind::Sequential,
        colors: &[
            "#00366C", "#00538E", "#0072B4", "#468FD0", "#79ABE2", "#A1C4F1", "#C3DBFD", "#E1EEFF",
            "#F9F9F9",
        ],
    },
    HclScheme {
        name: "Purples 2",
        kind: PaletteKind::Sequential,
        colors: &[
            "#3C2692", "#544895", "#6C64A2", "#847EB0", "#9D98BE", "#B4B2CD", "#CBC9DA", "#E0DFE7",
            "#F1F1F1",
        ],
    },
    HclScheme {
        name: "Purples 3",
        kind: PaletteKind::Sequential,
        colors: &[
            "#312271", "#4F4293", "#6D60BB", "#8B80D1", "#A79FE1", "#C2BCF0", "#DAD6FA", "#EDEBFF",
            "#F9F9F9",
        ],
    },
    HclScheme {
        name: "Reds 2",
        kind: PaletteKind::Sequential,
        colors: &[
            "#7F000D", "#953339", "#A9565A", "#BA7679", "#CA9496", "#D7B1B2", "#E2CBCB", "#EBE1E1",
            "#F1F1F1",
        ],
    },
    HclScheme {
        name: "Reds 3",
        kind: PaletteKind::Sequential,
        colors: &[
            "#69000C", "#990E1F", "#CC1C2F", "#F53C4B", "#FF7078", "#FF999E", "#FFBEC1", "#FFDEE0",
            "#F6F6F6",
        ],
    },
    HclScheme {
        name: "Greens 2",
        kind: PaletteKind::Sequential,
        colors: &[
            "#006027", "#3B754A", "#5E8B68", "#7D9F84", "#9AB39F", "#B5C6B8", "#CDD7CF", "#E2E6E3",
            "#F1F1F1",
        ],
    },
    HclScheme {
        name: "Greens 3",
        kind: PaletteKind::Sequential,
        colors: &[
            "#004616", "#06692D", "#188B41", "#3DA95D", "#74C286", "#9FD7AB", "#C4E8CB", "#E3F5E6",
            "#F9F9F9",
        ],
    },
    HclScheme {
        name: "Oslo",
        kind: PaletteKind::Sequential,
        colors: &[
            "#FCFCFC", "#D0DAED", "#A4B8DD", "#7698CE", "#3C79C0", "#2C5A91", "#1D3E64", "#0F233B",
            "#040404",
        ],
    },
    HclScheme {
        name: "Purple-Blue",
        kind: PaletteKind::Sequential,
        colors: &[
            "#6B0077", "#6F418D", "#7665A4", "#8085B8", "#8DA3CA", "#A0BDD8", "#B7D5E4", "#D2E7ED",
            "#F1F1F1",
        ],
    },
    HclScheme {
        name: "Red-Purple",
        kind: PaletteKind::Sequential,
        colors: &[
            "#7D0112", "#9A2A4D", "#B34A78", "#C76A9E", "#D68ABE", "#E1A8D9", "#E9C4EE", "#EFDDFA",
            "#F2F0F6",
        ],
    },
    HclScheme {
        name: "Red-Blue",
        kind: PaletteKind::Sequential,
        colors: &[
            "#A93154", "#B33C73", "#BA4B8E", "#BD5CA5", "#BC6EB9", "#B981C8", "#B494D5", "#B0A6DE",
            "#AEB6E5",
        ],
    },
    HclScheme {
        name: "Purple-Orange",
        kind: PaletteKind::Sequential,
        colors: &[
            "#5B3794", "#7D439B", "#9953A1", "#B266A7", "#C87AAD", "#DB90B2", "#EBA8BA", "#F8C0C5",
            "#F8DCD9",
        ],
    },
    HclScheme {
        name: "Purple-Yellow",
        kind: PaletteKind::Sequential,
        colors: &[
            "#80146E", "#8145A0", "#6474B9", "#399AC2", "#34B8C0", "#6ACFBA", "#A4E0B7", "#D5ECC0",
            "#F5F2D8",
        ],
    },
    HclScheme {
        name: "Blue-Yellow",
        kind: PaletteKind::Sequential,
        colors: &[
            "#2D3184", "#09679A", "#0A92AC", "#43B5B8", "#77CFBE", "#A5E2C3", "#CBEDCA", "#E6F2D4",
            "#F3F1E4",
        ],
    },
    HclScheme {
        name: "Green-Yellow",
        kind: PaletteKind::Sequential,
        colors: &[
            "#006E37", "#478B53", "#74A56E", "#98BC88", "#B7D0A0", "#D1E0B6", "#E6EDCA", "#F3F4DB",
            "#F9F7EA",
        ],
    },
    HclScheme {
        name: "Red-Yellow",
        kind: PaletteKind::Sequential,
        colors: &[
            "#7D0112", "#94371D", "#AA592C", "#BD7940", "#CE9758", "#DDB472", "#E8CE8F", "#F0E4AF",
            "#F2F1E4",
        ],
    },
    HclScheme {
        name: "Heat",
        kind: PaletteKind::Sequential,
        colors: &[
            "#8E063B", "#AF4548", "#CB6D53", "#E08E5C", "#EEAB65", "#F5C36E", "#F5D579", "#EEE286",
            "#E2E6BD",
        ],
    },
    HclScheme {
        name: "Heat 2",
        kind: PaletteKind::Sequential,
        colors: &[
            "#D33F6A", "#DB595C", "#E1704C", "#E6853B", "#E99A2C", "#EAAF29", "#E8C33C", "#E5D75D",
            "#E2E6BD",
        ],
    },
    HclScheme {
        name: "Terrain",
        kind: PaletteKind::Sequential,
        colors: &[
            "#26A63A", "#6EAD1C", "#9BB306", "#C0B727", "#E1BB4E", "#FFC076", "#FFC59E", "#FFCCC5",
            "#F1F1F1",
        ],
    },
    HclScheme {
        name: "Terrain 2",
        kind: PaletteKind::Sequential,
        colors: &[
            "#027C1E", "#558D2D", "#7F9D43", "#A2AB5C", "#C0B878", "#D8C493", "#E9CEAE", "#F2D8C8",
            "#E2E2E2",
        ],
    },
    HclScheme {
        name: "Viridis",
        kind: PaletteKind::Sequential,
        colors: &[
            "#4B0055", "#403173", "#00588B", "#007B97", "#009B95", "#00B785", "#53CC67", "#B2DC3C",
            "#FDE333",
        ],
    },
    HclScheme {
        name: "Plasma",
        kind: PaletteKind::Sequential,
        colors: &[
            "#001889", "#5F008C", "#91008D", "#B62485", "#D24E71", "#E4774D", "#EDA200", "#E9CF00",
            "#DAFF47",
        ],
    },
    HclScheme {
        name: "Inferno",
        kind: PaletteKind::Sequential,
        colors: &[
            "#040404", "#2D1243", "#611163", "#961474", "#C53270", "#EB5C4C", "#F69422", "#F8C952",
            "#FFFE9E",
        ],
    },
    HclScheme {
        name: "Rocket",
        kind: PaletteKind::Sequential,
        colors: &[
            "#070707", "#3C033D", "#690056", "#970064", "#C30E62", "#E6464B", "#ED8353", "#F1B889",
            "#FDF5EB",
        ],
    },
    HclScheme {
        name: "Mako",
        kind: PaletteKind::Sequential,
        colors: &[
            "#070707", "#311A35", "#423460", "#375788", "#007FA8", "#00A5B3", "#48C2B4", "#A0DDC2",
            "#E0F7E1",
        ],
    },
    HclScheme {
        name: "Dark Mint",
        kind: PaletteKind::Sequential,
        colors: &[
            "#0E3F5C", "#1A566B", "#2A6D7A", "#3F8489", "#579C97", "#72B4A6", "#8FCCB4", "#AFE4C4",
            "#D1FBD4",
        ],
    },
    HclScheme {
        name: "Mint",
        kind: PaletteKind::Sequential,
        colors: &[
            "#005D67", "#006F73", "#1B817F", "#44948C", "#64A79A", "#81BBA9", "#9FCEBA", "#BDE1CD",
            "#E0F2E6",
        ],
    },
    HclScheme {
        name: "BluGrn",
        kind: PaletteKind::Sequential,
        colors: &[
            "#14505C", "#1E646B", "#2A7979", "#3A8E85", "#4CA38F", "#63B797", "#81CA9F", "#A6D9AC",
            "#C7E5BE",
        ],
    },
    HclScheme {
        name: "Teal",
        kind: PaletteKind::Sequential,
        colors: &[
            "#2A5676", "#336B88", "#3B809A", "#5095A8", "#67A9B6", "#7FBCC3", "#99CFD1", "#B3E1DE",
            "#D2EEEA",
        ],
    },
    HclScheme {
        name: "TealGrn",
        kind: PaletteKind::Sequential,
        colors: &[
            "#177F97", "#0092A1", "#00A4A8", "#0BB5AD", "#2EC6AF", "#4DD5AF", "#72E2AD", "#98EBAF",
            "#B7F1B2",
        ],
    },
    HclScheme {
        name: "Emrld",
        kind: PaletteKind::Sequential,
        colors: &[
            "#0B4151", "#005762", "#006E70", "#0A867B", "#329D84", "#58B48A", "#80CA90", "#A9DF97",
            "#D4F3A3",
        ],
    },
    HclScheme {
        name: "BluYl",
        kind: PaletteKind::Sequential,
        colors: &[
            "#2E4F79", "#1A6886", "#028190", "#1D9997", "#46B09B", "#70C69E", "#9CDAA1", "#CAEDA7",
            "#F9FFAF",
        ],
    },
    HclScheme {
        name: "ag_GrnYl",
        kind: PaletteKind::Sequential,
        colors: &[
            "#255668", "#066A75", "#007E7D", "#009380", "#17A77E", "#51B977", "#82CC6C", "#B5DD60",
            "#EDEF5C",
        ],
    },
    HclScheme {
        name: "Peach",
        kind: PaletteKind::Sequential,
        colors: &[
            "#EA4C3B", "#EE6544", "#F17B51", "#F48E61", "#F6A173", "#F8B287", "#F9C29C", "#FAD1B0",
            "#FADDC3",
        ],
    },
    HclScheme {
        name: "PinkYl",
        kind: PaletteKind::Sequential,
        colors: &[
            "#E24C80", "#E96677", "#EF7E71", "#F3946F", "#F6A972", "#F8BD7B", "#FAD18B", "#FBE39E",
            "#FDF6B5",
        ],
    },
    HclScheme {
        name: "Burg",
        kind: PaletteKind::Sequential,
        colors: &[
            "#67223F", "#81304E", "#9C3E5D", "#B74D6C", "#CB627B", "#D97C8C", "#E6959F", "#F4ADB3",
            "#FFC5C7",
        ],
    },
    HclScheme {
        name: "BurgYl",
        kind: PaletteKind::Sequential,
        colors: &[
            "#772C4B", "#8E3D54", "#A74F5A", "#BF625E", "#D6765D", "#E39068", "#EDAA7D", "#F4C499",
            "#F8DFC1",
        ],
    },
    HclScheme {
        name: "RedOr",
        kind: PaletteKind::Sequential,
        colors: &[
            "#B13F63", "#C24E63", "#D35D60", "#DD7060", "#E38566", "#E99870", "#EEAC7D", "#F3BE90",
            "#F5D1A8",
        ],
    },
    HclScheme {
        name: "OrYel",
        kind: PaletteKind::Sequential,
        colors: &[
            "#EF4868", "#F55D57", "#F5744D", "#F48848", "#F39B4C", "#F1AC59", "#EFBC6B", "#EDCB81",
            "#ECD999",
        ],
    },
    HclScheme {
        name: "Purp",
        kind: PaletteKind::Sequential,
        colors: &[
            "#645A9F", "#7A67B1", "#8F75C0", "#A385CB", "#B696D6", "#C9A7E2", "#DBB9EC", "#EBCCF6",
            "#F6E2FB",
        ],
    },
    HclScheme {
        name: "PurpOr",
        kind: PaletteKind::Sequential,
        colors: &[
            "#583C88", "#7C4598", "#9D50A6", "#B762AB", "#CC78AF", "#DE8FB3", "#EDA7BA", "#F7C0C5",
            "#F8DCD9",
        ],
    },
    HclScheme {
        name: "Sunset",
        kind: PaletteKind::Sequential,
        colors: &[
            "#704D9E", "#9A51A7", "#BC5AA9", "#D868A3", "#ED7C97", "#F6978A", "#F9B282", "#F8CD86",
            "#F3E79A",
        ],
    },
    HclScheme {
        name: "Magenta",
        kind: PaletteKind::Sequential,
        colors: &[
            "#6D1C68", "#853177", "#9E4387", "#B75597", "#CB6CA2", "#DB83AD", "#E99BB9", "#F4B2C5",
            "#F3CAD2",
        ],
    },
    HclScheme {
        name: "SunsetDark",
        kind: PaletteKind::Sequential,
        colors: &[
            "#7D1D67", "#A02074", "#C22B79", "#E13C77", "#F65A6D", "#FD806D", "#FFA076", "#FFBD88",
            "#FFD99F",
        ],
    },
    HclScheme {
        name: "ag_Sunset",
        kind: PaletteKind::Sequential,
        colors: &[
            "#4B1D91", "#80119A", "#A8139C", "#CA2A97", "#E54787", "#F16E6F", "#F3935F", "#F0B566",
            "#E7D39A",
        ],
    },
    HclScheme {
        name: "BrwnYl",
        kind: PaletteKind::Sequential,
        colors: &[
            "#541C3A", "#703048", "#8D4653", "#AA5C5A", "#BD7864", "#CA9578", "#D6B191", "#E1CBAE",
            "#EBE2CA",
        ],
    },
    HclScheme {
        name: "YlOrRd",
        kind: PaletteKind::Sequential,
        colors: &[
            "#7D0025", "#AF1100", "#DA3500", "#EE6700", "#F39300", "#F6B732", "#F9D67E", "#FDEEAE",
            "#FFFFC8",
        ],
    },
    HclScheme {
        name: "YlOrBr",
        kind: PaletteKind::Sequential,
        colors: &[
            "#682714", "#9A3F00", "#C75C00", "#E97D00", "#F2A400", "#F7C54C", "#FAE094", "#FDF4C6",
            "#FEFEE3",
        ],
    },
    HclScheme {
        name: "OrRd",
        kind: PaletteKind::Sequential,
        colors: &[
            "#88002D", "#B30F32", "#DD3B24", "#F16C39", "#FE945C", "#FFB681", "#FFD3A7", "#FFE9CC",
            "#FDF5EB",
        ],
    },
    HclScheme {
        name: "Oranges",
        kind: PaletteKind::Sequential,
        colors: &[
            "#802A07", "#AA3C00", "#D35000", "#ED6F00", "#F7921E", "#FDB16E", "#FFCDA1", "#FFE5CC",
            "#FEF5EC",
        ],
    },
    HclScheme {
        name: "YlGn",
        kind: PaletteKind::Sequential,
        colors: &[
            "#004533", "#006A48", "#278E57", "#4DAF5E", "#85C876", "#B5DC98", "#D8EDB7", "#F1F8D2",
            "#FEFEE3",
        ],
    },
    HclScheme {
        name: "YlGnBu",
        kind: PaletteKind::Sequential,
        colors: &[
            "#26185F", "#004C90", "#007EB3", "#00A0AE", "#18BDB0", "#85D5B7", "#BCE9C5", "#E3F8D4",
            "#FCFFDD",
        ],
    },
    HclScheme {
        name: "Reds",
        kind: PaletteKind::Sequential,
        colors: &[
            "#6D0026", "#9C0032", "#CC1A36", "#F3413A", "#FF755F", "#FF9E86", "#FFC1AD", "#FFDFD3",
            "#FCF5F2",
        ],
    },
    HclScheme {
        name: "RdPu",
        kind: PaletteKind::Sequential,
        colors: &[
            "#490062", "#76067D", "#AA1C97", "#DB36A9", "#ED70A9", "#FA9BB0", "#FFC0C0", "#FFDFD7",
            "#FCF5F2",
        ],
    },
    HclScheme {
        name: "PuRd",
        kind: PaletteKind::Sequential,
        colors: &[
            "#611300", "#990028", "#D50069", "#DE249E", "#DB6AC0", "#D699D6", "#D7BFE3", "#E3DEEE",
            "#F6F6FC",
        ],
    },
    HclScheme {
        name: "Purples",
        kind: PaletteKind::Sequential,
        colors: &[
            "#3D1778", "#583A99", "#715DAA", "#8B7EBB", "#A69DCC", "#BFBADD", "#D8D4EC", "#EDECF9",
            "#FCFBFF",
        ],
    },
    HclScheme {
        name: "PuBuGn",
        kind: PaletteKind::Sequential,
        colors: &[
            "#004533", "#006459", "#00828B", "#0096B8", "#76A6D0", "#B1B8DF", "#D7CEE9", "#F0E4F2",
            "#FFF7FD",
        ],
    },
    HclScheme {
        name: "PuBu",
        kind: PaletteKind::Sequential,
        colors: &[
            "#0E3F5C", "#055987", "#1173B2", "#5C8AC2", "#89A2CE", "#ADBADA", "#CBD2E7", "#E5E8F3",
            "#F8F9FF",
        ],
    },
    HclScheme {
        name: "Greens",
        kind: PaletteKind::Sequential,
        colors: &[
            "#004616", "#16682B", "#30893B", "#50A84F", "#81C07A", "#A8D69F", "#CAE8C1", "#E4F5DE",
            "#F6FBF4",
        ],
    },
    HclScheme {
        name: "BuGn",
        kind: PaletteKind::Sequential,
        colors: &[
            "#1B4414", "#176A31", "#009052", "#32AD82", "#70C5AC", "#A0DACD", "#C6EAE5", "#E3F5F5",
            "#F2FBFC",
        ],
    },
    HclScheme {
        name: "GnBu",
        kind: PaletteKind::Sequential,
        colors: &[
            "#2F327D", "#0064A5", "#0090BA", "#00B1BC", "#54CABE", "#98DEC4", "#C7ECD0", "#E6F5DF",
            "#F5F8EA",
        ],
    },
    HclScheme {
        name: "BuPu",
        kind: PaletteKind::Sequential,
        colors: &[
            "#540046", "#6E2072", "#8346A1", "#8674B8", "#9099CA", "#A3BAD9", "#BED6E6", "#DBECF3",
            "#F2FBFC",
        ],
    },
    HclScheme {
        name: "Blues",
        kind: PaletteKind::Sequential,
        colors: &[
            "#273871", "#305596", "#3573B9", "#5C90C6", "#7FABD3", "#A1C4E0", "#C1DBEC", "#DEEEF7",
            "#F4FAFE",
        ],
    },
    HclScheme {
        name: "Lajolla",
        kind: PaletteKind::Sequential,
        colors: &[
            "#FCFFC9", "#F0E298", "#E8C167", "#E09D34", "#D67500", "#B75437", "#913640", "#631C37",
            "#1D0B14",
        ],
    },
    HclScheme {
        name: "Turku",
        kind: PaletteKind::Sequential,
        colors: &[
            "#FFE9EA", "#FFC9BE", "#EAAD89", "#BC9972", "#928261", "#6C6852", "#4B4C40", "#2C2E2A",
            "#040404",
        ],
    },
    HclScheme {
        name: "Hawaii",
        kind: PaletteKind::Sequential,
        colors: &[
            "#8B0069", "#9D3051", "#A75529", "#A77700", "#9A9800", "#80B74D", "#5DD291", "#55E9CF",
            "#B0F4FA",
        ],
    },
    HclScheme {
        name: "Batlow",
        kind: PaletteKind::Sequential,
        colors: &[
            "#201158", "#003E5F", "#005E5E", "#00784C", "#578B21", "#A89800", "#E89E6B", "#FFADC1",
            "#FFCEF4",
        ],
    },
    HclScheme {
        name: "Blue-Red",
        kind: PaletteKind::Diverging,
        colors: &[
            "#023FA5", "#6A76B2", "#A1A6C8", "#CBCDD9", "#E2E2E2", "#DBC9CC", "#CA9CA4", "#B16273",
            "#8E063B",
        ],
    },
    HclScheme {
        name: "Blue-Red 2",
        kind: PaletteKind::Diverging,
        colors: &[
            "#4A6FE3", "#788CE1", "#9DA8E2", "#C0C5E3", "#E2E2E2", "#E6BCC3", "#E495A5", "#DD6D87",
            "#D33F6A",
        ],
    },
    HclScheme {
        name: "Blue-Red 3",
        kind: PaletteKind::Diverging,
        colors: &[
            "#002F70", "#3167BB", "#879FDB", "#C8D2F1", "#F6F6F6", "#F4C8C8", "#DA8A8B", "#AE4647",
            "#5F1415",
        ],
    },
    HclScheme {
        name: "Red-Green",
        kind: PaletteKind::Diverging,
        colors: &[
            "#841859", "#D05196", "#F398C4", "#FFD0E8", "#F6F6F6", "#C1E9C1", "#7CC57D", "#129416",
            "#005600",
        ],
    },
    HclScheme {
        name: "Purple-Green",
        kind: PaletteKind::Diverging,
        colors: &[
            "#492050", "#90529C", "#C490CF", "#E4CAE9", "#F1F1F1", "#BCDABC", "#72B173", "#2C792D",
            "#023903",
        ],
    },
    HclScheme {
        name: "Purple-Brown",
        kind: PaletteKind::Diverging,
        colors: &[
            "#312A56", "#665C9E", "#9C92DF", "#D0CAF8", "#F9F9F9", "#F1C7AE", "#CD8D5A", "#8D5928",
            "#492900",
        ],
    },
    HclScheme {
        name: "Green-Brown",
        kind: PaletteKind::Diverging,
        colors: &[
            "#004B40", "#00897B", "#2EBEB0", "#A9E4DC", "#F6F6F6", "#EED5B8", "#CBA46C", "#966D12",
            "#533600",
        ],
    },
    HclScheme {
        name: "Blue-Yellow 2",
        kind: PaletteKind::Diverging,
        colors: &[
            "#4F53B7", "#7E80C4", "#AAABD5", "#D1D2E5", "#F1F1F1", "#D6D4C1", "#B5AF80", "#918923",
            "#6B6100",
        ],
    },
    HclScheme {
        name: "Blue-Yellow 3",
        kind: PaletteKind::Diverging,
        colors: &[
            "#9FA2FF", "#C0C2FF", "#D7D9FF", "#E7E8FF", "#F1F1F1", "#F5EEB8", "#EAE191", "#D7CC5F",
            "#BAAE00",
        ],
    },
    HclScheme {
        name: "Green-Orange",
        kind: PaletteKind::Diverging,
        colors: &[
            "#11C638", "#66CE70", "#95D69A", "#BDDDBF", "#E2E2E2", "#EBCFBD", "#F0BC95", "#F1AA66",
            "#EF9708",
        ],
    },
    HclScheme {
        name: "Cyan-Magenta",
        kind: PaletteKind::Diverging,
        colors: &[
            "#0FCFC0", "#89DBD0", "#BCE5DF", "#DFECEA", "#F1F1F1", "#F2E6ED", "#F5D3E7", "#F6BBDE",
            "#F79CD4",
        ],
    },
    HclScheme {
        name: "Tropic",
        kind: PaletteKind::Diverging,
        colors: &[
            "#009B9F", "#00B0B3", "#7DC5C7", "#BADADC", "#F1F1F1", "#E8CDDE", "#DEA9CC", "#D385BB",
            "#C75DAA",
        ],
    },
    HclScheme {
        name: "Broc",
        kind: PaletteKind::Diverging,
        colors: &[
            "#002B4B", "#05557C", "#6483A0", "#A9B8C8", "#F9F9F9", "#B8B8A1", "#838254", "#545300",
            "#292800",
        ],
    },
    HclScheme {
        name: "Cork",
        kind: PaletteKind::Diverging,
        colors: &[
            "#00294D", "#1E5A89", "#6A8DB7", "#B1C1D8", "#F1F1F1", "#ADC7AA", "#659760", "#246318",
            "#002F00",
        ],
    },
    HclScheme {
        name: "Vik",
        kind: PaletteKind::Diverging,
        colors: &[
            "#002E60", "#005E95", "#5A90BB", "#AAC2DD", "#F1F1F1", "#D3BCA1", "#A9854D", "#784F00",
            "#3E2000",
        ],
    },
    HclScheme {
        name: "Berlin",
        kind: PaletteKind::Diverging,
        colors: &[
            "#7FBFF5", "#0080BD", "#004B73", "#00263C", "#111111", "#3B1917", "#713430", "#BA5C56",
            "#F8A29E",
        ],
    },
    HclScheme {
        name: "Lisbon",
        kind: PaletteKind::Diverging,
        colors: &[
            "#E2FCFF", "#93BFE8", "#65829D", "#3B4958", "#181818", "#494933", "#828156", "#BFBD7D",
            "#FCFCD3",
        ],
    },
    HclScheme {
        name: "Tofino",
        kind: PaletteKind::Diverging,
        colors: &[
            "#D6E0FF", "#99A5E0", "#666E9A", "#373D58", "#111111", "#2D4424", "#557A47", "#82B56F",
            "#C2EFB4",
        ],
    },
    HclScheme {
        name: "ArmyRose",
        kind: PaletteKind::Diverging,
        colors: &[
            "#D66982", "#DD899A", "#E5A9B4", "#F3C9D1", "#F8FCE3", "#D6DDAF", "#B5BE7E", "#96A04A",
            "#798233",
        ],
    },
    HclScheme {
        name: "Earth",
        kind: PaletteKind::Diverging,
        colors: &[
            "#A36B2B", "#B48B50", "#C6AA74", "#D9CA9A", "#EDEAC2", "#C4CFC0", "#94B9A7", "#57A29E",
            "#2686A0",
        ],
    },
    HclScheme {
        name: "Fall",
        kind: PaletteKind::Diverging,
        colors: &[
            "#3C5941", "#667D5E", "#94A37D", "#C5CA9F", "#FBF2C4", "#E8CE9C", "#DBA870", "#D18046",
            "#C7522B",
        ],
    },
    HclScheme {
        name: "Geyser",
        kind: PaletteKind::Diverging,
        colors: &[
            "#008585", "#60A08D", "#9BBAA0", "#C7D6B2", "#FBF2C4", "#EACD96", "#DEA868", "#D37F40",
            "#C7522B",
        ],
    },
    HclScheme {
        name: "TealRose",
        kind: PaletteKind::Diverging,
        colors: &[
            "#009593", "#63A993", "#9FBCA4", "#C7D2B8", "#EFE9C9", "#E1CBAD", "#D9AB90", "#D5877C",
            "#D35C79",
        ],
    },
    HclScheme {
        name: "Temps",
        kind: PaletteKind::Diverging,
        colors: &[
            "#089392", "#29AD8E", "#6CC382", "#B2D387", "#EAE29C", "#EAC17A", "#E99F69", "#E4796D",
            "#CF597E",
        ],
    },
    HclScheme {
        name: "PuOr",
        kind: PaletteKind::Diverging,
        colors: &[
            "#743700", "#BB6A00", "#F29E51", "#FFD1A8", "#F9F9F9", "#D0CEDE", "#9792BE", "#594CA0",
            "#1C0D51",
        ],
    },
    HclScheme {
        name: "RdBu",
        kind: PaletteKind::Diverging,
        colors: &[
            "#611300", "#BD3200", "#DF8271", "#EFC6C1", "#F9F9F9", "#CCDEEB", "#6FAFD1", "#0079B3",
            "#003560",
        ],
    },
    HclScheme {
        name: "RdGy",
        kind: PaletteKind::Diverging,
        colors: &[
            "#68001D", "#BD310D", "#E28259", "#F1C7AF", "#F9F9F9", "#CFCFCF", "#9B9B9B", "#656565",
            "#303030",
        ],
    },
    HclScheme {
        name: "PiYG",
        kind: PaletteKind::Diverging,
        colors: &[
            "#90005D", "#D24896", "#EA99C0", "#F7D4E3", "#F9F9F9", "#CDECBB", "#94C96E", "#5C990D",
            "#315D00",
        ],
    },
    HclScheme {
        name: "PRGn",
        kind: PaletteKind::Diverging,
        colors: &[
            "#410E48", "#873D93", "#B085B9", "#D6C5DA", "#F6F6F6", "#C3E6C3", "#7CBF7C", "#408641",
            "#174417",
        ],
    },
    HclScheme {
        name: "BrBG",
        kind: PaletteKind::Diverging,
        colors: &[
            "#533600", "#986D00", "#D1A358", "#F2D4B0", "#F6F6F6", "#B8DFD9", "#67B2A9", "#007B71",
            "#003D34",
        ],
    },
    HclScheme {
        name: "RdYlBu",
        kind: PaletteKind::Diverging,
        colors: &[
            "#A51122", "#DE5400", "#EB9C00", "#F4D481", "#FEFDBE", "#C9DDC9", "#69BBAB", "#008EA8",
            "#324DA0",
        ],
    },
    HclScheme {
        name: "RdYlGn",
        kind: PaletteKind::Diverging,
        colors: &[
            "#A51122", "#DE5400", "#EB9C00", "#F4D481", "#FEFDBE", "#CAE181", "#85BC47", "#42903C",
            "#006228",
        ],
    },
    HclScheme {
        name: "Spectral",
        kind: PaletteKind::Diverging,
        colors: &[
            "#A71B4B", "#DE5925", "#F39B29", "#FBD476", "#FEFDBE", "#A5E8AD", "#22C4B3", "#0090B5",
            "#584B9F",
        ],
    },
    HclScheme {
        name: "Zissou 1",
        kind: PaletteKind::Diverging,
        colors: &[
            "#3B99B1", "#45ADA3", "#7CBA96", "#ADC491", "#EACB2B", "#E9AE1D", "#E78F0A", "#EA6900",
            "#F5191C",
        ],
    },
    HclScheme {
        name: "Cividis",
        kind: PaletteKind::Diverging,
        colors: &[
            "#00214E", "#04356E", "#3E4C6E", "#5E6374", "#7C7C7C", "#9D9678", "#BFB170", "#E1CD60",
            "#FFE93F",
        ],
    },
    HclScheme {
        name: "Roma",
        kind: PaletteKind::Diverging,
        colors: &[
            "#7D0112", "#A9620E", "#C5A341", "#CDD782", "#D6EFCF", "#89D3B6", "#00AAAB", "#0077A3",
            "#1F28A2",
        ],
    },
];
