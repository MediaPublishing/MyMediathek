//! International section powered by the public Internet Archive (`archive.org`).
//! Strictly separated from the German/DACH Mediathek catalog while mirroring its
//! familiar layout: Entdecken, Alle Filme (search, sort, filter tags, grid/list, details),
//! and TV-Guide (24/7 Retro-TV with direct playback and download support).

use crate::{
    archive_tree::{
        fetch_folder_items, fetch_folder_subfolders, folder_for_discover_channel,
        ArchiveExplorerState, ArchiveFolder, ArchiveFolderSort, ArchiveLanguage, FolderQuery,
        FOLDER_PAGE_ROWS, POPULAR_SUBJECTS, ROOT_COLLECTION,
    },
    art,
    catalog::{ArchivePreset, Film},
    net, preview,
    tv_guide::{
        berlin_now, compute_live_slot_indices_for_window, format_hhmm, render_live_cable_grid,
        stage_button, stage_icon_button, CableGridAction, CableRow, CableSlot,
    },
    ui::{
        browse::{hero_height, paint_hero_backdrop},
        icons::Glyph,
        theme::{text, Palette},
        widgets::{
            action, card, chip, collapse_whitespace, focus_ring, glyph_button, glyph_button_sized,
            group_digits, icon_action, icon_text_button, round_icon, CardAction,
        },
    },
    App, Event, ZapContext,
};
use egui::{
    pos2, Align, Align2, Button, Color32, Context, FontId, Frame, Id, Key, Layout, Margin, Rect,
    RichText, ScrollArea, Sense, Stroke, StrokeKind, TextEdit, Ui, Vec2, Widget,
};
use serde::{Deserialize, Serialize};
use std::{
    collections::{HashMap, HashSet},
    fs,
    path::Path,
    sync::Arc,
    thread,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

const FAILED_COOLDOWN: Duration = Duration::from_secs(120);
const ARCHIVE_CACHE_FILE: &str = "archive-catalog.json";
const ARCHIVE_CACHE_VERSION: u32 = 2;
const ARCHIVE_CACHE_TTL_SECS: u64 = 24 * 3600;
const ARCHIVE_CHANNEL_ROWS: usize = 100;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum ArchiveMode {
    Discover,
    All,
    TvGuide,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum ArchiveSort {
    Popular,
    Newest,
    Oldest,
    Title,
    Shortest,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum ArchiveDecade {
    All,
    Pre1950,
    Fifties,
    Sixties,
    SeventiesPlus,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum ArchiveLength {
    All,
    Short,
    Medium,
    Feature,
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum ArchiveResolveAction {
    PlayFull {
        start_secs: Option<f64>,
        zap_channel: Option<usize>,
    },
    PlayInline {
        start_secs: f64,
        channel_idx: usize,
    },
    Download,
}

#[derive(Clone, Debug)]
pub struct ArchiveItem {
    pub identifier: String,
    pub title: String,
    pub description: String,
    pub year: String,
    pub collection: &'static str,
    pub channel_idx: usize,
    pub seconds: u32,
    pub downloads: u64,
}

impl ArchiveItem {
    pub fn thumb_url(&self) -> String {
        format!("https://archive.org/services/img/{}", self.identifier)
    }

    pub fn details_url(&self) -> String {
        format!("https://archive.org/details/{}", self.identifier)
    }

    pub fn year_num(&self) -> Option<i32> {
        self.year
            .chars()
            .take(4)
            .collect::<String>()
            .parse::<i32>()
            .ok()
    }

    pub fn saved_key(&self) -> String {
        format!("ia:{}", self.identifier)
    }

    pub fn to_card_film(&self) -> Film {
        let mut f = Film {
            channel: Arc::from(self.collection),
            topic: Arc::from("Internet Archive"),
            title: self.title.clone(),
            date: self.year.clone(),
            seconds: self.seconds,
            description: self.description.clone(),
            url: self.saved_key(),
            website: self.details_url(),
            ..Film::default()
        };
        f.prepare();
        f
    }

    pub fn to_film(&self, stream_url: String, resolved_secs: Option<u32>) -> Film {
        let mut f = Film {
            channel: Arc::from("Internet Archive"),
            topic: Arc::from(self.collection),
            title: self.title.clone(),
            date: self.year.clone(),
            seconds: resolved_secs.unwrap_or(self.seconds),
            description: self.description.clone(),
            url: stream_url,
            website: self.details_url(),
            ..Film::default()
        };
        f.prepare();
        f
    }
}

#[derive(Clone)]
pub struct ArchiveChannelDef {
    pub number: usize,
    pub name: &'static str,
    pub short_name: &'static str,
    pub tagline: &'static str,
    pub query: &'static str,
}

pub const CHANNELS: &[ArchiveChannelDef] = &[
    ArchiveChannelDef {
        number: 1,
        name: "Classic Cinema",
        short_name: "Classic",
        tagline: "Public-Domain-Filmklassiker, Noir & Golden Age of Hollywood",
        query: "collection:(feature_films) AND mediatype:(movies) AND format:(MPEG4) AND NOT access-restricted-item:(true)",
    },
    ArchiveChannelDef {
        number: 2,
        name: "Retro Cartoons",
        short_name: "Cartoons",
        tagline: "Klassische Zeichentrickfilme & Animationen",
        query: "(collection:(classic_cartoons) OR collection:(animationandcartoons)) AND mediatype:(movies) AND format:(MPEG4) AND NOT access-restricted-item:(true)",
    },
    ArchiveChannelDef {
        number: 3,
        name: "Sci-Fi & Mystery",
        short_name: "Sci-Fi",
        tagline: "Vintage Science-Fiction, Horror & Kult-B-Movies",
        query: "(collection:(SciFi_Horror) OR (collection:(feature_films) AND (subject:(\"science fiction\") OR subject:(horror) OR subject:(\"sci-fi\")))) AND mediatype:(movies) AND format:(MPEG4) AND NOT access-restricted-item:(true)",
    },
    ArchiveChannelDef {
        number: 4,
        name: "Vintage TV & Ads",
        short_name: "Retro-TV",
        tagline: "Historische US-Fernsehsendungen & Retro-Werbespots",
        query: "(collection:(classic_tv) OR collection:(television_commercials)) AND mediatype:(movies) AND format:(MPEG4) AND NOT access-restricted-item:(true)",
    },
    ArchiveChannelDef {
        number: 5,
        name: "Prelinger Archives",
        short_name: "Prelinger",
        tagline: "Kultige Lehrfilme, Zeitgeschichte & Retro-Dokumentationen",
        query: "collection:(prelinger) AND mediatype:(movies) AND format:(MPEG4) AND NOT access-restricted-item:(true)",
    },
    ArchiveChannelDef {
        number: 6,
        name: "Comedy & Slapstick",
        short_name: "Comedy",
        tagline: "Slapstick-Klassiker, Charlie Chaplin, Buster Keaton & Komödien",
        query: "collection:(Comedy_Films) AND mediatype:(movies) AND format:(MPEG4) AND NOT access-restricted-item:(true)",
    },
    ArchiveChannelDef {
        number: 7,
        name: "Film Noir & Krimi",
        short_name: "Film Noir",
        tagline: "Schwarze Krimis, Detektive & klassische Thriller",
        query: "collection:(Film_Noir) AND mediatype:(movies) AND format:(MPEG4) AND NOT access-restricted-item:(true)",
    },
    ArchiveChannelDef {
        number: 8,
        name: "Wissenschaft & Raumfahrt",
        short_name: "Space & Sci",
        tagline: "NASA-Archiv, Raumfahrt-Meilensteine, Technik & Forschung",
        query: "(collection:(nasa) OR collection:(science_and_technology)) AND mediatype:(movies) AND format:(MPEG4) AND NOT access-restricted-item:(true)",
    },
    ArchiveChannelDef {
        number: 9,
        name: "Musik & Konzerte",
        short_name: "Musik",
        tagline: "Historische Musicals, Jazz-Auftritte & Musikfilme",
        query: "(collection:(concertfilms) OR ((collection:(feature_films) OR collection:(prelinger)) AND (subject:(musical) OR subject:(jazz) OR subject:(concert) OR subject:(soundies)))) AND mediatype:(movies) AND format:(MPEG4) AND NOT access-restricted-item:(true)",
    },
    ArchiveChannelDef {
        number: 10,
        name: "Stummfilm & Frühzeit",
        short_name: "Stummfilm",
        tagline: "Pioniere des Kinos, Stummfilm-Juwelen & frühe Filmgeschichte",
        query: "collection:(silent_films) AND mediatype:(movies) AND format:(MPEG4) AND NOT access-restricted-item:(true)",
    },
];

#[derive(Clone)]
pub struct ArchiveLiveSlot {
    pub channel_idx: usize,
    pub channel_number: usize,
    pub channel_name: &'static str,
    pub item: ArchiveItem,
    pub elapsed_secs: u32,
    pub remaining_secs: u32,
    pub progress: f32,
    pub started_hhmm: String,
    pub ends_hhmm: String,
    pub up_next: Vec<(String, ArchiveItem)>,
}

#[derive(Clone)]
pub struct ResolvedArchiveStream {
    pub identifier: String,
    pub stream_url: String,
    pub duration_secs: Option<u32>,
}

pub struct ArchiveState {
    pub mode: ArchiveMode,
    pub hero_index: usize,
    pub hero_since: f64,
    pub active_channel: usize,
    pub zap_paused: bool,
    pub selected_item: Option<ArchiveItem>,
    pub browse_channel: Option<usize>,
    pub discover_tab: usize,
    pub filters_open: bool,
    pub sort: ArchiveSort,
    pub decade: ArchiveDecade,
    pub length: ArchiveLength,
    pub list_view: bool,
    pub search_input: String,
    pub preset_name: String,
    pub search_results: Vec<ArchiveItem>,
    pub search_active_query: String,
    pub channel_items: Vec<Vec<ArchiveItem>>,
    pub fetched_channels: HashSet<usize>,
    pub failed_channels: HashMap<usize, Instant>,
    pub loading_channel: Option<usize>,
    pub searching: bool,
    pub resolving: Option<String>,
    pub resolve_failed: HashMap<String, Instant>,
    pub resolved_cache: HashMap<String, ResolvedArchiveStream>,
    pub unavailable: HashSet<String>,
    pub explorer: ArchiveExplorerState,
    pub cache_updated_unix: u64,
    pub error: Option<String>,
}

impl Default for ArchiveState {
    fn default() -> Self {
        Self {
            mode: ArchiveMode::Discover,
            hero_index: 0,
            hero_since: 0.,
            active_channel: 0,
            zap_paused: false,
            selected_item: None,
            browse_channel: None,
            discover_tab: 0,
            filters_open: false,
            sort: ArchiveSort::Popular,
            decade: ArchiveDecade::All,
            length: ArchiveLength::All,
            list_view: false,
            search_input: String::new(),
            preset_name: String::new(),
            search_results: Vec::new(),
            search_active_query: String::new(),
            channel_items: starter_channels(),
            fetched_channels: HashSet::new(),
            failed_channels: HashMap::new(),
            loading_channel: None,
            searching: false,
            resolving: None,
            resolve_failed: HashMap::new(),
            resolved_cache: HashMap::new(),
            unavailable: HashSet::new(),
            explorer: ArchiveExplorerState::default(),
            cache_updated_unix: 0,
            error: None,
        }
    }
}

#[derive(Serialize, Deserialize)]
struct CachedArchiveItem {
    identifier: String,
    title: String,
    #[serde(default)]
    description: String,
    #[serde(default)]
    year: String,
    #[serde(default)]
    seconds: u32,
    #[serde(default)]
    downloads: u64,
}

#[derive(Serialize, Deserialize)]
struct ArchiveCatalogCache {
    version: u32,
    updated_unix: u64,
    channels: Vec<Vec<CachedArchiveItem>>,
    #[serde(default)]
    unavailable: Vec<String>,
}

fn now_unix_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}

/// Curated built-in public-domain starter items from `archive.org` (every ID verified to have
/// a real thumbnail & MP4 stream) so the International section renders instantaneously.
fn starter_channels() -> Vec<Vec<ArchiveItem>> {
    let raw: &[(usize, &str, &str, &str, u32, u64, &str)] = &[
        // 0: Classic Cinema
        (
            0,
            "his_girl_friday",
            "His Girl Friday",
            "1940",
            5504,
            1_336_000,
            "Howard Hawks' rasanter Screwball-Klassiker mit Cary Grant und Rosalind Russell in einer Zeitungsredaktion.",
        ),
        (
            0,
            "Night.Of.The.Living.Dead_1080p",
            "Night of the Living Dead",
            "1968",
            5706,
            1_450_000,
            "George A. Romeros stilprägender Schwarz-Weiß-Klassiker, der das moderne Horror-Genre begründete.",
        ),
        (
            0,
            "charlie_chaplin_film_fest",
            "Charlie Chaplin Festival",
            "1938",
            4646,
            1_519_000,
            "Zusammenstellung klassischer Charlie-Chaplin-Filme aus der goldenen Ära der Stummfilmkomödie.",
        ),
        (
            0,
            "TheFastandtheFuriousJohnIreland1954goofyrip",
            "The Fast and the Furious (1955)",
            "1955",
            4380,
            1_480_000,
            "Klassischer US-Action-Thriller rund um ein waghalsiges Autorennen nach Mexiko.",
        ),
        // 1: Retro Cartoons
        (
            1,
            "superman_the_mechanical_monsters",
            "Superman: The Mechanical Monsters",
            "1941",
            630,
            490_000,
            "Einer der ikonischen Fleischer-Studios-Cartoons der frühen 1940er Jahre in klassischer Handanimation.",
        ),
        (
            1,
            "Popeye_forPresident",
            "Popeye for President",
            "1956",
            370,
            2_230_000,
            "Klassischer Popeye-Zeichentrick-Kurzfilm: Popeye und Bluto wetteifern um die Stimme von Olive Oyl.",
        ),
        (
            1,
            "popeye_patriotic_popeye",
            "Patriotic Popeye",
            "1957",
            360,
            1_007_000,
            "Retro-Zeichentrickklassiker mit Popeye und seinen Neffen am 4. Juli.",
        ),
        (
            1,
            "Sintel",
            "Sintel",
            "2010",
            888,
            1_015_000,
            "Preisgekrönter Open-Movie-Animationsfilm der Blender Foundation über eine junge Kriegerin auf der Suche nach einem Drachen.",
        ),
        // 2: Sci-Fi & Mystery
        (
            2,
            "house_on_haunted_hill_ipod",
            "House on Haunted Hill",
            "1959",
            4483,
            1_059_000,
            "Vincent Price lädt fünf Fremde ein, eine Nacht in einem unheimlichen Herrenhaus zu verbringen.",
        ),
        (
            2,
            "plan-9-from-outer-space_202009",
            "Plan 9 from Outer Space",
            "1959",
            4740,
            670_000,
            "Ed Woods berühmter Sci-Fi-Kultfilm mit fliegenden Untertassen und unfreiwilliger Komik.",
        ),
        (
            2,
            "TheLastManOnEarthHD",
            "The Last Man on Earth",
            "1964",
            5160,
            590_000,
            "Endzeit-Sci-Fi-Klassiker mit Vincent Price nach Richard Mathesons Romanvorlage.",
        ),
        (
            2,
            "VoyagetothePlanetofPrehistoricWomen",
            "Voyage to the Planet of Prehistoric Women",
            "1967",
            4774,
            1_172_000,
            "Retro-Science-Fiction-Abenteuer über Astronauten auf einer geheimnisvollen Mission zur Venus.",
        ),
        // 3: Vintage TV & Ads
        (
            3,
            "theloneranger_201705",
            "The Lone Ranger (Classic TV)",
            "1949",
            1560,
            516_000,
            "Klassische amerikanische Western-Fernsehserie aus den Anfängen des US-Fernsehens.",
        ),
        (
            3,
            "Dragnet_The_Big_Frame",
            "Dragnet: The Big Frame",
            "1954",
            1560,
            270_000,
            "Klassische US-Polizeiserie im nüchternen Dokumentarstil der 1950er Jahre.",
        ),
        (
            3,
            "Bonanza_-_The_Trail_Gang",
            "Bonanza: The Trail Gang",
            "1960",
            2957,
            384_000,
            "Klassische Western-Fernsehfolge von der Ponderosa-Ranch.",
        ),
        (
            3,
            "TheBeverlyHillbillies",
            "The Beverly Hillbillies (Classic TV)",
            "1962",
            1560,
            310_000,
            "Beliebte amerikanische Retro-Sitcom-Folge aus den frühen 1960er Jahren.",
        ),
        // 4: Prelinger Archives
        (
            4,
            "DuckandC1951",
            "Duck and Cover (Prelinger)",
            "1951",
            555,
            530_000,
            "Historischer Zivilschutz-Kurzfilm der 1950er Jahre aus den berühmten Prelinger Archives.",
        ),
        (
            4,
            "Designfo1956",
            "Design for Dreaming (1956)",
            "1956",
            560,
            450_000,
            "Retro-Futurismus pur: Wie man sich 1956 die Küche und Autos der Zukunft vorstellte.",
        ),
        (
            4,
            "DateWith1950",
            "A Date with Your Family",
            "1950",
            620,
            410_000,
            "Kultiger Mid-Century-Lehrfilm über amerikanische Tischmanieren der 1950er Jahre.",
        ),
        (
            4,
            "AboutBan1935",
            "About Bananas (1935)",
            "1935",
            663,
            2_720_000,
            "Historischer Lehr- und Dokumentarfilm aus den 1930er Jahren in den Prelinger Archives.",
        ),
        // 5: Comedy & Slapstick
        (
            5,
            "utopia",
            "Utopia (Laurel & Hardy)",
            "1951",
            4920,
            931_000,
            "Stan Laurel und Oliver Hardy stranden auf einer einsamen Insel voller überraschender Wendungen.",
        ),
        (
            5,
            "3stooges",
            "The Three Stooges",
            "1936",
            1080,
            754_000,
            "Slapstick-Klassiker der legendären Comedy-Truppe The Three Stooges.",
        ),
        (
            5,
            "mclintok_widescreen",
            "McLintock!",
            "1963",
            7607,
            658_000,
            "Western-Komödie mit John Wayne und Maureen O'Hara voller Wortgefechte und Slapstick.",
        ),
        // 6: Film Noir & Krimi
        (
            6,
            "suddenly",
            "Suddenly (Der Attentäter)",
            "1954",
            4500,
            751_000,
            "Spannungsgeladener Film Noir mit Frank Sinatra in einer packenden Thriller-Rolle.",
        ),
        (
            6,
            "TheStranger_0",
            "The Stranger (Die Spur des Fremden)",
            "1946",
            5700,
            670_000,
            "Orson Welles' packender Noir-Thriller über einen Ermittler auf der Jagd nach einem Kriegsverbrecher.",
        ),
        (
            6,
            "ScarletStreet",
            "Scarlet Street (Straße der Versuchung)",
            "1945",
            6180,
            538_000,
            "Fritz Langs meisterhafter Film Noir mit Edward G. Robinson und Joan Bennett.",
        ),
        (
            6,
            "Detour",
            "Detour (1945)",
            "1945",
            4020,
            392_000,
            "Kultiger Film-Noir-Klassiker über einen Pianisten auf einer schicksalhaften Fahrt nach Westen.",
        ),
        // 7: Wissenschaft & Raumfahrt
        (
            7,
            "Apollo1116mmOnboardFilm",
            "Apollo 11: 16mm Onboard Film",
            "1969",
            1800,
            305_000,
            "Historische NASA-Originalaufnahmen des Apollo-11-Flugs zum Mond.",
        ),
        (
            7,
            "NasaSciFiles-TheScientificMethod",
            "NASA SCI Files: The Scientific Method",
            "2001",
            203,
            325_000,
            "Wissenschaftsbeitrag der NASA über Forschungsmethoden und Raumfahrttechnik.",
        ),
        (
            7,
            "MSFC-0601215",
            "NASA: Laminar Flow in a Liquid",
            "2003",
            360,
            1_021_000,
            "Physik-Demonstration des NASA Marshall Space Flight Center zu laminaren Strömungen.",
        ),
        // 8: Musik & Konzerte
        (
            8,
            "royal_wedding",
            "Royal Wedding (1951)",
            "1951",
            5496,
            527_000,
            "Klassisches Hollywood-Musical mit Fred Astaire und Jane Powell samt legendärem Tanz an der Decke.",
        ),
        (
            8,
            "The_Pied_Piper_of_Hamelin",
            "The Pied Piper of Hamelin",
            "1957",
            5340,
            930_000,
            "Musikalischer Fernsehfilm-Klassiker mit Van Johnson zur Musik von Edvard Grieg.",
        ),
        (
            8,
            "AtWarWithTheArmy",
            "At War with the Army",
            "1950",
            5580,
            319_000,
            "Musikkomödie mit Dean Martin und Jerry Lewis in ihrem ersten gemeinsamen Kinofilm.",
        ),
        (
            8,
            "rhythm_blues_review",
            "Rhythm and Blues Revue",
            "1955",
            4285,
            208_000,
            "Historische Konzert-Revue aus dem Apollo Theater mit Count Basie, Nat King Cole und Dinah Washington.",
        ),
        // 9: Stummfilm & Frühzeit
        (
            9,
            "ThePhantomoftheOpera",
            "The Phantom of the Opera (1925)",
            "1925",
            6360,
            640_000,
            "Lon Chaney in der legendären Stummfilm-Verfilmung von Gaston Leroux' Klassiker.",
        ),
        (
            9,
            "20000LeaguesUndertheSea",
            "20,000 Leagues Under the Sea (1916)",
            "1916",
            6480,
            615_000,
            "Pionierwerk des frühen Kinos nach Jules Verne mit historischen Unterwasseraufnahmen.",
        ),
        (
            9,
            "DasKabinettdesDoktorCaligariTheCabinetofDrCaligari",
            "Das Cabinet des Dr. Caligari",
            "1919",
            3060,
            546_000,
            "Meilenstein des deutschen expressionistischen Stummfilms von Robert Wiene.",
        ),
        (
            9,
            "Nosferatu_most_complete_version_93_mins.",
            "Nosferatu – Eine Symphonie des Grauens",
            "1922",
            5593,
            490_000,
            "F. W. Murnaus expressionistischer Stummfilmklassiker mit Max Schreck.",
        ),
        (
            9,
            "Metropolis1927EnglishVersion",
            "Metropolis (1927)",
            "1927",
            7118,
            780_000,
            "Fritz Langs bahnbrechendes Stummfilm-Science-Fiction-Epos über eine futuristische Megastadt.",
        ),
        (
            9,
            "BattleshipPotemkin",
            "Panzerkreuzer Potemkin (1925)",
            "1925",
            4380,
            451_000,
            "Sergei Eisensteins filmgeschichtlicher Meilenstein der frühen Montagekunst.",
        ),
    ];

    let mut by_ch: Vec<Vec<ArchiveItem>> = vec![Vec::new(); CHANNELS.len()];
    for &(ch_idx, id, title, year, secs, downloads, desc) in raw {
        by_ch[ch_idx].push(ArchiveItem {
            identifier: id.to_owned(),
            title: title.to_owned(),
            description: desc.to_owned(),
            year: year.to_owned(),
            collection: CHANNELS[ch_idx].name,
            channel_idx: ch_idx,
            seconds: secs,
            downloads,
        });
    }
    by_ch
}

impl ArchiveState {
    /// Loads the locally cached Internet Archive catalog (`archive-catalog.json`) from disk
    /// so all 10 categories open immediately with hundreds of entries even offline.
    pub fn load_cache(&mut self, storage: &Path) {
        if storage.as_os_str().is_empty() {
            return;
        }
        let path = storage.join(ARCHIVE_CACHE_FILE);
        let Ok(bytes) = fs::read(&path) else {
            return;
        };
        let Ok(cache) = serde_json::from_slice::<ArchiveCatalogCache>(&bytes) else {
            return;
        };
        if cache.version != ARCHIVE_CACHE_VERSION || cache.channels.len() != CHANNELS.len() {
            return;
        }
        self.unavailable.extend(cache.unavailable);
        self.cache_updated_unix = cache.updated_unix;
        let fresh = now_unix_secs().saturating_sub(cache.updated_unix) < ARCHIVE_CACHE_TTL_SECS;
        for (ch_idx, cached_list) in cache.channels.into_iter().enumerate() {
            if let Some(slot) = self.channel_items.get_mut(ch_idx) {
                slot.retain(|it| !self.unavailable.contains(&it.identifier));
                let mut seen: HashSet<String> =
                    slot.iter().map(|i| i.identifier.clone()).collect();
                for c in cached_list {
                    if c.identifier.trim().is_empty()
                        || self.unavailable.contains(&c.identifier)
                        || is_unsuitable_archive_title(&c.title, &c.description)
                    {
                        continue;
                    }
                    if seen.insert(c.identifier.clone()) {
                        slot.push(ArchiveItem {
                            identifier: c.identifier,
                            title: c.title,
                            description: c.description,
                            year: c.year,
                            collection: CHANNELS[ch_idx].name,
                            channel_idx: ch_idx,
                            seconds: if c.seconds > 0 {
                                c.seconds
                            } else {
                                default_duration_for_channel(ch_idx)
                            },
                            downloads: c.downloads,
                        });
                    }
                }
                // Treat sufficiently populated channels from a fresh cache as ready without re-fetching.
                if fresh && slot.len() >= 20 {
                    self.fetched_channels.insert(ch_idx);
                }
            }
        }
    }

    /// Atomically persists the current Internet Archive catalog to `<storage>/archive-catalog.json`.
    pub fn save_cache(&mut self, storage: &Path) {
        if storage.as_os_str().is_empty() {
            return;
        }
        let now = now_unix_secs();
        self.cache_updated_unix = now;
        let cache = ArchiveCatalogCache {
            version: ARCHIVE_CACHE_VERSION,
            updated_unix: now,
            channels: self
                .channel_items
                .iter()
                .map(|list| {
                    list.iter()
                        .filter(|it| !self.unavailable.contains(&it.identifier))
                        .map(|it| CachedArchiveItem {
                            identifier: it.identifier.clone(),
                            title: it.title.clone(),
                            description: it.description.clone(),
                            year: it.year.clone(),
                            seconds: it.seconds,
                            downloads: it.downloads,
                        })
                        .collect()
                })
                .collect(),
            unavailable: self.unavailable.iter().cloned().collect(),
        };
        let Ok(bytes) = serde_json::to_vec(&cache) else {
            return;
        };
        let _ = fs::create_dir_all(storage);
        let target = storage.join(ARCHIVE_CACHE_FILE);
        let tmp = storage.join(format!("{ARCHIVE_CACHE_FILE}.tmp"));
        if fs::write(&tmp, bytes).is_ok() {
            let _ = fs::rename(&tmp, &target);
        }
    }

    /// Marks an Internet Archive item as permanently unavailable (no direct MP4 / removed)
    /// and purges it from all in-memory lists so unplayable films are never shown again.
    pub fn mark_unavailable(&mut self, identifier: &str, storage: &Path) {
        self.unavailable.insert(identifier.to_owned());
        for list in &mut self.channel_items {
            list.retain(|it| it.identifier != identifier);
        }
        for listing in self.explorer.listings.values_mut() {
            listing.items.retain(|it| it.identifier != identifier);
        }
        self.search_results.retain(|it| it.identifier != identifier);
        if self
            .selected_item
            .as_ref()
            .is_some_and(|it| it.identifier == identifier)
        {
            self.selected_item = None;
        }
        self.save_cache(storage);
    }

    /// Picks up to 8 diverse highlights interleaved across all Internet Archive collections
    /// for the rotating "Im Fokus" carousel.
    pub fn highlights(&self, hidden: &HashSet<String>) -> Vec<ArchiveItem> {
        let mut out = Vec::with_capacity(8);
        let mut seen = HashSet::new();
        for round in 0..4 {
            for list in &self.channel_items {
                if out.len() >= 8 {
                    return out;
                }
                if let Some(item) = list
                    .iter()
                    .filter(|it| {
                        !hidden.contains(&it.saved_key())
                            && !self.unavailable.contains(&it.identifier)
                    })
                    .nth(round)
                {
                    if seen.insert(item.identifier.clone()) {
                        out.push(item.clone());
                    }
                }
            }
        }
        out
    }

    pub fn live_slot(&self, channel_idx: usize, deterministic: bool) -> Option<ArchiveLiveSlot> {
        let def = CHANNELS.get(channel_idx)?;
        let items = self.channel_items.get(channel_idx)?;
        if items.is_empty() {
            return None;
        }
        let durations: Vec<u32> = items.iter().map(|i| i.seconds.max(300)).collect();
        let (_, secs_of_day) = berlin_now(deterministic);
        let (slot_pos, elapsed, remaining, next_slots) =
            compute_live_slot_indices_for_window(&durations, secs_of_day, 7_200)?;
        let item = items.get(slot_pos)?.clone();
        let total = elapsed + remaining;
        let progress = (elapsed as f32 / total.max(1) as f32).clamp(0., 1.);
        let started = (secs_of_day + 86_400 - (elapsed % 86_400)) % 86_400;
        let ends = (secs_of_day + remaining) % 86_400;
        let up_next = next_slots
            .into_iter()
            .filter_map(|(pos, clock_secs)| {
                let it = items.get(pos)?.clone();
                Some((format_hhmm(clock_secs), it))
            })
            .collect();
        Some(ArchiveLiveSlot {
            channel_idx,
            channel_number: def.number,
            channel_name: def.name,
            item,
            elapsed_secs: elapsed,
            remaining_secs: remaining,
            progress,
            started_hhmm: format_hhmm(started),
            ends_hhmm: format_hhmm(ends),
            up_next,
        })
    }

    pub fn matches_filters(&self, item: &ArchiveItem, local_query: &str) -> bool {
        if let Some(ch) = self.browse_channel {
            if item.channel_idx != ch {
                return false;
            }
        }
        if self.decade != ArchiveDecade::All {
            let Some(y) = item.year_num() else {
                return false;
            };
            let ok = match self.decade {
                ArchiveDecade::All => true,
                ArchiveDecade::Pre1950 => y < 1950,
                ArchiveDecade::Fifties => (1950..=1959).contains(&y),
                ArchiveDecade::Sixties => (1960..=1969).contains(&y),
                ArchiveDecade::SeventiesPlus => y >= 1970,
            };
            if !ok {
                return false;
            }
        }
        if self.length != ArchiveLength::All {
            let ok = match self.length {
                ArchiveLength::All => true,
                ArchiveLength::Short => item.seconds < 20 * 60,
                ArchiveLength::Medium => (20 * 60..=60 * 60).contains(&item.seconds),
                ArchiveLength::Feature => item.seconds > 60 * 60,
            };
            if !ok {
                return false;
            }
        }
        if !local_query.is_empty() && self.search_active_query.is_empty() {
            let q = local_query.to_lowercase();
            let hay = format!(
                "{} {} {} {}",
                item.title.to_lowercase(),
                item.description.to_lowercase(),
                item.collection.to_lowercase(),
                item.year
            );
            if !q.split_whitespace().all(|tok| hay.contains(tok)) {
                return false;
            }
        }
        true
    }

    fn decade_code(d: ArchiveDecade) -> &'static str {
        match d {
            ArchiveDecade::All => "all",
            ArchiveDecade::Pre1950 => "pre1950",
            ArchiveDecade::Fifties => "1950s",
            ArchiveDecade::Sixties => "1960s",
            ArchiveDecade::SeventiesPlus => "1970s+",
        }
    }

    fn decade_from_code(s: &str) -> ArchiveDecade {
        match s {
            "pre1950" => ArchiveDecade::Pre1950,
            "1950s" => ArchiveDecade::Fifties,
            "1960s" => ArchiveDecade::Sixties,
            "1970s+" => ArchiveDecade::SeventiesPlus,
            _ => ArchiveDecade::All,
        }
    }

    fn length_code(l: ArchiveLength) -> &'static str {
        match l {
            ArchiveLength::All => "all",
            ArchiveLength::Short => "short",
            ArchiveLength::Medium => "medium",
            ArchiveLength::Feature => "feature",
        }
    }

    fn length_from_code(s: &str) -> ArchiveLength {
        match s {
            "short" => ArchiveLength::Short,
            "medium" => ArchiveLength::Medium,
            "feature" => ArchiveLength::Feature,
            _ => ArchiveLength::All,
        }
    }

    fn sort_code(s: ArchiveSort) -> &'static str {
        match s {
            ArchiveSort::Popular => "popular",
            ArchiveSort::Newest => "newest",
            ArchiveSort::Oldest => "oldest",
            ArchiveSort::Title => "title",
            ArchiveSort::Shortest => "shortest",
        }
    }

    fn sort_from_code(s: &str) -> ArchiveSort {
        match s {
            "newest" => ArchiveSort::Newest,
            "oldest" => ArchiveSort::Oldest,
            "title" => ArchiveSort::Title,
            "shortest" => ArchiveSort::Shortest,
            _ => ArchiveSort::Popular,
        }
    }

    pub fn current_folder_query(&self) -> FolderQuery {
        FolderQuery {
            text: self.search_input.trim().to_owned(),
            decade: self.decade,
            year_from: self.explorer.year_from.trim().to_owned(),
            year_to: self.explorer.year_to.trim().to_owned(),
            language: self.explorer.language,
            subject: self.explorer.subject.trim().to_owned(),
            sort: self.explorer.sort,
        }
    }

    pub fn matches_preset(&self, preset: &ArchivePreset) -> bool {
        let folder_ok = if preset.folder_id.is_empty() {
            self.browse_channel == preset.browse_channel
        } else {
            self.explorer.current_id() == preset.folder_id
        };
        let sort_ok = if preset.folder_id.is_empty() {
            Self::sort_code(self.sort) == preset.sort
        } else {
            self.explorer.sort.code() == preset.sort
        };
        self.search_input.trim() == preset.query.trim()
            && folder_ok
            && Self::decade_code(self.decade) == preset.decade
            && self.explorer.year_from.trim() == preset.year_from.trim()
            && self.explorer.year_to.trim() == preset.year_to.trim()
            && self.explorer.language.code()
                == if preset.language.is_empty() {
                    "all"
                } else {
                    preset.language.as_str()
                }
            && self.explorer.subject.trim() == preset.subject.trim()
            && Self::length_code(self.length) == preset.length
            && sort_ok
    }

    pub fn current_as_preset(&self) -> ArchivePreset {
        let in_explorer = self.mode == ArchiveMode::All;
        let folder_id = if in_explorer {
            self.explorer.current_id().to_owned()
        } else {
            String::new()
        };
        let folder_title = if in_explorer {
            self.explorer.current_title().to_owned()
        } else {
            String::new()
        };
        let mut name = self.preset_name.trim().to_owned();
        if name.is_empty() {
            let mut parts = Vec::new();
            let q = self.search_input.trim();
            if !q.is_empty() {
                parts.push(q.to_owned());
            }
            if in_explorer && !self.explorer.is_root() {
                parts.push(self.explorer.current_title().to_owned());
            } else if let Some(ch) = self.browse_channel.and_then(|i| CHANNELS.get(i)) {
                parts.push(ch.short_name.to_owned());
            }
            if self.explorer.language != ArchiveLanguage::All {
                parts.push(self.explorer.language.label().to_owned());
            }
            if !self.explorer.subject.trim().is_empty() {
                parts.push(self.explorer.subject.trim().to_owned());
            }
            if self.decade != ArchiveDecade::All {
                parts.push(
                    match self.decade {
                        ArchiveDecade::Pre1950 => "Bis 1949",
                        ArchiveDecade::Fifties => "1950er",
                        ArchiveDecade::Sixties => "1960er",
                        ArchiveDecade::SeventiesPlus => "1970er+",
                        ArchiveDecade::All => "",
                    }
                    .to_owned(),
                );
            }
            if self.length != ArchiveLength::All {
                parts.push(
                    match self.length {
                        ArchiveLength::Short => "Bis 20 Min.",
                        ArchiveLength::Medium => "20–60 Min.",
                        ArchiveLength::Feature => "Ab 60 Min.",
                        ArchiveLength::All => "",
                    }
                    .to_owned(),
                );
            }
            name = if parts.is_empty() {
                "Internet Archive".to_owned()
            } else {
                parts.join(" · ")
            };
        }
        ArchivePreset {
            name,
            query: self.search_input.trim().to_owned(),
            browse_channel: self.browse_channel,
            folder_id,
            folder_title,
            decade: Self::decade_code(self.decade).to_owned(),
            year_from: self.explorer.year_from.trim().to_owned(),
            year_to: self.explorer.year_to.trim().to_owned(),
            language: self.explorer.language.code().to_owned(),
            subject: self.explorer.subject.trim().to_owned(),
            length: Self::length_code(self.length).to_owned(),
            sort: if in_explorer {
                self.explorer.sort.code().to_owned()
            } else {
                Self::sort_code(self.sort).to_owned()
            },
        }
    }
}

#[derive(Deserialize)]
struct SearchEnvelope {
    response: SearchResponseBody,
}

#[derive(Deserialize)]
struct SearchResponseBody {
    docs: Vec<SearchDoc>,
}

#[derive(Deserialize)]
struct SearchDoc {
    identifier: String,
    #[serde(default)]
    title: serde_json::Value,
    #[serde(default)]
    description: serde_json::Value,
    #[serde(default)]
    year: serde_json::Value,
    #[serde(default)]
    runtime: serde_json::Value,
    #[serde(default)]
    downloads: Option<u64>,
}

#[derive(Deserialize)]
struct MetadataFilesEnvelope {
    #[serde(default)]
    result: Vec<MetadataFile>,
}

#[derive(Deserialize)]
struct MetadataFile {
    name: String,
    #[serde(default)]
    format: String,
    #[serde(default)]
    length: String,
}

pub(crate) fn json_text(v: &serde_json::Value) -> String {
    match v {
        serde_json::Value::String(s) => s.clone(),
        serde_json::Value::Number(n) => n.to_string(),
        serde_json::Value::Array(arr) => arr
            .iter()
            .filter_map(|el| el.as_str())
            .collect::<Vec<_>>()
            .join(" "),
        _ => String::new(),
    }
}

pub(crate) fn strip_basic_html(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut in_tag = false;
    for ch in s.chars() {
        match ch {
            '<' => in_tag = true,
            '>' => {
                in_tag = false;
                out.push(' ');
            }
            _ if !in_tag => out.push(ch),
            _ => {}
        }
    }
    collapse_whitespace(&out)
}

pub(crate) fn encode_query_component(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    for byte in raw.bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(byte as char);
            }
            b' ' => out.push('+'),
            _ => out.push_str(&format!("%{byte:02X}")),
        }
    }
    out
}

