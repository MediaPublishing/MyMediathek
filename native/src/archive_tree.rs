//! Hierarchical Internet Archive Moving Image Explorer (`https://archive.org/details/movies`).
//! Mirrors the real folder/collection tree, breadcrumb navigation, and left-hand facet sidebar
//! (Folder tree, Sort, Year/Decade, Language, Subject/Genre, Duration) of `archive.org`.

use crate::{
    archive::{
        channel_idx_for_collection, encode_query_component, is_unsuitable_archive_title, json_text,
        parse_archive_length, strip_basic_html, ArchiveDecade, ArchiveItem, ArchiveLength, CHANNELS,
    },
    net,
    ui::widgets::collapse_whitespace,
};
use serde::{Deserialize, Serialize};
use std::{
    collections::{HashMap, HashSet},
    time::{Duration, Instant},
};

pub const ROOT_COLLECTION: &str = "movies";
pub const ROOT_TITLE: &str = "Moving Image Archive";
pub const FOLDER_PAGE_ROWS: usize = 60;
const FOLDER_COOLDOWN: Duration = Duration::from_secs(90);

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ArchiveFolder {
    pub identifier: String,
    pub title: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub item_count: u64,
}

impl ArchiveFolder {
    pub fn thumb_url(&self) -> String {
        format!("https://archive.org/services/img/{}", self.identifier)
    }

    pub fn details_url(&self) -> String {
        format!("https://archive.org/details/{}", self.identifier)
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum ArchiveLanguage {
    #[default]
    All,
    German,
    English,
    French,
    Spanish,
    Italian,
    Silent,
}

impl ArchiveLanguage {
    pub const ALL: &[Self] = &[
        Self::All,
        Self::German,
        Self::English,
        Self::French,
        Self::Spanish,
        Self::Italian,
        Self::Silent,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::All => "Alle",
            Self::German => "Deutsch",
            Self::English => "Englisch",
            Self::French => "Französisch",
            Self::Spanish => "Spanisch",
            Self::Italian => "Italienisch",
            Self::Silent => "Stummfilm",
        }
    }

    pub fn code(self) -> &'static str {
        match self {
            Self::All => "all",
            Self::German => "de",
            Self::English => "en",
            Self::French => "fr",
            Self::Spanish => "es",
            Self::Italian => "it",
            Self::Silent => "silent",
        }
    }

    pub fn from_code(s: &str) -> Self {
        match s {
            "de" => Self::German,
            "en" => Self::English,
            "fr" => Self::French,
            "es" => Self::Spanish,
            "it" => Self::Italian,
            "silent" => Self::Silent,
            _ => Self::All,
        }
    }

    pub fn lucene_clause(self) -> Option<&'static str> {
        match self {
            Self::All => None,
            Self::German => Some("language:(German OR ger OR deu)"),
            Self::English => Some("language:(English OR eng)"),
            Self::French => Some("language:(French OR fre OR fra)"),
            Self::Spanish => Some("language:(Spanish OR spa)"),
            Self::Italian => Some("language:(Italian OR ita)"),
            Self::Silent => Some("(collection:(silent_films) OR subject:(silent))"),
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum ArchiveFolderSort {
    #[default]
    Views,
    Added,
    Newest,
    Oldest,
    Title,
}

impl ArchiveFolderSort {
    pub const ALL: &[Self] = &[
        Self::Views,
        Self::Added,
        Self::Newest,
        Self::Oldest,
        Self::Title,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::Views => "Beliebteste (Aufrufe)",
            Self::Added => "Kürzlich hinzugefügt",
            Self::Newest => "Neueste (Jahr)",
            Self::Oldest => "Älteste (Jahr)",
            Self::Title => "Titel A–Z",
        }
    }

    pub fn short_label(self) -> &'static str {
        match self {
            Self::Views => "Beliebteste",
            Self::Added => "Neu im Archiv",
            Self::Newest => "Neueste",
            Self::Oldest => "Älteste",
            Self::Title => "Titel A–Z",
        }
    }

