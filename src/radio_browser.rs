//! Free open-source Radio Browser (`radio-browser.info`) HTTPS directory client and quality ranker.
//!
//! Uses Windows' built-in `winhttp.dll` for HTTPS JSON queries with zero external crate bloat,
//! groups multi-bitrate/codec feeds for the same station together, and always ranks each station's
//! highest M-CR510-compatible stream quality first (`variants[0]`).

use std::collections::{BTreeMap, HashSet};
use std::sync::mpsc::{self, Receiver};
use std::thread;

use eframe::egui;
use serde::{Deserialize, Serialize};

const MIRRORS: [&str; 3] = [
    "de1.api.radio-browser.info",
    "de2.api.radio-browser.info",
    "all.api.radio-browser.info",
];
const MAX_HTTP_BODY_BYTES: usize = 4 * 1024 * 1024;
const DEFAULT_LIMIT: usize = 180;

/// Raw station record deserialized from Radio Browser `/json/stations/search`.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct RadioStationRaw {
    pub stationuuid: String,
    pub name: String,
    pub url: String,
    pub url_resolved: String,
    pub homepage: String,
    pub tags: String,
    pub country: String,
    pub countrycode: String,
    pub state: String,
    pub language: String,
    pub codec: String,
    pub bitrate: u32,
    pub votes: u32,
    pub clickcount: u32,
    pub hls: u8,
}

/// One concrete playable stream variant belonging to a grouped station.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StreamVariant {
    pub stationuuid: String,
    pub url: String,
    pub codec: String,
    pub bitrate: u32,
    pub is_http: bool,
    pub is_hls: bool,
    pub votes: u32,
    pub clickcount: u32,
}

impl StreamVariant {
    /// Returns `true` if the variant URL uses `http://` or `https://`.
    pub fn is_supported_scheme(&self) -> bool {
        let trimmed = self.url.trim();
        trimmed.starts_with("http://") || trimmed.starts_with("https://")
    }

    /// Returns `true` if the 2013 Marantz M-CR510 can play this stream directly or via HTTPS downgrade/relay.
    pub fn is_mcr510_compatible(&self) -> bool {
        self.is_supported_scheme() && !self.is_hls && is_compatible_codec(&self.codec)
    }

    /// Formats a concise badge string such as `"FLAC · Lossless"` or `"MP3 · 320 kbps"`.
    pub fn quality_label(&self) -> String {
        let codec = if self.codec.trim().is_empty() {
            "AUDIO"
        } else {
            self.codec.trim()
        };
        if matches!(codec.to_ascii_uppercase().as_str(), "FLAC" | "WAV") {
            if self.bitrate > 0 {
                format!("{codec} · Lossless ({} kbps)", self.bitrate)
            } else {
                format!("{codec} · Lossless")
            }
        } else if self.bitrate > 0 {
            format!("{codec} · {} kbps", self.bitrate)
        } else {
            codec.to_string()
        }
    }

    /// Formats a compact pill label for list rows such as `"MP3 320k"` or `"FLAC"`.
    pub fn short_badge(&self) -> String {
        let codec = if self.codec.trim().is_empty() {
            "AUDIO"
        } else {
            self.codec.trim()
        };
        let upper = codec.to_ascii_uppercase();
        if matches!(upper.as_str(), "FLAC" | "WAV") {
            upper
        } else if self.bitrate > 0 {
            format!("{upper} {}k", self.bitrate)
        } else {
            upper
        }
    }
}

/// Deduplicated radio station combining all discovered stream qualities (index `0` = best quality).
#[derive(Debug, Clone)]
pub struct RadioStationGroup {
    pub id: String,
    pub name: String,
    pub country: String,
    pub countrycode: String,
    pub state: String,
    pub language: String,
    pub tags: Vec<String>,
    pub homepage: String,
    pub total_votes: u32,
    pub total_clicks: u32,
    /// Sorted descending by [`quality_score`] so index `0` is always the best quality.
    pub variants: Vec<StreamVariant>,
}

impl RadioStationGroup {
    pub fn best_variant(&self) -> &StreamVariant {
        &self.variants[0]
    }

    pub fn joined_tags(&self) -> String {
        self.tags.join(", ")
    }
}

/// Selectable codec filter in the Web Radio Browser toolbar.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum CodecFilter {
    #[default]
    All,
    Mp3,
    Flac,
}

impl CodecFilter {
    pub fn all() -> &'static [CodecFilter] {
        &[CodecFilter::All, CodecFilter::Mp3, CodecFilter::Flac]
    }

    pub fn label(self) -> &'static str {
        match self {
            CodecFilter::All => "All",
            CodecFilter::Mp3 => "MP3",
            CodecFilter::Flac => "FLAC",
        }
    }

    fn api_param(self) -> Option<&'static str> {
        match self {
            CodecFilter::All => None,
            CodecFilter::Mp3 => Some("MP3"),
            CodecFilter::Flac => Some("FLAC"),
        }
    }

    fn matches(self, codec: &str) -> bool {
        let upper = codec.trim().to_ascii_uppercase();
        match self {
            CodecFilter::All => true,
            CodecFilter::Mp3 => upper == "MP3",
            CodecFilter::Flac => upper == "FLAC",
        }
    }
}

/// Minimum stream bitrate threshold filter.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum MinBitrateFilter {
    #[default]
    Any,
    Kbps128,
    Kbps192,
    Kbps256,
    Lossless,
}