fn encode_path_segment(raw: &str) -> String {
    raw.split('/')
        .map(|seg| {
            let mut out = String::with_capacity(seg.len());
            for byte in seg.bytes() {
                match byte {
                    b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                        out.push(byte as char);
                    }
                    _ => out.push_str(&format!("%{byte:02X}")),
                }
            }
            out
        })
        .collect::<Vec<_>>()
        .join("/")
}

fn default_duration_for_channel(channel_idx: usize) -> u32 {
    match channel_idx {
        0 | 2 | 5 | 6 => 4800,
        1 | 8 => 480,
        3 | 7 => 1800,
        9 => 3600,
        _ => 720,
    }
}

pub(crate) fn channel_idx_for_collection(col_id: &str) -> usize {
    match col_id.to_lowercase().as_str() {
        "classic_cartoons" | "animationandcartoons" | "vintage_cartoons" | "more_animation"
        | "brick_films" | "machinima" => 1,
        "scifi_horror" | "film_scifi" => 2,
        "television" | "classic_tv" | "television_commercials" | "vhsvault" => 3,
        "prelinger" | "ephemera" => 4,
        "comedy_films" => 5,
        "film_noir" => 6,
        "nasa" | "science_and_technology" | "computersandtechvideos" => 7,
        "artsandmusicvideos" | "concertfilms" | "soundies" => 8,
        "silent_films" | "silenthalloffame" | "georgesmelies" => 9,
        _ => 0,
    }
}

pub(crate) fn is_unsuitable_archive_title(title: &str, desc: &str) -> bool {
    let hay = format!("{} {}", title.to_lowercase(), desc.to_lowercase());
    [
        "molester",
        "real sex",
        "sex madness",
        "naked witch",
        "xxx",
        "porn",
        "erotica",
        "hardcore",
        "nudist camp",
        "strip tease",
        "adult only",
    ]
    .iter()
    .any(|bad| hay.contains(bad))
}

/// Fetches a live channel or search query from `https://archive.org/advancedsearch.php`.
pub fn fetch_search(
    lucene_query: &str,
    channel_idx: usize,
    collection_label: &'static str,
    rows: usize,
) -> Result<Vec<ArchiveItem>, String> {
    let url = format!(
        "https://archive.org/advancedsearch.php?q={}&fl[]=identifier&fl[]=title&fl[]=description&fl[]=year&fl[]=runtime&fl[]=downloads&sort[]=downloads+desc&rows={rows}&output=json",
        encode_query_component(lucene_query)
    );
    let bytes = net::fetch_public_bytes(&url, 4 * 1024 * 1024, Duration::from_secs(18), "MyMediathek/0.2")?;
    let parsed: SearchEnvelope =
        serde_json::from_slice(&bytes).map_err(|e| format!("Internet Archive Antwort ungültig: {e}"))?;
    let default_secs = default_duration_for_channel(channel_idx);
    let items: Vec<ArchiveItem> = parsed
        .response
        .docs
        .into_iter()
        .filter(|doc| !doc.identifier.trim().is_empty())
        .filter_map(|doc| {
            let title = collapse_whitespace(&json_text(&doc.title));
            let title = if title.is_empty() {
                doc.identifier.clone()
            } else {
                title
            };
            let description = strip_basic_html(&json_text(&doc.description));
            if is_unsuitable_archive_title(&title, &description) {
                return None;
            }
            let year = json_text(&doc.year);
            let runtime_raw = json_text(&doc.runtime);
            let seconds = parse_archive_length(&runtime_raw).unwrap_or(default_secs);
            Some(ArchiveItem {
                identifier: doc.identifier,
                title,
                description,
                year,
                collection: collection_label,
                channel_idx,
                seconds,
                downloads: doc.downloads.unwrap_or(0),
            })
        })
        .collect();
    if items.is_empty() {
        return Err("Keine passenden Einträge im Internet Archive gefunden.".into());
    }
    Ok(items)
}