    pub fn code(self) -> &'static str {
        match self {
            Self::Views => "popular",
            Self::Added => "added",
            Self::Newest => "newest",
            Self::Oldest => "oldest",
            Self::Title => "title",
        }
    }

    pub fn from_code(s: &str) -> Self {
        match s {
            "added" => Self::Added,
            "newest" => Self::Newest,
            "oldest" => Self::Oldest,
            "title" => Self::Title,
            _ => Self::Views,
        }
    }

    pub fn api_sort(self) -> &'static str {
        match self {
            Self::Views => "downloads desc",
            Self::Added => "addeddate desc",
            Self::Newest => "year desc",
            Self::Oldest => "year asc",
            Self::Title => "titleSorter asc",
        }
    }
}

pub const POPULAR_SUBJECTS: &[(&str, &str)] = &[
    ("science fiction", "Sci-Fi"),
    ("horror", "Horror"),
    ("comedy", "Comedy"),
    ("film noir", "Film Noir"),
    ("documentary", "Doku"),
    ("animation", "Animation"),
    ("music", "Musik"),
    ("western", "Western"),
    ("history", "Geschichte"),
    ("space", "Raumfahrt"),
];

#[derive(Clone, Debug, Default)]
pub struct ArchiveFolderListing {
    pub subfolders: Vec<ArchiveFolder>,
    pub subfolders_loaded: bool,
    pub items: Vec<ArchiveItem>,
    pub total_items: u64,
    pub page_loaded: usize,
    pub query_signature: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FolderQuery {
    pub text: String,
    pub decade: ArchiveDecade,
    pub year_from: String,
    pub year_to: String,
    pub language: ArchiveLanguage,
    pub subject: String,
    pub sort: ArchiveFolderSort,
}

impl FolderQuery {
    pub fn signature(&self) -> String {
        format!(
            "{}|{:?}|{}|{}|{:?}|{}|{:?}",
            self.text.trim().to_lowercase(),
            self.decade,
            self.year_from.trim(),
            self.year_to.trim(),
            self.language,
            self.subject.trim().to_lowercase(),
            self.sort,
        )
    }

    pub fn has_active_facets(&self) -> bool {
        !self.text.trim().is_empty()
            || self.decade != ArchiveDecade::All
            || !self.year_from.trim().is_empty()
            || !self.year_to.trim().is_empty()
            || self.language != ArchiveLanguage::All
            || !self.subject.trim().is_empty()
    }

    /// Builds a clean Lucene query targeting `collection_id` with all active archive.org facets.
    pub fn build_lucene(&self, collection_id: &str) -> String {
        let mut clauses = vec![
            format!("collection:({})", sanitize_ident(collection_id)),
            "mediatype:(movies)".to_owned(),
            "format:(MPEG4)".to_owned(),
            "NOT access-restricted-item:(true)".to_owned(),
        ];
        if let Some(lang) = self.language.lucene_clause() {
            clauses.push(lang.to_owned());
        }
        let subj = self.subject.trim().replace('"', "");
        if !subj.is_empty() {
            clauses.push(format!("subject:(\"{subj}\")"));
        }
        let y_from = self.year_from.trim().parse::<i32>().ok().filter(|&y| (1880..=2035).contains(&y));
        let y_to = self.year_to.trim().parse::<i32>().ok().filter(|&y| (1880..=2035).contains(&y));
        if y_from.is_some() || y_to.is_some() {
            let lo = y_from.map_or("*".to_owned(), |y| y.to_string());
            let hi = y_to.map_or("*".to_owned(), |y| y.to_string());
            clauses.push(format!("year:[{lo} TO {hi}]"));
        } else if self.decade != ArchiveDecade::All {
            let range = match self.decade {
                ArchiveDecade::All => "",
                ArchiveDecade::Pre1950 => "year:[1890 TO 1949]",
                ArchiveDecade::Fifties => "year:[1950 TO 1959]",
                ArchiveDecade::Sixties => "year:[1960 TO 1969]",
                ArchiveDecade::SeventiesPlus => "year:[1970 TO 2030]",
            };
            if !range.is_empty() {
                clauses.push(range.to_owned());
            }
        }
        let q = self.text.trim().replace('"', "");
        if !q.is_empty() {
            clauses.push(format!("({q})"));
        }
        clauses.join(" AND ")
    }
}

pub struct ArchiveExplorerState {
    /// Breadcrumb stack starting with `("movies", "Moving Image Archive")`.
    pub path: Vec<(String, String)>,
    pub second_nav_open: bool,
    pub expanded_nodes: HashSet<String>,
    pub language: ArchiveLanguage,
    pub subject: String,
    pub year_from: String,
    pub year_to: String,
    pub sort: ArchiveFolderSort,
    pub show_root_films: bool,
    pub folders_collapsed: bool,
    pub listings: HashMap<String, ArchiveFolderListing>,
    pub loading_subfolders: Option<String>,
    /// `(collection_id, query_signature, page)`
    pub loading_items: Option<(String, String, usize)>,
    pub failed_subfolders: HashMap<String, Instant>,
    pub failed_items: HashMap<(String, String), Instant>,
}

impl Default for ArchiveExplorerState {
    fn default() -> Self {
        let mut expanded = HashSet::new();
        expanded.insert(ROOT_COLLECTION.to_owned());
        Self {
            path: vec![(ROOT_COLLECTION.to_owned(), ROOT_TITLE.to_owned())],
            second_nav_open: true,
            expanded_nodes: expanded,
            language: ArchiveLanguage::All,
            subject: String::new(),
            year_from: String::new(),
            year_to: String::new(),
            sort: ArchiveFolderSort::Views,
            show_root_films: false,
            folders_collapsed: false,
            listings: seed_builtin_folders(),
            loading_subfolders: None,
            loading_items: None,
            failed_subfolders: HashMap::new(),
            failed_items: HashMap::new(),
        }
    }
}

impl ArchiveExplorerState {
    pub fn current_id(&self) -> &str {
        self.path
            .last()
            .map(|(id, _)| id.as_str())
            .unwrap_or(ROOT_COLLECTION)
    }