impl MinBitrateFilter {
    pub fn all() -> &'static [MinBitrateFilter] {
        &[
            MinBitrateFilter::Any,
            MinBitrateFilter::Kbps128,
            MinBitrateFilter::Kbps192,
            MinBitrateFilter::Kbps256,
            MinBitrateFilter::Lossless,
        ]
    }

    pub fn label(self) -> &'static str {
        match self {
            MinBitrateFilter::Any => "Any",
            MinBitrateFilter::Kbps128 => "128k+",
            MinBitrateFilter::Kbps192 => "192k+",
            MinBitrateFilter::Kbps256 => "256k+",
            MinBitrateFilter::Lossless => "FLAC",
        }
    }

    fn min_kbps(self) -> Option<u32> {
        match self {
            MinBitrateFilter::Any | MinBitrateFilter::Lossless => None,
            MinBitrateFilter::Kbps128 => Some(128),
            MinBitrateFilter::Kbps192 => Some(192),
            MinBitrateFilter::Kbps256 => Some(256),
        }
    }

    fn matches(self, variant: &StreamVariant) -> bool {
        let upper = variant.codec.trim().to_ascii_uppercase();
        let is_lossless = matches!(upper.as_str(), "FLAC" | "WAV");
        match self {
            MinBitrateFilter::Any => true,
            MinBitrateFilter::Kbps128 => is_lossless || variant.bitrate >= 128,
            MinBitrateFilter::Kbps192 => is_lossless || variant.bitrate >= 192,
            MinBitrateFilter::Kbps256 => is_lossless || variant.bitrate >= 256,
            MinBitrateFilter::Lossless => is_lossless,
        }
    }
}

/// Result list sort order.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum RadioSort {
    #[default]
    Popular,
    BestQuality,
    TopVoted,
    Name,
}

impl RadioSort {
    pub fn all() -> &'static [RadioSort] {
        &[
            RadioSort::Popular,
            RadioSort::BestQuality,
            RadioSort::TopVoted,
            RadioSort::Name,
        ]
    }

    pub fn label(self) -> &'static str {
        match self {
            RadioSort::Popular => "Popular",
            RadioSort::BestQuality => "Best Quality",
            RadioSort::TopVoted => "Top Voted",
            RadioSort::Name => "Name (A–Z)",
        }
    }

    fn api_order(self) -> (&'static str, bool) {
        match self {
            RadioSort::Popular => ("clickcount", true),
            RadioSort::BestQuality => ("bitrate", true),
            RadioSort::TopVoted => ("votes", true),
            RadioSort::Name => ("name", false),
        }
    }
}

/// Active search & filter parameters for querying Radio Browser.
#[derive(Debug, Clone)]
pub struct RadioSearchQuery {
    pub name: String,
    pub tag: String,
    pub countrycode: String,
    pub codec: CodecFilter,
    pub min_bitrate: MinBitrateFilter,
    pub sort: RadioSort,
    pub http_only: bool,
    pub limit: usize,
}

impl Default for RadioSearchQuery {
    fn default() -> Self {
        Self {
            name: String::new(),
            tag: String::new(),
            countrycode: String::new(),
            codec: CodecFilter::All,
            min_bitrate: MinBitrateFilter::Any,
            sort: RadioSort::Popular,
            http_only: true,
            limit: DEFAULT_LIMIT,
        }
    }
}

/// Locally bookmarked web radio station saved in `AppConfig`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct SavedWebStation {
    pub name: String,
    pub country: String,
    pub countrycode: String,
    pub tags: String,
    pub homepage: String,
    pub url: String,
    pub codec: String,
    pub bitrate: u32,
}

impl Default for SavedWebStation {
    fn default() -> Self {
        Self {
            name: String::new(),
            country: String::new(),
            countrycode: String::new(),
            tags: String::new(),
            homepage: String::new(),
            url: String::new(),
            codec: "MP3".to_string(),
            bitrate: 128,
        }
    }
}

impl SavedWebStation {
    pub fn from_group(group: &RadioStationGroup, variant: &StreamVariant) -> Self {
        Self {
            name: group.name.clone(),
            country: group.country.clone(),
            countrycode: group.countrycode.clone(),
            tags: group.joined_tags(),
            homepage: group.homepage.clone(),
            url: variant.url.clone(),
            codec: variant.codec.clone(),
            bitrate: variant.bitrate,
        }
    }

    /// Converts a local bookmark back into a single-variant `RadioStationGroup` for unified display.
    pub fn to_group(&self, idx: usize) -> RadioStationGroup {
        let is_http = self.url.trim().starts_with("http://");
        RadioStationGroup {
            id: format!("saved-{idx}-{}", self.url),
            name: self.name.clone(),
            country: self.country.clone(),
            countrycode: self.countrycode.clone(),
            state: String::new(),
            language: String::new(),
            tags: self
                .tags
                .split(',')
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string)
                .collect(),
            homepage: self.homepage.clone(),
            total_votes: 0,
            total_clicks: 0,
            variants: vec![StreamVariant {
                stationuuid: String::new(),
                url: self.url.clone(),
                codec: self.codec.clone(),
                bitrate: self.bitrate,
                is_http,
                is_hls: false,
                votes: 0,
                clickcount: 0,
            }],
        }
    }
}

/// Returns `true` if the stream codec matches what the Marantz M-CR510 DLNA renderer supports.
///
/// Raw ADTS AAC/AAC+ live radio streams (`audio/aac`, `audio/aacp`) trigger a `File Format Error`
/// on the 2013 M-CR510 (its `GetProtocolInfo` Sink only accepts `AAC_ISO` inside MP4/M4A file
/// containers), so only `MP3`, `FLAC`, `WAV`, and `WMA` streams are marked compatible.
pub fn is_compatible_codec(codec: &str) -> bool {
    matches!(
        codec.trim().to_ascii_uppercase().as_str(),
        "MP3" | "FLAC" | "WAV" | "WMA"
    )
}