pub(crate) fn parse_archive_length(raw: &str) -> Option<u32> {
    let s = raw.trim();
    if s.is_empty() {
        return None;
    }
    if let Ok(secs) = s.parse::<f64>() {
        if secs.is_finite() && secs > 10. {
            return Some(secs.round() as u32);
        }
    }
    // Handle colon-separated timestamps including "01:14:43", "14:17", and "1:33.13".
    if s.contains(':') {
        let parts: Vec<u32> = s
            .split([':', '.'])
            .filter_map(|p| p.trim().parse::<u32>().ok())
            .collect();
        match parts.as_slice() {
            [m, sec] => return Some(m * 60 + sec),
            [h, m, sec] => return Some(h * 3600 + m * 60 + sec),
            _ => {}
        }
    }
    // Handle prose runtimes from archive.org metadata like "89 min.", "106 min", "22 hours 32 minutes".
    let lower = s.to_lowercase();
    let tokens: Vec<&str> = lower.split_whitespace().collect();
    let mut total_secs: u32 = 0;
    let mut matched = false;
    let mut idx = 0;
    while idx < tokens.len() {
        let num_str = tokens[idx].trim_matches(|c: char| !c.is_ascii_digit());
        if let Ok(val) = num_str.parse::<u32>() {
            let unit = tokens
                .get(idx + 1)
                .map(|u| u.trim_matches(|c: char| !c.is_ascii_alphabetic()))
                .unwrap_or("");
            if unit.starts_with("hour") || unit.starts_with("hr") || unit == "h" {
                total_secs = total_secs.saturating_add(val.saturating_mul(3600));
                matched = true;
                idx += 2;
                continue;
            } else if unit.starts_with("min") || unit == "m" {
                total_secs = total_secs.saturating_add(val.saturating_mul(60));
                matched = true;
                idx += 2;
                continue;
            } else if unit.starts_with("sec") || unit == "s" {
                total_secs = total_secs.saturating_add(val);
                matched = true;
                idx += 2;
                continue;
            }
        }
        idx += 1;
    }
    if matched && total_secs > 10 {
        return Some(total_secs);
    }
    None
}

fn select_best_mp4(files: &[MetadataFile]) -> Option<(&MetadataFile, Option<u32>)> {
    let mut best: Option<(i32, &MetadataFile, Option<u32>)> = None;
    for f in files {
        let lower = f.name.to_lowercase();
        if !lower.ends_with(".mp4") {
            continue;
        }
        if lower.contains("__ia_thumb") || lower.contains(".thumbs/") {
            continue;
        }
        let fmt = f.format.to_lowercase();
        let mut score = 10;
        if fmt.contains("h.264") || fmt.contains("mpeg4") {
            score += 20;
        }
        if lower.ends_with("_512kb.mp4") {
            score -= 8;
        }
        if lower.contains("hd") || lower.contains("720") || lower.contains("1080") {
            score += 6;
        }
        let dur = parse_archive_length(&f.length);
        if dur.is_some_and(|d| d >= 120) {
            score += 5;
        }
        if best.is_none_or(|(best_score, _, _)| score > best_score) {
            best = Some((score, f, dur));
        }
    }
    best.map(|(_, f, dur)| (f, dur))
}

/// Resolves an Internet Archive identifier into a direct HTTPS `.mp4` playback/download URL.
pub fn resolve_mp4_stream(identifier: &str) -> Result<ResolvedArchiveStream, String> {
    let clean_id = identifier.trim();
    if clean_id.is_empty() || clean_id.contains('/') || clean_id.contains("..") {
        return Err("Ungültige Internet-Archive-ID.".into());
    }
    let meta_url = format!("https://archive.org/metadata/{clean_id}/files");
    let bytes = net::fetch_public_bytes(&meta_url, 3 * 1024 * 1024, Duration::from_secs(9), "MyMediathek/0.2")?;
    let parsed: MetadataFilesEnvelope =
        serde_json::from_slice(&bytes).map_err(|e| format!("Metadaten ungültig: {e}"))?;
    let (file, dur) = select_best_mp4(&parsed.result)
        .ok_or_else(|| "Für diesen Eintrag gibt es keinen direkten MP4-Stream — nutze „Auf archive.org öffnen“.".to_owned())?;
    let stream_url = format!(
        "https://archive.org/download/{clean_id}/{}",
        encode_path_segment(&file.name)
    );
    Ok(ResolvedArchiveStream {
        identifier: clean_id.to_owned(),
        stream_url,
        duration_secs: dur,
    })
}

fn format_compact_count(n: u64) -> String {
    if n >= 1_000_000 {
        format!("{:.1}M", n as f64 / 1_000_000.)
    } else if n >= 1_000 {
        format!("{}k", n / 1_000)
    } else {
        n.to_string()
    }
}

/// Priority+ responsive tab splitter: returns how many leading tabs fit directly inside `max_w`.
/// When all tabs fit, returns `widths.len()` (no `"Mehr ▾"` dropdown needed); otherwise reserves
/// room for `more_w` and returns the largest prefix that fits cleanly.
fn split_responsive_tabs(widths: &[f32], max_w: f32, more_w: f32, spacing: f32) -> usize {
    if widths.is_empty() {
        return 0;
    }
    let total: f32 =
        widths.iter().sum::<f32>() + spacing * widths.len().saturating_sub(1) as f32;
    if total <= max_w {
        return widths.len();
    }
    let mut used = 0.0f32;
    let mut fit = 0usize;
    for (i, &w) in widths.iter().enumerate() {
        let next_used = if i == 0 { w } else { used + spacing + w };
        if next_used + spacing + more_w <= max_w {
            used = next_used;
            fit = i + 1;
        } else {
            break;
        }
    }
    fit.max(1)
}

impl App {
    /// Politely loads at most ONE Internet Archive channel at a time in the background,
    /// with a 120s cooldown after errors so failed requests can NEVER spin up a thread/repaint storm.
    pub fn ensure_archive_channel_loaded(&mut self, ctx: &Context, preferred: usize) {
        if self.shot.is_some() || self.archive.loading_channel.is_some() {
            return;
        }
        let next = std::iter::once(preferred)
            .chain(0..CHANNELS.len())
            .find(|&idx| {
                idx < CHANNELS.len()
                    && !self.archive.fetched_channels.contains(&idx)
                    && self
                        .archive
                        .failed_channels
                        .get(&idx)
                        .is_none_or(|when| when.elapsed() >= FAILED_COOLDOWN)
            });
        let Some(ch_idx) = next else {
            return;
        };
        self.archive.loading_channel = Some(ch_idx);
        let def = &CHANNELS[ch_idx];
        let query = def.query.to_owned();
        let name = def.name;
        let (tx, ctx) = (self.tx.clone(), ctx.clone());
        thread::spawn(move || {
            let result = fetch_search(&query, ch_idx, name, ARCHIVE_CHANNEL_ROWS);
            let _ = tx.send(Event::ArchiveChannelLoaded(ch_idx, result));
            ctx.request_repaint();
        });
    }

    pub fn search_archive(&mut self, ctx: &Context) {
        let trimmed = self.archive.search_input.trim().to_owned();
        if trimmed.is_empty() {
            self.archive.search_results.clear();
            self.archive.search_active_query.clear();
            self.archive.searching = false;
            return;
        }
        if self.shot.is_some() {
            return;
        }
        self.archive.searching = true;
        self.archive.error = None;
        self.archive.search_active_query = trimmed.clone();
        let col_filter = self
            .archive
            .browse_channel
            .and_then(|idx| CHANNELS.get(idx))
            .map(|c| format!("({}) AND ", c.query))
            .unwrap_or_else(|| {
                "mediatype:(movies) AND format:(MPEG4) AND NOT access-restricted-item:(true) AND "
                    .into()
            });
        let safe_term = trimmed.replace('"', "");
        let lucene = format!("{col_filter}({safe_term})");
        let ch_idx = self.archive.browse_channel.unwrap_or(0);
        let label = self
            .archive
            .browse_channel
            .and_then(|idx| CHANNELS.get(idx))
            .map_or("Internet Archive", |c| c.name);
        let (tx, ctx) = (self.tx.clone(), ctx.clone());
        thread::spawn(move || {
            let result = fetch_search(&lucene, ch_idx, label, 36);
            let _ = tx.send(Event::ArchiveSearchDone(trimmed, result));
            ctx.request_repaint();
        });
    }

    /// Politely loads live subfolders (always) and paginated playable films (when inside a subfolder
    /// or actively filtering/searching) for the currently open Internet Archive folder.
    pub fn ensure_folder_loaded(&mut self, ctx: &Context, load_items: bool) {
        if self.shot.is_some() {
            return;
        }
        let col_id = self.archive.explorer.current_id().to_owned();
        if self.archive.explorer.should_fetch_subfolders(&col_id) {
            self.archive.explorer.loading_subfolders = Some(col_id.clone());
            let (tx, ctx_bg) = (self.tx.clone(), ctx.clone());
            let id_bg = col_id.clone();
            thread::spawn(move || {
                let result = fetch_folder_subfolders(&id_bg);
                let _ = tx.send(Event::ArchiveFolderSubfoldersLoaded(id_bg, result));
                ctx_bg.request_repaint();
            });
        }
        if load_items {
            let query = self.archive.current_folder_query();
            let sig = query.signature();
            if self.archive.explorer.should_fetch_items(&col_id, &sig) {
                self.archive.explorer.loading_items = Some((col_id.clone(), sig.clone(), 1));
                let (tx, ctx_bg) = (self.tx.clone(), ctx.clone());
                let id_bg = col_id.clone();
                let sig_bg = sig.clone();
                thread::spawn(move || {
                    let result = fetch_folder_items(&id_bg, &query, 1, FOLDER_PAGE_ROWS);
                    let _ = tx.send(Event::ArchiveFolderItemsLoaded {
                        collection_id: id_bg,
                        query_sig: sig_bg,
                        page: 1,
                        result,
                    });
                    ctx_bg.request_repaint();
                });
            }
        }
    }

    /// Loads the next paginated batch of playable films inside the current folder.
    pub fn load_next_folder_page(&mut self, ctx: &Context) {
        if self.shot.is_some() || self.archive.explorer.loading_items.is_some() {
            return;
        }
        let col_id = self.archive.explorer.current_id().to_owned();
        let query = self.archive.current_folder_query();
        let sig = query.signature();
        let next_page = self
            .archive
            .explorer
            .listings
            .get(&col_id)
            .filter(|l| l.query_signature == sig)
            .map_or(1, |l| l.page_loaded + 1);
        self.archive.explorer.loading_items = Some((col_id.clone(), sig.clone(), next_page));
        let (tx, ctx_bg) = (self.tx.clone(), ctx.clone());
        thread::spawn(move || {
            let result = fetch_folder_items(&col_id, &query, next_page, FOLDER_PAGE_ROWS);
            let _ = tx.send(Event::ArchiveFolderItemsLoaded {
                collection_id: col_id,
                query_sig: sig,
                page: next_page,
                result,
            });
            ctx_bg.request_repaint();
        });
    }

    pub fn resolve_archive_item(
        &mut self,
        ctx: &Context,
        item: ArchiveItem,
        action: ArchiveResolveAction,
    ) {
        if self.shot.is_some() {
            self.status = "Vorschaumodus · Internet-Archive-Stream im Live-Betrieb verfügbar.".into();
            return;
        }
        if let Some(cached) = self.archive.resolved_cache.get(&item.identifier).cloned() {
            let film = item.to_film(cached.stream_url, cached.duration_secs);
            match action {
                ArchiveResolveAction::PlayFull {
                    start_secs,
                    zap_channel,
                } => {
                    let zap = zap_channel.map(|channel_idx| ZapContext::Archive { channel_idx });
                    self.play_at(&film, start_secs, zap);
                }
                ArchiveResolveAction::PlayInline { .. } => {
                    // Handled inline on the next frame via resolved_cache.
                }
                ArchiveResolveAction::Download => {
                    self.download(ctx, &film);
                }
            }
            return;
        }
        if self.archive.resolving.as_deref() == Some(item.identifier.as_str()) {
            return;
        }
        // Avoid retrying a just-failed item in an inline auto-play loop.
        if matches!(action, ArchiveResolveAction::PlayInline { .. })
            && self
                .archive
                .resolve_failed
                .get(&item.identifier)
                .is_some_and(|when| when.elapsed() < FAILED_COOLDOWN)
        {
            return;
        }
        self.archive.resolving = Some(item.identifier.clone());
        self.archive.error = None;
        self.status = match action {
            ArchiveResolveAction::Download => {
                format!("Bereite Download für „{}“ (archive.org) vor …", item.title)
            }
            _ => format!("Lade Stream für „{}“ (archive.org) …", item.title),
        };
        let (tx, ctx) = (self.tx.clone(), ctx.clone());
        thread::spawn(move || {
            let result = resolve_mp4_stream(&item.identifier);
            let _ = tx.send(Event::ArchiveStreamResolved {
                item,
                action,
                result,
            });
            ctx.request_repaint();
        });
    }

    pub fn play_archive_item(
        &mut self,
        ctx: &Context,
        item: ArchiveItem,
        start_secs: Option<f64>,
        zap_channel: Option<usize>,
    ) {
        self.resolve_archive_item(
            ctx,
            item,
            ArchiveResolveAction::PlayFull {
                start_secs,
                zap_channel,
            },
        );
    }

    pub fn download_archive_item(&mut self, ctx: &Context, item: ArchiveItem) {
        self.resolve_archive_item(ctx, item, ArchiveResolveAction::Download);
    }