    pub fn current_title(&self) -> &str {
        self.path
            .last()
            .map(|(_, t)| t.as_str())
            .unwrap_or(ROOT_TITLE)
    }

    pub fn is_root(&self) -> bool {
        self.current_id() == ROOT_COLLECTION
    }

    pub fn navigate_to_root(&mut self) {
        self.path = vec![(ROOT_COLLECTION.to_owned(), ROOT_TITLE.to_owned())];
        self.folders_collapsed = false;
    }

    pub fn enter_subfolder(&mut self, id: String, title: String) {
        if let Some(pos) = self.path.iter().position(|(p_id, _)| p_id == &id) {
            self.path.truncate(pos + 1);
        } else {
            self.path.push((id.clone(), title));
        }
        self.expanded_nodes.insert(id);
        self.folders_collapsed = false;
    }

    pub fn navigate_breadcrumb(&mut self, index: usize) {
        if index < self.path.len() {
            self.path.truncate(index + 1);
            self.folders_collapsed = false;
        }
    }

    pub fn navigate_up(&mut self) {
        if self.path.len() > 1 {
            self.path.pop();
            self.folders_collapsed = false;
        }
    }

    /// Jumps directly to any known folder with its proper canonical parent path from `movies`.
    pub fn open_folder_with_ancestors(&mut self, id: &str, title: &str) {
        if id == ROOT_COLLECTION || id.is_empty() {
            self.navigate_to_root();
            return;
        }
        if let Some(mut path) = self.find_path_from_root(id) {
            for (seg_id, _) in &path {
                self.expanded_nodes.insert(seg_id.clone());
            }
            if let Some(last) = path.last_mut() {
                if !title.is_empty() {
                    last.1 = title.to_owned();
                }
            }
            self.path = path;
        } else {
            self.path = vec![
                (ROOT_COLLECTION.to_owned(), ROOT_TITLE.to_owned()),
                (id.to_owned(), title.to_owned()),
            ];
            self.expanded_nodes.insert(id.to_owned());
        }
        self.folders_collapsed = false;
    }

    fn find_path_from_root(&self, target_id: &str) -> Option<Vec<(String, String)>> {
        let mut visited = HashSet::new();
        let mut stack = vec![(
            ROOT_COLLECTION.to_owned(),
            vec![(ROOT_COLLECTION.to_owned(), ROOT_TITLE.to_owned())],
        )];
        while let Some((cur, path)) = stack.pop() {
            if !visited.insert(cur.clone()) {
                continue;
            }
            if cur == target_id {
                return Some(path);
            }
            if let Some(listing) = self.listings.get(&cur) {
                for sub in &listing.subfolders {
                    let mut next = path.clone();
                    next.push((sub.identifier.clone(), sub.title.clone()));
                    if sub.identifier == target_id {
                        return Some(next);
                    }
                    stack.push((sub.identifier.clone(), next));
                }
            }
        }
        None
    }