/// Ordering key ranking highest compatible quality first.
///
/// Order: `(compatible, lossless, bitrate_kbps, codec_tier, is_plain_http, votes)`.
pub fn quality_score(variant: &StreamVariant) -> (u8, u8, u32, u8, u8, u32) {
    let upper = variant.codec.trim().to_ascii_uppercase();
    let is_lossless = matches!(upper.as_str(), "FLAC" | "WAV");
    let codec_tier = match upper.as_str() {
        "FLAC" | "WAV" => 3,
        "MP3" => 2,
        "WMA" => 1,
        _ => 0,
    };
    (
        u8::from(variant.is_mcr510_compatible()),
        u8::from(is_lossless),
        variant.bitrate,
        codec_tier,
        u8::from(variant.is_http),
        variant.votes,
    )
}

/// Builds a canonical grouping key so multi-bitrate feeds of one station merge into a quality picker.
fn station_group_key(name: &str, countrycode: &str) -> (String, String) {
    let tokens: Vec<String> = name
        .split_whitespace()
        .map(|t| {
            t.trim_matches(|c: char| matches!(c, '(' | ')' | '[' | ']' | '-' | '|'))
                .to_ascii_lowercase()
        })
        .filter(|t| !t.is_empty())
        .collect();

    let mut trimmed = tokens;
    let mut saw_bitrate_unit = false;
    while let Some(last) = trimmed.last() {
        let is_unit_or_tag =
            matches!(last.as_str(), "hq" | "lq" | "hd" | "kbps" | "kb/s" | "mp3" | "aac" | "flac");
        let is_compact_bitrate = (last.ends_with("kbps") || last.ends_with('k'))
            && !last.is_empty()
            && last
                .trim_end_matches("kbps")
                .trim_end_matches('k')
                .chars()
                .all(|c| c.is_ascii_digit());
        let is_preceded_number =
            saw_bitrate_unit && last.chars().all(|c| c.is_ascii_digit());
        if (is_unit_or_tag || is_compact_bitrate || is_preceded_number) && trimmed.len() > 1 {
            saw_bitrate_unit = matches!(last.as_str(), "kbps" | "kb/s");
            trimmed.pop();
        } else {
            break;
        }
    }

    (trimmed.join(" "), countrycode.trim().to_ascii_uppercase())
}

/// Filters, groups by station, sorts each station's qualities best-first, and sorts the station list.
pub fn group_and_rank_stations(
    raw: Vec<RadioStationRaw>,
    query: &RadioSearchQuery,
) -> Vec<RadioStationGroup> {
    struct Acc {
        name: String,
        country: String,
        countrycode: String,
        state: String,
        language: String,
        tags: Vec<String>,
        tag_seen: HashSet<String>,
        homepage: String,
        total_votes: u32,
        total_clicks: u32,
        variants: Vec<StreamVariant>,
        url_seen: HashSet<String>,
    }

    let mut groups: BTreeMap<(String, String), Acc> = BTreeMap::new();

    for item in raw {
        let decoded_name = crate::http_api::decode_receiver_text(&item.name);
        let name = decoded_name.split_whitespace().collect::<Vec<_>>().join(" ");
        if name.is_empty() {
            continue;
        }
        let chosen_url = if !item.url_resolved.trim().is_empty() {
            item.url_resolved.trim().to_string()
        } else {
            item.url.trim().to_string()
        };
        if chosen_url.is_empty() {
            continue;
        }

        let path_no_query = chosen_url
            .split('?')
            .next()
            .unwrap_or(&chosen_url)
            .to_ascii_lowercase();
        let is_http = chosen_url.starts_with("http://");
        let is_hls = item.hls == 1 || path_no_query.ends_with(".m3u8");
        let codec = if path_no_query.ends_with(".aac") || path_no_query.ends_with(".aacp") {
            "AAC".to_string()
        } else {
            item.codec.trim().to_ascii_uppercase()
        };
        let variant = StreamVariant {
            stationuuid: item.stationuuid,
            url: chosen_url.clone(),
            codec,
            bitrate: item.bitrate,
            is_http,
            is_hls,
            votes: item.votes,
            clickcount: item.clickcount,
        };

        if query.http_only && !variant.is_mcr510_compatible() {
            continue;
        }
        if !query.codec.matches(&variant.codec) {
            continue;
        }
        if !query.min_bitrate.matches(&variant) {
            continue;
        }

        let key = station_group_key(&name, &item.countrycode);
        let acc = groups.entry(key).or_insert_with(|| Acc {
            name: name.clone(),
            country: item.country.trim().to_string(),
            countrycode: item.countrycode.trim().to_ascii_uppercase(),
            state: item.state.trim().to_string(),
            language: item.language.trim().to_string(),
            tags: Vec::new(),
            tag_seen: HashSet::new(),
            homepage: item.homepage.trim().to_string(),
            total_votes: 0,
            total_clicks: 0,
            variants: Vec::new(),
            url_seen: HashSet::new(),
        });

        if acc.homepage.is_empty() && !item.homepage.trim().is_empty() {
            acc.homepage = item.homepage.trim().to_string();
        }
        if acc.state.is_empty() && !item.state.trim().is_empty() {
            acc.state = item.state.trim().to_string();
        }
        if acc.language.is_empty() && !item.language.trim().is_empty() {
            acc.language = item.language.trim().to_string();
        }
        for t in item.tags.split(',').map(str::trim).filter(|s| !s.is_empty()) {
            let low = t.to_ascii_lowercase();
            if acc.tag_seen.insert(low) && acc.tags.len() < 8 {
                acc.tags.push(t.to_string());
            }
        }
        acc.total_votes = acc.total_votes.saturating_add(item.votes);
        acc.total_clicks = acc.total_clicks.saturating_add(item.clickcount);

        if acc.url_seen.insert(chosen_url) {
            acc.variants.push(variant);
        }
    }

    let mut out: Vec<RadioStationGroup> = groups
        .into_values()
        .filter_map(|mut acc| {
            if acc.variants.is_empty() {
                return None;
            }
            acc.variants
                .sort_by_key(|a| std::cmp::Reverse(quality_score(a)));
            let id = if acc.variants[0].stationuuid.is_empty() {
                acc.variants[0].url.clone()
            } else {
                acc.variants[0].stationuuid.clone()
            };
            Some(RadioStationGroup {
                id,
                name: acc.name,
                country: acc.country,
                countrycode: acc.countrycode,
                state: acc.state,
                language: acc.language,
                tags: acc.tags,
                homepage: acc.homepage,
                total_votes: acc.total_votes,
                total_clicks: acc.total_clicks,
                variants: acc.variants,
            })
        })
        .collect();

    match query.sort {
        RadioSort::Popular => out.sort_by(|a, b| {
            b.total_clicks
                .cmp(&a.total_clicks)
                .then_with(|| quality_score(b.best_variant()).cmp(&quality_score(a.best_variant())))
        }),
        RadioSort::BestQuality => out.sort_by(|a, b| {
            quality_score(b.best_variant())
                .cmp(&quality_score(a.best_variant()))
                .then_with(|| b.total_clicks.cmp(&a.total_clicks))
        }),
        RadioSort::TopVoted => out.sort_by(|a, b| {
            b.total_votes
                .cmp(&a.total_votes)
                .then_with(|| quality_score(b.best_variant()).cmp(&quality_score(a.best_variant())))
        }),
        RadioSort::Name => out.sort_by(|a, b| {
            a.name
                .to_ascii_lowercase()
                .cmp(&b.name.to_ascii_lowercase())
        }),
    }

    out
}