    pub fn international_page(&mut self, ui: &mut Ui, p: &Palette, frame: &eframe::Frame) {
        let ctx = ui.ctx().clone();
        let deterministic = self.shot.is_some();

        // Politely load one channel at a time in the background (never 5 at once!).
        self.ensure_archive_channel_loaded(&ctx, self.archive.active_channel);
        if self.archive.mode == ArchiveMode::TvGuide && !deterministic {
            ctx.request_repaint_after(Duration::from_secs(5));
        }

        // If an item's detail view is open inside International, show it cleanly (Esc returns).
        if let Some(item) = self.archive.selected_item.clone() {
            if ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape)) {
                self.archive.selected_item = None;
                return;
            }
            self.international_details(ui, p, &item);
            return;
        }

        // Unified header mirroring Mediathek (sidebar owns Entdecken / Alle Filme / TV-Guide).
        if self.archive.mode == ArchiveMode::TvGuide {
            let (_, now_secs) = berlin_now(deterministic);
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing = Vec2::new(10., 6.);
                ui.label(text("TV-Guide · Internet Archive", 24., p.text).family(art::heading()));
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    ui.spacing_mut().item_spacing.x = 10.;
                    if glyph_button_sized(
                        ui,
                        p,
                        Glyph::Refresh,
                        "Frische Einträge von archive.org laden",
                        false,
                        36.,
                    )
                    .clicked()
                    {
                        self.archive.fetched_channels.clear();
                        self.archive.failed_channels.clear();
                        self.archive.error = None;
                        self.ensure_archive_channel_loaded(&ctx, self.archive.active_channel);
                    }
                    ui.label(text(format!("{} Uhr", format_hhmm(now_secs)), 12., p.muted));
                });
            });
            ui.add_space(8.);
        } else {
            self.archive_toolbar(ui, p);
            ui.add_space(5.);
        }

        if let Some(err) = &self.archive.error {
            self.status = err.clone();
        }
        if self.archive.resolving.is_some() {
            self.status = "Stream-Adresse wird vom Internet Archive geladen …".into();
        }

        match self.archive.mode {
            ArchiveMode::Discover => self.international_discover(ui, p, deterministic),
            ArchiveMode::All => self.international_all(ui, p, deterministic),
            ArchiveMode::TvGuide => self.international_tv_guide(ui, p, frame, deterministic),
        }
    }

    fn archive_active_filter_count(&self) -> usize {
        usize::from(self.archive.browse_channel.is_some())
            + usize::from(self.archive.decade != ArchiveDecade::All)
            + usize::from(self.archive.length != ArchiveLength::All)
            + usize::from(!self.archive.search_active_query.is_empty())
    }

    /// Unified search bar, Filter panel button, refresh button and collapsible quick-filter strip
    /// mirroring Mediathek's `toolbar()` pixel-for-pixel.
    fn archive_toolbar(&mut self, ui: &mut Ui, p: &Palette) {
        const BAR_HEIGHT: f32 = 46.;
        let ctx = ui.ctx().clone();
        let search_id = Id::unique("archive_search_bar");
        let cmd_f = ctx.input(|i| i.modifiers.command && i.key_pressed(Key::F));
        let slash = !ctx.egui_wants_keyboard_input()
            && ctx.input_mut(|i| {
                if i.consume_key(egui::Modifiers::NONE, Key::Slash) {
                    i.events
                        .retain(|e| !matches!(e, egui::Event::Text(t) if t == "/"));
                    true
                } else {
                    false
                }
            });
        if cmd_f || slash {
            ctx.memory_mut(|m| m.request_focus(search_id));
        }
        let focused = ctx.memory(|m| m.has_focus(search_id));
        if focused && ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, Key::Escape)) {
            if !self.archive.search_input.is_empty() {
                self.archive.search_input.clear();
                self.archive.search_active_query.clear();
                self.archive.search_results.clear();
            } else {
                ctx.memory_mut(|m| m.surrender_focus(search_id));
            }
        }
        let in_explorer = self.archive.mode == ArchiveMode::All;
        let filters_active = if in_explorer {
            self.archive.explorer.active_facet_count(
                &self.archive.search_input,
                self.archive.decade,
                self.archive.length,
            )
        } else {
            self.archive_active_filter_count()
        };
        let mut trigger_remote_search = false;

        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 10.;
            let narrow = ui.available_width() < 640.;
            let filter_width = if narrow {
                BAR_HEIGHT
            } else if in_explorer {
                164.
            } else {
                128.
            };
            let right = filter_width + 10. + BAR_HEIGHT + 10.;
            let bar_width = (ui.available_width() - right).max(220.);
            let stroke = if focused {
                Stroke::new(1.5, p.accent)
            } else {
                Stroke::new(1., p.line)
            };
            let bar = Frame::new()
                .fill(p.surface)
                .stroke(stroke)
                .corner_radius(14)
                .inner_margin(Margin::symmetric(12, 0))
                .show(ui, |ui| {
                    ui.allocate_ui_with_layout(
                        Vec2::new(bar_width - 24., BAR_HEIGHT),
                        Layout::left_to_right(Align::Center),
                        |ui| {
                            ui.set_min_size(Vec2::new(bar_width - 24., BAR_HEIGHT));
                            ui.spacing_mut().item_spacing.x = 6.;
                            let (icon, _) =
                                ui.allocate_exact_size(Vec2::new(24., 24.), Sense::hover());
                            Glyph::Search.paint(
                                ui.painter(),
                                icon.center(),
                                if focused { p.accent } else { p.muted },
                            );
                            ui.add_space(2.);
                            let tail = if self.archive.search_input.is_empty() {
                                52.
                            } else {
                                86.
                            };
                            let width = (ui.available_width() - tail).max(60.);
                            let hint = if width < 230. {
                                "Suchen".to_owned()
                            } else if in_explorer {
                                format!("In „{}“ suchen …", self.archive.explorer.current_title())
                            } else if filters_active == 0 {
                                "Titel, Genre oder Jahr suchen".to_owned()
                            } else {
                                "In dieser Auswahl suchen".to_owned()
                            };
                            let edit = ui.add(
                                TextEdit::singleline(&mut self.archive.search_input)
                                    .id(search_id)
                                    .frame(Frame::NONE)
                                    .font(FontId::proportional(15.))
                                    .align(Align2::LEFT_CENTER)
                                    .min_size(Vec2::new(width, BAR_HEIGHT - 8.))
                                    .desired_width(width)
                                    .hint_text(text(hint, 15., p.muted)),
                            );
                            if edit.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter)) {
                                trigger_remote_search = true;
                            }
                            if edit.changed() {
                                if self.archive.search_input.trim()
                                    != self.archive.search_active_query.trim()
                                {
                                    self.archive.search_active_query.clear();
                                    self.archive.search_results.clear();
                                }
                                if self.archive.mode == ArchiveMode::Discover {
                                    self.archive.mode = ArchiveMode::All;
                                }
                            }
                            if !self.archive.search_input.is_empty() {
                                let (rect, response) =
                                    ui.allocate_exact_size(Vec2::splat(28.), Sense::click());
                                if response.hovered() {
                                    ui.painter()
                                        .circle_filled(rect.center(), 13., p.surface_hover);
                                    ctx.set_cursor_icon(egui::CursorIcon::PointingHand);
                                }
                                Glyph::Close.paint(ui.painter(), rect.center(), p.muted);
                                if response.on_hover_text("Suche leeren").clicked() {
                                    self.archive.search_input.clear();
                                    self.archive.search_active_query.clear();
                                    self.archive.search_results.clear();
                                    ctx.memory_mut(|m| m.request_focus(search_id));
                                }
                            }
                            let key = if cfg!(target_os = "macos") {
                                "⌘ F"
                            } else {
                                "Strg F"
                            };
                            ui.label(text(key, 12., p.muted));
                        },
                    );
                });
            if bar.response.interact(Sense::click()).clicked() {
                ctx.memory_mut(|m| m.request_focus(search_id));
            }

            let size = Vec2::new(filter_width, BAR_HEIGHT);
            let filter_active_visual = if in_explorer {
                self.archive.explorer.second_nav_open || filters_active > 0
            } else {
                self.archive.filters_open || filters_active > 0
            };
            let filter_label = if in_explorer {
                if filters_active > 0 {
                    format!("Ordner & Filter ({filters_active})")
                } else {
                    "Ordner & Filter".to_owned()
                }
            } else {
                "Filter".to_owned()
            };
            let filter_hint = if in_explorer {
                if self.archive.explorer.second_nav_open {
                    "Ordner- & Filter-Navigation einklappen"
                } else {
                    "Ordner- & Filter-Navigation ausklappen"
                }
                .to_owned()
            } else if filters_active > 0 {
                format!("Alle Filter anzeigen ({filters_active} aktiv)")
            } else {
                "Alle Filter anzeigen".to_owned()
            };
            let filter_button = if narrow {
                glyph_button_sized(
                    ui,
                    p,
                    Glyph::Filter,
                    &filter_hint,
                    filter_active_visual,
                    BAR_HEIGHT,
                )
            } else {
                icon_text_button(
                    ui,
                    p,
                    Glyph::Filter,
                    &filter_label,
                    filter_active_visual,
                    size,
                )
                .on_hover_text(filter_hint)
            };
            if filter_button.clicked() {
                if in_explorer {
                    self.archive.explorer.second_nav_open =
                        !self.archive.explorer.second_nav_open;
                } else {
                    self.archive.filters_open = !self.archive.filters_open;
                }
            }
            let is_busy = if in_explorer {
                self.archive.explorer.loading_subfolders.is_some()
                    || self.archive.explorer.loading_items.is_some()
            } else {
                self.archive.loading_channel.is_some() || self.archive.searching
            };
            if is_busy {
                let (rect, _) = ui.allocate_exact_size(Vec2::splat(BAR_HEIGHT), Sense::hover());
                egui::Spinner::new()
                    .size(22.)
                    .paint_at(ui, Rect::from_center_size(rect.center(), Vec2::splat(22.)));
            } else if glyph_button_sized(
                ui,
                p,
                Glyph::Refresh,
                "Frische Einträge von archive.org laden",
                false,
                BAR_HEIGHT,
            )
            .clicked()
            {
                if in_explorer {
                    let cur = self.archive.explorer.current_id().to_owned();
                    if let Some(l) = self.archive.explorer.listings.get_mut(&cur) {
                        l.subfolders_loaded = false;
                        l.page_loaded = 0;
                        l.query_signature.clear();
                    }
                    self.archive.explorer.failed_subfolders.remove(&cur);
                    self.archive.explorer.failed_items.retain(|(id, _), _| id != &cur);
                    self.archive.error = None;
                    let load_films = !self.archive.explorer.is_root()
                        || self.archive.current_folder_query().has_active_facets()
                        || self.archive.explorer.show_root_films;
                    self.ensure_folder_loaded(&ctx, load_films);
                } else {
                    self.archive.fetched_channels.clear();
                    self.archive.failed_channels.clear();
                    self.archive.error = None;
                    self.ensure_archive_channel_loaded(&ctx, self.archive.active_channel);
                }
            }
        });

        if trigger_remote_search {
            self.archive.mode = ArchiveMode::All;
            let cur = self.archive.explorer.current_id().to_owned();
            if let Some(l) = self.archive.explorer.listings.get_mut(&cur) {
                l.page_loaded = 0;
                l.query_signature.clear();
            }
            self.archive.explorer.failed_items.retain(|(id, _), _| id != &cur);
            self.ensure_folder_loaded(&ctx, true);
        }

        if in_explorer {
            return;
        }

        // Collapsible quick-filter strip (identical sort capsule + chip pills as Mediathek).
        ui.add_space(6.);
        let open = !self.profile.collapsed.contains("ia_quick");
        let mut toggle = false;
        let mut clear = false;
        ui.horizontal(|ui| {
            let (rect, response) = ui.allocate_exact_size(Vec2::splat(30.), Sense::click());
            if response.hovered() {
                ui.painter().circle_filled(rect.center(), 15., p.surface);
                ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
            }
            (if open { Glyph::Down } else { Glyph::Forward }).paint(
                ui.painter(),
                rect.center(),
                p.muted,
            );
            focus_ring(ui, p, &response, 15);
            toggle |= response
                .on_hover_text(if open {
                    "Schnellfilter einklappen"
                } else {
                    "Schnellfilter ausklappen"
                })
                .clicked();
            if open {
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing = Vec2::new(8., 6.);
                    Frame::new()
                        .fill(p.input_well)
                        .stroke(Stroke::new(1., p.line))
                        .corner_radius(19)
                        .inner_margin(Margin::same(3))
                        .show(ui, |ui| {
                            ui.spacing_mut().item_spacing.x = 2.;
                            for (sort, label) in [
                                (ArchiveSort::Popular, "Beliebteste"),
                                (ArchiveSort::Newest, "Neueste"),
                                (ArchiveSort::Title, "Titel A–Z"),
                                (ArchiveSort::Shortest, "Kürzeste"),
                            ] {
                                let active = self.archive.sort == sort;
                                let resp = ui.add(
                                    Button::new(
                                        text(label, 13., if active { p.on_accent } else { p.muted })
                                            .strong(),
                                    )
                                    .fill(if active {
                                        p.text
                                    } else {
                                        Color32::TRANSPARENT
                                    })
                                    .stroke(Stroke::NONE)
                                    .corner_radius(16)
                                    .min_size(Vec2::new(0., 30.)),
                                );
                                if resp.hovered() {
                                    ctx.set_cursor_icon(egui::CursorIcon::PointingHand);
                                }
                                focus_ring(ui, p, &resp, 18);
                                if resp.on_hover_text("Sortierung").clicked() {
                                    self.archive.sort = sort;
                                }
                            }
                        });
                    ui.add_space(4.);
                    for (dec, label) in [
                        (ArchiveDecade::Pre1950, "Bis 1949"),
                        (ArchiveDecade::Fifties, "1950er"),
                        (ArchiveDecade::Sixties, "1960er"),
                        (ArchiveDecade::SeventiesPlus, "1970er+"),
                    ] {
                        let active = self.archive.decade == dec;
                        if chip(ui, p, label, active).clicked() {
                            self.archive.decade = if active { ArchiveDecade::All } else { dec };
                        }
                    }
                    for (len, label) in [
                        (ArchiveLength::Short, "Bis 20 Min."),
                        (ArchiveLength::Medium, "20–60 Min."),
                        (ArchiveLength::Feature, "Ab 60 Min."),
                    ] {
                        let active = self.archive.length == len;
                        if chip(ui, p, label, active).clicked() {
                            self.archive.length = if active { ArchiveLength::All } else { len };
                        }
                    }
                });
            } else {
                let sort_label = match self.archive.sort {
                    ArchiveSort::Popular => "Beliebteste",
                    ArchiveSort::Newest => "Neueste",
                    ArchiveSort::Oldest => "Älteste",
                    ArchiveSort::Title => "Titel A–Z",
                    ArchiveSort::Shortest => "Kürzeste",
                };
                let mut parts = vec![format!("Sortiert: {sort_label}")];
                if filters_active == 0 {
                    parts.push("keine Filter".into());
                } else {
                    parts.push(format!("{filters_active} aktiv"));
                }
                let summary = ui.add(
                    egui::Label::new(text(parts.join("  ·  "), 13., p.muted))
                        .truncate()
                        .sense(Sense::click()),
                );
                if summary.hovered() {
                    ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
                }
                toggle |= summary.on_hover_text("Schnellfilter ausklappen").clicked();
                if filters_active > 0 && ui.link(text("Alle löschen", 13., p.accent)).clicked() {
                    clear = true;
                }
            }
        });
        if toggle {
            if !self.profile.collapsed.remove("ia_quick") {
                self.profile.collapsed.insert("ia_quick".into());
            }
            self.save();
        }
        if clear {
            self.archive.browse_channel = None;
            self.archive.discover_tab = 0;
            self.archive.decade = ArchiveDecade::All;
            self.archive.length = ArchiveLength::All;
            self.archive.search_active_query.clear();
            self.archive.search_results.clear();
        }

        // Expandable "Alle Filter" panel matching Mediathek's filter panel.
        if self.archive.filters_open {
            ui.add_space(6.);
            let max_height = (ui.available_height() * 0.72).max(200.);
            p.panel_frame(16).show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.horizontal(|ui| {
                    ui.label(text("Alle Filter", 18., p.text).family(art::heading()));
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if glyph_button(ui, p, Glyph::Close, "Filter schließen", false).clicked() {
                            self.archive.filters_open = false;
                        }
                        if action(ui, p, "Alles zurücksetzen", false).clicked() {
                            self.archive.browse_channel = None;
                            self.archive.discover_tab = 0;
                            self.archive.decade = ArchiveDecade::All;
                            self.archive.length = ArchiveLength::All;
                            self.archive.sort = ArchiveSort::Popular;
                            self.archive.search_input.clear();
                            self.archive.search_active_query.clear();
                            self.archive.search_results.clear();
                        }
                        if !self.archive.search_input.trim().is_empty()
                            && action(ui, p, "Live auf archive.org suchen", true).clicked()
                        {
                            self.archive.mode = ArchiveMode::All;
                            self.search_archive(&ctx);
                        }
                    });
                });
                ui.add_space(4.);
                ScrollArea::vertical()
                    .id_salt("archive_filter_panel")
                    .max_height(max_height)
                    .auto_shrink([false, true])
                    .show(ui, |ui| {
                ui.label(text("Sammlung", 12., p.muted).strong());
                ui.add_space(2.);
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing = Vec2::new(6., 6.);
                    if chip(ui, p, "Alle Sammlungen", self.archive.browse_channel.is_none())
                        .clicked()
                    {
                        self.archive.browse_channel = None;
                        self.archive.discover_tab = 0;
                        self.archive.search_active_query.clear();
                        self.archive.search_results.clear();
                    }
                    for (idx, ch) in CHANNELS.iter().enumerate() {
                        let active = self.archive.browse_channel == Some(idx);
                        if chip(ui, p, ch.name, active).clicked() {
                            self.archive.browse_channel = if active { None } else { Some(idx) };
                            self.archive.discover_tab = if active { 0 } else { idx + 1 };
                            self.archive.search_active_query.clear();
                            self.archive.search_results.clear();
                            self.ensure_archive_channel_loaded(&ctx, idx);
                        }
                    }
                });
                ui.add_space(6.);
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing = Vec2::new(6., 6.);
                    ui.label(text("Jahrzehnt:", 12., p.muted).strong());
                    for (dec, label) in [
                        (ArchiveDecade::Pre1950, "Bis 1949"),
                        (ArchiveDecade::Fifties, "1950er"),
                        (ArchiveDecade::Sixties, "1960er"),
                        (ArchiveDecade::SeventiesPlus, "1970er+"),
                    ] {
                        let active = self.archive.decade == dec;
                        if chip(ui, p, label, active).clicked() {
                            self.archive.decade = if active { ArchiveDecade::All } else { dec };
                        }
                    }
                    ui.add_space(10.);
                    ui.label(text("Dauer:", 12., p.muted).strong());
                    for (len, label) in [
                        (ArchiveLength::Short, "Bis 20 Min."),
                        (ArchiveLength::Medium, "20–60 Min."),
                        (ArchiveLength::Feature, "Ab 60 Min."),
                    ] {
                        let active = self.archive.length == len;
                        if chip(ui, p, label, active).clicked() {
                            self.archive.length = if active { ArchiveLength::All } else { len };
                        }
                    }
                });
                ui.add_space(8.);
                ui.separator();
                ui.add_space(6.);
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing = Vec2::new(8., 6.);
                    ui.label(text("Suche speichern:", 12., p.muted).strong());
                    let preset_id = Id::unique("archive_preset_name");
                    let edit = ui.add(
                        TextEdit::singleline(&mut self.archive.preset_name)
                            .id(preset_id)
                            .desired_width(210.)
                            .hint_text("Name der Suche (z. B. 50er Sci-Fi)"),
                    );
                    let enter = edit.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
                    if action(ui, p, "Speichern", true).clicked() || enter {
                        let preset = self.archive.current_as_preset();
                        if let Some(pos) = self
                            .profile
                            .archive_presets
                            .iter()
                            .position(|p| p.name.eq_ignore_ascii_case(&preset.name))
                        {
                            self.profile.archive_presets[pos] = preset.clone();
                        } else {
                            self.profile.archive_presets.push(preset.clone());
                        }
                        self.archive.preset_name.clear();
                        self.status = format!("Suche „{}“ gespeichert", preset.name);
                        self.save();
                    }
                });
                });
            });
        }
    }

    pub fn apply_archive_preset(&mut self, ctx: &Context, preset: &ArchivePreset) {
        self.archive.search_input = preset.query.clone();
        self.archive.browse_channel = preset.browse_channel.filter(|&i| i < CHANNELS.len());
        self.archive.discover_tab = self.archive.browse_channel.map_or(0, |i| i + 1);
        self.archive.decade = ArchiveState::decade_from_code(&preset.decade);
        self.archive.length = ArchiveState::length_from_code(&preset.length);
        self.archive.sort = ArchiveState::sort_from_code(&preset.sort);
        self.archive.explorer.year_from = preset.year_from.clone();
        self.archive.explorer.year_to = preset.year_to.clone();
        self.archive.explorer.language = ArchiveLanguage::from_code(&preset.language);
        self.archive.explorer.subject = preset.subject.clone();
        self.archive.explorer.sort = ArchiveFolderSort::from_code(&preset.sort);
        if !preset.folder_id.is_empty() {
            self.archive
                .explorer
                .open_folder_with_ancestors(&preset.folder_id, &preset.folder_title);
        } else if let Some(ch) = self.archive.browse_channel {
            let (fid, ftitle) = folder_for_discover_channel(ch);
            self.archive.explorer.open_folder_with_ancestors(fid, ftitle);
        } else {
            self.archive.explorer.navigate_to_root();
        }
        self.archive.selected_item = None;
        self.archive.mode = ArchiveMode::All;
        self.go(crate::Page::International);
        let load_films = !self.archive.explorer.is_root()
            || self.archive.current_folder_query().has_active_facets();
        self.ensure_folder_loaded(ctx, load_films);
    }

    fn filtered_archive_items(&self, channel_override: Option<Option<usize>>) -> Vec<ArchiveItem> {
        let effective_channel = channel_override.unwrap_or(self.archive.browse_channel);
        let raw_pool: Vec<ArchiveItem> = if !self.archive.search_active_query.is_empty() {
            self.archive.search_results.clone()
        } else if let Some(ch) = effective_channel {
            // Pull directly from the selected collection BEFORE deduplicating so cross-listed classics stay visible!
            let mut seen = HashSet::new();
            self.archive
                .channel_items
                .get(ch)
                .into_iter()
                .flatten()
                .filter(|it| seen.insert(it.identifier.clone()))
                .cloned()
                .collect()
        } else {
            let mut seen = HashSet::new();
            self.archive
                .channel_items
                .iter()
                .flat_map(|list| list.iter().cloned())
                .filter(|it| seen.insert(it.identifier.clone()))
                .collect()
        };
        let local_q = self.archive.search_input.trim().to_owned();
        let mut items: Vec<ArchiveItem> = raw_pool
            .into_iter()
            .filter(|it| {
                if self.profile.hidden.contains(&it.saved_key())
                    || self.archive.unavailable.contains(&it.identifier)
                {
                    return false;
                }
                if let Some(ch) = effective_channel {
                    if it.channel_idx != ch && self.archive.search_active_query.is_empty() {
                        return false;
                    }
                }
                let decade_ok = match self.archive.decade {
                    ArchiveDecade::All => true,
                    other => it.year_num().is_some_and(|y| match other {
                        ArchiveDecade::All => true,
                        ArchiveDecade::Pre1950 => y < 1950,
                        ArchiveDecade::Fifties => (1950..=1959).contains(&y),
                        ArchiveDecade::Sixties => (1960..=1969).contains(&y),
                        ArchiveDecade::SeventiesPlus => y >= 1970,
                    }),
                };
                let length_ok = match self.archive.length {
                    ArchiveLength::All => true,
                    ArchiveLength::Short => it.seconds < 20 * 60,
                    ArchiveLength::Medium => (20 * 60..=60 * 60).contains(&it.seconds),
                    ArchiveLength::Feature => it.seconds > 60 * 60,
                };
                let query_ok = local_q.is_empty()
                    || !self.archive.search_active_query.is_empty()
                    || {
                        let q = local_q.to_lowercase();
                        let hay = format!(
                            "{} {} {} {}",
                            it.title.to_lowercase(),
                            it.description.to_lowercase(),
                            it.collection.to_lowercase(),
                            it.year
                        );
                        q.split_whitespace().all(|tok| hay.contains(tok))
                    };
                decade_ok && length_ok && query_ok
            })
            .collect();

        match self.archive.sort {
            ArchiveSort::Popular => items.sort_by_key(|i| std::cmp::Reverse(i.downloads)),
            ArchiveSort::Newest => items.sort_by_key(|i| std::cmp::Reverse(i.year_num().unwrap_or(0))),
            ArchiveSort::Oldest => items.sort_by_key(|i| i.year_num().unwrap_or(9999)),
            ArchiveSort::Title => items.sort_by_key(|a| a.title.to_lowercase()),
            ArchiveSort::Shortest => items.sort_by_key(|i| i.seconds),
        }
        items
    }

    fn international_discover(&mut self, ui: &mut Ui, p: &Palette, deterministic: bool) {
        let ctx = ui.ctx().clone();
        let mut open_detail: Option<ArchiveItem> = None;
        let mut play_item: Option<ArchiveItem> = None;
        let mut dl_item: Option<ArchiveItem> = None;
        let mut bookmark_item: Option<ArchiveItem> = None;
        let mut hide_item: Option<ArchiveItem> = None;

        ScrollArea::vertical()
            .id_salt("archive_discover")
            .auto_shrink([false, false])
            .show(ui, |ui| {
                // 1. Collapsible rotating "Im Fokus" Hero — identical design & buttons to Mediathek!
                let highlights = self.archive.highlights(&self.profile.hidden);
                if !highlights.is_empty() {
                    if self.fold_header(ui, p, "ia_highlights", "Im Fokus") {
                        ui.add_space(4.);
                        let count = highlights.len();
                        let now = ctx.input(|i| i.time);
                        if self.archive.hero_since == 0. {
                            self.archive.hero_since = now;
                        }
                        let index = self.archive.hero_index % count;
                        let hero = highlights[index].clone();

                        let width = ui.available_width();
                        let compact = width < 620.;
                        let inner_w = (width - 56.).max(120.);
                        let title_width = inner_w.min(if compact {
                            440.
                        } else {
                            (width * 0.52).clamp(420., 640.)
                        });
                        let text_width =
                            inner_w.min(if compact { 420. } else { (width * 0.48).clamp(380., 540.) });
                        let title_chars = hero.title.chars().count();
                        let title_size = if compact {
                            if title_chars > 38 { 22. } else { 26. }
                        } else if title_chars > 46 {
                            28.
                        } else if title_chars > 26 {
                            34.
                        } else {
                            38.
                        };
                        let mut title_job = egui::text::LayoutJob::simple(
                            hero.title.clone(),
                            FontId::new(title_size, art::heading()),
                            art::rgb(0xf6f4f9),
                            title_width,
                        );
                        title_job.wrap.max_rows = 2;
                        let description = if hero.description.is_empty() {
                            None
                        } else {
                            let plain = collapse_whitespace(&hero.description);
                            let mut job = egui::text::LayoutJob::simple(
                                plain.clone(),
                                FontId::proportional(14.5),
                                art::rgb(0xe1e9e8),
                                text_width,
                            );
                            job.wrap.max_rows = 2;
                            Some((job, plain))
                        };
                        let gap = ui.spacing().item_spacing.y;
                        let title_galley = ui.painter().layout_job(title_job.clone());
                        let title_elided = title_galley.elided;
                        let title_height = title_galley.size().y;
                        let (desc_height, desc_elided) =
                            description.as_ref().map_or((0., false), |(job, _)| {
                                let g = ui.painter().layout_job(job.clone());
                                (g.size().y + gap, g.elided)
                            });
                        let content_height =
                            16. + gap + title_height + gap + 17. + desc_height + gap + 10. + 40.;
                        let height = hero_height(width);
                        let top_space = (height - 40. - content_height).max(0.);

                        let thumb = if deterministic {
                            None
                        } else {
                            let key = hero.saved_key();
                            let url = hero.thumb_url();
                            self.previews.get_image_url(&ctx, &key, &url).cloned()
                        };

                        let mut frame = Frame::new()
                            .inner_margin(Margin::symmetric(24, 20))
                            .begin(ui);
                        let content = &mut frame.content_ui;
                        content.set_width((width - 48.).max(100.));
                        content.set_min_height(height - 40.);
                        let hrect = Rect::from_min_size(
                            content.min_rect().min - Vec2::new(24., 20.),
                            Vec2::new(width, height),
                        );
                        paint_hero_backdrop(
                            content.painter(),
                            p,
                            hrect,
                            thumb.as_ref(),
                            hero.collection,
                        );
                        content.add_space(top_space);
                        content.scope(|ui| {
                            ui.set_max_width(title_width);
                            ui.add(
                                egui::Label::new(
                                    RichText::new("")
                                        .size(12.)
                                        .color(p.accent_dark)
                                        .family(art::heading()),
                                )
                                .show_tooltip_when_elided(false),
                            );
                            let tresp = ui.add(
                                egui::Label::new(title_job)
                                    .wrap()
                                    .show_tooltip_when_elided(false),
                            );
                            if title_elided {
                                tresp.on_hover_ui(|ui| {
                                    ui.set_max_width(420.);
                                    ui.label(text(&hero.title, 14., p.text).strong());
                                });
                            }
                        });
                        content.scope(|ui| {
                            ui.set_max_width(text_width);
                            let mins = (hero.seconds / 60).max(1);
                            let meta = [
                                Some(hero.collection.to_owned()),
                                (!hero.year.is_empty()).then(|| hero.year.clone()),
                                Some(format!("{mins} Min.")),
                            ]
                            .into_iter()
                            .flatten()
                            .collect::<Vec<_>>()
                            .join("  ·  ");
                            ui.add(
                                egui::Label::new(
                                    RichText::new(meta)
                                        .size(13.)
                                        .color(art::rgb(0xc9dcd9)),
                                )
                                .show_tooltip_when_elided(false),
                            );
                            if let Some((job, plain)) = description {
                                let dresp = ui.add(
                                    egui::Label::new(job)
                                        .wrap()
                                        .show_tooltip_when_elided(false),
                                );
                                if desc_elided {
                                    dresp.on_hover_ui(|ui| {
                                        ui.set_max_width(420.);
                                        ui.label(text(&plain, 13., p.text));
                                    });
                                }
                            }
                        });
                        content.add_space(10.);
                        content.horizontal(|ui| {
                            ui.spacing_mut().item_spacing.x = 10.;
                            if icon_action(ui, p, Glyph::Play, "Abspielen", true, false).clicked() {
                                play_item = Some(hero.clone());
                            }
                            if icon_action(ui, p, Glyph::Info, "Details", false, false).clicked() {
                                open_detail = Some(hero.clone());
                            }
                            if round_icon(ui, p, Glyph::Download, "Herunterladen", false, true)
                                .clicked()
                            {
                                dl_item = Some(hero.clone());
                            }
                            let hero_film = hero.to_card_film();
                            let hero_saved = self.saved(&hero_film);
                            if round_icon(
                                ui,
                                p,
                                if hero_saved { Glyph::Check } else { Glyph::Bookmark },
                                if hero_saved {
                                    "Gemerkt · von der Merkliste entfernen"
                                } else {
                                    "Merken"
                                },
                                hero_saved,
                                true,
                            )
                            .clicked()
                            {
                                self.bookmark(&hero_film);
                            }
                            if round_icon(
                                ui,
                                p,
                                Glyph::External,
                                "Auf archive.org öffnen",
                                false,
                                true,
                            )
                            .clicked()
                            {
                                ctx.open_url(egui::OpenUrl::new_tab(hero.details_url()));
                            }
                        });
                        let hrect = frame.end(ui).rect;

                        // Carousel controls: pagination dots + hover prev/next arrows + 8s auto-rotate.
                        if count > 1 {
                            let hovered = ui.rect_contains_pointer(hrect);
                            if hovered {
                                self.archive.hero_since = now;
                            } else if now - self.archive.hero_since >= 8.0 && !deterministic {
                                self.archive.hero_index = (index + 1) % count;
                                self.archive.hero_since = now;
                            }
                            if !deterministic {
                                ctx.request_repaint_after(Duration::from_secs_f64(
                                    (8.0 - (now - self.archive.hero_since)).clamp(0.1, 8.0),
                                ));
                            }
                            let painter = ui.painter();
                            let step = 16.;
                            let mut x = hrect.right() - 28. - (count as f32 - 1.) * step - 10.;
                            let y = hrect.bottom() - 22.;
                            let mut jump = None;
                            for (dot, highlight) in highlights.iter().enumerate() {
                                let active = dot == index;
                                let size = if active {
                                    Vec2::new(22., 6.)
                                } else {
                                    Vec2::new(7., 7.)
                                };
                                let center = pos2(x + size.x / 2., y);
                                let dot_rect = Rect::from_center_size(center, size);
                                painter.rect_filled(
                                    dot_rect,
                                    3,
                                    if active {
                                        Color32::WHITE
                                    } else {
                                        Color32::from_white_alpha(110)
                                    },
                                );
                                let hit = ui.interact(
                                    dot_rect.expand(6.),
                                    ui.scope_id().with(("ia_hero_dot", dot)),
                                    Sense::click(),
                                );
                                if hit.hovered() {
                                    ctx.set_cursor_icon(egui::CursorIcon::PointingHand);
                                }
                                if hit
                                    .on_hover_text(format!(
                                        "Highlight {} von {count}: {}",
                                        dot + 1,
                                        highlight.title
                                    ))
                                    .clicked()
                                {
                                    jump = Some(dot);
                                }
                                x += size.x + 9.;
                            }
                            if hovered {
                                for (slot, glyph, delta, tip) in [
                                    (1., Glyph::Back, count - 1, "Vorheriges Highlight"),
                                    (0., Glyph::Forward, 1, "Nächstes Highlight"),
                                ] {
                                    let center =
                                        pos2(hrect.right() - 30. - slot * 48., hrect.top() + 30.);
                                    let area = Rect::from_center_size(center, Vec2::splat(42.));
                                    let hit = ui.interact(
                                        area,
                                        ui.scope_id().with(("ia_hero_arrow", delta)),
                                        Sense::click(),
                                    );
                                    painter.circle_filled(
                                        center,
                                        18.,
                                        Color32::from_black_alpha(if hit.hovered() {
                                            200
                                        } else {
                                            130
                                        }),
                                    );
                                    glyph.paint(painter, center, Color32::WHITE);
                                    if hit.hovered() {
                                        ctx.set_cursor_icon(egui::CursorIcon::PointingHand);
                                    }
                                    if hit.on_hover_text(tip).clicked() {
                                        jump = Some((index + delta) % count);
                                    }
                                }
                            }
                            if let Some(dot) = jump {
                                self.archive.hero_index = dot;
                                self.archive.hero_since = now;
                            }
                        }
                    }
                    ui.add_space(20.);
                }

                // 2. Underlined Tabbed Collection Grid — mirrors Mediathek's `tab_section` 1:1!
                let open = !self.profile.collapsed.contains("ia_tabs");
                let active_tab = self.archive.discover_tab.min(CHANNELS.len());
                let mut picked_tab: Option<usize> = None;
                let mut toggle_tabs_fold = false;

                ui.horizontal(|ui| {
                    // Responsive Priority+ category tabs: show ALL categories on wide screens,
                    // and move only the overflow into a clean "Mehr ▾" dropdown on narrower windows.
                    let all_tabs: Vec<(usize, &str, &str)> =
                        std::iter::once((0usize, "Alle", "Alle Sammlungen"))
                            .chain(
                                CHANNELS
                                    .iter()
                                    .enumerate()
                                    .map(|(i, c)| (i + 1, c.short_name, c.tagline)),
                            )
                            .collect();
                    let tab_font = FontId::new(19., art::heading());
                    let spacing = 2.0f32;
                    let tab_widths: Vec<f32> = all_tabs
                        .iter()
                        .map(|(_, name, _)| {
                            ui.painter()
                                .layout_no_wrap((*name).to_owned(), tab_font.clone(), p.text)
                                .size()
                                .x
                                + 16.
                        })
                        .collect();
                    let active_overflow_label = all_tabs
                        .iter()
                        .find(|(idx, _, _)| *idx == active_tab)
                        .map(|(_, name, _)| format!("{name} ▾"))
                        .unwrap_or_else(|| "Mehr ▾".to_owned());
                    let more_measure_text = if active_tab > 0 {
                        active_overflow_label.as_str()
                    } else {
                        "Mehr ▾"
                    };
                    let more_w = ui
                        .painter()
                        .layout_no_wrap(more_measure_text.to_owned(), tab_font.clone(), p.text)
                        .size()
                        .x
                        .max(
                            ui.painter()
                                .layout_no_wrap("Mehr ▾".to_owned(), tab_font.clone(), p.text)
                                .size()
                                .x,
                        )
                        + 16.;
                    let right_reserve = if open { 215. } else { 0. } + 36.;
                    let avail_tabs_w = (ui.available_width() - right_reserve).max(120.);
                    let visible_count =
                        split_responsive_tabs(&tab_widths, avail_tabs_w, more_w, spacing);
                    let visible_tabs = &all_tabs[..visible_count];
                    let overflow_tabs = &all_tabs[visible_count..];

                    let paint_tab = |ui: &mut Ui, name: &str, is_active: bool, tip: &str| {
                        let galley = ui.painter().layout_no_wrap(
                            name.to_owned(),
                            tab_font.clone(),
                            p.text,
                        );
                        let (rect, response) = ui.allocate_exact_size(
                            Vec2::new(galley.size().x + 16., 38.),
                            Sense::click(),
                        );
                        let color = if is_active && open {
                            p.text
                        } else if response.hovered() {
                            p.text.gamma_multiply(0.85)
                        } else {
                            p.muted
                        };
                        ui.painter().galley_with_override_text_color(
                            pos2(
                                rect.left() + 8.,
                                rect.center().y - galley.size().y / 2. - 2.,
                            ),
                            galley,
                            color,
                        );
                        if is_active && open {
                            ui.painter().rect_filled(
                                Rect::from_min_size(
                                    pos2(rect.left() + 8., rect.bottom() - 4.),
                                    Vec2::new(rect.width() - 16., 3.),
                                ),
                                2,
                                p.accent,
                            );
                        }
                        focus_ring(ui, p, &response, 8);
                        if response.hovered() {
                            ctx.set_cursor_icon(egui::CursorIcon::PointingHand);
                        }
                        response.on_hover_text(tip)
                    };
                    ui.spacing_mut().item_spacing.x = spacing;
                    for &(tab_idx, name, tip) in visible_tabs {
                        if paint_tab(ui, name, tab_idx == active_tab, tip).clicked() {
                            picked_tab = Some(tab_idx);
                        }
                    }
                    if !overflow_tabs.is_empty() {
                        let overflow_active = overflow_tabs
                            .iter()
                            .find(|(idx, _, _)| *idx == active_tab)
                            .copied();
                        let more_label = overflow_active
                            .map(|(_, short, _)| format!("{short} ▾"))
                            .unwrap_or_else(|| "Mehr ▾".to_owned());
                        let more_resp = paint_tab(
                            ui,
                            &more_label,
                            overflow_active.is_some(),
                            "Weitere Sammlungen auswählen",
                        );
                        let popup_id = ui.make_persistent_id("ia_more_tabs_menu");
                        egui::Popup::menu(&more_resp)
                            .id(popup_id)
                            .show(|ui| {
                                ui.set_min_width(210.);
                                for &(tab_idx, _, _) in overflow_tabs {
                                    let full_label = tab_idx
                                        .checked_sub(1)
                                        .and_then(|i| CHANNELS.get(i))
                                        .map_or("Alle", |c| c.name);
                                    let btn = ui.button(full_label);
                                    if btn.hovered() {
                                        ctx.set_cursor_icon(egui::CursorIcon::PointingHand);
                                    }
                                    if btn.clicked() {
                                        picked_tab = Some(tab_idx);
                                        ui.close();
                                    }
                                }
                            });
                    }
                    if Self::fold_chevron(ui, p, open, "Sammlungen").clicked() {
                        toggle_tabs_fold = true;
                    }
                    if open {
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            ui.spacing_mut().item_spacing.x = 4.;
                            if glyph_button(
                                ui,
                                p,
                                Glyph::List,
                                "Als Liste anzeigen",
                                self.archive.list_view,
                            )
                            .clicked()
                            {
                                self.archive.list_view = true;
                            }
                            if glyph_button(
                                ui,
                                p,
                                Glyph::Grid,
                                "Als Kacheln anzeigen",
                                !self.archive.list_view,
                            )
                            .clicked()
                            {
                                self.archive.list_view = false;
                            }
                            ui.add_space(6.);
                            if action(ui, p, "Alle ansehen", false).clicked() {
                                self.archive.browse_channel = active_tab.checked_sub(1);
                                if let Some(ch) = active_tab.checked_sub(1) {
                                    let (fid, ftitle) = folder_for_discover_channel(ch);
                                    self.archive.explorer.open_folder_with_ancestors(fid, ftitle);
                                } else {
                                    self.archive.explorer.navigate_to_root();
                                }
                                self.archive.mode = ArchiveMode::All;
                            }
                        });
                    }
                });
                if toggle_tabs_fold {
                    if !self.profile.collapsed.remove("ia_tabs") {
                        self.profile.collapsed.insert("ia_tabs".into());
                    }
                    self.save();
                }
                if let Some(tab_idx) = picked_tab {
                    if self.profile.collapsed.remove("ia_tabs") {
                        self.save();
                    }
                    self.archive.discover_tab = tab_idx;
                    self.archive.browse_channel = tab_idx.checked_sub(1);
                    if let Some(ch_idx) = tab_idx.checked_sub(1) {
                        self.ensure_archive_channel_loaded(&ctx, ch_idx);
                    }
                }

                if !self.profile.collapsed.contains("ia_tabs") {
                    let ch_filter = self.archive.discover_tab.checked_sub(1);
                    let items = self.filtered_archive_items(Some(ch_filter));
                    let loading_this = match ch_filter {
                        Some(ch) => {
                            self.archive.loading_channel == Some(ch)
                                || (!self.archive.fetched_channels.contains(&ch)
                                    && !self.archive.failed_channels.contains_key(&ch)
                                    && !deterministic)
                        }
                        None => self.archive.loading_channel.is_some(),
                    };
                    let count_text = if loading_this {
                        format!(
                            "{} Filme  ·  lade weitere aus dem Internet Archive …",
                            group_digits(items.len())
                        )
                    } else {
                        format!("{} Filme", group_digits(items.len()))
                    };
                    ui.label(text(count_text, 12., p.muted));
                    ui.add_space(6.);
                    if items.is_empty() {
                        ui.add_space(8.);
                        ui.label(text("Keine Filme für diese Auswahl.", 14., p.muted));
                    } else {
                        let width = ui.available_width();
                        let gap = ui.spacing().item_spacing.x;
                        let tile_width = self.profile.tile_width.unwrap_or(174.).clamp(112., 320.);
                        let columns = if self.archive.list_view {
                            1
                        } else {
                            ((width + gap) / (tile_width + gap)).floor().max(1.) as usize
                        };
                        let item_width =
                            ((width - (columns - 1) as f32 * gap - 1.) / columns as f32).max(1.);
                        let shown = if self.archive.list_view {
                            12
                        } else {
                            columns * 4
                        }
                        .min(items.len());
                        if self.archive.list_view {
                            for item in items.iter().take(shown) {
                                match self.archive_list_row(ui, p, item, deterministic) {
                                    CardAction::Open => open_detail = Some(item.clone()),
                                    CardAction::Play => play_item = Some(item.clone()),
                                    CardAction::Download => dl_item = Some(item.clone()),
                                    CardAction::Bookmark => bookmark_item = Some(item.clone()),
                                    CardAction::Remove => hide_item = Some(item.clone()),
                                    CardAction::None => {}
                                }
                            }
                        } else {
                            for row in items[..shown].chunks(columns) {
                                ui.horizontal(|ui| {
                                    for item in row {
                                        match self.archive_card(
                                            ui,
                                            p,
                                            item,
                                            item_width,
                                            deterministic,
                                        ) {
                                            CardAction::Open => open_detail = Some(item.clone()),
                                            CardAction::Play => play_item = Some(item.clone()),
                                            CardAction::Download => dl_item = Some(item.clone()),
                                            CardAction::Bookmark => {
                                                bookmark_item = Some(item.clone())
                                            }
                                            CardAction::Remove => hide_item = Some(item.clone()),
                                            CardAction::None => {}
                                        }
                                    }
                                });
                            }
                        }
                        if items.len() > shown {
                            ui.add_space(8.);
                            if action(
                                ui,
                                p,
                                format!("Alle {} Filme ansehen", group_digits(items.len())),
                                false,
                            )
                            .clicked()
                            {
                                self.archive.browse_channel = ch_filter;
                                if let Some(ch) = ch_filter {
                                    let (fid, ftitle) = folder_for_discover_channel(ch);
                                    self.archive.explorer.open_folder_with_ancestors(fid, ftitle);
                                } else {
                                    self.archive.explorer.navigate_to_root();
                                }
                                self.archive.mode = ArchiveMode::All;
                            }
                        }
                    }
                }
                ui.add_space(20.);
            });

        if let Some(item) = bookmark_item {
            let film = item.to_card_film();
            self.bookmark(&film);
        } else if let Some(item) = hide_item {
            let film = item.to_card_film();
            self.hide_film(&film);
        } else if let Some(item) = dl_item {
            self.download_archive_item(&ctx, item);
        } else if let Some(item) = play_item {
            self.play_archive_item(&ctx, item, Some(0.), None);
        } else if let Some(item) = open_detail {
            self.archive.selected_item = Some(item);
        }
    }

    fn archive_list_row(
        &mut self,
        ui: &mut Ui,
        p: &Palette,
        item: &ArchiveItem,
        deterministic: bool,
    ) -> CardAction {
        let ctx = ui.ctx().clone();
        let row_w = ui.available_width();
        let (rect, resp) = ui.allocate_exact_size(Vec2::new(row_w, 62.), Sense::click());
        let hovered = resp.hovered();
        let rp = ui.painter().with_clip_rect(rect);
        rp.rect_filled(rect, 8, if hovered { p.surface_hover } else { p.panel });
        rp.rect_stroke(rect, 8, Stroke::new(1., p.line), StrokeKind::Inside);

        let thumb_rect = Rect::from_min_size(rect.min + Vec2::new(6., 6.), Vec2::new(88., 50.));
        let tex = if deterministic {
            None
        } else {
            let key = format!("ia:{}", item.identifier);
            let url = item.thumb_url();
            self.previews.get_image_url(&ctx, &key, &url).cloned()
        };
        if let Some(tex) = &tex {
            preview::paint(&rp.with_clip_rect(thumb_rect), thumb_rect, tex);
        } else {
            art::channel_cover(&rp, thumb_rect, item.collection, &item.year);
        }

        let text_x = thumb_rect.right() + 12.;
        let right_space = 170.;
        let title_w = (rect.right() - text_x - right_space).max(80.);
        let mut tj = egui::text::LayoutJob::simple_singleline(
            item.title.clone(),
            FontId::new(14., art::heading()),
            p.text,
        );
        tj.wrap = egui::text::TextWrapping::truncate_at_width(title_w);
        let tg = rp.layout_job(tj);
        rp.galley(pos2(text_x, rect.top() + 11.), tg, p.text);

        let sub = format!(
            "{}  ·  {}  ·  {} Min.",
            item.collection,
            if item.year.is_empty() { "–" } else { &item.year },
            item.seconds / 60
        );
        rp.text(
            pos2(text_x, rect.bottom() - 16.),
            Align2::LEFT_CENTER,
            sub,
            FontId::proportional(12.),
            p.muted,
        );

        let saved = self.saved(&item.to_card_film());
        let play_c = pos2(rect.right() - 26., rect.center().y);
        let dl_c = pos2(rect.right() - 66., rect.center().y);
        let bm_c = pos2(rect.right() - 106., rect.center().y);
        let over_play = ui.rect_contains_pointer(Rect::from_center_size(play_c, Vec2::splat(32.)));
        let over_dl = ui.rect_contains_pointer(Rect::from_center_size(dl_c, Vec2::splat(32.)));
        let over_bm = ui.rect_contains_pointer(Rect::from_center_size(bm_c, Vec2::splat(32.)));
        rp.circle_filled(
            bm_c,
            15.,
            if saved || over_bm {
                p.accent
            } else {
                p.surface
            },
        );
        if saved {
            Glyph::Check.paint(&rp, bm_c, p.on_accent);
        } else {
            let stroke = Stroke::new(1.8, if over_bm { p.on_accent } else { p.text });
            rp.line_segment([bm_c + Vec2::new(-4.5, 0.), bm_c + Vec2::new(4.5, 0.)], stroke);
            rp.line_segment([bm_c + Vec2::new(0., -4.5), bm_c + Vec2::new(0., 4.5)], stroke);
        }
        rp.circle_filled(dl_c, 15., if over_dl { p.accent } else { p.surface });
        Glyph::Download.paint(&rp, dl_c, if over_dl { p.on_accent } else { p.text });
        rp.circle_filled(play_c, 15., if over_play { p.accent } else { p.surface });
        Glyph::Play.paint(
            &rp,
            play_c + Vec2::new(1., 0.),
            if over_play { p.on_accent } else { p.text },
        );
        if hovered {
            ctx.set_cursor_icon(egui::CursorIcon::PointingHand);
        }
        if over_bm {
            resp.clone().on_hover_text(if saved {
                "Gemerkt · von der Merkliste entfernen"
            } else {
                "Merken"
            });
        } else if over_dl {
            resp.clone().on_hover_text("Herunterladen");
        } else if over_play {
            resp.clone().on_hover_text("Direkt abspielen");
        }
        ui.add_space(5.);
        if resp.clicked() {
            if over_bm {
                CardAction::Bookmark
            } else if over_dl {
                CardAction::Download
            } else if over_play {
                CardAction::Play
            } else {
                CardAction::Open
            }
        } else {
            CardAction::None
        }
    }

    /// Hierarchical Internet Archive Explorer mirroring `https://archive.org/details/movies`:
    /// collapsible left Second Navigation (Folder Tree + Sort + Year/Decade + Language + Subject + Duration)
    /// paired with Breadcrumbs, Folder cards (drill-down), and paginated playable Films inside subfolders.
    fn international_all(&mut self, ui: &mut Ui, p: &Palette, deterministic: bool) {
        let ctx = ui.ctx().clone();
        let query = self.archive.current_folder_query();
        let show_films = !self.archive.explorer.is_root()
            || query.has_active_facets()
            || self.archive.explorer.show_root_films;
        self.ensure_folder_loaded(&ctx, show_films);

        let avail_w = ui.available_width();
        let show_second_nav = self.archive.explorer.second_nav_open && avail_w >= 720.;

        let mut open_detail: Option<ArchiveItem> = None;
        let mut play_item: Option<ArchiveItem> = None;
        let mut dl_item: Option<ArchiveItem> = None;
        let mut bookmark_item: Option<ArchiveItem> = None;
        let mut hide_item: Option<ArchiveItem> = None;
        let mut enter_folder: Option<(String, String)> = None;
        let mut jump_folder: Option<(String, String)> = None;
        let mut nav_crumb: Option<usize> = None;
        let mut nav_up = false;
        let mut load_more = false;
        let mut save_preset_now = false;
        let mut reset_all_facets = false;

        let total_w = ui.available_width();
        let total_h = ui.available_height().max(320.);
        let nav_w = if show_second_nav { 256. } else { 0. };
        let gap_x = if show_second_nav { 14. } else { 0. };
        let right_w = (total_w - nav_w - gap_x).max(320.);

        ui.horizontal_top(|ui| {
            ui.spacing_mut().item_spacing.x = gap_x;
            if show_second_nav {
                ui.allocate_ui_with_layout(
                    Vec2::new(nav_w, total_h),
                    Layout::top_down(Align::Min),
                    |ui| {
                        Frame::new()
                            .fill(p.panel)
                            .stroke(Stroke::new(1., p.line))
                            .corner_radius(12)
                            .inner_margin(Margin::symmetric(10, 10))
                            .show(ui, |ui| {
                                let inner_w = nav_w - 22.;
                                let inner_h = (total_h - 24.).max(260.);
                                ui.set_width(inner_w);
                                ui.set_min_height(inner_h);
                                ScrollArea::vertical()
                                    .id_salt("archive_second_nav")
                                    .auto_shrink([false, false])
                                    .max_height(inner_h)
                                    .show(ui, |ui| {
                                        ui.set_width(inner_w - 4.);
                                        self.archive_second_nav(
                                            ui,
                                            p,
                                            &mut jump_folder,
                                            &mut save_preset_now,
                                            &mut reset_all_facets,
                                        );
                                    });
                            });
                    },
                );
            }

            // Right main explorer pane (Breadcrumbs + Folder Header + Subfolders Grid + Films Grid).
            ui.allocate_ui_with_layout(
                Vec2::new(right_w, total_h),
                Layout::top_down(Align::Min),
                |ui| {
                ui.set_width(right_w);
                let cur_id = self.archive.explorer.current_id().to_owned();
                let cur_title = self.archive.explorer.current_title().to_owned();
                let is_root = self.archive.explorer.is_root();
                let sig = query.signature();

                // 1. Breadcrumb bar mirroring archive.org's hierarchy path.
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing = Vec2::new(6., 4.);
                    if !is_root {
                        let up_btn = ui.add(
                            Button::new(text("↑ Zurück", 12.5, p.text).strong())
                                .fill(p.surface)
                                .stroke(Stroke::new(1., p.line))
                                .corner_radius(8)
                                .min_size(Vec2::new(0., 28.)),
                        );
                        if up_btn.hovered() {
                            ctx.set_cursor_icon(egui::CursorIcon::PointingHand);
                        }
                        if up_btn.on_hover_text("Eine Ordnerebene höher").clicked() {
                            nav_up = true;
                        }
                        ui.add_space(4.);
                    }
                    let path_len = self.archive.explorer.path.len();
                    for (idx, (_, seg_title)) in self.archive.explorer.path.iter().enumerate() {
                        if idx > 0 {
                            ui.label(text("›", 13., p.muted));
                        }
                        let is_last = idx + 1 == path_len;
                        if is_last {
                            ui.label(text(seg_title, 13., p.text).strong());
                        } else {
                            let link = ui.add(
                                egui::Label::new(text(seg_title, 13., p.accent))
                                    .sense(Sense::click()),
                            );
                            if link.hovered() {
                                ctx.set_cursor_icon(egui::CursorIcon::PointingHand);
                            }
                            if link.clicked() {
                                nav_crumb = Some(idx);
                            }
                        }
                    }
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        let web_url = format!("https://archive.org/details/{cur_id}");
                        if glyph_button(
                            ui,
                            p,
                            Glyph::External,
                            "Diesen Ordner auf archive.org öffnen",
                            false,
                        )
                        .clicked()
                        {
                            ctx.open_url(egui::OpenUrl::new_tab(web_url));
                        }
                    });
                });
                ui.add_space(4.);

                // Gather subfolders & films for the active folder.
                let subfolders: Vec<ArchiveFolder> = self
                    .archive
                    .explorer
                    .listings
                    .get(&cur_id)
                    .map(|l| l.subfolders.clone())
                    .unwrap_or_default();
                let (mut folder_items, total_items, has_live_page) = self
                    .archive
                    .explorer
                    .listings
                    .get(&cur_id)
                    .filter(|l| l.query_signature == sig && l.page_loaded >= 1)
                    .map(|l| (l.items.clone(), l.total_items, true))
                    .unwrap_or_else(|| (Vec::new(), 0, false));

                // While live page 1 is loading (or in offline/screenshot mode), show instant cached films
                // from the matching local collection so subfolders feel responsive immediately.
                if show_films && !has_live_page && !query.has_active_facets() && !is_root {
                    let ch_idx = channel_idx_for_collection(&cur_id);
                    if let Some(cached) = self.archive.channel_items.get(ch_idx) {
                        folder_items = cached
                            .iter()
                            .filter(|it| {
                                !self.profile.hidden.contains(&it.saved_key())
                                    && !self.archive.unavailable.contains(&it.identifier)
                            })
                            .cloned()
                            .collect();
                    }
                }

                // Apply local hidden / unavailable / duration filters.
                folder_items.retain(|it| {
                    if self.profile.hidden.contains(&it.saved_key())
                        || self.archive.unavailable.contains(&it.identifier)
                    {
                        return false;
                    }
                    match self.archive.length {
                        ArchiveLength::All => true,
                        ArchiveLength::Short => it.seconds > 0 && it.seconds < 20 * 60,
                        ArchiveLength::Medium => (20 * 60..=60 * 60).contains(&it.seconds),
                        ArchiveLength::Feature => it.seconds > 60 * 60,
                    }
                });

                let loading_subs =
                    self.archive.explorer.loading_subfolders.as_deref() == Some(cur_id.as_str());
                let loading_films = self
                    .archive
                    .explorer
                    .loading_items
                    .as_ref()
                    .is_some_and(|(id, s, _)| id == &cur_id && s == &sig);

                // 2. Folder Title + Subtitle + View Controls.
                ui.horizontal(|ui| {
                    ui.vertical(|ui| {
                        ui.label(text(&cur_title, 24., p.text).family(art::heading()));
                        let subtitle = if !show_films {
                            if loading_subs {
                                format!("{} Ordner  ·  lade weitere Unterordner …", subfolders.len())
                            } else {
                                format!(
                                    "{} Hauptordner  ·  Wähle einen Ordner, um die enthaltenen Filme anzuzeigen",
                                    subfolders.len()
                                )
                            }
                        } else if loading_films && folder_items.is_empty() {
                            "Lade Filme aus diesem Ordner von archive.org …".to_owned()
                        } else if loading_films {
                            format!(
                                "{} Filme  ·  lade weitere von archive.org …",
                                group_digits(folder_items.len())
                            )
                        } else if total_items > folder_items.len() as u64 {
                            format!(
                                "{} von {} Filmen geladen{}",
                                group_digits(folder_items.len()),
                                group_digits(total_items as usize),
                                if subfolders.is_empty() {
                                    String::new()
                                } else {
                                    format!("  ·  {} Unterordner", subfolders.len())
                                }
                            )
                        } else {
                            format!(
                                "{} Filme{}",
                                group_digits(folder_items.len()),
                                if subfolders.is_empty() {
                                    String::new()
                                } else {
                                    format!("  ·  {} Unterordner", subfolders.len())
                                }
                            )
                        };
                        ui.label(text(subtitle, 12., p.muted));
                    });
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        ui.spacing_mut().item_spacing.x = 4.;
                        if show_films {
                            if glyph_button(
                                ui,
                                p,
                                Glyph::List,
                                "Als Liste anzeigen",
                                self.archive.list_view,
                            )
                            .clicked()
                            {
                                self.archive.list_view = true;
                            }
                            if glyph_button(
                                ui,
                                p,
                                Glyph::Grid,
                                "Als Kacheln anzeigen",
                                !self.archive.list_view,
                            )
                            .clicked()
                            {
                                self.archive.list_view = false;
                            }
                            ui.spacing_mut().item_spacing.x = 9.;
                            if !self.archive.list_view {
                                let mut tile_width =
                                    self.profile.tile_width.unwrap_or(174.).clamp(112., 320.);
                                if ui
                                    .add(
                                        egui::Slider::new(&mut tile_width, 112.0..=320.0)
                                            .show_value(false)
                                            .text("Kachelgröße"),
                                    )
                                    .changed()
                                {
                                    self.profile.tile_width = Some(tile_width);
                                    self.save();
                                }
                            }
                        }
                    });
                });
                ui.add_space(8.);

                // 3. Scrollable Main Area: Subfolder Grid + Films Grid/List.
                ScrollArea::vertical()
                    .id_salt(("archive_explorer_main", &cur_id))
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        let width = ui.available_width();
                        let gap = ui.spacing().item_spacing.x;

                        // Subfolders section (full view at root, collapsible header inside subfolders).
                        if !subfolders.is_empty() {
                            let show_subs_grid = if show_films {
                                ui.horizontal(|ui| {
                                    let open = !self.archive.explorer.folders_collapsed;
                                    if Self::fold_chevron(ui, p, open, "Unterordner").clicked() {
                                        self.archive.explorer.folders_collapsed =
                                            !self.archive.explorer.folders_collapsed;
                                    }
                                    ui.label(
                                        text(
                                            format!("Unterordner ({})", subfolders.len()),
                                            16.,
                                            p.text,
                                        )
                                        .family(art::heading()),
                                    );
                                });
                                ui.add_space(4.);
                                !self.archive.explorer.folders_collapsed
                            } else {
                                true
                            };
                            if show_subs_grid {
                                let folder_tile =
                                    self.profile.tile_width.unwrap_or(196.).clamp(165., 280.);
                                let fcols =
                                    ((width + gap) / (folder_tile + gap)).floor().max(1.) as usize;
                                let fcard_w =
                                    ((width - (fcols - 1) as f32 * gap - 1.) / fcols as f32)
                                        .max(1.);
                                for row in subfolders.chunks(fcols) {
                                    ui.horizontal(|ui| {
                                        for folder in row {
                                            if self
                                                .archive_folder_card(
                                                    ui,
                                                    p,
                                                    folder,
                                                    fcard_w,
                                                    deterministic,
                                                )
                                                .clicked()
                                            {
                                                enter_folder = Some((
                                                    folder.identifier.clone(),
                                                    folder.title.clone(),
                                                ));
                                            }
                                        }
                                    });
                                    ui.add_space(4.);
                                }
                            }
                        }

                        if !show_films {
                            ui.add_space(12.);
                            p.panel_frame(10).show(ui, |ui| {
                                ui.set_min_width(ui.available_width());
                                ui.horizontal_wrapped(|ui| {
                                    ui.label(text(
                                        "Tipp: Öffne oben oder links einen Ordner (z. B. Movies › Feature Films), um die darin enthaltenen Filme zu durchstöbern.",
                                        13.,
                                        p.muted,
                                    ));
                                    if action(ui, p, "Alle Filme direkt anzeigen", false).clicked()
                                    {
                                        self.archive.explorer.show_root_films = true;
                                    }
                                });
                            });
                            ui.add_space(20.);
                            return;
                        }

                        if !subfolders.is_empty() {
                            ui.add_space(14.);
                            ui.label(
                                text(format!("Filme in „{cur_title}“"), 16., p.text)
                                    .family(art::heading()),
                            );
                            ui.add_space(6.);
                        }

                        if folder_items.is_empty() {
                            if loading_films {
                                ui.horizontal(|ui| {
                                    egui::Spinner::new().size(18.).ui(ui);
                                    ui.label(text(
                                        "Lade verfügbare Filme aus diesem Ordner …",
                                        13.5,
                                        p.muted,
                                    ));
                                });
                            } else {
                                ui.label(text(
                                    "Keine passenden Filme in diesem Ordner gefunden — passe links die Filter an oder wechsle in einen Unterordner.",
                                    13.5,
                                    p.muted,
                                ));
                            }
                            ui.add_space(20.);
                            return;
                        }

                        if self.archive.list_view {
                            for item in &folder_items {
                                match self.archive_list_row(ui, p, item, deterministic) {
                                    CardAction::Open => open_detail = Some(item.clone()),
                                    CardAction::Play => play_item = Some(item.clone()),
                                    CardAction::Download => dl_item = Some(item.clone()),
                                    CardAction::Bookmark => bookmark_item = Some(item.clone()),
                                    CardAction::Remove => hide_item = Some(item.clone()),
                                    CardAction::None => {}
                                }
                            }
                        } else {
                            let tile_width =
                                self.profile.tile_width.unwrap_or(174.).clamp(112., 320.);
                            let cols =
                                ((width + gap) / (tile_width + gap)).floor().max(1.) as usize;
                            let card_w =
                                ((width - (cols - 1) as f32 * gap - 1.) / cols as f32).max(1.);
                            for row in folder_items.chunks(cols) {
                                ui.horizontal(|ui| {
                                    for item in row {
                                        match self.archive_card(ui, p, item, card_w, deterministic)
                                        {
                                            CardAction::Open => open_detail = Some(item.clone()),
                                            CardAction::Play => play_item = Some(item.clone()),
                                            CardAction::Download => dl_item = Some(item.clone()),
                                            CardAction::Bookmark => {
                                                bookmark_item = Some(item.clone())
                                            }
                                            CardAction::Remove => hide_item = Some(item.clone()),
                                            CardAction::None => {}
                                        }
                                    }
                                });
                            }
                        }

                        // Server-side pagination ("Mehr laden").
                        if has_live_page && total_items > folder_items.len() as u64 {
                            ui.add_space(12.);
                            if loading_films {
                                ui.horizontal(|ui| {
                                    egui::Spinner::new().size(18.).ui(ui);
                                    ui.label(text("Lade weitere Filme …", 13., p.muted));
                                });
                            } else if action(
                                ui,
                                p,
                                format!(
                                    "Weitere Filme laden ({} von {})",
                                    group_digits(folder_items.len()),
                                    group_digits(total_items as usize)
                                ),
                                false,
                            )
                            .clicked()
                            {
                                load_more = true;
                            }
                        }
                        ui.add_space(20.);
                    });
            });
        });

        // Apply deferred actions cleanly outside borrow scopes.
        if reset_all_facets {
            self.archive.search_input.clear();
            self.archive.decade = ArchiveDecade::All;
            self.archive.length = ArchiveLength::All;
            self.archive.explorer.reset_facets();
            self.archive.explorer.show_root_films = false;
        }
        if save_preset_now {
            let preset = self.archive.current_as_preset();
            if let Some(pos) = self
                .profile
                .archive_presets
                .iter()
                .position(|p| p.name.eq_ignore_ascii_case(&preset.name))
            {
                self.profile.archive_presets[pos] = preset.clone();
            } else {
                self.profile.archive_presets.push(preset.clone());
            }
            self.archive.preset_name.clear();
            self.status = format!("Suche „{}“ gespeichert", preset.name);
            self.save();
        }
        if nav_up {
            self.archive.explorer.navigate_up();
        } else if let Some(idx) = nav_crumb {
            self.archive.explorer.navigate_breadcrumb(idx);
        } else if let Some((id, title)) = jump_folder {
            self.archive.explorer.open_folder_with_ancestors(&id, &title);
            self.archive.explorer.show_root_films = false;
        } else if let Some((id, title)) = enter_folder {
            self.archive.explorer.enter_subfolder(id, title);
        }
        if load_more {
            self.load_next_folder_page(&ctx);
        }
        if let Some(item) = bookmark_item {
            let film = item.to_card_film();
            self.bookmark(&film);
        } else if let Some(item) = hide_item {
            let film = item.to_card_film();
            self.hide_film(&film);
        } else if let Some(item) = dl_item {
            self.download_archive_item(&ctx, item);
        } else if let Some(item) = play_item {
            self.play_archive_item(&ctx, item, Some(0.), None);
        } else if let Some(item) = open_detail {
            self.archive.selected_item = Some(item);
        }
    }

    /// Collapsible left Second Navigation inside Internet Archive (`Ordner & Filme`),
    /// exposing the live collection tree and archive.org's facet filters (Sort, Year, Language, Subject, Duration).
    fn archive_second_nav(
        &mut self,
        ui: &mut Ui,
        p: &Palette,
        jump_folder: &mut Option<(String, String)>,
        save_preset_now: &mut bool,
        reset_all_facets: &mut bool,
    ) {
        let ctx = ui.ctx().clone();
        ui.spacing_mut().item_spacing.y = 4.;

        // 1. Hierarchical Folder Tree (`ORDNER`).
        ui.label(text("ORDNER", 11., p.muted).family(art::heading()));
        ui.add_space(2.);
        let active_id = self.archive.explorer.current_id().to_owned();
        let tree_snapshot: HashMap<String, Vec<ArchiveFolder>> = self
            .archive
            .explorer
            .listings
            .iter()
            .map(|(k, v)| (k.clone(), v.subfolders.clone()))
            .collect();
        let mut toggle_expand: Option<String> = None;

        // Render root + up to 3 levels of expanded children cleanly.
        self.render_folder_tree_node(
            ui,
            p,
            ROOT_COLLECTION,
            "Moving Image Archive",
            None,
            0,
            &active_id,
            &tree_snapshot,
            jump_folder,
            &mut toggle_expand,
        );
        if let Some(node_id) = toggle_expand {
            if !self.archive.explorer.expanded_nodes.remove(&node_id) {
                self.archive.explorer.expanded_nodes.insert(node_id);
            }
        }

        ui.add_space(8.);
        ui.separator();
        ui.add_space(6.);

        // 2. Sort (`SORTIERUNG` — matches archive.org sort choices).
        ui.label(text("SORTIERUNG", 11., p.muted).family(art::heading()));
        ui.add_space(2.);
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = Vec2::new(5., 5.);
            for &sort in ArchiveFolderSort::ALL {
                let active = self.archive.explorer.sort == sort;
                if chip(ui, p, sort.short_label(), active)
                    .on_hover_text(sort.label())
                    .clicked()
                {
                    self.archive.explorer.sort = sort;
                }
            }
        });

        ui.add_space(8.);
        ui.separator();
        ui.add_space(6.);

        // 3. Year / Decade (`JAHR / JAHRZEHNT`).
        ui.label(text("JAHR / JAHRZEHNT", 11., p.muted).family(art::heading()));
        ui.add_space(2.);
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = Vec2::new(5., 5.);
            for (dec, label) in [
                (ArchiveDecade::Pre1950, "Bis 1949"),
                (ArchiveDecade::Fifties, "1950er"),
                (ArchiveDecade::Sixties, "1960er"),
                (ArchiveDecade::SeventiesPlus, "1970er+"),
            ] {
                let active = self.archive.decade == dec
                    && self.archive.explorer.year_from.is_empty()
                    && self.archive.explorer.year_to.is_empty();
                if chip(ui, p, label, active).clicked() {
                    self.archive.explorer.year_from.clear();
                    self.archive.explorer.year_to.clear();
                    self.archive.decade = if active { ArchiveDecade::All } else { dec };
                }
            }
        });
        ui.add_space(4.);
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 6.;
            ui.add(
                TextEdit::singleline(&mut self.archive.explorer.year_from)
                    .desired_width(74.)
                    .hint_text("Von (1920)"),
            );
            ui.label(text("–", 12., p.muted));
            ui.add(
                TextEdit::singleline(&mut self.archive.explorer.year_to)
                    .desired_width(74.)
                    .hint_text("Bis (1969)"),
            );
        });

        ui.add_space(8.);
        ui.separator();
        ui.add_space(6.);

        // 4. Language (`SPRACHE` — matches archive.org language facet).
        ui.label(text("SPRACHE", 11., p.muted).family(art::heading()));
        ui.add_space(2.);
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = Vec2::new(5., 5.);
            for &lang in ArchiveLanguage::ALL {
                let active = self.archive.explorer.language == lang;
                if chip(ui, p, lang.label(), active).clicked() {
                    self.archive.explorer.language = if active && lang != ArchiveLanguage::All {
                        ArchiveLanguage::All
                    } else {
                        lang
                    };
                }
            }
        });

        ui.add_space(8.);
        ui.separator();
        ui.add_space(6.);

        // 5. Subject / Genre (`THEMA / GENRE` — matches archive.org topics facet).
        ui.label(text("THEMA / GENRE", 11., p.muted).family(art::heading()));
        ui.add_space(2.);
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = Vec2::new(5., 5.);
            for &(subj_val, label) in POPULAR_SUBJECTS {
                let active = self.archive.explorer.subject.eq_ignore_ascii_case(subj_val);
                if chip(ui, p, label, active).clicked() {
                    if active {
                        self.archive.explorer.subject.clear();
                    } else {
                        self.archive.explorer.subject = subj_val.to_owned();
                    }
                }
            }
        });
        ui.add_space(4.);
        ui.add(
            TextEdit::singleline(&mut self.archive.explorer.subject)
                .desired_width(ui.available_width())
                .hint_text("Eigenes Thema (z. B. detective)"),
        );

        ui.add_space(8.);
        ui.separator();
        ui.add_space(6.);

        // 6. Duration (`LAUFZEIT`).
        ui.label(text("LAUFZEIT", 11., p.muted).family(art::heading()));
        ui.add_space(2.);
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = Vec2::new(5., 5.);
            for (len, label) in [
                (ArchiveLength::Short, "Bis 20 Min."),
                (ArchiveLength::Medium, "20–60 Min."),
                (ArchiveLength::Feature, "Ab 60 Min."),
            ] {
                let active = self.archive.length == len;
                if chip(ui, p, label, active).clicked() {
                    self.archive.length = if active { ArchiveLength::All } else { len };
                }
            }
        });

        ui.add_space(8.);
        ui.separator();
        ui.add_space(6.);

        // 7. Save Search & Reset (`AKTIONEN`).
        ui.label(text("SUCHE SPEICHERN", 11., p.muted).family(art::heading()));
        ui.add_space(2.);
        let edit = ui.add(
            TextEdit::singleline(&mut self.archive.preset_name)
                .id(Id::unique("archive_preset_name"))
                .desired_width(ui.available_width())
                .hint_text("Name (z. B. Stummfilm Deutsch)"),
        );
        let enter = edit.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
        ui.add_space(4.);
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 6.;
            if action(ui, p, "Speichern", true).clicked() || enter {
                *save_preset_now = true;
            }
            let facets = self.archive.explorer.active_facet_count(
                &self.archive.search_input,
                self.archive.decade,
                self.archive.length,
            );
            if facets > 0 || self.archive.explorer.sort != ArchiveFolderSort::Views {
                let reset_btn = action(ui, p, "Zurücksetzen", false);
                if reset_btn.hovered() {
                    ctx.set_cursor_icon(egui::CursorIcon::PointingHand);
                }
                if reset_btn.clicked() {
                    *reset_all_facets = true;
                }
            }
        });
    }

    #[allow(clippy::too_many_arguments)]
    fn render_folder_tree_node(
        &self,
        ui: &mut Ui,
        p: &Palette,
        id: &str,
        title: &str,
        count: Option<u64>,
        depth: usize,
        active_id: &str,
        tree: &HashMap<String, Vec<ArchiveFolder>>,
        jump_folder: &mut Option<(String, String)>,
        toggle_expand: &mut Option<String>,
    ) {
        let children = tree.get(id).map(Vec::as_slice).unwrap_or(&[]);
        let has_children = !children.is_empty();
        let expanded = self.archive.explorer.expanded_nodes.contains(id);
        let is_active = id == active_id;
        let indent = (depth as f32) * 14.;
        let row_w = ui.available_width();
        let (rect, resp) = ui.allocate_exact_size(Vec2::new(row_w, 28.), Sense::click());
        let painter = ui.painter();
        if is_active {
            painter.rect_filled(rect, 7, p.accent_tint);
        } else if resp.hovered() {
            painter.rect_filled(rect, 7, p.surface);
        }
        let chev_rect = Rect::from_min_size(pos2(rect.left() + indent, rect.top()), Vec2::new(18., 28.));
        let over_chev = has_children
            && resp
                .hover_pos()
                .is_some_and(|pos| chev_rect.expand(2.).contains(pos));
        if has_children {
            let c = chev_rect.center();
            let stroke = Stroke::new(1.3, if is_active { p.accent } else { p.muted });
            if expanded {
                painter.line_segment([c + Vec2::new(-3., -1.5), c + Vec2::new(0., 2.)], stroke);
                painter.line_segment([c + Vec2::new(0., 2.), c + Vec2::new(3., -1.5)], stroke);
            } else {
                painter.line_segment([c + Vec2::new(-1.5, -3.), c + Vec2::new(2., 0.)], stroke);
                painter.line_segment([c + Vec2::new(2., 0.), c + Vec2::new(-1.5, 3.)], stroke);
            }
        }
        let icon_x = rect.left() + indent + 24.;
        Glyph::Folder.paint(
            painter,
            pos2(icon_x, rect.center().y),
            if is_active { p.accent } else { p.muted },
        );
        let text_x = icon_x + 14.;
        let count_reserve = if let Some(c) = count.filter(|&c| c > 0) {
            let cs = format_compact_count(c);
            let cg = painter.layout_no_wrap(cs, FontId::proportional(10.5), p.muted);
            let cw = cg.size().x + 6.;
            painter.galley(
                pos2(rect.right() - cw, rect.center().y - cg.size().y / 2.),
                cg,
                p.muted,
            );
            cw + 6.
        } else {
            6.
        };
        let mut job = egui::text::LayoutJob::simple_singleline(
            title.to_owned(),
            FontId::proportional(12.5),
            if is_active { p.accent } else { p.text },
        );
        job.wrap =
            egui::text::TextWrapping::truncate_at_width((rect.right() - text_x - count_reserve).max(20.));
        let galley = painter.layout_job(job);
        painter.galley(
            pos2(text_x, rect.center().y - galley.size().y / 2.),
            galley,
            p.text,
        );
        if resp.hovered() {
            ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
        }
        if resp.clicked() {
            if over_chev {
                *toggle_expand = Some(id.to_owned());
            } else {
                *jump_folder = Some((id.to_owned(), title.to_owned()));
            }
        }
        if expanded && depth < 3 {
            for child in children.iter().take(16) {
                self.render_folder_tree_node(
                    ui,
                    p,
                    &child.identifier,
                    &child.title,
                    Some(child.item_count),
                    depth + 1,
                    active_id,
                    tree,
                    jump_folder,
                    toggle_expand,
                );
            }
        }
    }

    /// Distinct, visual folder card for Archive collections (clearly distinguished from playable film cards).
    fn archive_folder_card(
        &mut self,
        ui: &mut Ui,
        p: &Palette,
        folder: &ArchiveFolder,
        width: f32,
        deterministic: bool,
    ) -> egui::Response {
        let ctx = ui.ctx().clone();
        let img_h = (width * 9. / 16.).clamp(78., 128.);
        let total_h = img_h + 62.;
        let (rect, resp) = ui.allocate_exact_size(Vec2::new(width, total_h), Sense::click());
        let hovered = resp.hovered();
        let painter = ui.painter().with_clip_rect(rect);

        // Subtle folder tab silhouette at top-left + crisp card body.
        painter.rect_filled(rect, 8, if hovered { p.surface } else { p.panel });
        let img_rect = Rect::from_min_size(rect.min, Vec2::new(width, img_h));
        let tex = if deterministic {
            None
        } else {
            let key = format!("ia_col:{}", folder.identifier);
            let url = folder.thumb_url();
            self.previews.get_image_url(&ctx, &key, &url).cloned()
        };
        if let Some(tex) = &tex {
            preview::paint(&painter.with_clip_rect(img_rect), img_rect, tex);
            painter.rect_filled(img_rect, 0, Color32::from_black_alpha(65));
        } else {
            art::channel_background(&painter, img_rect, &folder.title);
        }

        // Top-left "Ordner" pill with folder glyph.
        let pill_rect = Rect::from_min_size(img_rect.min + Vec2::new(8., 8.), Vec2::new(72., 22.));
        painter.rect_filled(pill_rect, 5, Color32::from_black_alpha(165));
        Glyph::Folder.paint(&painter, pos2(pill_rect.left() + 14., pill_rect.center().y), Color32::WHITE);
        painter.text(
            pos2(pill_rect.left() + 26., pill_rect.center().y),
            Align2::LEFT_CENTER,
            "Ordner",
            FontId::new(11., art::heading()),
            Color32::WHITE,
        );

        // Bottom-right chevron affordance indicating drill-down.
        let chev_c = pos2(img_rect.right() - 18., img_rect.bottom() - 18.);
        painter.circle_filled(
            chev_c,
            12.,
            if hovered {
                p.accent
            } else {
                Color32::from_black_alpha(150)
            },
        );
        Glyph::Forward.paint(
            &painter,
            chev_c,
            if hovered { p.on_accent } else { Color32::WHITE },
        );

        // Title + item count below image.
        let mut tjob = egui::text::LayoutJob::simple(
            folder.title.clone(),
            FontId::new(14.5, art::heading()),
            p.text,
            (width - 20.).max(20.),
        );
        tjob.wrap.max_rows = 2;
        let tclip = Rect::from_min_max(
            img_rect.left_bottom() + Vec2::new(10., 6.),
            rect.right_bottom() - Vec2::new(10., 20.),
        );
        painter
            .with_clip_rect(tclip)
            .galley(tclip.min, painter.layout_job(tjob), p.text);

        let count_lbl = if folder.item_count > 0 {
            format!("{} Einträge", group_digits(folder.item_count as usize))
        } else {
            "Sammlung öffnen".to_owned()
        };
        painter.text(
            rect.left_bottom() + Vec2::new(10., -7.),
            Align2::LEFT_BOTTOM,
            count_lbl,
            FontId::proportional(11.5),
            p.muted,
        );

        painter.rect_stroke(
            rect,
            8,
            if hovered {
                Stroke::new(2., p.accent)
            } else {
                Stroke::new(1., p.line)
            },
            StrokeKind::Inside,
        );
        if hovered {
            ctx.set_cursor_icon(egui::CursorIcon::PointingHand);
        }
        if !folder.description.is_empty() {
            resp.on_hover_ui(|ui| {
                ui.set_max_width(320.);
                ui.label(text(&folder.title, 14., p.text).strong());
                ui.label(text(&folder.description, 12.5, p.muted));
            })
        } else {
            resp
        }
    }

    fn international_details(&mut self, ui: &mut Ui, p: &Palette, item: &ArchiveItem) {
        let ctx = ui.ctx().clone();
        let deterministic = self.shot.is_some();
        let mut go_back = false;
        let mut play_now = false;
        let mut download_now = false;
        let mut pick_related: Option<ArchiveItem> = None;

        ui.horizontal(|ui| {
            if round_icon(
                ui,
                p,
                Glyph::Back,
                "Zurück zu Internet Archive (Esc)",
                false,
                true,
            )
            .clicked()
            {
                go_back = true;
            }
            ui.label(text("Internet Archive · Details", 14., p.muted));
        });
        ui.add_space(10.);

        ScrollArea::vertical()
            .id_salt("archive_details")
            .auto_shrink([false, false])
            .show(ui, |ui| {
                let avail_w = ui.available_width();
                let wide = avail_w >= 860.;
                let cover_w = if wide {
                    (avail_w * 0.44).clamp(320., 560.)
                } else {
                    let max_h = (ctx.content_rect().height() * 0.45).max(180.);
                    avail_w.min(max_h * 16. / 9.)
                };
                let cover_h = cover_w * 9. / 16.;
                let tex = if deterministic {
                    None
                } else {
                    let key = format!("ia:{}", item.identifier);
                    let url = item.thumb_url();
                    self.previews.get_image_url(&ctx, &key, &url).cloned()
                };

                let paint_poster = |ui: &mut Ui, play_now: &mut bool| {
                    let (crect, cresp) =
                        ui.allocate_exact_size(Vec2::new(cover_w, cover_h), Sense::click());
                    let cp = ui.painter().with_clip_rect(crect);
                    cp.rect_filled(crect, 10, p.image_base);
                    if let Some(tex) = &tex {
                        preview::paint(&cp, crect, tex);
                    } else {
                        art::channel_background(&cp, crect, item.collection);
                    }
                    art::channel_badge(&cp, crect.min + Vec2::new(12., 12.), item.collection, 24.);
                    let hover = ctx.animate_bool_with_time(
                        cresp.id.with("hover"),
                        cresp.hovered(),
                        0.15,
                    );
                    cp.rect_filled(
                        crect,
                        0,
                        Color32::from_black_alpha((25. + 65. * hover) as u8),
                    );
                    let radius = 30. + 4. * hover;
                    cp.circle_filled(
                        crect.center(),
                        radius,
                        p.accent.gamma_multiply(0.88 + 0.12 * hover),
                    );
                    Glyph::Play.paint(&cp, crect.center() + Vec2::new(1.5, 0.), p.on_accent);
                    if cresp.hovered() {
                        ctx.set_cursor_icon(egui::CursorIcon::PointingHand);
                    }
                    if cresp.on_hover_text("Abspielen").clicked() {
                        *play_now = true;
                    }
                };

                let render_info = |app: &mut App,
                                   ui: &mut Ui,
                                   play_now: &mut bool,
                                   download_now: &mut bool| {
                    ui.spacing_mut().item_spacing.y = 8.;
                    ui.label(text(&item.title, 28., p.text).family(art::heading()));
                    let mut facts =
                        vec!["Internet Archive".to_owned(), item.collection.to_owned()];
                    if !item.year.is_empty() {
                        facts.push(item.year.clone());
                    }
                    if item.seconds >= 60 {
                        facts.push(format!("ca. {} Min.", item.seconds / 60));
                    }
                    if item.downloads > 0 {
                        facts.push(format!("{} Aufrufe", group_digits(item.downloads as usize)));
                    }
                    ui.label(text(facts.join("  ·  "), 14., p.muted));

                    ui.add_space(4.);
                    ui.horizontal_wrapped(|ui| {
                        ui.spacing_mut().item_spacing = Vec2::new(8., 8.);
                        if icon_action(ui, p, Glyph::Play, "Abspielen", true, false).clicked() {
                            *play_now = true;
                        }
                        let card_film = item.to_card_film();
                        let saved = app.saved(&card_film);
                        if icon_action(
                            ui,
                            p,
                            if saved { Glyph::Check } else { Glyph::Bookmark },
                            if saved { "Gemerkt" } else { "Merken" },
                            false,
                            saved,
                        )
                        .on_hover_text(if saved {
                            "Von der Merkliste entfernen"
                        } else {
                            "Auf die Merkliste setzen"
                        })
                        .clicked()
                        {
                            app.bookmark(&card_film);
                        }
                        if icon_action(ui, p, Glyph::Download, "Herunterladen", false, false)
                            .on_hover_text("Film lokal speichern")
                            .clicked()
                        {
                            *download_now = true;
                        }
                        if icon_action(
                            ui,
                            p,
                            Glyph::External,
                            "Auf archive.org öffnen",
                            false,
                            false,
                        )
                        .on_hover_text("Originalseite im Browser öffnen")
                        .clicked()
                        {
                            ctx.open_url(egui::OpenUrl::new_tab(item.details_url()));
                        }
                        if round_icon(ui, p, Glyph::Copy, "Link kopieren", false, true).clicked() {
                            ctx.copy_text(item.details_url());
                            app.status = "Link kopiert".into();
                        }
                    });

                    if !item.description.is_empty() {
                        ui.add_space(10.);
                        ui.scope(|ui| {
                            ui.set_max_width(ui.available_width().min(760.));
                            ui.label(text(&item.description, 15., p.text));
                        });
                    }
                };

                if wide {
                    ui.horizontal_top(|ui| {
                        ui.spacing_mut().item_spacing.x = 24.;
                        paint_poster(ui, &mut play_now);
                        ui.vertical(|ui| {
                            render_info(self, ui, &mut play_now, &mut download_now);
                        });
                    });
                } else {
                    paint_poster(ui, &mut play_now);
                    ui.add_space(14.);
                    render_info(self, ui, &mut play_now, &mut download_now);
                }

                // Full-width responsive tile grid for related films (mirrors Mediathek Details 1:1).
                let width = ui.available_width();
                let gap = ui.spacing().item_spacing.x;
                let tile_width = self.profile.tile_width.unwrap_or(174.).clamp(112., 320.);
                let cols = ((width + gap) / (tile_width + gap)).floor().max(1.) as usize;
                let card_w = ((width - (cols - 1) as f32 * gap - 1.) / cols as f32).max(1.);
                let max_related = cols * 3;
                let related: Vec<ArchiveItem> = self
                    .archive
                    .channel_items
                    .get(item.channel_idx)
                    .map(|list| {
                        list.iter()
                            .filter(|other| {
                                other.identifier != item.identifier
                                    && !self.profile.hidden.contains(&other.saved_key())
                                    && !self.archive.unavailable.contains(&other.identifier)
                            })
                            .take(max_related)
                            .cloned()
                            .collect()
                    })
                    .unwrap_or_default();
                if !related.is_empty() {
                    ui.add_space(26.);
                    ui.horizontal(|ui| {
                        ui.label(
                            text(format!("Mehr aus „{}“", item.collection), 19., p.text)
                                .family(art::heading()),
                        );
                        ui.label(text(format!("{} Filme", related.len()), 12., p.muted));
                    });
                    ui.add_space(8.);
                    for row in related.chunks(cols) {
                        ui.horizontal(|ui| {
                            for other in row {
                                match self.archive_card(ui, p, other, card_w, deterministic) {
                                    CardAction::Open => pick_related = Some(other.clone()),
                                    CardAction::Play => {
                                        self.play_archive_item(&ctx, other.clone(), Some(0.), None);
                                    }
                                    CardAction::Download => {
                                        self.download_archive_item(&ctx, other.clone());
                                    }
                                    CardAction::Bookmark => {
                                        let film = other.to_card_film();
                                        self.bookmark(&film);
                                    }
                                    CardAction::Remove => {
                                        let film = other.to_card_film();
                                        self.hide_film(&film);
                                    }
                                    CardAction::None => {}
                                }
                            }
                        });
                    }
                }
                ui.add_space(20.);
            });

        if go_back {
            self.archive.selected_item = None;
        } else if download_now {
            self.download_archive_item(&ctx, item.clone());
        } else if play_now {
            self.play_archive_item(&ctx, item.clone(), Some(0.), None);
        } else if let Some(other) = pick_related {
            self.archive.selected_item = Some(other);
        }
    }

    fn international_tv_guide(
        &mut self,
        ui: &mut Ui,
        p: &Palette,
        frame: &eframe::Frame,
        deterministic: bool,
    ) {
        let ctx = ui.ctx().clone();
        let count = CHANNELS.len();
        let mut channel_switched = false;

        if !ctx.egui_wants_keyboard_input() {
            let delta = ctx.input_mut(|i| {
                if i.consume_key(egui::Modifiers::NONE, egui::Key::ArrowDown)
                    || i.consume_key(egui::Modifiers::NONE, egui::Key::PageDown)
                {
                    1isize
                } else if i.consume_key(egui::Modifiers::NONE, egui::Key::ArrowUp)
                    || i.consume_key(egui::Modifiers::NONE, egui::Key::PageUp)
                {
                    -1isize
                } else {
                    0
                }
            });
            if delta != 0 {
                self.archive.active_channel =
                    (self.archive.active_channel as isize + delta).rem_euclid(count as isize)
                        as usize;
                channel_switched = true;
            }
        }

        let active = self.archive.active_channel.min(count - 1);
        let Some(live) = self.archive.live_slot(active, deterministic) else {
            return;
        };

        let mut zap_to: Option<(usize, bool)> = None;
        let mut expand_full: Option<(ArchiveItem, Option<f64>, usize)> = None;
        let mut dl_item: Option<ArchiveItem> = None;
        let mut open_detail: Option<ArchiveItem> = None;
        let mut toggle_pause = false;
        let mut restart_inline = false;

        // 1. Pinned split Live-Stage card (exact same structure & 38px uniform buttons as Mediathek TV-Guide!).
        let stage_width = ui.available_width();
        let thumb = if deterministic {
            None
        } else {
            let key = format!("ia:{}", live.item.identifier);
            let url = live.item.thumb_url();
            self.previews.get_image_url(&ctx, &key, &url).cloned()
        };
        let def = &CHANNELS[active];
        let mut video_box_rect: Option<Rect> = None;

        let bg_slot = ui.painter().add(egui::Shape::Noop);
        let stage_resp = Frame::new()
            .inner_margin(Margin::symmetric(20, 20))
            .show(ui, |ui| {
                ui.set_min_width((stage_width - 40.).max(200.));
                let wide_stage = stage_width >= 780.;
                let video_w = if wide_stage {
                    ((stage_width - 40.) * 0.35).clamp(290., 356.)
                } else {
                    0.
                };
                let video_h = (video_w * 9. / 16.).round();

                ui.horizontal_top(|ui| {
                    ui.spacing_mut().item_spacing.x = 20.;
                    if wide_stage {
                        let (vrect, vresp) =
                            ui.allocate_exact_size(Vec2::new(video_w, video_h), Sense::click());
                        video_box_rect = Some(vrect);
                        let vp = ui.painter().with_clip_rect(vrect);
                        vp.rect_filled(vrect, 8, Color32::BLACK);
                        if let Some(tex) = &thumb {
                            preview::paint(&vp, vrect, tex);
                        } else {
                            art::channel_background(&vp, vrect, def.name);
                        }
                        let is_loading_stream =
                            self.archive.resolving.as_deref() == Some(live.item.identifier.as_str());
                        if self.archive.zap_paused || deterministic || is_loading_stream {
                            vp.rect_filled(vrect, 8, Color32::from_black_alpha(95));
                            if is_loading_stream {
                                vp.text(
                                    vrect.center(),
                                    Align2::CENTER_CENTER,
                                    "Stream wird geladen …",
                                    FontId::proportional(13.),
                                    Color32::WHITE,
                                );
                            } else {
                                let c = vrect.center();
                                vp.circle_filled(c, 22., p.accent);
                                Glyph::Play.paint(&vp, c + Vec2::new(1.5, 0.), p.on_accent);
                                if vresp.hovered() {
                                    ctx.set_cursor_icon(egui::CursorIcon::PointingHand);
                                }
                                if vresp.clicked() {
                                    toggle_pause = true;
                                }
                            }
                        }
                        vp.rect_stroke(
                            vrect,
                            8,
                            Stroke::new(1., Color32::from_white_alpha(28)),
                            StrokeKind::Inside,
                        );
                    }

                    ui.vertical(|ui| {
                        let calc_w = if wide_stage {
                            (stage_width - 40. - video_w - 24.).max(220.)
                        } else {
                            (stage_width - 40.).max(220.)
                        };
                        let info_w = ui.available_width().min(calc_w).max(200.);
                        ui.set_max_width(info_w);
                        ui.spacing_mut().item_spacing.y = 6.;

                        ui.horizontal_wrapped(|ui| {
                            let badge = if self.archive.zap_paused {
                                format!("PAUSIERT · CH {:02}", live.channel_number)
                            } else {
                                format!("● RETRO-TV · CH {:02}", live.channel_number)
                            };
                            Frame::new()
                                .fill(if self.archive.zap_paused {
                                    Color32::from_white_alpha(40)
                                } else {
                                    p.accent
                                })
                                .corner_radius(5)
                                .inner_margin(Margin::symmetric(8, 2))
                                .show(ui, |ui| {
                                    ui.label(
                                        RichText::new(badge)
                                            .size(11.)
                                            .color(if self.archive.zap_paused {
                                                Color32::WHITE
                                            } else {
                                                p.on_accent
                                            })
                                            .strong(),
                                    );
                                });
                            ui.add(
                                egui::Label::new(
                                    RichText::new(format!("{}  ·  {}", def.name, def.tagline))
                                        .size(12.5)
                                        .color(art::rgb(0xc9dcd9)),
                                )
                                .show_tooltip_when_elided(false),
                            );
                        });

                        let mut tjob = egui::text::LayoutJob::simple(
                            live.item.title.clone(),
                            FontId::new(24., art::heading()),
                            art::rgb(0xf6f4f9),
                            info_w,
                        );
                        tjob.wrap.max_rows = 2;
                        let title_elided = ui.painter().layout_job(tjob.clone()).elided;
                        let tresp = ui.add(
                            egui::Label::new(tjob)
                                .wrap()
                                .show_tooltip_when_elided(false),
                        );
                        if title_elided {
                            tresp.on_hover_ui(|ui| {
                                ui.set_max_width(420.);
                                ui.label(text(&live.item.title, 14., p.text).strong());
                            });
                        }

                        let mut meta_parts = vec!["archive.org".to_owned()];
                        if !live.item.year.is_empty() {
                            meta_parts.push(live.item.year.clone());
                        }
                        meta_parts.push(format!("{} – {} Uhr", live.started_hhmm, live.ends_hhmm));
                        meta_parts.push(format!(
                            "läuft seit {} Min. (noch {} Min.)",
                            live.elapsed_secs / 60,
                            live.remaining_secs.div_ceil(60)
                        ));
                        ui.add(
                            egui::Label::new(
                                RichText::new(meta_parts.join("  ·  "))
                                    .size(12.5)
                                    .color(art::rgb(0xc9dcd9)),
                            )
                            .show_tooltip_when_elided(false),
                        );

                        if !live.item.description.is_empty() {
                            let plain = collapse_whitespace(&live.item.description);
                            let mut djob = egui::text::LayoutJob::simple(
                                plain.clone(),
                                FontId::proportional(13.5),
                                art::rgb(0xe1e9e8),
                                info_w,
                            );
                            djob.wrap.max_rows = 2;
                            let elided = ui.painter().layout_job(djob.clone()).elided;
                            let dresp =
                                ui.add(egui::Label::new(djob).show_tooltip_when_elided(false));
                            if elided {
                                dresp.on_hover_ui(|ui| {
                                    ui.set_max_width(420.);
                                    ui.label(text(&plain, 13., p.text));
                                });
                            }
                        }

                        ui.add_space(2.);
                        let bar_w = info_w.min(480.);
                        let (bar_rect, _) =
                            ui.allocate_exact_size(Vec2::new(bar_w, 5.), Sense::hover());
                        ui.painter()
                            .rect_filled(bar_rect, 3, Color32::from_white_alpha(45));
                        ui.painter().rect_filled(
                            Rect::from_min_size(
                                bar_rect.min,
                                Vec2::new(bar_rect.width() * live.progress, 5.),
                            ),
                            3,
                            p.accent_dark,
                        );

                        ui.add_space(6.);
                        ui.horizontal_wrapped(|ui| {
                            ui.spacing_mut().item_spacing = Vec2::new(6., 8.);
                            let paused = self.archive.zap_paused;
                            let play_glyph = if paused { Glyph::Play } else { Glyph::Pause };
                            let play_lbl = if paused { "Abspielen" } else { "Pause" };
                            if stage_button(ui, p, Some(play_glyph), play_lbl, true)
                                .on_hover_text(if paused {
                                    "Live-Wiedergabe starten (automatischer Start beim Kanalwechsel aktiv)"
                                } else {
                                    "Wiedergabe pausieren (Kanalwechsel startet dann nicht automatisch)"
                                })
                                .clicked()
                            {
                                toggle_pause = true;
                            }
                            if stage_button(ui, p, None, "Von vorn", false)
                                .on_hover_text("Aktuellen Film ab 0:00 abspielen")
                                .clicked()
                            {
                                restart_inline = true;
                            }
                            if stage_button(ui, p, None, "‹ Kanal", false)
                                .on_hover_text("Vorheriger Kanal (Pfeil hoch)")
                                .clicked()
                            {
                                zap_to = Some(((active + count - 1) % count, false));
                            }
                            if stage_button(ui, p, None, "Kanal ›", false)
                                .on_hover_text("Nächster Kanal (Pfeil runter)")
                                .clicked()
                            {
                                zap_to = Some(((active + 1) % count, false));
                            }
                            if stage_button(ui, p, None, "Groß", false)
                                .on_hover_text("Im großen Vollfenster-Player öffnen")
                                .clicked()
                            {
                                expand_full = Some((
                                    live.item.clone(),
                                    Some(live.elapsed_secs as f64),
                                    active,
                                ));
                            }
                            if stage_icon_button(ui, p, Glyph::Download, "Herunterladen", false)
                                .clicked()
                            {
                                dl_item = Some(live.item.clone());
                            }
                            if stage_icon_button(ui, p, Glyph::Info, "Details öffnen", false)
                                .clicked()
                            {
                                open_detail = Some(live.item.clone());
                            }
                            let live_film = live.item.to_card_film();
                            let live_saved = self.saved(&live_film);
                            if stage_icon_button(
                                ui,
                                p,
                                if live_saved { Glyph::Check } else { Glyph::Bookmark },
                                if live_saved { "Gemerkt" } else { "Merken" },
                                live_saved,
                            )
                            .clicked()
                            {
                                self.bookmark(&live_film);
                            }
                            if stage_icon_button(
                                ui,
                                p,
                                Glyph::External,
                                "Auf archive.org öffnen",
                                false,
                            )
                            .clicked()
                            {
                                ctx.open_url(egui::OpenUrl::new_tab(live.item.details_url()));
                            }
                        });
                    });
                });
            });

        let stage_rect = stage_resp.response.rect;
        ui.painter().set(
            bg_slot,
            egui::Shape::rect_filled(stage_rect, 10, p.image_base),
        );

        // 2. Full-width "Als Nächstes" bar matching Live-Stage & channel rows.
        if !live.up_next.is_empty() {
            ui.add_space(10.);
            p.panel_frame(10).show(ui, |ui| {
                ui.set_min_width(ui.available_width());
                ui.horizontal_wrapped(|ui| {
                    ui.label(text("Als Nächstes:", 12., p.muted).strong());
                    for (i, (clock, next_it)) in live.up_next.iter().take(3).enumerate() {
                        if i > 0 {
                            ui.label(text("·", 12., p.muted));
                        }
                        let label = format!("{clock}  {}", next_it.title);
                        let mut short: String = label.chars().take(46).collect();
                        if label.chars().count() > 46 {
                            short.push('…');
                        }
                        if ui
                            .link(text(short, 12., p.text))
                            .on_hover_text(format!("{} · Klicken für Details", next_it.title))
                            .clicked()
                        {
                            open_detail = Some(next_it.clone());
                        }
                    }
                });
            });
        }

        // 3. Real time-aligned 3-hour Retro Cable TV Program Grid below!
        ui.add_space(12.);
        ui.horizontal(|ui| {
            ui.label(text("Retro-Kabel-Programm (24/7)", 18., p.text).family(art::heading()));
            ui.label(text(
                if self.archive.zap_paused {
                    "·  Pausiert: Klick zeigt Vorschau, „Abspielen“ startet live"
                } else {
                    "·  Klick auf Kanal/Sendung schaltet sofort live um (Pause stoppt Auto-Start)"
                },
                12.,
                p.muted,
            ));
        });
        ui.add_space(6.);

        let (_, now_secs) = berlin_now(deterministic);
        let mut cable_rows: Vec<CableRow> = Vec::with_capacity(count);
        let mut row_items: Vec<Vec<ArchiveItem>> = Vec::with_capacity(count);
        for ch_idx in 0..count {
            let Some(slot) = self.archive.live_slot(ch_idx, deterministic) else {
                row_items.push(Vec::new());
                continue;
            };
            let mut slots = Vec::new();
            let mut items_for_row = Vec::new();
            let live_dur = slot.elapsed_secs + slot.remaining_secs;
            let live_sub = if slot.item.year.is_empty() {
                "archive.org".to_owned()
            } else {
                format!("{} · archive.org", slot.item.year)
            };
            slots.push(CableSlot {
                title: slot.item.title.clone(),
                subtitle: live_sub,
                description: collapse_whitespace(&slot.item.description),
                start_rel_secs: -(slot.elapsed_secs as i64),
                duration_secs: live_dur,
                start_clock: slot.started_hhmm.clone(),
                end_clock: slot.ends_hhmm.clone(),
                is_live: true,
                progress: slot.progress,
                remaining_mins: slot.remaining_secs.div_ceil(60),
                slot_index: 0,
            });
            items_for_row.push(slot.item.clone());
            let mut rel_cursor = i64::from(slot.remaining_secs);
            for (i, (clock, next_it)) in slot.up_next.iter().enumerate() {
                let dur = next_it.seconds.max(300);
                let end_clock = format_hhmm(
                    (now_secs as i64 + rel_cursor + i64::from(dur)).rem_euclid(86_400) as u32,
                );
                let sub = if next_it.year.is_empty() {
                    "archive.org".to_owned()
                } else {
                    next_it.year.clone()
                };
                slots.push(CableSlot {
                    title: next_it.title.clone(),
                    subtitle: sub,
                    description: collapse_whitespace(&next_it.description),
                    start_rel_secs: rel_cursor,
                    duration_secs: dur,
                    start_clock: clock.clone(),
                    end_clock,
                    is_live: false,
                    progress: 0.,
                    remaining_mins: 0,
                    slot_index: i + 1,
                });
                items_for_row.push(next_it.clone());
                rel_cursor += i64::from(dur);
            }
            cable_rows.push(CableRow {
                editable: false,
                channel_idx: ch_idx,
                channel_number: slot.channel_number,
                channel_name: slot.channel_name.to_owned(),
                slots,
            });
            row_items.push(items_for_row);
        }

        match render_live_cable_grid(ui, p, "archive_retro_tv_grid", &cable_rows, active, now_secs) {
            CableGridAction::TuneChannel(ch_idx) => {
                zap_to = Some((ch_idx, false));
            }
            CableGridAction::ExpandLive(ch_idx) => {
                if let Some(slot) = self.archive.live_slot(ch_idx, deterministic) {
                    expand_full = Some((slot.item, Some(slot.elapsed_secs as f64), ch_idx));
                }
            }
            CableGridAction::OpenSlot {
                channel_idx,
                slot_index,
            } => {
                if let Some(item) = row_items
                    .get(channel_idx)
                    .and_then(|v| v.get(slot_index))
                    .cloned()
                {
                    open_detail = Some(item);
                }
            }
            CableGridAction::DownloadSlot {
                channel_idx,
                slot_index,
            } => {
                if let Some(item) = row_items
                    .get(channel_idx)
                    .and_then(|v| v.get(slot_index))
                    .cloned()
                {
                    dl_item = Some(item);
                }
            }
            CableGridAction::None
            | CableGridAction::RemoveSlot { .. }
            | CableGridAction::AddToChannel(_)
            | CableGridAction::DeleteChannel(_)
            | CableGridAction::ChannelCommand(..) => {}
        }

        if let Some(item) = dl_item {
            self.download_archive_item(&ctx, item);
        }
        if let Some((ch_idx, force_play)) = zap_to {
            self.archive.active_channel = ch_idx;
            channel_switched = true;
            if force_play {
                self.archive.zap_paused = false;
            }
        }
        if toggle_pause {
            self.archive.zap_paused = !self.archive.zap_paused;
            if self.archive.zap_paused {
                self.pause_inline_player();
            }
        }
        let mut force_start_zero = false;
        if restart_inline {
            self.archive.zap_paused = false;
            force_start_zero = true;
            self.restart_inline_player();
        }
        if let Some((item, offset, ch_idx)) = expand_full {
            self.archive.active_channel = ch_idx;
            self.play_archive_item(&ctx, item, offset, Some(ch_idx));
            return;
        }
        if let Some(item) = open_detail {
            self.close_inline_player();
            self.archive.selected_item = Some(item);
            return;
        }

        // Sync inline macOS player for the tuned Internet Archive channel!
        if let Some(vrect) = video_box_rect {
            let cur_idx = self.archive.active_channel.min(count - 1);
            if let Some(cur) = self.archive.live_slot(cur_idx, deterministic) {
                if channel_switched && self.archive.zap_paused {
                    self.close_inline_player();
                } else if !self.archive.zap_paused && !deterministic && !self.report.open {
                    let start_pos = if force_start_zero {
                        0.0
                    } else {
                        cur.elapsed_secs as f64
                    };
                    if let Some(cached) = self.archive.resolved_cache.get(&cur.item.identifier).cloned() {
                        let film = cur.item.to_film(cached.stream_url, cached.duration_secs);
                        self.sync_inline_player(
                            frame,
                            vrect,
                            ctx.pixels_per_point(),
                            &film,
                            start_pos,
                        );
                    } else {
                        self.close_inline_player();
                        self.resolve_archive_item(
                            &ctx,
                            cur.item,
                            ArchiveResolveAction::PlayInline {
                                start_secs: start_pos,
                                channel_idx: cur_idx,
                            },
                        );
                    }
                } else if self.archive.zap_paused && !self.report.open {
                    self.layout_inline_player_if_open(vrect, ctx.pixels_per_point());
                }
            }
        }
    }

    fn archive_card(
        &mut self,
        ui: &mut Ui,
        p: &Palette,
        item: &ArchiveItem,
        card_w: f32,
        deterministic: bool,
    ) -> CardAction {
        let ctx = ui.ctx().clone();
        let film = item.to_card_film();
        let saved = self.saved(&film);
        let progress = self.progress(&film);
        let force_hover = self.shot_hover(&film.url);
        let tex = if deterministic {
            None
        } else {
            let key = film.url.clone();
            let url = item.thumb_url();
            self.previews.get_image_url(&ctx, &key, &url).cloned()
        };
        card(
            ui,
            p,
            &film,
            card_w,
            tex.as_ref(),
            saved,
            progress,
            "Aus der Übersicht ausblenden",
            force_hover,
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn starter_channels_cover_all_five_retro_channels() {
        let state = ArchiveState::default();
        assert_eq!(state.channel_items.len(), CHANNELS.len());
        for idx in 0..CHANNELS.len() {
            let slot = state.live_slot(idx, true).expect("each channel has live slot");
            assert!(!slot.item.identifier.is_empty());
            assert!(!slot.up_next.is_empty());
        }
    }

    #[test]
    fn mp4_selector_prefers_standard_h264_over_512kb_derivative() {
        let files = vec![
            MetadataFile {
                name: "movie_512kb.mp4".into(),
                format: "512Kb MPEG4".into(),
                length: "4500".into(),
            },
            MetadataFile {
                name: "movie.mp4".into(),
                format: "h.264".into(),
                length: "4500.2".into(),
            },
            MetadataFile {
                name: "movie.ogv".into(),
                format: "Ogg Video".into(),
                length: "4500".into(),
            },
        ];
        let (picked, dur) = select_best_mp4(&files).unwrap();
        assert_eq!(picked.name, "movie.mp4");
        assert_eq!(dur, Some(4500));
    }

    #[test]
    fn archive_length_parser_handles_seconds_hms_and_prose() {
        assert_eq!(parse_archive_length("630.4"), Some(630));
        assert_eq!(parse_archive_length("10:30"), Some(630));
        assert_eq!(parse_archive_length("1:20:05"), Some(4805));
        assert_eq!(parse_archive_length("1:33.13"), Some(5593));
        assert_eq!(parse_archive_length("89 min."), Some(89 * 60));
        assert_eq!(parse_archive_length("106 min"), Some(106 * 60));
        assert_eq!(
            parse_archive_length("22 hours 32 minutes"),
            Some(22 * 3600 + 32 * 60)
        );
    }

    #[test]
    fn archive_catalog_cache_roundtrips_and_marks_fresh_channels() {
        let dir = std::env::temp_dir().join(format!("mymediathek-ia-cache-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let mut writer = ArchiveState::default();
        for i in 0..25 {
            writer.channel_items[2].push(ArchiveItem {
                identifier: format!("scifi_test_{i}"),
                title: format!("Sci-Fi Test {i}"),
                description: "Test".into(),
                year: "1958".into(),
                collection: CHANNELS[2].name,
                channel_idx: 2,
                seconds: 4200,
                downloads: 1000 + i as u64,
            });
        }
        writer.save_cache(&dir);

        let mut reader = ArchiveState::default();
        reader.load_cache(&dir);
        assert!(reader.channel_items[2].len() >= 25);
        assert!(reader.fetched_channels.contains(&2));
        assert!(!reader.fetched_channels.contains(&1));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn archive_filters_support_decade_and_length_tags() {
        let mut state = ArchiveState::default();
        let all: Vec<ArchiveItem> = state.channel_items.iter().flatten().cloned().collect();
        state.decade = ArchiveDecade::Fifties;
        let fifties: Vec<_> = all.iter().filter(|i| state.matches_filters(i, "")).collect();
        assert!(!fifties.is_empty());
        assert!(fifties.iter().all(|i| (1950..=1959).contains(&i.year_num().unwrap())));

        state.decade = ArchiveDecade::All;
        state.length = ArchiveLength::Short;
        let shorts: Vec<_> = all.iter().filter(|i| state.matches_filters(i, "")).collect();
        assert!(!shorts.is_empty());
        assert!(shorts.iter().all(|i| i.seconds < 20 * 60));
    }

    #[test]
    fn archive_presets_roundtrip_and_unsuitable_titles_are_filtered() {
        let state = ArchiveState {
            search_input: "Chaplin".into(),
            browse_channel: Some(5),
            decade: ArchiveDecade::Pre1950,
            length: ArchiveLength::Feature,
            sort: ArchiveSort::Oldest,
            ..Default::default()
        };
        let preset = state.current_as_preset();
        assert!(preset.name.contains("Chaplin"));
        assert!(state.matches_preset(&preset));
        assert!(CHANNELS.len() >= 10);
        assert!(is_unsuitable_archive_title("Real Sex (HBO)", ""));
        assert!(!is_unsuitable_archive_title("His Girl Friday", "Screwball comedy"));
    }

    #[test]
    fn responsive_tabs_show_all_on_wide_screens_and_overflow_on_narrow() {
        let widths = [50., 80., 90., 70., 90., 95., 85., 95., 105., 70., 100.];
        // Wide screen: every single tab fits directly (no Mehr dropdown).
        assert_eq!(split_responsive_tabs(&widths, 1100., 80., 2.), widths.len());
        // Medium screen: fits leading subset + reserves space for Mehr dropdown.
        let med = split_responsive_tabs(&widths, 560., 80., 2.);
        assert!(med > 3 && med < widths.len());
        // Narrow screen: always shows at least 1 tab + Mehr dropdown.
        assert_eq!(split_responsive_tabs(&widths, 120., 80., 2.), 1);
    }
}