    pub fn active_facet_count(&self, search_text: &str, decade: ArchiveDecade, length: ArchiveLength) -> usize {
        usize::from(!search_text.trim().is_empty())
            + usize::from(decade != ArchiveDecade::All)
            + usize::from(!self.year_from.trim().is_empty() || !self.year_to.trim().is_empty())
            + usize::from(self.language != ArchiveLanguage::All)
            + usize::from(!self.subject.trim().is_empty())
            + usize::from(length != ArchiveLength::All)
    }

    pub fn should_fetch_subfolders(&self, col_id: &str) -> bool {
        if self.loading_subfolders.is_some() {
            return false;
        }
        if self
            .listings
            .get(col_id)
            .is_some_and(|l| l.subfolders_loaded)
        {
            return false;
        }
        self.failed_subfolders
            .get(col_id)
            .is_none_or(|when| when.elapsed() >= FOLDER_COOLDOWN)
    }

    pub fn should_fetch_items(&self, col_id: &str, sig: &str) -> bool {
        if self.loading_items.is_some() {
            return false;
        }
        if let Some(l) = self.listings.get(col_id) {
            if l.query_signature == sig && l.page_loaded >= 1 {
                return false;
            }
        }
        self.failed_items
            .get(&(col_id.to_owned(), sig.to_owned()))
            .is_none_or(|when| when.elapsed() >= FOLDER_COOLDOWN)
    }