fn percent_encode_query(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for byte in input.as_bytes() {
        match *byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(*byte as char);
            }
            b' ' => out.push_str("%20"),
            b => out.push_str(&format!("%{b:02X}")),
        }
    }
    out
}

/// Builds the Radio Browser `/json/stations/search?...` request path from `query`.
pub fn build_search_path(query: &RadioSearchQuery) -> String {
    let (order, reverse) = query.sort.api_order();
    let limit = query.limit.clamp(20, 250);
    let mut params = vec![
        "hidebroken=true".to_string(),
        format!("order={order}"),
        format!("reverse={reverse}"),
        format!("limit={limit}"),
    ];
    if !query.name.trim().is_empty() {
        params.push(format!("name={}", percent_encode_query(query.name.trim())));
    }
    if !query.tag.trim().is_empty() {
        params.push(format!("tag={}", percent_encode_query(query.tag.trim())));
    }
    if !query.countrycode.trim().is_empty() {
        params.push(format!(
            "countrycode={}",
            percent_encode_query(&query.countrycode.trim().to_ascii_uppercase())
        ));
    }
    if let Some(codec) = query.codec.api_param() {
        params.push(format!("codec={codec}"));
    }
    if let Some(kbps) = query.min_bitrate.min_kbps() {
        params.push(format!("bitrateMin={kbps}"));
    }
    format!("/json/stations/search?{}", params.join("&"))
}

/// Fetches Radio Browser stations asynchronously on a worker thread (or curated catalog in Demo Mode).
pub fn search_stations_async(
    ctx: egui::Context,
    query: RadioSearchQuery,
    demo_mode: bool,
) -> Receiver<Result<Vec<RadioStationGroup>, String>> {
    let (tx, rx) = mpsc::channel();
    thread::spawn(move || {
        let result = if demo_mode {
            Ok(demo_stations(&query))
        } else {
            search_stations_blocking(&query)
        };
        let _ = tx.send(result);
        ctx.request_repaint();
    });
    rx
}

/// Executes a synchronous Radio Browser search across mirrors until one succeeds.
pub fn search_stations_blocking(query: &RadioSearchQuery) -> Result<Vec<RadioStationGroup>, String> {
    let path = build_search_path(query);
    let mut errors = Vec::with_capacity(MIRRORS.len());
    for mirror in MIRRORS {
        match https_get(mirror, &path) {
            Ok(body) => {
                let raw: Vec<RadioStationRaw> = serde_json::from_str(&body)
                    .map_err(|e| format!("Failed to parse Radio Browser JSON from {mirror}: {e}"))?;
                return Ok(group_and_rank_stations(raw, query));
            }
            Err(e) => {
                errors.push(format!("{mirror}: {e}"));
            }
        }
    }
    let summary = if errors.is_empty() {
        "no Radio Browser mirrors queried".to_string()
    } else {
        errors.join("; ")
    };
    Err(format!("Radio Browser search failed ({summary})"))
}

/// Reports a station click to Radio Browser in the background per API community guidelines.
pub fn report_station_click_async(stationuuid: String) {
    let uuid = stationuuid.trim().to_string();
    if uuid.is_empty()
        || uuid.starts_with("demo-")
        || !uuid
            .chars()
            .all(|c| c.is_ascii_hexdigit() || c == '-')
    {
        return;
    }
    thread::spawn(move || {
        let path = format!("/json/url/{uuid}");
        for mirror in MIRRORS {
            if https_get(mirror, &path).is_ok() {
                break;
            }
        }
    });
}

fn demo_stations(query: &RadioSearchQuery) -> Vec<RadioStationGroup> {
    let catalog = vec![
        RadioStationRaw {
            stationuuid: "demo-rp-flac".into(),
            name: "Radio Paradise (Main Mix)".into(),
            url_resolved: "http://stream.radioparadise.com/flac".into(),
            homepage: "https://radioparadise.com".into(),
            tags: "eclectic, rock, indie, audiophile".into(),
            country: "United States".into(),
            countrycode: "US".into(),
            state: "California".into(),
            language: "english".into(),
            codec: "FLAC".into(),
            bitrate: 900,
            votes: 18420,
            clickcount: 95400,
            ..Default::default()
        },
        RadioStationRaw {
            stationuuid: "demo-rp-mp3320".into(),
            name: "Radio Paradise (Main Mix)".into(),
            url_resolved: "http://stream.radioparadise.com/mp3-320".into(),
            homepage: "https://radioparadise.com".into(),
            tags: "eclectic, rock, indie, audiophile".into(),
            country: "United States".into(),
            countrycode: "US".into(),
            language: "english".into(),
            codec: "MP3".into(),
            bitrate: 320,
            votes: 6200,
            clickcount: 42100,
            ..Default::default()
        },
        RadioStationRaw {
            stationuuid: "demo-rp-mp3192".into(),
            name: "Radio Paradise (Main Mix)".into(),
            url_resolved: "http://stream.radioparadise.com/mp3-192".into(),
            homepage: "https://radioparadise.com".into(),
            tags: "eclectic, rock, indie, audiophile".into(),
            country: "United States".into(),
            countrycode: "US".into(),
            language: "english".into(),
            codec: "MP3".into(),
            bitrate: 192,
            votes: 4100,
            clickcount: 31200,
            ..Default::default()
        },
        RadioStationRaw {
            stationuuid: "demo-sj-192".into(),
            name: "101 Smooth Jazz".into(),
            url_resolved: "http://jking.cdnstream1.com/b22139_128mp3".into(),
            homepage: "https://www.101smoothjazz.com".into(),
            tags: "smooth jazz, jazz, instrumental".into(),
            country: "United States".into(),
            countrycode: "US".into(),
            language: "english".into(),
            codec: "MP3".into(),
            bitrate: 192,
            votes: 9240,
            clickcount: 84200,
            ..Default::default()
        },
        RadioStationRaw {
            stationuuid: "demo-fip-128".into(),
            name: "FIP".into(),
            url_resolved: "http://icecast.radiofrance.fr/fip-midfi.mp3".into(),
            homepage: "https://www.radiofrance.fr/fip".into(),
            tags: "eclectic, jazz, electronic, world".into(),
            country: "France".into(),
            countrycode: "FR".into(),
            state: "Paris".into(),
            language: "french".into(),
            codec: "MP3".into(),
            bitrate: 128,
            votes: 14100,
            clickcount: 79300,
            ..Default::default()
        },
        RadioStationRaw {
            stationuuid: "demo-fip-192".into(),
            name: "FIP".into(),
            url_resolved: "http://icecast.radiofrance.fr/fip-hifi.mp3".into(),
            homepage: "https://www.radiofrance.fr/fip".into(),
            tags: "eclectic, jazz, electronic, world".into(),
            country: "France".into(),
            countrycode: "FR".into(),
            state: "Paris".into(),
            language: "french".into(),
            codec: "MP3".into(),
            bitrate: 192,
            votes: 8500,
            clickcount: 44100,
            ..Default::default()
        },
        RadioStationRaw {
            stationuuid: "demo-swr3-mp3".into(),
            name: "SWR3".into(),
            url_resolved: "https://liveradio.swr.de/sw282p3/swr3/play.mp3".into(),
            homepage: "https://www.swr3.de".into(),
            tags: "pop, rock, news, top 40".into(),
            country: "Germany".into(),
            countrycode: "DE".into(),
            state: "Baden-Württemberg".into(),
            language: "german".into(),
            codec: "MP3".into(),
            bitrate: 128,
            votes: 8900,
            clickcount: 64000,
            ..Default::default()
        },
        RadioStationRaw {
            stationuuid: "demo-rsc-mp3".into(),
            name: "Radio Swiss Classic".into(),
            url_resolved: "http://stream.srg-ssr.ch/m/rsc_de/mp3_128".into(),
            homepage: "https://www.radioswissclassic.ch".into(),
            tags: "classical, orchestral, instrumental".into(),
            country: "Switzerland".into(),
            countrycode: "CH".into(),
            language: "german".into(),
            codec: "MP3".into(),
            bitrate: 128,
            votes: 7620,
            clickcount: 58900,
            ..Default::default()
        },
        RadioStationRaw {
            stationuuid: "demo-rsj-mp3".into(),
            name: "Radio Swiss Jazz".into(),
            url_resolved: "http://stream.srg-ssr.ch/m/rsj/mp3_128".into(),
            homepage: "https://www.radioswissjazz.ch".into(),
            tags: "jazz, swing, blues".into(),
            country: "Switzerland".into(),
            countrycode: "CH".into(),
            language: "german".into(),
            codec: "MP3".into(),
            bitrate: 128,
            votes: 6810,
            clickcount: 51200,
            ..Default::default()
        },
        RadioStationRaw {
            stationuuid: "demo-somafm-256".into(),
            name: "SomaFM Groove Salad".into(),
            url_resolved: "http://ice2.somafm.com/groovesalad-256-mp3".into(),
            homepage: "https://somafm.com/groovesalad".into(),
            tags: "ambient, downtempo, chillout".into(),
            country: "United States".into(),
            countrycode: "US".into(),
            state: "California".into(),
            language: "english".into(),
            codec: "MP3".into(),
            bitrate: 256,
            votes: 11200,
            clickcount: 68400,
            ..Default::default()
        },
        RadioStationRaw {
            stationuuid: "demo-somafm-128".into(),
            name: "SomaFM Groove Salad".into(),
            url_resolved: "http://ice2.somafm.com/groovesalad-128-mp3".into(),
            homepage: "https://somafm.com/groovesalad".into(),
            tags: "ambient, downtempo, chillout".into(),
            country: "United States".into(),
            countrycode: "US".into(),
            state: "California".into(),
            language: "english".into(),
            codec: "MP3".into(),
            bitrate: 128,
            votes: 4300,
            clickcount: 29100,
            ..Default::default()
        },
        RadioStationRaw {
            stationuuid: "demo-jazz24-mp3".into(),
            name: "Jazz24".into(),
            url_resolved: "http://live.wostreaming.net/direct/ppm-jazz24mp3-ibc1".into(),
            homepage: "https://www.jazz24.org".into(),
            tags: "jazz, bebop, swing".into(),
            country: "United States".into(),
            countrycode: "US".into(),
            state: "Washington".into(),
            language: "english".into(),
            codec: "MP3".into(),
            bitrate: 128,
            votes: 5400,
            clickcount: 46500,
            ..Default::default()
        },
        RadioStationRaw {
            stationuuid: "demo-classicfm".into(),
            name: "Classic FM UK".into(),
            url_resolved: "http://media-ice.musicradio.com/ClassicFMMP3".into(),
            homepage: "https://www.classicfm.com".into(),
            tags: "classical, soundtrack, piano".into(),
            country: "United Kingdom".into(),
            countrycode: "GB".into(),
            language: "english".into(),
            codec: "MP3".into(),
            bitrate: 128,
            votes: 9800,
            clickcount: 72400,
            ..Default::default()
        },
    ];

    let name_needle = query.name.trim().to_ascii_lowercase();
    let tag_needle = query.tag.trim().to_ascii_lowercase();
    let cc_needle = query.countrycode.trim().to_ascii_uppercase();

    let filtered: Vec<RadioStationRaw> = catalog
        .into_iter()
        .filter(|s| {
            (name_needle.is_empty() || s.name.to_ascii_lowercase().contains(&name_needle))
                && (tag_needle.is_empty() || s.tags.to_ascii_lowercase().contains(&tag_needle))
                && (cc_needle.is_empty() || s.countrycode.to_ascii_uppercase() == cc_needle)
        })
        .collect();

    group_and_rank_stations(filtered, query)
}