    pub fn reset_facets(&mut self) {
        self.language = ArchiveLanguage::All;
        self.subject.clear();
        self.year_from.clear();
        self.year_to.clear();
        self.sort = ArchiveFolderSort::Views;
    }
}

/// Maps one of our 10 Discover quick-channel indices to its canonical folder in `archive.org/details/movies`.
pub fn folder_for_discover_channel(ch_idx: usize) -> (&'static str, &'static str) {
    match ch_idx {
        0 => ("feature_films", "Feature Films"),
        1 => ("animationandcartoons", "Animation & Cartoons"),
        2 => ("SciFi_Horror", "Sci-Fi / Horror"),
        3 => ("television", "Television"),
        4 => ("prelinger", "Prelinger Archives"),
        5 => ("Comedy_Films", "Comedy Films"),
        6 => ("Film_Noir", "Film Noir"),
        7 => ("nasa", "NASA"),
        8 => ("artsandmusicvideos", "Arts & Music"),
        9 => ("silent_films", "Silent Films"),
        _ => (ROOT_COLLECTION, ROOT_TITLE),
    }
}

fn sanitize_ident(raw: &str) -> String {
    raw.chars()
        .filter(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.'))
        .collect()
}

/// Pre-seeded authentic folder hierarchy mirroring `https://archive.org/details/movies`
/// so the hierarchical browser renders instantaneously without waiting on network requests.
fn seed_builtin_folders() -> HashMap<String, ArchiveFolderListing> {
    let mut map: HashMap<String, ArchiveFolderListing> = HashMap::new();
    let add_group = |map: &mut HashMap<String, ArchiveFolderListing>,
                     parent: &str,
                     children: &[(&str, &str, &str, u64)]| {
        let subfolders = children
            .iter()
            .map(|&(id, title, desc, count)| ArchiveFolder {
                identifier: id.to_owned(),
                title: title.to_owned(),
                description: desc.to_owned(),
                item_count: count,
            })
            .collect();
        map.insert(
            parent.to_owned(),
            ArchiveFolderListing {
                subfolders,
                subfolders_loaded: false,
                ..Default::default()
            },
        );
    };

    add_group(
        &mut map,
        ROOT_COLLECTION,
        &[
            (
                "moviesandfilms",
                "Movies",
                "Spielfilme, Filmklassiker, Kurzfilme, Trailer & Stummfilme",
                114_691,
            ),
            (
                "animationandcartoons",
                "Animation & Cartoons",
                "Klassische Zeichentrickfilme, Vintage Cartoons & Animationskunst",
                16_548,
            ),
            (
                "television",
                "Television",
                "Klassische US-Fernsehserien, Retro-Sendungen & historische Werbespots",
                840_764,
            ),
            (
                "prelinger",
                "Prelinger Archives",
                "Kultige Lehrfilme, Zeitgeschichte, Industrie- & Alltagsdokumentationen",
                10_580,
            ),
            (
                "artsandmusicvideos",
                "Arts & Music",
                "Musikfilme, Konzerte, Kunstprojekte & Bühnenaufzeichnungen",
                38_103,
            ),
            (
                "vhsvault",
                "The VHS Vault",
                "Digitalisierte VHS-Schätze, Retro-Mitschnitte & Sammlerstücke",
                133_772,
            ),
            (
                "nasa",
                "NASA",
                "Historische Raumfahrt-Aufnahmen, Mondlandung, Forschung & Technik",
                208_899,
            ),
            (
                "computersandtechvideos",
                "Computers & Technology",
                "Computergeschichte, Tech-Vorträge, Retro-Computing & Software-Demos",
                140_465,
            ),
            (
                "newsandpublicaffairs",
                "News & Public Affairs",
                "Historische Nachrichten, Zeitgeschichte & öffentliche Debatten",
                3_605_763,
            ),
            (
                "ephemera",
                "Ephemeral Films",
                "Historische Gebrauchs-, Werbe- und Dokumentarfilme des 20. Jahrhunderts",
                24_835,
            ),
            (
                "gamevideos",
                "Videogame Videos",
                "Spielekultur, Retro-Gaming, Speedruns & Entwickler-Archiv",
                299_739,
            ),
            (
                "opensource_movies",
                "Community Video",
                "Freie Filme und Beiträge aus der weltweiten Internet-Archive-Community",
                2_701_950,
            ),
            (
                "spiritualityandreligion",
                "Spirituality & Religion",
                "Vorträge, Dokumentationen und Archivaufnahmen zu Religion & Philosophie",
                119_024,
            ),
            (
                "vlogs",
                "Vlogs",
                "Videoblogs, Interviews & persönliche Dokumentationen",
                113_109,
            ),
        ],
    );

    add_group(
        &mut map,
        "moviesandfilms",
        &[
            (
                "feature_films",
                "Feature Films",
                "Vollständige Spielfilme aus der Public Domain & Filmgeschichte",
                30_756,
            ),
            (
                "short_films",
                "Short Format Films",
                "Kurzfilme aller Genres und Epochen",
                4_726,
            ),
            (
                "movie_trailers",
                "Movie Trailers",
                "Historische Kinotrailer und Filmvorschauen",
                62_725,
            ),
            (
                "stock_footage",
                "Stock Footage",
                "Frei nutzbares historisches Archiv- und Filmmaterial",
                2_014,
            ),
            (
                "home_movies",
                "Home Movies",
                "Historische Privat- und Familienfilme aus aller Welt",
                1_898,
            ),
        ],
    );

    add_group(
        &mut map,
        "feature_films",
        &[
            (
                "SciFi_Horror",
                "Sci-Fi / Horror",
                "Vintage Science-Fiction, Horror-Klassiker & Kult-B-Movies",
                949,
            ),
            (
                "Comedy_Films",
                "Comedy Films",
                "Slapstick-Klassiker, Screwball-Komödien & Humor der Filmgeschichte",
                1_584,
            ),
            (
                "Film_Noir",
                "Film Noir",
                "Schwarze Krimis, Detektive & klassische Thriller",
                1_671,
            ),
            (
                "silent_films",
                "Silent Films",
                "Pioniere des Kinos, Stummfilm-Juwelen & frühe Filmgeschichte",
                3_524,
            ),
            (
                "mid-century-german-film",
                "Mid-20th-Century German Film",
                "Historische deutschsprachige Filme aus der Mitte des 20. Jahrhunderts",
                1_383,
            ),
            (
                "german_cinema",
                "German Cinema",
                "Ausgewählte Werke des deutschen Kinos im Internet Archive",
                104,
            ),
            (
                "colorized-movies",
                "Colorized & Upscaled Movies",
                "Nachkolorierte und restaurierte Filmklassiker in hoher Auflösung",
                877,
            ),
            (
                "film_scifi",
                "Science Fiction Films",
                "Reine Science-Fiction-Spielfilme & Zukunfts-Klassiker",
                294,
            ),
            (
                "silenthalloffame",
                "Silent Hall of Fame",
                "Kuratierte Meisterwerke der Stummfilm-Ära",
                441,
            ),
            (
                "georgesmelies",
                "Georges Méliès Collection",
                "Frühe Trickfilm- und Kinopionierwerke von Georges Méliès",
                38,
            ),
        ],
    );

    add_group(
        &mut map,
        "animationandcartoons",
        &[
            (
                "vintage_cartoons",
                "Vintage Cartoons",
                "Klassische Zeichentrick-Kurzfilme aus den 1930er–1960er Jahren",
                481,
            ),
            (
                "classic_cartoons",
                "Film Chest Vintage Cartoons",
                "Restaurierte Popeye-, Betty-Boop- und Superman-Cartoons",
                81,
            ),
            (
                "more_animation",
                "Animation Shorts",
                "Unabhängige Animations-Kurzfilme & Open Movies",
                1_182,
            ),
            (
                "brick_films",
                "Brick Films",
                "Stop-Motion-Filme aus Klemmbausteinen",
                602,
            ),
            (
                "machinima",
                "Machinima",
                "Echtzeit-3D-Kurzfilme aus Spiel-Engines",
                2_784,
            ),
        ],
    );

    add_group(
        &mut map,
        "television",
        &[
            (
                "classic_tv",
                "Classic TV",
                "Historische Fernsehserien wie Bonanza, Dragnet & The Lone Ranger",
                4_200,
            ),
            (
                "television_commercials",
                "Television Commercials",
                "Retro-Werbespots aus fünf Jahrzehnten Fernsehgeschichte",
                3_400,
            ),
        ],
    );

    add_group(
        &mut map,
        "artsandmusicvideos",
        &[(
            "concertfilms",
            "Concert Films",
            "Historische Konzerte, Musikfilme & Bühnenmitschnitte",
            310,
        )],
    );

    map
}

#[derive(Deserialize)]
struct FolderSearchEnvelope {
    response: FolderSearchBody,
}

#[derive(Deserialize)]
struct FolderSearchBody {
    #[serde(default, rename = "numFound")]
    num_found: u64,
    #[serde(default)]
    docs: Vec<FolderSearchDoc>,
}

#[derive(Deserialize)]
struct FolderSearchDoc {
    identifier: String,
    #[serde(default)]
    title: serde_json::Value,
    #[serde(default)]
    description: serde_json::Value,
    #[serde(default)]
    item_count: Option<u64>,
    #[serde(default)]
    collection: serde_json::Value,
    #[serde(default)]
    year: serde_json::Value,
    #[serde(default)]
    runtime: serde_json::Value,
    #[serde(default)]
    downloads: Option<u64>,
}

fn collection_parents(v: &serde_json::Value) -> Vec<String> {
    match v {
        serde_json::Value::String(s) => vec![s.clone()],
        serde_json::Value::Array(arr) => arr
            .iter()
            .filter_map(|el| el.as_str().map(str::to_owned))
            .collect(),
        _ => Vec::new(),
    }
}

/// Fetches direct sub-collections (folders) inside `collection_id` from `archive.org`.
pub fn fetch_folder_subfolders(collection_id: &str) -> Result<Vec<ArchiveFolder>, String> {
    let clean = sanitize_ident(collection_id);
    if clean.is_empty() {
        return Ok(Vec::new());
    }
    let q = format!("collection:({clean}) AND mediatype:(collection)");
    let url = format!(
        "https://archive.org/advancedsearch.php?q={}&fl[]=identifier&fl[]=title&fl[]=description&fl[]=item_count&fl[]=collection&sort[]=downloads+desc&rows=48&output=json",
        encode_query_component(&q)
    );
    let bytes =
        net::fetch_public_bytes(&url, 3 * 1024 * 1024, Duration::from_secs(16), "MyMediathek/0.2")?;
    let parsed: FolderSearchEnvelope = serde_json::from_slice(&bytes)
        .map_err(|e| format!("Ordnerliste ungültig: {e}"))?;

    let mut direct = Vec::new();
    let mut all = Vec::new();
    for doc in parsed.response.docs {
        if doc.identifier.trim().is_empty() || doc.identifier == clean {
            continue;
        }
        let title = collapse_whitespace(&json_text(&doc.title));
        let title = if title.is_empty() {
            doc.identifier.clone()
        } else {
            title
        };
        let description = strip_basic_html(&json_text(&doc.description));
        if is_unsuitable_archive_title(&title, &description) {
            continue;
        }
        let item_count = doc.item_count.unwrap_or(0);
        if item_count == 0 {
            continue;
        }
        let parents = collection_parents(&doc.collection);
        let is_direct = parents.first().is_some_and(|p| p.eq_ignore_ascii_case(&clean));
        let folder = ArchiveFolder {
            identifier: doc.identifier,
            title,
            description,
            item_count,
        };
        if is_direct {
            direct.push(folder.clone());
        }
        all.push(folder);
    }
    let mut chosen = if !direct.is_empty() { direct } else { all };
    chosen.truncate(32);
    Ok(chosen)
}

/// Fetches a paginated, facet-filtered list of playable MP4 movies inside `collection_id`.
pub fn fetch_folder_items(
    collection_id: &str,
    query: &FolderQuery,
    page: usize,
    rows: usize,
) -> Result<(Vec<ArchiveItem>, u64), String> {
    let lucene = query.build_lucene(collection_id);
    let sort = query.sort.api_sort();
    let page = page.max(1);
    let url = format!(
        "https://archive.org/advancedsearch.php?q={}&fl[]=identifier&fl[]=title&fl[]=description&fl[]=year&fl[]=runtime&fl[]=downloads&sort[]={}&rows={rows}&page={page}&output=json",
        encode_query_component(&lucene),
        encode_query_component(sort),
    );
    let bytes =
        net::fetch_public_bytes(&url, 4 * 1024 * 1024, Duration::from_secs(18), "MyMediathek/0.2")?;
    let parsed: FolderSearchEnvelope = serde_json::from_slice(&bytes)
        .map_err(|e| format!("Internet Archive Antwort ungültig: {e}"))?;

    let ch_idx = channel_idx_for_collection(collection_id);
    let label = CHANNELS
        .get(ch_idx)
        .map_or("Internet Archive", |c| c.name);
    let total = parsed.response.num_found;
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
            let seconds = parse_archive_length(&runtime_raw).unwrap_or(0);
            Some(ArchiveItem {
                identifier: doc.identifier,
                title,
                description,
                year,
                collection: label,
                channel_idx: ch_idx,
                seconds,
                downloads: doc.downloads.unwrap_or(0),
            })
        })
        .collect();
    Ok((items, total))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn explorer_starts_at_root_and_tracks_breadcrumbs() {
        let mut ex = ArchiveExplorerState::default();
        assert!(ex.is_root());
        assert_eq!(ex.current_id(), ROOT_COLLECTION);
        assert!(ex.listings[ROOT_COLLECTION].subfolders.len() >= 12);

        ex.enter_subfolder("moviesandfilms".into(), "Movies".into());
        ex.enter_subfolder("feature_films".into(), "Feature Films".into());
        ex.enter_subfolder("Film_Noir".into(), "Film Noir".into());
        assert_eq!(ex.path.len(), 4);
        assert_eq!(ex.current_id(), "Film_Noir");

        ex.navigate_breadcrumb(1);
        assert_eq!(ex.current_id(), "moviesandfilms");
        ex.navigate_up();
        assert!(ex.is_root());
    }

    #[test]
    fn open_folder_with_ancestors_builds_canonical_path() {
        let mut ex = ArchiveExplorerState::default();
        ex.open_folder_with_ancestors("SciFi_Horror", "Sci-Fi / Horror");
        let ids: Vec<&str> = ex.path.iter().map(|(id, _)| id.as_str()).collect();
        assert_eq!(ids, vec!["movies", "moviesandfilms", "feature_films", "SciFi_Horror"]);
    }

    #[test]
    fn folder_query_builds_valid_archive_lucene_with_all_facets() {
        let q = FolderQuery {
            text: "Metropolis".into(),
            decade: ArchiveDecade::Pre1950,
            year_from: "1920".into(),
            year_to: "1935".into(),
            language: ArchiveLanguage::German,
            subject: "science fiction".into(),
            sort: ArchiveFolderSort::Oldest,
        };
        let lucene = q.build_lucene("silent_films");
        assert!(lucene.contains("collection:(silent_films)"));
        assert!(lucene.contains("NOT access-restricted-item:(true)"));
        assert!(lucene.contains("language:(German OR ger OR deu)"));
        assert!(lucene.contains("subject:(\"science fiction\")"));
        assert!(lucene.contains("year:[1920 TO 1935]"));
        assert!(lucene.contains("(Metropolis)"));
        assert_eq!(q.sort.api_sort(), "year asc");
    }
}