#[cfg(target_os = "windows")]
fn https_get(host: &str, path: &str) -> Result<String, String> {
    use std::ffi::{OsStr, c_void};
    use std::os::windows::ffi::OsStrExt;
    use std::ptr;

    const WINHTTP_ACCESS_TYPE_DEFAULT_PROXY: u32 = 0;
    const WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY: u32 = 4;
    const WINHTTP_FLAG_SECURE: u32 = 0x0080_0000;
    const WINHTTP_QUERY_STATUS_CODE: u32 = 19;
    const WINHTTP_QUERY_FLAG_NUMBER: u32 = 0x2000_0000;
    const INTERNET_DEFAULT_HTTPS_PORT: u16 = 443;

    #[link(name = "winhttp")]
    unsafe extern "system" {
        fn WinHttpOpen(
            psz_agent_w: *const u16,
            dw_access_type: u32,
            psz_proxy_w: *const u16,
            psz_proxy_bypass_w: *const u16,
            dw_flags: u32,
        ) -> *mut c_void;
        fn WinHttpSetTimeouts(
            h_internet: *mut c_void,
            n_resolve_timeout: i32,
            n_connect_timeout: i32,
            n_send_timeout: i32,
            n_receive_timeout: i32,
        ) -> i32;
        fn WinHttpConnect(
            h_session: *mut c_void,
            pswz_server_name: *const u16,
            n_server_port: u16,
            dw_reserved: u32,
        ) -> *mut c_void;
        fn WinHttpOpenRequest(
            h_connect: *mut c_void,
            pwsz_verb: *const u16,
            pwsz_object_name: *const u16,
            pwsz_version: *const u16,
            pwsz_referrer: *const u16,
            ppwsz_accept_types: *const *const u16,
            dw_flags: u32,
        ) -> *mut c_void;
        fn WinHttpSendRequest(
            h_request: *mut c_void,
            lpsz_headers: *const u16,
            dw_headers_length: u32,
            lp_optional: *mut c_void,
            dw_optional_length: u32,
            dw_total_length: u32,
            dw_context: usize,
        ) -> i32;
        fn WinHttpReceiveResponse(h_request: *mut c_void, lp_reserved: *mut c_void) -> i32;
        fn WinHttpQueryHeaders(
            h_request: *mut c_void,
            dw_info_level: u32,
            pwsz_name: *const u16,
            lp_buffer: *mut c_void,
            lpdw_buffer_length: *mut u32,
            lpdw_index: *mut u32,
        ) -> i32;
        fn WinHttpQueryDataAvailable(
            h_request: *mut c_void,
            lpdw_number_of_bytes_available: *mut u32,
        ) -> i32;
        fn WinHttpReadData(
            h_request: *mut c_void,
            lp_buffer: *mut c_void,
            dw_number_of_bytes_to_read: u32,
            lpdw_number_of_bytes_read: *mut u32,
        ) -> i32;
        fn WinHttpCloseHandle(h_internet: *mut c_void) -> i32;
    }

    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetLastError() -> u32;
    }

    struct WinHttpHandle(*mut c_void);
    impl Drop for WinHttpHandle {
        fn drop(&mut self) {
            if !self.0.is_null() {
                // SAFETY: `self.0` was returned by a WinHTTP handle-creating call and has not been closed yet.
                unsafe {
                    let _ = WinHttpCloseHandle(self.0);
                }
            }
        }
    }

    fn to_wide(s: &str) -> Vec<u16> {
        OsStr::new(s).encode_wide().chain(Some(0)).collect()
    }

    fn last_win_err(step: &str) -> String {
        // SAFETY: `GetLastError` reads thread-local Win32 error state with no pointer arguments.
        let code = unsafe { GetLastError() };
        let detail = match code {
            12002 => "request timed out",
            12007 => "DNS name not resolved",
            12029 => "cannot connect",
            12030 => "connection aborted",
            _ => "",
        };
        if detail.is_empty() {
            format!("{step} failed (WinHTTP error {code})")
        } else {
            format!("{step} failed: {detail} (WinHTTP error {code})")
        }
    }

    let agent = to_wide(&format!(
        "marantzControl/{} (https://github.com/guidooswald/marantzControl)",
        env!("APP_VERSION_SHORT")
    ));
    let host_w = to_wide(host);
    let verb_w = to_wide("GET");
    let path_w = to_wide(path);
    let headers_w = to_wide("Accept: application/json\r\n");

    // SAFETY: Every pointer passed to WinHTTP is either null or points to a live null-terminated UTF-16
    // `Vec<u16>` / stack scalar valid across the synchronous call, and every HINTERNET is owned by `WinHttpHandle`.
    unsafe {
        let mut session_raw = WinHttpOpen(
            agent.as_ptr(),
            WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY,
            ptr::null(),
            ptr::null(),
            0,
        );
        if session_raw.is_null() {
            session_raw = WinHttpOpen(
                agent.as_ptr(),
                WINHTTP_ACCESS_TYPE_DEFAULT_PROXY,
                ptr::null(),
                ptr::null(),
                0,
            );
        }
        if session_raw.is_null() {
            return Err(last_win_err("WinHttpOpen"));
        }
        let session = WinHttpHandle(session_raw);
        let _ = WinHttpSetTimeouts(session.0, 5000, 6000, 6000, 12000);

        let conn_raw = WinHttpConnect(session.0, host_w.as_ptr(), INTERNET_DEFAULT_HTTPS_PORT, 0);
        if conn_raw.is_null() {
            return Err(last_win_err("WinHttpConnect"));
        }
        let conn = WinHttpHandle(conn_raw);

        let req_raw = WinHttpOpenRequest(
            conn.0,
            verb_w.as_ptr(),
            path_w.as_ptr(),
            ptr::null(),
            ptr::null(),
            ptr::null(),
            WINHTTP_FLAG_SECURE,
        );
        if req_raw.is_null() {
            return Err(last_win_err("WinHttpOpenRequest"));
        }
        let req = WinHttpHandle(req_raw);

        let header_len = (headers_w.len().saturating_sub(1)) as u32;
        if WinHttpSendRequest(req.0, headers_w.as_ptr(), header_len, ptr::null_mut(), 0, 0, 0) == 0 {
            return Err(last_win_err("WinHttpSendRequest"));
        }
        if WinHttpReceiveResponse(req.0, ptr::null_mut()) == 0 {
            return Err(last_win_err("WinHttpReceiveResponse"));
        }

        let mut status: u32 = 0;
        let mut status_len: u32 = std::mem::size_of::<u32>() as u32;
        if WinHttpQueryHeaders(
            req.0,
            WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER,
            ptr::null(),
            (&raw mut status).cast::<c_void>(),
            &raw mut status_len,
            ptr::null_mut(),
        ) != 0
            && status != 200
        {
            return Err(format!("HTTP {status} from {host}"));
        }

        let mut body = Vec::with_capacity(32 * 1024);
        loop {
            let mut avail: u32 = 0;
            if WinHttpQueryDataAvailable(req.0, &raw mut avail) == 0 {
                return Err(last_win_err("WinHttpQueryDataAvailable"));
            }
            if avail == 0 {
                break;
            }
            let to_read = (avail as usize).min(MAX_HTTP_BODY_BYTES.saturating_sub(body.len()));
            if to_read == 0 {
                break;
            }
            let start = body.len();
            body.resize(start + to_read, 0);
            let mut read_bytes: u32 = 0;
            if WinHttpReadData(
                req.0,
                body[start..].as_mut_ptr().cast::<c_void>(),
                to_read as u32,
                &raw mut read_bytes,
            ) == 0
            {
                return Err(last_win_err("WinHttpReadData"));
            }
            body.truncate(start + read_bytes as usize);
            if read_bytes == 0 || body.len() >= MAX_HTTP_BODY_BYTES {
                break;
            }
        }

        String::from_utf8(body).map_err(|e| format!("Invalid UTF-8 from {host}: {e}"))
    }
}

#[cfg(not(target_os = "windows"))]
fn https_get(_host: &str, _path: &str) -> Result<String, String> {
    Err("WinHTTP HTTPS client is only supported on Windows".to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn groups_multi_quality_variants_and_defaults_to_best_quality() {
        let raw = vec![
            RadioStationRaw {
                stationuuid: "u-64aac".into(),
                name: "Paradise Radio 64k".into(),
                url_resolved: "http://example.com/64.aac".into(),
                country: "United States".into(),
                countrycode: "US".into(),
                codec: "AAC".into(),
                bitrate: 64,
                votes: 50,
                clickcount: 100,
                ..Default::default()
            },
            RadioStationRaw {
                stationuuid: "u-128mp3".into(),
                name: "Paradise Radio".into(),
                url_resolved: "http://example.com/128.mp3".into(),
                country: "United States".into(),
                countrycode: "US".into(),
                codec: "MP3".into(),
                bitrate: 128,
                votes: 80,
                clickcount: 200,
                ..Default::default()
            },
            RadioStationRaw {
                stationuuid: "u-320mp3".into(),
                name: "Paradise Radio (320 kbps)".into(),
                url_resolved: "http://example.com/320.mp3".into(),
                country: "United States".into(),
                countrycode: "US".into(),
                codec: "MP3".into(),
                bitrate: 320,
                votes: 120,
                clickcount: 300,
                ..Default::default()
            },
            RadioStationRaw {
                stationuuid: "u-flac".into(),
                name: "Paradise Radio HQ".into(),
                url_resolved: "http://example.com/lossless.flac".into(),
                country: "United States".into(),
                countrycode: "US".into(),
                codec: "FLAC".into(),
                bitrate: 0,
                votes: 90,
                clickcount: 150,
                ..Default::default()
            },
            RadioStationRaw {
                stationuuid: "u-https".into(),
                name: "Paradise Radio".into(),
                url_resolved: "https://example.com/secure.mp3".into(),
                country: "United States".into(),
                countrycode: "US".into(),
                codec: "MP3".into(),
                bitrate: 320,
                votes: 500,
                clickcount: 900,
                ..Default::default()
            },
        ];

        // With http_only = true (M-CR510 compatible), raw AAC is excluded while HTTPS MP3 is included;
        // at equal 320 kbps MP3, plain HTTP outranks HTTPS.
        let q_compat = RadioSearchQuery::default();
        let groups = group_and_rank_stations(raw.clone(), &q_compat);
        assert_eq!(groups.len(), 1);
        let g = &groups[0];
        assert_eq!(g.variants.len(), 4);
        assert_eq!(g.best_variant().codec, "FLAC");
        assert_eq!(g.variants[1].bitrate, 320);
        assert!(g.variants[1].is_http);
        assert_eq!(g.variants[2].bitrate, 320);
        assert!(!g.variants[2].is_http);
        assert_eq!(g.variants[3].bitrate, 128);

        // With http_only = false, compatible streams still outrank incompatible AAC variants
        let q_all = RadioSearchQuery {
            http_only: false,
            ..Default::default()
        };
        let groups_all = group_and_rank_stations(raw, &q_all);
        assert_eq!(groups_all[0].variants.len(), 5);
        assert_eq!(groups_all[0].best_variant().codec, "FLAC");
        assert!(groups_all[0].variants[2].is_mcr510_compatible());
        assert!(!groups_all[0].variants[4].is_mcr510_compatible());
    }

    #[test]
    fn treats_mislabelled_aac_and_m3u8_urls_as_incompatible() {
        let raw = vec![
            RadioStationRaw {
                stationuuid: "u-swr3-mp3".into(),
                name: "SWR3".into(),
                url_resolved: "https://liveradio.swr.de/sw282p3/swr3/play.mp3".into(),
                country: "Germany".into(),
                countrycode: "DE".into(),
                codec: "MP3".into(),
                bitrate: 128,
                ..Default::default()
            },
            RadioStationRaw {
                stationuuid: "u-swr3-fake-aac".into(),
                name: "SWR3".into(),
                url_resolved: "https://liveradio.swr.de/sw331ch/swr3/play.aac".into(),
                country: "Germany".into(),
                countrycode: "DE".into(),
                codec: "MP3".into(),
                bitrate: 128,
                ..Default::default()
            },
            RadioStationRaw {
                stationuuid: "u-swr3-hls".into(),
                name: "SWR3".into(),
                url_resolved: "https://liveradio.swr.de/sw73hl2/swr3/play.m3u8?token=abc".into(),
                country: "Germany".into(),
                countrycode: "DE".into(),
                codec: "MP3".into(),
                bitrate: 128,
                hls: 0,
                ..Default::default()
            },
        ];

        let compat = group_and_rank_stations(raw.clone(), &RadioSearchQuery::default());
        assert_eq!(compat.len(), 1);
        assert_eq!(compat[0].variants.len(), 1);
        assert!(compat[0].variants[0].url.ends_with("play.mp3"));

        let all = group_and_rank_stations(
            raw,
            &RadioSearchQuery {
                http_only: false,
                ..Default::default()
            },
        );
        assert_eq!(all[0].variants.len(), 3);
        let aac_var = all[0]
            .variants
            .iter()
            .find(|v| v.url.ends_with("play.aac"))
            .expect("aac variant present");
        let hls_var = all[0]
            .variants
            .iter()
            .find(|v| v.url.contains("play.m3u8"))
            .expect("hls variant present");
        assert_eq!(aac_var.codec, "AAC");
        assert!(!aac_var.is_mcr510_compatible());
        assert!(hls_var.is_hls);
        assert!(!hls_var.is_mcr510_compatible());
    }

    #[test]
    fn mirrors_use_active_radio_browser_hosts() {
        assert!(!MIRRORS.is_empty());
        for host in MIRRORS {
            assert!(host.ends_with(".api.radio-browser.info"));
            assert!(!host.starts_with("fi1."));
            assert!(!host.starts_with("at1."));
        }
    }

    #[test]
    fn builds_percent_encoded_search_path() {
        let q = RadioSearchQuery {
            name: "Smooth Jazz".into(),
            tag: "chill out".into(),
            countrycode: "ch".into(),
            codec: CodecFilter::Mp3,
            min_bitrate: MinBitrateFilter::Kbps192,
            sort: RadioSort::BestQuality,
            http_only: true,
            limit: 100,
        };
        let path = build_search_path(&q);
        assert!(path.starts_with("/json/stations/search?"));
        assert!(path.contains("name=Smooth%20Jazz"));
        assert!(path.contains("tag=chill%20out"));
        assert!(path.contains("countrycode=CH"));
        assert!(path.contains("codec=MP3"));
        assert!(path.contains("bitrateMin=192"));
        assert!(path.contains("order=bitrate&reverse=true"));
    }

    #[test]
    #[ignore]
    fn live_radio_browser_search() {
        let q = RadioSearchQuery {
            tag: "jazz".into(),
            limit: 40,
            ..Default::default()
        };
        let groups = search_stations_blocking(&q).expect("live radio-browser search");
        assert!(!groups.is_empty(), "expected non-empty radio stations");
        assert!(groups[0].best_variant().is_mcr510_compatible());
        println!(
            "First station: {} [{}] ({} variant(s))",
            groups[0].name,
            groups[0].best_variant().quality_label(),
            groups[0].variants.len()
        );
    }
}
