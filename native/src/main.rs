mod archive;
mod archive_tree;
mod art;
mod catalog;
mod channels;
mod demo;
mod downloads;
mod geo;
mod home;
mod integrations;
mod mcp;
mod net;
mod news;
mod personal;
#[cfg(target_os = "macos")]
mod player;
mod preview;
mod query;
mod recommend;
mod report;
mod search;
mod shot;
mod tv_guide;
mod ui;
mod updater;
mod youtube;

use catalog::{CatalogData, Film, Filter, ImportBundle, LoadOutcome, Profile};
use downloads::{DownloadItem, DownloadState};
use egui::{Color32, Context, Frame, Margin, ScrollArea, Stroke, Ui, Vec2};
use query::{SearchOutput, SearchParams, SearchScope, Sort};
use shot::ShotConfig;
use std::{
    collections::{HashMap, HashSet},
    fs,
    path::PathBuf,
    sync::{
        atomic::{AtomicBool, Ordering},
        mpsc, Arc,
    },
    thread,
    time::{Duration, Instant},
};
use ui::{
    icons::Glyph,
    theme::{text, Palette},
    widgets::{action, glyph_button_sized, group_digits, program_metadata, program_text},
};

#[derive(PartialEq, Eq, Clone, Copy)]
pub enum Page {
    Discover,
    Library,
    TvGuide,
    Saved,
    History,
    Follows,
    Downloads,
    Personal,
    International,
    YouTube,
    Channels,
    Settings,
}

impl Page {
    pub fn label(self) -> &'static str {
        match self {
            Self::Discover => "Entdecken",
            Self::Library => "Alle Sendungen",
            Self::TvGuide => "TV-Guide",
            Self::Saved => "Merkliste",
            Self::History => "Verlauf",
            Self::Follows => "Abos",
            Self::Downloads => "Downloads",
            Self::Personal => "Eigene Filme",
            Self::International => "Internet Archive",
            Self::YouTube => "YouTube",
            Self::Channels => "Meine Kanäle",
            Self::Settings => "Einstellungen",
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum ZapContext {
    Mediathek { channel_idx: usize },
    Archive { channel_idx: usize },
}

#[derive(Clone)]
pub struct NavSnapshot {
    pub page: Page,
    pub selected: Option<Film>,
    pub tv_mode: tv_guide::GuideMode,
    pub archive_mode: archive::ArchiveMode,
    pub archive_channel: Option<usize>,
    pub archive_folder_path: Vec<(String, String)>,
    pub archive_item: Option<archive::ArchiveItem>,
}

impl NavSnapshot {
    pub fn same_location(&self, other: &Self) -> bool {
        if self.page != other.page {
            return false;
        }
        if self.selected.as_ref().map(|f| f.url.as_str())
            != other.selected.as_ref().map(|f| f.url.as_str())
        {
            return false;
        }
        if self.page == Page::TvGuide && self.tv_mode != other.tv_mode {
            return false;
        }
        if self.page == Page::International
            && (self.archive_mode != other.archive_mode
                || self.archive_channel != other.archive_channel
                || self.archive_folder_path != other.archive_folder_path
                || self.archive_item.as_ref().map(|i| i.identifier.as_str())
                    != other.archive_item.as_ref().map(|i| i.identifier.as_str()))
        {
            return false;
        }
        true
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum PickTarget {
    Catalog,
    Folder,
    Import,
}

pub enum Event {
    Picked(PickTarget, Option<String>),
    Reports(Vec<(String, Result<String, String>)>),
    Catalog(Result<CatalogData, String>),
    Results(SearchOutput),
    Restored(Vec<(String, Film)>),
    Subscriptions(Vec<Film>),
    Import(Result<(ImportBundle, String), String>),
    Bookmarks(Result<(ImportBundle, usize), String>),
    DownloadProgress(u64, u64, Option<u64>),
    DownloadDone(u64, Result<PathBuf, String>),
    ProfileSaveFailed(String),
    Country(Option<String>),
    UpdateChecked(Result<Option<updater::ReleaseInfo>, String>),
    UpdateProgress(u64, Option<u64>),
    UpdateReadyToRestart(Result<(), String>),
    ArchivedLinksBatch(Vec<(String, bool)>),
    ArchivedLinksDone,
    ArchiveChannelLoaded(usize, Result<Vec<archive::ArchiveItem>, String>),
    ArchiveSearchDone(String, Result<Vec<archive::ArchiveItem>, String>),
    ArchiveFolderSubfoldersLoaded(String, Result<Vec<archive_tree::ArchiveFolder>, String>),
    ArchiveFolderItemsLoaded {
        collection_id: String,
        query_sig: String,
        page: usize,
        result: Result<(Vec<archive::ArchiveItem>, u64), String>,
    },
    ArchiveStreamResolved {
        item: archive::ArchiveItem,
        action: archive::ArchiveResolveAction,
        result: Result<archive::ResolvedArchiveStream, String>,
    },
    YoutubeLoaded {
        items: Vec<youtube::YtItem>,
        errors: Vec<String>,
    },
    YoutubeSearchDone(String, Result<Vec<youtube::YtItem>, String>),
    YoutubeResolved {
        film: Film,
        action: youtube::YtAction,
        result: Result<youtube::Resolved, String>,
    },
    ChannelBuilt(String, channels::BuiltChannel),
    ChannelSearchDone(Vec<(Film, String)>),
    ChannelLinkDone(usize, Result<Film, String>),
    ProxyTested(Result<String, String>),
    YoutubeProbe(Vec<String>),
}

pub struct App {
    personal: personal::State,
    pub page: Page,
    pub films: Arc<Vec<Film>>,
    pub unfinished: Vec<Film>,
    pub demo: bool,
    pub profile: Profile,
    pub profile_warning: Option<String>,
    pub profile_write_locked: bool,
    pub filter: Filter,
    pub results: Vec<usize>,
    pub archived_saved: Vec<Film>,
    pub archived_open: bool,
    pub archived_alive: HashMap<String, bool>,
    pub archived_checking: bool,
    archived_check_cancel: Arc<AtomicBool>,
    pub sort: Sort,
    pub channels: Vec<String>,
    pub known_urls: HashSet<String>,
    pub modified: bool,
    pub search_at: Option<Instant>,
    pub searching: bool,
    pub cancel_search: Arc<AtomicBool>,
    pub filters_open: bool,
    pub error: String,
    pub selected: Option<Film>,
    pub selected_row: Option<usize>,
    pub detail_revision: usize,
    pub source: PathBuf,
    pub storage: PathBuf,
    pub import_dir: String,
    pub catalog_path: String,
    pub status: String,
    pub busy: bool,
    pub importing: bool,
    pub tx: mpsc::Sender<Event>,
    pub rx: mpsc::Receiver<Event>,
    pub downloads: Vec<DownloadItem>,
    pub downloads_ui: downloads::DownloadsUiState,
    pub download_toast: Option<(String, String, Instant)>,
    next_download_id: u64,
    pub shot: Option<ShotConfig>,
    pub frames: usize,
    pub list: bool,
    pub next_revision: usize,
    pub save_at: Option<Instant>,
    profile_writer: Option<(mpsc::Sender<Profile>, thread::JoinHandle<()>)>,
    pub preset_name: String,
    pub min_input: String,
    pub max_input: String,
    pub follow_input: String,
    pub topics: Vec<(String, String, usize)>,
    pub highlight: Option<usize>,
    pub suggest_closed: bool,
    pub popup_rect: Option<egui::Rect>,
    pub first_chip: Option<egui::Id>,
    pub episodes: Option<(String, Vec<usize>)>,
    hide_seen_episodes: bool,
    pub highlights: Vec<usize>,
    pub hero_index: usize,
    pub hero_since: f64,
    pub tab_drag: Option<usize>,
    pub picking: bool,
    pub undo_hide: Option<(String, String, Instant)>,
    pub report: report::Draft,
    pub reports: Vec<report::Queued>,
    pub mcp_note: Option<(integrations::Assistant, String)>,
    pub assistant_states: Option<integrations::AssistantStates>,
    pub detected_country: Option<String>,
    pub update_status: updater::UpdateStatus,
    pub update_dismissed: bool,
    show_news: bool,
    news_expanded: bool,
    catalog_due: Option<std::time::SystemTime>,
    fresh_minute: i64,
    pub previews: preview::Previews,
    pub tv_guide: tv_guide::TvGuideState,
    pub archive: archive::ArchiveState,
    pub youtube: youtube::YoutubeState,
    pub mychannels: channels::ChannelsState,
    pub saved_recs_cache: Option<(u64, std::rc::Rc<recommend::Recs>)>,
    pub proxy_testing: bool,
    pub proxy_note: Option<String>,
    pub proxy_show: bool,
    pub nav_drag: Option<String>,
    pub nav_header_rects: Vec<(String, egui::Rect)>,
    pub nav_history: Vec<NavSnapshot>,
    pub nav_cursor: usize,
    nav_restoring: bool,
    last_ctx: Option<Context>,
    #[cfg(target_os = "macos")]
    playing: Option<Film>,
    #[cfg(target_os = "macos")]
    player_open: bool,
    #[cfg(target_os = "macos")]
    inline_playing_url: Option<String>,
    #[cfg(target_os = "macos")]
    inline_player_used: bool,
    #[cfg(target_os = "macos")]
    inline_paused: bool,
    #[cfg(target_os = "macos")]
    play_start_override: Option<f64>,
    #[cfg(target_os = "macos")]
    zap_context: Option<ZapContext>,
    #[cfg(target_os = "macos")]
    autoplay_next: Option<(String, Option<query::AutoplayCandidate>)>,
    #[cfg(target_os = "macos")]
    autoplay_deadline: Option<Instant>,
    #[cfg(target_os = "macos")]
    autoplay_canceled_for: Option<String>,
}

impl App {
    fn new(cc: &eframe::CreationContext<'_>, shot: Option<ShotConfig>) -> Self {
        let ctx = &cc.egui_ctx;
        art::load_heading_font(ctx);
        let source = catalog::home().join(".mediathek3");
        let storage = if shot.is_some() {
            PathBuf::new()
        } else {
            catalog::storage_dir()
        };

        let existing_profile = shot.is_none() && storage.join("profile.json").is_file();
        let mut profile_warning = None;
        let mut profile_write_locked = false;
        let mut profile = if shot.is_none() {
            fs::create_dir_all(&storage).ok();
            match catalog::load_profile_safe(&storage) {
                LoadOutcome::Fresh => Profile::default(),
                LoadOutcome::Loaded(p) => p,
                LoadOutcome::RecoveredFromBackup(p, msg) => {
                    profile_warning = Some(msg);
                    p
                }
                LoadOutcome::Corrupted {
                    quarantine_path,
                    error,
                } => {
                    profile_write_locked = true;
                    profile_warning = Some(format!(
                        "Die Profildatei konnte nicht gelesen werden ({error}). Eine Sicherungskopie liegt unter {}. Um nichts zu überschreiben, ist das automatische Speichern vorübergehend pausiert.",
                        quarantine_path.display()
                    ));
                    Profile::default()
                }
            }
        } else {
            Profile::default()
        };

        let appearance = shot
            .as_ref()
            .map_or(profile.appearance, ShotConfig::appearance);
        Palette::apply(ctx, appearance, profile.accent);
        #[cfg(target_os = "macos")]
        player::appearance(cc, appearance as i32);

        let (tx, rx) = mpsc::channel();
        if shot.is_some() {
            profile
                .playback_positions
                .extend([("demo:1".into(), 1080.), ("demo:2".into(), 3180.)]);
        }
        let started: HashSet<String> = profile.playback_positions.keys().cloned().collect();
        let initial_country = (profile.hide_unplayable_geo
            && !profile.region_override.is_empty()
            && profile.region_override != "ALL")
            .then_some(profile.region_override.as_str());
        let mut demo_catalog = CatalogData::build(demo::films(), &started, initial_country);
        if let Some(cfg) = &shot {
            cfg.apply_demo_overrides(&mut demo_catalog.films);
        }

        let previews = preview::Previews::new(shot.is_none(), &storage);
        let mut filter = profile.current.clone();
        filter.normalize();

        let mut app = Self {
            personal: personal::State::default(),
            page: Page::Discover,
            youtube: youtube::YoutubeState::default(),
            mychannels: channels::ChannelsState::default(),
            saved_recs_cache: None,
            proxy_testing: false,
            proxy_note: None,
            proxy_show: false,
            nav_drag: None,
            nav_header_rects: Vec::new(),
            #[cfg(target_os = "macos")]
            playing: None,
            #[cfg(target_os = "macos")]
            player_open: false,
            #[cfg(target_os = "macos")]
            inline_playing_url: None,
            #[cfg(target_os = "macos")]
            inline_player_used: false,
            #[cfg(target_os = "macos")]
            inline_paused: false,
            #[cfg(target_os = "macos")]
            play_start_override: None,
            #[cfg(target_os = "macos")]
            zap_context: None,
            #[cfg(target_os = "macos")]
            autoplay_next: None,
            #[cfg(target_os = "macos")]
            autoplay_deadline: None,
            #[cfg(target_os = "macos")]
            autoplay_canceled_for: None,
            films: demo_catalog.films,
            unfinished: demo_catalog.unfinished,
            demo: true,
            filter,
            results: Vec::new(),
            archived_saved: Vec::new(),
            archived_open: false,
            archived_alive: HashMap::new(),
            archived_checking: false,
            archived_check_cancel: Arc::new(AtomicBool::new(false)),
            sort: Sort::Recent,
            channels: demo_catalog.channels,
            known_urls: demo_catalog.known_urls,
            modified: true,
            search_at: None,
            searching: false,
            cancel_search: Arc::new(AtomicBool::new(false)),
            filters_open: false,
            error: String::new(),
            selected: None,
            selected_row: None,
            detail_revision: 0,
            import_dir: source.display().to_string(),
            catalog_path: profile.catalog_path.clone(),
            source,
            storage,
            profile,
            profile_warning,
            profile_write_locked,
            status: String::new(),
            busy: false,
            importing: false,
            tx,
            rx,
            downloads: Vec::new(),
            downloads_ui: downloads::DownloadsUiState::default(),
            download_toast: None,
            next_download_id: 1,
            previews,
            shot: shot.clone(),
            frames: 0,
            list: false,
            next_revision: 0,
            save_at: None,
            profile_writer: None,
            preset_name: String::new(),
            min_input: String::new(),
            max_input: String::new(),
            follow_input: String::new(),
            topics: demo_catalog.topics,
            highlight: None,
            suggest_closed: false,
            popup_rect: None,
            first_chip: None,
            episodes: None,
            hide_seen_episodes: false,
            highlights: demo_catalog.highlights,
            hero_index: 0,
            hero_since: 0.,
            tab_drag: None,
            picking: false,
            undo_hide: None,
            report: report::Draft {
                technical: true,
                ..Default::default()
            },
            reports: Vec::new(),
            mcp_note: None,
            assistant_states: None,
            detected_country: None,
            update_status: updater::UpdateStatus::Idle,
            update_dismissed: false,
            show_news: false,
            news_expanded: false,
            catalog_due: None,
            fresh_minute: home::now_unix() / 60,
            tv_guide: tv_guide::TvGuideState::default(),
            archive: archive::ArchiveState::default(),
            nav_history: Vec::new(),
            nav_cursor: 0,
            nav_restoring: false,
            last_ctx: Some(ctx.clone()),
        };

        for saved_dl in &app.profile.downloads_history {
            let id = app.next_download_id;
            app.next_download_id += 1;
            app.downloads.push(DownloadItem::from_saved(id, saved_dl));
        }
        if !app.profile.favorites.is_empty() && !app.filter.channels.is_empty() {
            app.tv_guide.favorites_only = true;
        }
        app.refresh_highlights();

        if let Some(cfg) = &shot {
            app.show_news = std::env::var_os("MYMEDIATHEK_SHOT_NEWS").is_some() && !cfg.settings;
            app.news_expanded = std::env::var_os("MYMEDIATHEK_SHOT_NEWS").is_some() && cfg.settings;
            if std::env::var_os("MYMEDIATHEK_SHOT_PERSONAL").is_some() {app.page = Page::Personal;}
            if std::env::var_os("MYMEDIATHEK_SHOT_DOWNLOADS").is_some() {
                app.page = Page::Downloads;
                app.downloads = vec![
                    DownloadItem {
                        id: 101,
                        title: "Die Stille am See".into(),
                        channel: "ARD".into(),
                        topic: "Krimi".into(),
                        date: "30.11.2026".into(),
                        seconds: 89 * 60,
                        description: "Ein vermisster Zeuge führt die Ermittlerin in ihr Heimatdorf zurück.".into(),
                        website: String::new(),
                        file: PathBuf::from("/tmp/Die_Stille_am_See.mp4"),
                        file_exists: false,
                        size_bytes: 0,
                        added_unix: 1_764_530_000,
                        state: DownloadState::Downloading {
                            downloaded: 245_000_000,
                            total: Some(580_000_000),
                        },
                        url: String::new(),
                        film_url: "demo:2".into(),
                        cancel: Arc::new(AtomicBool::new(false)),
                    },
                    DownloadItem {
                        id: 102,
                        title: "His Girl Friday".into(),
                        channel: "Internet Archive".into(),
                        topic: "Classic Cinema".into(),
                        date: "1940".into(),
                        seconds: 92 * 60,
                        description: "Howard Hawks' rasanter Screwball-Klassiker mit Cary Grant und Rosalind Russell in einer Zeitungsredaktion.".into(),
                        website: "https://archive.org/details/his_girl_friday".into(),
                        file: PathBuf::from("/tmp/His Girl Friday.mp4"),
                        file_exists: false,
                        size_bytes: 642_000_000,
                        added_unix: 1_764_520_000,
                        state: DownloadState::Completed,
                        url: String::new(),
                        film_url: "ia:his_girl_friday".into(),
                        cancel: Arc::new(AtomicBool::new(false)),
                    },
                ];
            }
            if cfg.tv_guide {
                app.page = Page::TvGuide;
                app.tv_guide.mode = tv_guide::GuideMode::Schedule;
            }
            if cfg.zap {
                app.page = Page::TvGuide;
                app.tv_guide.mode = tv_guide::GuideMode::Zap;
            }
            if cfg.international {
                app.page = Page::International;
                app.archive.mode = match std::env::var("MYMEDIATHEK_SHOT_ARCHIVE_MODE").ok().as_deref() {
                    Some("all") => archive::ArchiveMode::All,
                    Some("tv") => archive::ArchiveMode::TvGuide,
                    _ => archive::ArchiveMode::Discover,
                };
                if let Ok(folder_id) = std::env::var("MYMEDIATHEK_SHOT_ARCHIVE_FOLDER") {
                    app.archive.explorer.open_folder_with_ancestors(&folder_id, "");
                }
                if cfg.details {
                    app.archive.selected_item = app.archive.channel_items[9]
                        .iter()
                        .find(|it| it.identifier == "Metropolis1927EnglishVersion")
                        .cloned();
                }
            }
            if let Some(query) = &cfg.query {
                app.filter.query = query.clone();
                app.page = Page::Library;
                ctx.memory_mut(|m| m.request_focus(egui::Id::unique(search::SEARCH_ID)));
            }
            if cfg.list {
                app.list = true;
                app.page = Page::Library;
            }
            if cfg.report {
                app.report.open = true;
                app.report.title = "Vorschaubild lädt nicht".into();
                app.report.description =
                    "Bei einigen ARD-Sendungen bleibt die Kachel ohne Bild.".into();
            }
            if cfg.undo {
                app.profile.hidden.insert("demo:4".into());
                app.undo_hide = Some((
                    "demo:4".into(),
                    "Zeit der Entdeckungen".into(),
                    Instant::now(),
                ));
            }
            if cfg.settings {
                app.page = Page::Settings;
            }
            app.youtube.sample();
            app.profile.youtube_sources = youtube::starter_sources();
            if cfg.youtube {
                app.page = Page::YouTube;
            }
            if cfg.channels {
                app.channels_sample();
                app.page = Page::Channels;
            }
            if cfg.saved {
                // Bookmark the oldest issue of a few series so "Für dich" has something to show.
                let mut picks: Vec<Film> = Vec::new();
                let mut topics = HashSet::new();
                let mut films: Vec<&Film> = app.films.iter().collect();
                films.sort_by_key(|f| f.timestamp);
                for f in films {
                    if !f.topic.is_empty() && topics.insert(f.topic.to_string()) && picks.len() < 4 {
                        picks.push(f.clone());
                    }
                }
                for f in picks {
                    app.profile.saved.insert(f.url.clone(), f);
                }
                app.page = Page::Saved;
            }
            if let Some(tab) = &cfg.tab {
                app.profile.home_tab = tab.clone();
            }
            if cfg.library {
                app.page = Page::Library;
            }
            if cfg.filters {
                app.filters_open = true;
                app.filter.channels = vec!["ARTE".into()];
                app.filter.hd = true;
            }
        } else {
            app.reports = report::load_queue(&app.storage);
            if app.reports.iter().any(|q| q.state != "sent") && report::endpoint().is_some() {
                app.send_reports(ctx);
            }
            app.start_profile_writer(ctx);
            if app.profile_warning.is_none() && news::record_version(&mut app.profile.last_news_version) {
                app.show_news = existing_profile;
                app.save();
            }
            app.archive.load_cache(&app.storage);
            if app.profile.sources.archive {
                app.ensure_archive_channel_loaded(ctx, 0);
            }
            app.channels_init();
            app.youtube_init(ctx);
            if !app.profile.sources.mediathek {
                app.page = if app.profile.sources.youtube { Page::YouTube } else { Page::Channels };
            }
            let local = catalog::find_catalog(&app.profile, &app.storage);
            app.load_catalog(ctx, local);
            app.detect_country(ctx);
            if app.profile.auto_check_updates {
                app.check_updates(ctx, false);
            }
            if !app.profile.bookmarks_imported && app.source.join("bookmarks.json").is_file() {
                app.import_bookmarks(ctx);
            }
        }
        geo::configure(&app.profile.proxy_url, &app.profile.proxy_mode);
        let initial_nav = app.current_nav_snapshot();
        app.nav_history.push(initial_nav);
        app
    }

    pub fn shot_hover(&self, url: &str) -> bool {
        self.shot.as_ref().and_then(|s| s.hover_url.as_deref()) == Some(url)
    }

    pub fn save(&mut self) {
        if self.shot.is_none() && !self.profile_write_locked {
            self.profile.current = self.filter.clone();
            self.save_at = Some(Instant::now() + Duration::from_millis(350));
        }
    }

    pub fn schedule_search(&mut self) {
        self.modified = true;
        if self.demo {
            self.search_at = None;
        } else {
            self.search_at = Some(Instant::now() + Duration::from_millis(90));
        }
        self.save();
    }

    fn flush_profile(&mut self) {
        if self.save_at.take().is_none() || self.profile_write_locked {
            return;
        }
        if let Some((sender, _)) = &self.profile_writer {
            if sender.send(self.profile.clone()).is_err() {
                self.status = "Das Profil konnte nicht gespeichert werden.".into();
            }
        }
    }

    fn start_profile_writer(&mut self, ctx: &Context) {
        let (sender, receiver) = mpsc::channel::<Profile>();
        let (tx, ctx, storage) = (self.tx.clone(), ctx.clone(), self.storage.clone());
        let worker = thread::spawn(move || {
            while let Ok(mut profile) = receiver.recv() {
                while let Ok(next) = receiver.try_recv() {
                    profile = next;
                }
                if let Err(error) = catalog::save(&profile, &storage) {
                    let _ = tx.send(Event::ProfileSaveFailed(error.to_string()));
                    ctx.request_repaint();
                }
            }
        });
        self.profile_writer = Some((sender, worker));
    }

    /// Active country filter code (`None` when geoblock hiding is disabled or set to "ALL").
    pub fn active_country(&self) -> Option<&str> {
        if !self.profile.hide_unplayable_geo || self.profile.region_override == "ALL" {
            return None;
        }
        if !self.profile.region_override.is_empty() {
            Some(self.profile.region_override.as_str())
        } else if geo::active().is_some() {
            // With the app-only proxy, programmes for the proxy's country become playable.
            Some(if self.profile.proxy_country.is_empty() {
                "DE"
            } else {
                self.profile.proxy_country.as_str()
            })
        } else {
            self.detected_country.as_deref()
        }
    }

    pub fn test_proxy(&mut self, ctx: &Context) {
        let url = self.profile.proxy_url.trim().to_owned();
        if !geo::valid_proxy_url(&url) {
            self.proxy_note =
                Some("Adresse beginnt mit socks5://, http:// oder https://".into());
            return;
        }
        self.proxy_testing = true;
        self.proxy_note = None;
        let (tx, ctx) = (self.tx.clone(), ctx.clone());
        thread::spawn(move || {
            let _ = tx.send(Event::ProxyTested(geo::test_proxy(&url)));
            ctx.request_repaint();
        });
    }

    /// Copy of `film` whose addresses go through the app-only proxy, when it should.
    pub fn proxied_film(&self, film: &Film) -> Option<Film> {
        geo::active()?;
        if geo::original_url(&film.url).is_some() || !catalog::is_web(&film.url) {
            return None;
        }
        let blocked_here = film.has_geo()
            && self
                .detected_country
                .as_deref()
                .is_some_and(|country| !film.available_in(country));
        if !geo::always() && !blocked_here {
            return None;
        }
        let mut out = film.clone();
        out.url = geo::relay_url(&film.url)?;
        if catalog::is_web(&film.hd) {
            out.hd = geo::relay_url(&film.hd)?;
        }
        if catalog::is_web(&film.low) {
            out.low = geo::relay_url(&film.low)?;
        }
        Some(out)
    }

    /// Country used for informational warnings even if auto-hiding is turned off.
    pub fn effective_country_display(&self) -> Option<String> {
        if !self.profile.region_override.is_empty() && self.profile.region_override != "ALL" {
            Some(self.profile.region_override.clone())
        } else {
            self.detected_country.clone()
        }
    }

    pub fn detect_country(&mut self, ctx: &Context) {
        if self.shot.is_some() {
            return;
        }
        let tx = self.tx.clone();
        let ctx = ctx.clone();
        thread::spawn(move || {
            let country = net::detect_country();
            let _ = tx.send(Event::Country(country));
            ctx.request_repaint();
        });
    }

    pub fn check_updates(&mut self, ctx: &Context, manual: bool) {
        if self.shot.is_some()
            || matches!(
                self.update_status,
                updater::UpdateStatus::Checking
                    | updater::UpdateStatus::Downloading { .. }
                    | updater::UpdateStatus::Installing
            )
        {
            return;
        }
        if manual {
            self.update_dismissed = false;
        }
        self.update_status = updater::UpdateStatus::Checking;
        let tx = self.tx.clone();
        let ctx = ctx.clone();
        let current = env!("CARGO_PKG_VERSION").to_owned();
        thread::spawn(move || {
            let result = updater::check_latest(&current);
            let _ = tx.send(Event::UpdateChecked(result));
            ctx.request_repaint();
        });
    }

    pub fn install_update(&mut self, ctx: &Context, info: updater::ReleaseInfo) {
        if !updater::can_self_update(&info) {
            ctx.open_url(egui::OpenUrl::new_tab(info.html_url));
            return;
        }
        self.update_status = updater::UpdateStatus::Downloading {
            downloaded: 0,
            total: None,
        };
        let tx = self.tx.clone();
        let ctx = ctx.clone();
        let storage = self.storage.clone();
        thread::spawn(move || {
            let mut last = Instant::now() - Duration::from_secs(1);
            let progress_tx = tx.clone();
            let progress_ctx = ctx.clone();
            let result = updater::download_and_install(&info, &storage, |done, total| {
                if last.elapsed() >= Duration::from_millis(120) || total.is_some_and(|t| done >= t)
                {
                    last = Instant::now();
                    let _ = progress_tx.send(Event::UpdateProgress(done, total));
                    progress_ctx.request_repaint();
                }
            });
            let _ = tx.send(Event::UpdateReadyToRestart(result));
            ctx.request_repaint();
        });
    }

    pub fn valid_favorite_channels(&self) -> Vec<String> {
        let mut favs: Vec<String> = self
            .channels
            .iter()
            .filter(|ch| {
                self.profile
                    .favorites
                    .iter()
                    .any(|f| f.eq_ignore_ascii_case(ch))
            })
            .cloned()
            .collect();
        favs.sort();
        favs
    }

    pub fn refresh_highlights(&mut self) {
        let country = self.active_country().map(str::to_owned);
        self.highlights = home::pick_highlights(
            &self.films,
            country.as_deref(),
            &self.filter.channels,
            &self.profile.hidden,
        );
        self.hero_index = 0;
    }

    pub fn sync_favorites_to_filter(&mut self) {
        let valid_favs = self.valid_favorite_channels();
        let all_selected = !self.channels.is_empty() && valid_favs.len() == self.channels.len();
        if valid_favs.is_empty() || all_selected {
            self.filter.channels.clear();
            self.tv_guide.favorites_only = false;
        } else {
            self.filter.channels = valid_favs;
            self.tv_guide.favorites_only = true;
        }
        self.refresh_highlights();
        self.modified = true;
        self.save();
    }

    pub fn refresh_geo_filter(&mut self) {
        self.refresh_highlights();
        self.modified = true;
    }

    pub fn load_catalog(&mut self, ctx: &Context, path: Option<PathBuf>) {
        if self.busy || self.shot.is_some() {
            return;
        }
        let cache = self.storage.join("catalog.xz");
        // Only refresh our own cache. A manually loaded file is an explicit choice.
        self.catalog_due = match path.as_ref() {
            Some(file) if file != &cache => None,
            Some(file) => {
                let age = fs::metadata(file).and_then(|m| m.modified()).ok()
                    .and_then(|m| m.elapsed().ok()).unwrap_or(Duration::MAX);
                Some(std::time::SystemTime::now() + home::CATALOG_INTERVAL.saturating_sub(age))
            }
            None => Some(std::time::SystemTime::now() + home::CATALOG_INTERVAL),
        };
        self.busy = true;
        self.status = "Filmliste wird geladen …".into();
        let tx = self.tx.clone();
        let ctx = ctx.clone();
        let storage = self.storage.clone();
        let started: HashSet<String> = self.profile.playback_positions.keys().cloned().collect();
        let country = self.active_country().map(str::to_owned);
        let youtube_films = if self.profile.sources.youtube {
            self.youtube.films()
        } else {
            Vec::new()
        };
        thread::spawn(move || {
            let result = match path {
                Some(path) => catalog::load(&path),
                None => catalog::refresh(&storage),
            };
            let _ =
                tx.send(Event::Catalog(result.map(|mut films| {
                    films.extend(youtube_films);
                    CatalogData::build(films, &started, country.as_deref())
                })));
            ctx.request_repaint();
        });
    }

    pub fn import(&mut self, ctx: &Context) {
        if self.importing {
            return;
        }
        self.importing = true;
        let path = PathBuf::from(self.import_dir.trim());
        let tx = self.tx.clone();
        let ctx = ctx.clone();
        thread::spawn(move || {
            let result = catalog::import_from_dir(&path);
            let _ = tx.send(Event::Import(result));
            ctx.request_repaint();
        });
    }

    pub fn import_bookmarks(&mut self, ctx: &Context) {
        if self.importing {
            return;
        }
        self.importing = true;
        let path = PathBuf::from(self.import_dir.trim());
        let tx = self.tx.clone();
        let ctx = ctx.clone();
        thread::spawn(move || {
            let result = catalog::import_bookmarks_from_dir(&path);
            let _ = tx.send(Event::Bookmarks(result));
            ctx.request_repaint();
        });
    }

    fn receive(&mut self, ctx: &Context) {
        while let Ok(event) = self.rx.try_recv() {
            match event {
                Event::Reports(results) => self.reports_delivered(results),
                Event::Picked(target, path) => {
                    self.picking = false;
                    if let Some(path) = path {
                        let path = if target == PickTarget::Catalog {
                            path
                        } else {
                            path.trim_end_matches('/').to_owned()
                        };
                        match target {
                            PickTarget::Catalog => {
                                self.catalog_path = path.clone();
                                self.profile.catalog_path = path.clone();
                                self.save();
                                self.load_catalog(ctx, Some(PathBuf::from(path)));
                            }
                            PickTarget::Folder => {
                                self.profile.folder = path;
                                self.save();
                            }
                            PickTarget::Import => self.import_dir = path,
                        }
                    }
                }
                Event::Catalog(result) => {
                    self.busy = false;
                    match result {
                        Ok(catalog) => {
                            let previous = (
                                std::mem::replace(&mut self.films, catalog.films),
                                std::mem::replace(&mut self.channels, catalog.channels),
                                std::mem::replace(&mut self.known_urls, catalog.known_urls),
                                std::mem::replace(&mut self.topics, catalog.topics),
                                std::mem::replace(&mut self.highlights, catalog.highlights),
                            );
                            thread::spawn(move || drop(previous));
                            self.unfinished.retain(|film| {
                                self.profile.playback_positions.contains_key(&film.url)
                            });
                            for film in catalog.unfinished {
                                if self.profile.playback_positions.contains_key(&film.url)
                                    && !self.unfinished.iter().any(|entry| entry.url == film.url)
                                {
                                    self.unfinished.push(film);
                                }
                            }
                            self.demo = false;
                            self.episodes = None;
                            #[cfg(target_os = "macos")]
                            { self.autoplay_next = None; }
                            self.refresh_highlights();
                            self.results.clear();
                            self.modified = true;
                            self.search_at = None;
                            self.status =
                                format!("{} Sendungen geladen", group_digits(self.films.len()));
                            self.restore_bookmarks(ctx);
                            self.queue_subscriptions(ctx);
                            if self.youtube.merge_pending {
                                self.youtube_sync_catalog(ctx);
                            }
                            if !self.demo {
                                // Rebuild own channels that are old or were made with older rules.
                                self.refresh_stale_channels(ctx);
                            }
                        }
                        Err(e) => {
                            self.status = e;
                            if let Some(due) = self.catalog_due.as_mut() {
                                *due = (*due).min(std::time::SystemTime::now() + Duration::from_secs(30 * 60));
                            }
                        }
                    }
                }
                Event::YoutubeLoaded { items, errors } => self.youtube_loaded(ctx, items, errors),
                Event::YoutubeSearchDone(query, result) => {
                    self.youtube.searching = false;
                    match result {
                        Ok(items) => {
                            self.youtube.search_error = if items.is_empty() {
                                Some(format!("Keine ganzen Filme oder Folgen zu „{query}“ gefunden."))
                            } else {
                                None
                            };
                            self.youtube.search_results = items;
                        }
                        Err(e) => self.youtube.search_error = Some(e),
                    }
                }
                Event::YoutubeResolved { film, action, result } => {
                    self.youtube_resolved(film, action, result)
                }
                Event::ChannelBuilt(name, built) => self.channel_built(name, built),
                Event::ChannelSearchDone(results) => self.channel_search_done(results),
                Event::ChannelLinkDone(idx, result) => self.channel_link_done(idx, result),
                Event::ProxyTested(result) => {
                    self.proxy_testing = false;
                    match result {
                        Ok(country) => {
                            self.proxy_note = Some(if country == "DE" {
                                "Verbunden · Ausgang in Deutschland".to_owned()
                            } else {
                                format!("Verbunden · Ausgang in {country} (nicht Deutschland)")
                            });
                            self.profile.proxy_country = country;
                            self.refresh_geo_filter();
                            self.save();
                        }
                        Err(e) => self.proxy_note = Some(e),
                    }
                }
                Event::YoutubeProbe(blocked) => {
                    self.youtube.blocked_sources = blocked.into_iter().collect();
                }
                Event::Import(result) => {
                    self.importing = false;
                    match result {
                        Ok((bundle, message)) => {
                            let has_current = bundle.current.is_some();
                            self.profile.merge_import(bundle);
                            if has_current {
                                self.filter = self.profile.current.clone();
                            }
                            self.refresh_highlights();
                            self.restore_bookmarks(ctx);
                            self.modified = true;
                            self.status = format!("Importiert · {message}");
                            self.save();
                        }
                        Err(e) => self.status = format!("Import fehlgeschlagen · {e}"),
                    }
                }
                Event::Bookmarks(result) => {
                    self.importing = false;
                    match result {
                        Ok((bundle, count)) => {
                            self.profile.merge_import(bundle);
                            self.restore_bookmarks(ctx);
                            self.modified = true;
                            self.status =
                                format!("Merkliste aktualisiert · {count} Einträge gelesen");
                            self.save();
                        }
                        Err(error) => self.status = error,
                    }
                }
                Event::ProfileSaveFailed(error) => {
                    self.status = format!("Speichern fehlgeschlagen · {error}");
                }
                Event::Country(country) => {
                    if self.detected_country != country {
                        self.detected_country = country;
                        self.refresh_geo_filter();
                    }
                }
                Event::UpdateChecked(result) => match result {
                    Ok(Some(info)) => {
                        self.update_status = updater::UpdateStatus::Available(info);
                    }
                    Ok(None) => {
                        self.update_status = updater::UpdateStatus::UpToDate;
                    }
                    Err(e) => {
                        self.update_status = updater::UpdateStatus::Error(e);
                    }
                },
                Event::UpdateProgress(downloaded, total) => {
                    self.update_status = updater::UpdateStatus::Downloading { downloaded, total };
                }
                Event::UpdateReadyToRestart(result) => match result {
                    Ok(()) => {
                        self.update_status = updater::UpdateStatus::Installing;
                        self.status =
                            "Update wird installiert – MyMediathek startet gleich neu …".into();
                        self.flush_profile();
                        ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                    }
                    Err(e) => {
                        self.update_status = updater::UpdateStatus::Error(e);
                    }
                },
                Event::Results(output) => {
                    self.searching = false;
                    if !self.modified {
                        self.results = output.results;
                        self.error = output.error;
                        self.next_revision = self.next_revision.wrapping_add(1);
                        if let Some((url, row)) = output.selected {
                            if self
                                .selected
                                .as_ref()
                                .or(self.playing_film())
                                .is_some_and(|film| film.url == url)
                            {
                                self.selected_row = Some(row);
                                self.detail_revision = self.next_revision;
                            }
                        }
                    }
                }
                Event::Restored(matches) => {
                    let mut changed = false;
                    for (hash, mut film) in matches {
                        if self.profile.old_hashes.remove(&hash) {
                            if self.profile.seen_hashes.remove(&hash) {
                                self.profile.seen.insert(film.url.clone());
                            }
                            film.prepare();
                            self.profile.saved.entry(film.url.clone()).or_insert(film);
                            changed = true;
                        }
                    }
                    if changed {
                        self.modified = true;
                        self.save();
                    }
                }
                Event::Subscriptions(films) => {
                    if self.profile.auto_record {
                        for film in films {
                            if !self.profile.recorded.contains(&film.url)
                                && !self.downloads.iter().any(|d| d.film_url == film.url)
                                && self.profile.follows.iter().any(|(channel, topic)| {
                                    film.matches_subscription(channel, topic)
                                })
                            {
                                self.download(ctx, &film);
                            }
                        }
                    }
                }
                Event::DownloadProgress(id, downloaded, total) => {
                    if let Some(item) = self.downloads.iter_mut().find(|d| d.id == id) {
                        if matches!(item.state, DownloadState::Downloading { .. }) {
                            item.state = DownloadState::Downloading { downloaded, total };
                        }
                    }
                }
                Event::DownloadDone(id, result) => {
                    let mut finished_toast = None;
                    if let Some(item) = self.downloads.iter_mut().find(|d| d.id == id) {
                        match result {
                            Ok(final_path) => {
                                item.size_bytes = fs::metadata(&final_path).map_or(0, |m| m.len());
                                item.file = final_path;
                                item.file_exists = true;
                                item.state = DownloadState::Completed;
                                self.profile.recorded.insert(item.film_url.clone());
                                finished_toast = Some(("Gespeichert".to_owned(), item.title.clone()));
                            }
                            Err(e) if e == "Abgebrochen" => {
                                item.state = DownloadState::Cancelled;
                            }
                            Err(e) => {
                                item.state = DownloadState::Failed(e);
                            }
                        }
                    }
                    if let Some((kind, title)) = finished_toast {
                        self.download_toast = Some((kind, title, Instant::now()));
                    }
                    self.sync_downloads_history();
                    self.start_downloads(ctx);
                }
                Event::ArchivedLinksBatch(batch) => {
                    for (url, alive) in batch {
                        self.archived_alive.insert(url, alive);
                    }
                }
                Event::ArchivedLinksDone => {
                    self.archived_checking = false;
                    if self.page == Page::Saved {
                        self.start_archived_check(ctx);
                    }
                }
                Event::ArchiveChannelLoaded(ch_idx, result) => {
                    if self.archive.loading_channel == Some(ch_idx) {
                        self.archive.loading_channel = None;
                    }
                    match result {
                        Ok(items) if !items.is_empty() => {
                            if let Some(slot) = self.archive.channel_items.get_mut(ch_idx) {
                                // Keep curated starter classics intact (so live playback never jumps mid-stream)
                                // and append freshly fetched archive.org entries without duplicates.
                                let mut seen: HashSet<String> =
                                    slot.iter().map(|i| i.identifier.clone()).collect();
                                for it in items {
                                    if !self.archive.unavailable.contains(&it.identifier)
                                        && seen.insert(it.identifier.clone())
                                    {
                                        slot.push(it);
                                    }
                                }
                            }
                            self.archive.fetched_channels.insert(ch_idx);
                            self.archive.failed_channels.remove(&ch_idx);
                            self.archive.save_cache(&self.storage);
                        }
                        Ok(_) => {
                            self.archive.fetched_channels.insert(ch_idx);
                            self.archive.failed_channels.remove(&ch_idx);
                        }
                        Err(e) => {
                            self.archive.failed_channels.insert(ch_idx, Instant::now());
                            if self.page == Page::International {
                                self.archive.error = Some(format!(
                                    "Internet Archive gerade langsam ({e}) — zeige zwischengespeicherte Auswahl."
                                ));
                            }
                        }
                    }
                    // Politely continue warming the remaining uncached/stale categories in the background,
                    // prioritizing whichever category the user is currently viewing.
                    let preferred = self
                        .archive
                        .browse_channel
                        .filter(|c| !self.archive.fetched_channels.contains(c))
                        .unwrap_or((ch_idx + 1) % archive::CHANNELS.len());
                    self.ensure_archive_channel_loaded(ctx, preferred);
                }
                Event::ArchiveSearchDone(query, result) => {
                    if self.archive.search_active_query == query {
                        self.archive.searching = false;
                        match result {
                            Ok(mut items) => {
                                items.retain(|it| !self.archive.unavailable.contains(&it.identifier));
                                self.archive.search_results = items;
                                self.archive.error = None;
                            }
                            Err(e) => {
                                self.archive.search_results.clear();
                                self.archive.error = Some(e);
                            }
                        }
                    }
                }
                Event::ArchiveFolderSubfoldersLoaded(col_id, result) => {
                    if self.archive.explorer.loading_subfolders.as_deref() == Some(col_id.as_str()) {
                        self.archive.explorer.loading_subfolders = None;
                    }
                    match result {
                        Ok(subs) => {
                            let entry = self
                                .archive
                                .explorer
                                .listings
                                .entry(col_id.clone())
                                .or_default();
                            entry.subfolders_loaded = true;
                            let mut seen: HashSet<String> = entry
                                .subfolders
                                .iter()
                                .map(|f| f.identifier.clone())
                                .collect();
                            for sub in subs {
                                if seen.insert(sub.identifier.clone()) {
                                    entry.subfolders.push(sub);
                                } else if let Some(existing) = entry
                                    .subfolders
                                    .iter_mut()
                                    .find(|f| f.identifier == sub.identifier)
                                {
                                    if sub.item_count > 0 {
                                        existing.item_count = sub.item_count;
                                    }
                                    if existing.description.is_empty() && !sub.description.is_empty()
                                    {
                                        existing.description = sub.description;
                                    }
                                }
                            }
                            self.archive.explorer.failed_subfolders.remove(&col_id);
                        }
                        Err(_) => {
                            self.archive
                                .explorer
                                .failed_subfolders
                                .insert(col_id, Instant::now());
                        }
                    }
                }
                Event::ArchiveFolderItemsLoaded {
                    collection_id,
                    query_sig,
                    page,
                    result,
                } => {
                    if self
                        .archive
                        .explorer
                        .loading_items
                        .as_ref()
                        .is_some_and(|(id, sig, p)| id == &collection_id && sig == &query_sig && *p == page)
                    {
                        self.archive.explorer.loading_items = None;
                    }
                    match result {
                        Ok((mut items, total)) => {
                            items.retain(|it| !self.archive.unavailable.contains(&it.identifier));
                            let entry = self
                                .archive
                                .explorer
                                .listings
                                .entry(collection_id.clone())
                                .or_default();
                            if page <= 1 || entry.query_signature != query_sig {
                                entry.items = items;
                                entry.query_signature = query_sig.clone();
                                entry.page_loaded = page.max(1);
                            } else {
                                let mut seen: HashSet<String> =
                                    entry.items.iter().map(|i| i.identifier.clone()).collect();
                                for it in items {
                                    if seen.insert(it.identifier.clone()) {
                                        entry.items.push(it);
                                    }
                                }
                                entry.page_loaded = entry.page_loaded.max(page);
                            }
                            entry.total_items = total;
                            self.archive
                                .explorer
                                .failed_items
                                .remove(&(collection_id, query_sig));
                            self.archive.error = None;
                        }
                        Err(e) => {
                            self.archive
                                .explorer
                                .failed_items
                                .insert((collection_id, query_sig), Instant::now());
                            if self.page == Page::International {
                                self.archive.error = Some(e);
                            }
                        }
                    }
                }
                Event::ArchiveStreamResolved {
                    item,
                    action,
                    result,
                } => {
                    if self.archive.resolving.as_deref() == Some(item.identifier.as_str()) {
                        self.archive.resolving = None;
                    }
                    match result {
                        Ok(resolved) => {
                            self.archive
                                .resolved_cache
                                .insert(item.identifier.clone(), resolved.clone());
                            self.archive.resolve_failed.remove(&item.identifier);
                            let film = item.to_film(resolved.stream_url, resolved.duration_secs);
                            match action {
                                archive::ArchiveResolveAction::PlayFull {
                                    start_secs,
                                    zap_channel,
                                } => {
                                    let zap = zap_channel
                                        .map(|channel_idx| ZapContext::Archive { channel_idx });
                                    self.status = format!("Spiele „{}“ (archive.org)", item.title);
                                    self.play_at(&film, start_secs, zap);
                                }
                                archive::ArchiveResolveAction::PlayInline { .. } => {
                                    self.status = format!("Live: „{}“ (archive.org)", item.title);
                                }
                                archive::ArchiveResolveAction::Download => {
                                    self.download(ctx, &film);
                                }
                            }
                        }
                        Err(e) => {
                            self.archive
                                .resolve_failed
                                .insert(item.identifier.clone(), Instant::now());
                            let permanently_unavailable = e.contains("keinen direkten MP4-Stream")
                                || e.contains("403")
                                || e.contains("404");
                            if permanently_unavailable {
                                self.archive.mark_unavailable(&item.identifier, &self.storage);
                                let msg = format!(
                                    "„{}“ ist auf archive.org nicht abspielbar und wurde aus der Übersicht entfernt.",
                                    item.title
                                );
                                self.archive.error = None;
                                self.status = msg;
                            } else {
                                self.archive.error = Some(e.clone());
                                self.status = e;
                            }
                        }
                    }
                }
            }
        }
    }

    pub fn go(&mut self, page: Page) {
        self.selected = None;
        if page == Page::Settings {
            self.assistant_states = Some(integrations::AssistantStates::refresh());
        }
        if self.page != page {
            if self.page == Page::International {
                self.archive.error = None;
                if self.status.contains("archive.org") || self.status.contains("MP4-Stream") {
                    self.status.clear();
                }
            }
            self.page = page;
            self.modified = true;
            self.search_at = None;
        }
    }

    pub fn current_nav_snapshot(&self) -> NavSnapshot {
        NavSnapshot {
            page: self.page,
            selected: self.selected.clone(),
            tv_mode: self.tv_guide.mode,
            archive_mode: self.archive.mode,
            archive_channel: self.archive.browse_channel,
            archive_folder_path: self.archive.explorer.path.clone(),
            archive_item: self.archive.selected_item.clone(),
        }
    }

    pub fn can_go_back(&self) -> bool {
        self.nav_cursor > 0
    }

    pub fn can_go_forward(&self) -> bool {
        self.nav_cursor + 1 < self.nav_history.len()
    }

    pub fn nav_back(&mut self) {
        if self.nav_cursor > 0 {
            self.nav_cursor -= 1;
            let snap = self.nav_history[self.nav_cursor].clone();
            self.apply_nav_snapshot(snap);
        }
    }

    pub fn nav_forward(&mut self) {
        if self.nav_cursor + 1 < self.nav_history.len() {
            self.nav_cursor += 1;
            let snap = self.nav_history[self.nav_cursor].clone();
            self.apply_nav_snapshot(snap);
        }
    }

    fn apply_nav_snapshot(&mut self, snap: NavSnapshot) {
        self.close_playback();
        self.nav_restoring = true;
        if self.page != snap.page {
            self.page = snap.page;
            self.modified = true;
            self.search_at = None;
        }
        if snap.page == Page::Settings {
            self.assistant_states = Some(integrations::AssistantStates::refresh());
        }
        self.selected = snap.selected;
        self.selected_row = self.selected.as_ref().and_then(|sel| {
            self.results
                .iter()
                .position(|&i| self.films[i].url == sel.url)
        });
        self.tv_guide.mode = snap.tv_mode;
        self.archive.mode = snap.archive_mode;
        self.archive.browse_channel = snap.archive_channel;
        self.archive.discover_tab = snap.archive_channel.map_or(0, |i| i + 1);
        if !snap.archive_folder_path.is_empty() {
            self.archive.explorer.path = snap.archive_folder_path;
        }
        self.archive.selected_item = snap.archive_item;
    }

    pub fn record_nav_if_changed(&mut self) {
        if self.nav_restoring {
            self.nav_restoring = false;
            return;
        }
        let current = self.current_nav_snapshot();
        if self
            .nav_history
            .get(self.nav_cursor)
            .is_some_and(|prev| prev.same_location(&current))
        {
            return;
        }
        if !self.nav_history.is_empty() {
            self.nav_history.truncate(self.nav_cursor + 1);
        }
        self.nav_history.push(current);
        if self.nav_history.len() > 60 {
            self.nav_history.remove(0);
        }
        self.nav_cursor = self.nav_history.len().saturating_sub(1);
    }

    fn tracking_key(film: &Film) -> String {
        if let Some(original) = geo::original_url(&film.url) {
            return original;
        }
        if youtube::is_youtube(&film.website) {
            return film.website.clone();
        }
        if let Some(id) = film.website.strip_prefix("https://archive.org/details/") {
            let clean = id.trim_matches('/');
            if !clean.is_empty() {
                return format!("ia:{clean}");
            }
        }
        film.url.clone()
    }

    pub fn hide_film(&mut self, film: &Film) {
        let key = Self::tracking_key(film);
        self.profile.hidden.insert(key.clone());
        let films = Arc::clone(&self.films);
        self.results.retain(|&i| films[i].url != key);
        self.highlights.retain(|&i| films[i].url != key);
        self.undo_hide = Some((key, film.title.clone(), Instant::now()));
        self.save();
    }

    fn download_toast_note(&mut self, ctx: &Context, p: &Palette) {
        let Some((kind, title, since)) = self.download_toast.clone() else {
            return;
        };
        if since.elapsed().as_secs_f32() > 6. {
            self.download_toast = None;
            return;
        }
        ctx.request_repaint_after(Duration::from_millis(250));
        let screen = ctx.content_rect();
        let offset_y = if self.undo_hide.is_some() { -104. } else { -44. };
        egui::Area::new(egui::Id::unique("download_toast"))
            .order(egui::Order::Foreground)
            .anchor(egui::Align2::CENTER_BOTTOM, Vec2::new(100., offset_y))
            .show(ctx, |ui| {
                Frame::new()
                    .fill(p.panel)
                    .stroke(Stroke::new(1., p.accent))
                    .corner_radius(12)
                    .inner_margin(Margin::symmetric(16, 10))
                    .shadow(egui::Shadow {
                        offset: [0, 8],
                        blur: 24,
                        spread: 0,
                        color: Color32::from_black_alpha(90),
                    })
                    .show(ui, |ui| {
                        ui.set_max_width((screen.width() - 280.).clamp(260., 600.));
                        ui.horizontal(|ui| {
                            let mut short: String = title.chars().take(42).collect();
                            if title.chars().count() > 42 {
                                short.push('…');
                            }
                            ui.label(text(format!("{kind}: „{short}“"), 13.5, p.text));
                            ui.add_space(8.);
                            if self.page != Page::Downloads
                                && action(ui, p, "Downloads öffnen", true).clicked()
                            {
                                self.close_playback();
                                self.go(Page::Downloads);
                                self.download_toast = None;
                            }
                            if glyph_button_sized(ui, p, Glyph::Close, "Schließen", false, 28.)
                                .clicked()
                            {
                                self.download_toast = None;
                            }
                        });
                    });
            });
    }

    pub fn sync_downloads_history(&mut self) {
        self.profile.downloads_history = self
            .downloads
            .iter()
            .filter(|d| d.state == DownloadState::Completed)
            .map(DownloadItem::to_saved)
            .collect();
        self.save();
    }

    pub fn film_from_download(&self, item: &DownloadItem) -> Film {
        let mut film = Film {
            channel: Arc::from(if item.channel.is_empty() {
                "Offline"
            } else {
                item.channel.as_str()
            }),
            topic: Arc::from(item.topic.as_str()),
            title: item.title.clone(),
            date: item.date.clone(),
            seconds: item.seconds,
            description: item.description.clone(),
            url: item.file.to_string_lossy().into_owned(),
            website: item.website.clone(),
            ..Film::default()
        };
        film.prepare();
        film
    }

    fn undo_note(&mut self, ctx: &Context, p: &Palette) {
        let Some((url, title, since)) = self.undo_hide.clone() else {
            return;
        };
        if since.elapsed().as_secs_f32() > 7. {
            self.undo_hide = None;
            return;
        }
        ctx.request_repaint_after(Duration::from_millis(250));
        let screen = ctx.content_rect();
        egui::Area::new(egui::Id::unique("undo_hide"))
            .order(egui::Order::Foreground)
            .anchor(egui::Align2::CENTER_BOTTOM, Vec2::new(100., -44.))
            .show(ctx, |ui| {
                Frame::new()
                    .fill(p.panel)
                    .stroke(Stroke::new(1., p.line))
                    .corner_radius(12)
                    .inner_margin(Margin::symmetric(16, 10))
                    .shadow(egui::Shadow {
                        offset: [0, 8],
                        blur: 24,
                        spread: 0,
                        color: Color32::from_black_alpha(90),
                    })
                    .show(ui, |ui| {
                        ui.set_max_width((screen.width() - 280.).clamp(240., 560.));
                        ui.horizontal(|ui| {
                            let mut short: String = title.chars().take(48).collect();
                            if title.chars().count() > 48 {
                                short.push('…');
                            }
                            ui.label(text(format!("„{short}“ ausgeblendet"), 14., p.text));
                            ui.add_space(8.);
                            if action(ui, p, "Rückgängig", true).clicked() {
                                self.unhide(&url);
                                self.undo_hide = None;
                            }
                            if glyph_button_sized(
                                ui,
                                p,
                                Glyph::Close,
                                "Hinweis schließen",
                                false,
                                32.,
                            )
                            .clicked()
                            {
                                self.undo_hide = None;
                            }
                        });
                    });
            });
    }

    fn unhide(&mut self, url: &str) {
        self.profile.hidden.remove(url);
        self.refresh_highlights();
        self.modified = true;
        self.save();
    }

    pub fn saved(&self, f: &Film) -> bool {
        self.profile.saved.contains_key(&f.url)
    }

    pub fn bookmark(&mut self, film: &Film) {
        if self.profile.saved.remove(&film.url).is_none() {
            let mut copy = film.clone();
            copy.prepare();
            self.profile.saved.insert(film.url.clone(), copy);
        }
        self.modified = true;
        self.save();
    }

    pub fn mark(&mut self, film: &Film) {
        if !self.profile.seen.remove(&film.url) {
            self.profile.seen.insert(film.url.clone());
        }
        self.modified = true;
        self.save();
    }

    pub fn progress(&self, film: &Film) -> Option<f32> {
        let key = Self::tracking_key(film);
        if let Some(&seconds) = self.profile.playback_positions.get(&key) {
            return (seconds > 0. && film.seconds > 0)
                .then(|| (seconds / f64::from(film.seconds)).clamp(0., 0.99) as f32);
        }
        self.profile.seen.contains(&key).then_some(1.)
    }

    pub fn apply_row_action(
        &mut self,
        hide_row: Option<usize>,
        play_row: Option<usize>,
        open_row: Option<usize>,
    ) {
        if let Some(row) = hide_row {
            if let Some(&idx) = self.results.get(row) {
                let film = self.films[idx].clone();
                if self.source_page() == Page::Saved {
                    self.bookmark(&film);
                } else {
                    self.hide_film(&film);
                }
            }
        } else if let Some(row) = play_row {
            if let Some(&idx) = self.results.get(row) {
                self.open_details(row);
                let film = self.films[idx].clone();
                self.play(&film);
            }
        } else if let Some(row) = open_row {
            self.open_details(row);
        }
    }

    /// Checks archived bookmark URLs in the background (bounded worker pool, SSRF-safe HEAD/Range)
    /// so dead links can be completely hidden while reachable ones render as thumbnail cards.
    pub fn start_archived_check(&mut self, ctx: &Context) {
        if self.shot.is_some() || self.archived_checking {
            return;
        }
        // Internet Archive bookmarks ("ia:<id>") are resolved on demand and are always alive.
        let mut pending = Vec::new();
        for f in &self.archived_saved {
            if self.archived_alive.contains_key(&f.url) {
                continue;
            }
            if f.url.starts_with("ia:") {
                self.archived_alive.insert(f.url.clone(), true);
            } else {
                pending.push(f.url.clone());
            }
        }
        if pending.is_empty() {
            return;
        }
        self.archived_checking = true;
        self.archived_check_cancel.store(true, Ordering::Relaxed);
        let cancel = Arc::new(AtomicBool::new(false));
        self.archived_check_cancel = Arc::clone(&cancel);
        let tx = self.tx.clone();
        let ctx = ctx.clone();
        thread::spawn(move || {
            let queue = Arc::new(std::sync::Mutex::new(std::collections::VecDeque::from(
                pending,
            )));
            let workers = 8usize.min(queue.lock().map(|q| q.len()).unwrap_or(0));
            let mut handles = Vec::with_capacity(workers);
            for _ in 0..workers {
                let queue = Arc::clone(&queue);
                let cancel = Arc::clone(&cancel);
                let tx = tx.clone();
                let ctx = ctx.clone();
                handles.push(thread::spawn(move || {
                    let mut batch = Vec::with_capacity(8);
                    while !cancel.load(Ordering::Relaxed) {
                        let url = match queue.lock() {
                            Ok(mut q) => q.pop_front(),
                            Err(_) => None,
                        };
                        let Some(url) = url else {
                            break;
                        };
                        let alive = net::check_public_url_alive(&url, Duration::from_secs(4));
                        batch.push((url, alive));
                        if alive || batch.len() >= 8 {
                            let _ = tx.send(Event::ArchivedLinksBatch(std::mem::take(&mut batch)));
                            ctx.request_repaint();
                        }
                    }
                    if !batch.is_empty() && !cancel.load(Ordering::Relaxed) {
                        let _ = tx.send(Event::ArchivedLinksBatch(batch));
                        ctx.request_repaint();
                    }
                }));
            }
            for h in handles {
                let _ = h.join();
            }
            if !cancel.load(Ordering::Relaxed) {
                let _ = tx.send(Event::ArchivedLinksDone);
                ctx.request_repaint();
            }
        });
    }

    fn rebuild_results(&mut self, ctx: &Context) {
        if !self.modified {
            return;
        }
        if let Some(when) = self.search_at {
            let remaining = when.saturating_duration_since(Instant::now());
            if !remaining.is_zero() {
                ctx.request_repaint_after(remaining);
                return;
            }
            self.search_at = None;
        }
        if self.searching {
            self.cancel_search.store(true, Ordering::Relaxed);
            return;
        }
        self.cancel_search.store(false, Ordering::Relaxed);
        let canceled = Arc::clone(&self.cancel_search);
        self.modified = false;
        self.searching = true;

        if self.page == Page::Saved {
            let terms = self.filter.query.to_lowercase();
            let mut extra: Vec<Film> = self
                .profile
                .saved
                .values()
                .filter(|film| {
                    !self.known_urls.contains(film.url.as_str())
                        && terms
                            .split_whitespace()
                            .all(|token| film.index.contains(token))
                        && (!self.filter.unseen || !self.profile.seen.contains(&film.url))
                })
                .cloned()
                .collect();
            extra.sort_by_key(|f| std::cmp::Reverse(f.timestamp));
            self.archived_saved = extra;
            self.start_archived_check(ctx);
        } else {
            self.archived_saved.clear();
        }

        let films = Arc::clone(&self.films);
        let source_page = self.source_page();
        let scope = match source_page {
            Page::Discover => SearchScope::Discover,
            Page::Saved => SearchScope::Saved,
            Page::History => SearchScope::History,
            Page::Follows => SearchScope::Follows,
            _ => SearchScope::All,
        };
        let need_personal = self.sort == Sort::Personal;
        let saved_urls: HashSet<String> = if source_page == Page::Saved || self.filter.saved {
            self.profile.saved.keys().cloned().collect()
        } else {
            HashSet::new()
        };
        let saved_topics: HashSet<String> = if need_personal {
            self.profile
                .saved
                .values()
                .filter(|f| !f.topic.is_empty())
                .map(|f| f.topic.to_lowercase())
                .collect()
        } else {
            HashSet::new()
        };
        let seen_urls = if source_page == Page::History || self.filter.unseen || need_personal {
            self.profile.seen.clone()
        } else {
            HashSet::new()
        };
        let follows = if source_page == Page::Follows || need_personal {
            self.profile.follows.clone()
        } else {
            Vec::new()
        };
        let hidden_urls = if source_page == Page::Saved {
            HashSet::new()
        } else {
            self.profile.hidden.clone()
        };
        let blacklist_titles = if self.profile.use_blacklist {
            self.profile
                .blacklist
                .iter()
                .map(|(_, _, title)| title.clone())
                .collect()
        } else {
            Vec::new()
        };
        let current_url = self
            .selected
            .as_ref()
            .or(self.playing_film())
            .map(|film| film.url.clone());

        let params = SearchParams {
            scope,
            sort: self.sort,
            filter: self.filter.clone(),
            saved_urls,
            saved_topics,
            seen_urls,
            follows,
            favorites: self.profile.favorites.clone(),
            hidden_urls,
            blacklist_titles,
            active_country: self.active_country().map(str::to_owned),
            current_url,
        };

        if self.demo {
            let output = query::execute_search(&films, &params, None);
            self.results = output.results;
            self.error = output.error;
            self.searching = false;
            self.next_revision = self.next_revision.wrapping_add(1);
            self.selected_row = output.selected.map(|(_, row)| row);
            self.detail_revision = self.next_revision;
        } else {
            let (tx, ctx) = (self.tx.clone(), ctx.clone());
            thread::spawn(move || {
                let output = query::execute_search(&films, &params, Some(&canceled));
                let _ = tx.send(Event::Results(output));
                ctx.request_repaint();
            });
        }
    }

    fn restore_bookmarks(&self, ctx: &Context) {
        if self.demo || self.profile.old_hashes.is_empty() {
            return;
        }
        let films = Arc::clone(&self.films);
        let hashes = self.profile.old_hashes.clone();
        let (tx, ctx) = (self.tx.clone(), ctx.clone());
        thread::spawn(move || {
            let matches = catalog::match_hashed_bookmarks(&films, hashes);
            let _ = tx.send(Event::Restored(matches));
            ctx.request_repaint();
        });
    }

    pub fn play(&mut self, film: &Film) {
        if let Some(id) = film.url.strip_prefix("ia:") {
            let item = self.archive_item_from_film(id, film);
            if let Some(ctx) = self.last_ctx.clone() {
                self.play_archive_item(&ctx, item, Some(0.), None);
                return;
            }
        }
        self.play_at(film, None, None);
    }

    pub fn play_at(
        &mut self,
        film: &Film,
        start_secs: Option<f64>,
        zap_context: Option<ZapContext>,
    ) {
        if youtube::is_youtube(&film.url) {
            if let Some(playable) =
                self.youtube_playable(film, youtube::YtAction::Play { start: start_secs })
            {
                self.play_at(&playable, start_secs, zap_context);
            }
            return;
        }
        if let Some(proxied) = self.proxied_film(film) {
            self.play_at(&proxied, start_secs, zap_context);
            return;
        }
        let url = film.quality(self.profile.quality);
        let is_local_file = if let Some(rest) = url.strip_prefix("file://") {
            std::path::Path::new(rest).is_file()
        } else {
            url.starts_with('/') && std::path::Path::new(url).is_file()
        };
        if !catalog::is_web(url) && !is_local_file {
            self.status = "Beispielsendung · Für die Wiedergabe eine Filmliste laden.".into();
            return;
        }
        #[cfg(target_os = "macos")]
        {
            let track_key = Self::tracking_key(film);
            if self.player_open {
                let resume = start_secs.unwrap_or_else(|| {
                    self.profile
                        .playback_positions
                        .get(&track_key)
                        .copied()
                        .unwrap_or(0.)
                });
                let subtitles = if catalog::is_web(&film.subtitle) {
                    film.subtitle.as_str()
                } else {
                    ""
                };
                if player::switch(url, resume, subtitles) {
                    self.playing = Some(film.clone());
                    self.inline_playing_url = None;
                    self.zap_context = zap_context;
                    self.play_start_override = None;
                    self.autoplay_next = None;
                    self.autoplay_deadline = None;
                    self.autoplay_canceled_for = None;
                    if zap_context.is_none() && !is_local_file {
                        self.profile.seen.insert(track_key);
                        self.save();
                    }
                    return;
                }
            }
            self.inline_playing_url = None;
            self.play_start_override = start_secs;
            self.zap_context = zap_context;
            self.playing = Some(film.clone());
        }
        #[cfg(not(target_os = "macos"))]
        {
            let _ = (start_secs, zap_context);
            self.play_external(film, url);
        }
    }

    pub fn sync_inline_player(
        &mut self,
        frame: &eframe::Frame,
        rect: egui::Rect,
        scale: f32,
        film: &Film,
        start_secs: f64,
    ) {
        #[cfg(target_os = "macos")]
        {
            let resolved;
            let film = if youtube::is_youtube(&film.url) {
                match self.youtube_playable(film, youtube::YtAction::Inline) {
                    Some(f) => {
                        resolved = f;
                        &resolved
                    }
                    None => return,
                }
            } else {
                film
            };
            let proxied;
            let film = match self.proxied_film(film) {
                Some(f) => {
                    proxied = f;
                    &proxied
                }
                None => film,
            };
            let url = film.quality(self.profile.quality);
            if !catalog::is_web(url) {
                return;
            }
            self.inline_player_used = true;
            if self.inline_playing_url.as_deref() != Some(url) {
                let subtitles = if catalog::is_web(&film.subtitle) {
                    film.subtitle.as_str()
                } else {
                    ""
                };
                let ok = if self.player_open {
                    player::switch(url, start_secs, subtitles)
                } else {
                    player::open_inline(frame, url, start_secs, subtitles)
                };
                if ok {
                    self.player_open = true;
                    self.inline_playing_url = Some(url.to_owned());
                    self.inline_paused = false;
                } else {
                    return;
                }
            } else if self.inline_paused {
                // Only resume once when transitioning from paused -> playing (never spam 60x/sec!).
                self.inline_paused = false;
                player::set_paused(false);
            }
            player::layout(rect, scale);
        }
        #[cfg(not(target_os = "macos"))]
        {
            let _ = (frame, rect, scale, film, start_secs);
        }
    }

    pub fn layout_inline_player_if_open(&mut self, rect: egui::Rect, scale: f32) {
        #[cfg(target_os = "macos")]
        if self.inline_playing_url.is_some() && self.player_open {
            self.inline_player_used = true;
            player::layout(rect, scale);
        }
        #[cfg(not(target_os = "macos"))]
        {
            let _ = (rect, scale);
        }
    }

    pub fn pause_inline_player(&mut self) {
        #[cfg(target_os = "macos")]
        if self.inline_playing_url.is_some() && self.player_open {
            self.inline_paused = true;
            player::set_paused(true);
        }
    }

    pub fn restart_inline_player(&mut self) {
        #[cfg(target_os = "macos")]
        if self.inline_playing_url.is_some() && self.player_open {
            self.inline_paused = false;
            player::restart();
        }
    }

    pub fn close_inline_player(&mut self) {
        #[cfg(target_os = "macos")]
        if self.inline_playing_url.is_some() {
            player::close();
            self.player_open = false;
            self.inline_playing_url = None;
            self.inline_paused = false;
        }
    }

    #[cfg(not(target_os = "macos"))]
    fn play_external(&mut self, film: &Film, url: &str) {
        #[cfg(target_os = "linux")]
        let result = std::process::Command::new("xdg-open").arg(url).spawn();
        #[cfg(target_os = "windows")]
        let result = std::process::Command::new("rundll32")
            .args(["url.dll,FileProtocolHandler", url])
            .spawn();
        match result {
            Ok(_) => {
                self.profile.seen.insert(film.url.clone());
                self.modified = true;
                self.save();
                self.status = "Wiedergabe im externen Player geöffnet".into();
            }
            Err(e) => self.status = format!("Player konnte nicht geöffnet werden · {e}"),
        }
    }

    #[cfg(target_os = "macos")]
    fn remember_position(&mut self) {
        if let (Some(film), Some(seconds)) = (&self.playing, player::position()) {
            let is_local = film.url.starts_with('/') || film.url.starts_with("file://");
            if is_local {
                return;
            }
            let key = Self::tracking_key(film);
            let is_ia = key.starts_with("ia:");
            self.unfinished.retain(|entry| entry.url != key && entry.url != film.url);
            if seconds == 0. {
                self.profile.playback_positions.remove(&key);
            } else {
                if !is_ia {
                    self.unfinished.insert(0, film.clone());
                }
                self.profile.playback_positions.insert(key, seconds);
            }
            self.save();
        }
    }

    #[cfg(target_os = "macos")]
    fn tick_player(&mut self, ctx: &Context) {
        if !self.player_open {
            return;
        }
        // eframe runs logic without painting while the main window is covered or minimized.
        // AVKit still needs to finish seeks and update the floating video's loading state.
        player::update();
        let Some(film) = self.playing.as_ref() else {
            return;
        };
        ctx.request_repaint_after(Duration::from_millis(250));
        if self.page == Page::Personal { return; }
        // Compute & cache the next Autoplay candidate once per playing Mediathek episode.
        // Skip scanning the 700k-film Mediathek catalog when playing Internet Archive or 24/7 zap channels.
        if self
            .autoplay_next
            .as_ref()
            .is_none_or(|(url, _)| url != &film.url)
        {
            let channel_key = Self::tracking_key(film);
            let next = if let Some(next) = self.channel_next(&channel_key) {
                Some(query::AutoplayCandidate {
                    film: next,
                    reason: query::NextReason::Channel,
                })
            } else if self.zap_context.is_some()
                || film.channel.as_ref() == "Internet Archive"
                || film.url.contains("archive.org/")
            {
                None
            } else {
                let active_country = self.active_country();
                query::pick_next_autoplay(
                    film,
                    &self.films,
                    &self.profile.seen,
                    &self.profile.hidden,
                    active_country,
                )
            };
            self.autoplay_next = Some((film.url.clone(), next));
        }
        let next = self.autoplay_next.as_ref().and_then(|(_, item)| item.as_ref());
        if !self.profile.autoplay
            || !player::ended()
            || player::failed()
            || next.is_none()
            || self.autoplay_canceled_for.as_deref() == Some(film.url.as_str())
        {
            self.autoplay_deadline = None;
            return;
        }

        let now = Instant::now();
        let deadline = self.autoplay_deadline.get_or_insert(now + Duration::from_secs(5));
        if now >= *deadline {
            // Consume this end event even if resolving the next stream is asynchronous.
            self.autoplay_deadline = None;
            self.autoplay_canceled_for = Some(film.url.clone());
            if let Some(next) = next {
                self.switch_player_to(next.film.clone());
            }
            ctx.request_repaint();
        }
    }

    #[cfg(target_os = "macos")]
    fn switch_player_to(&mut self, next: Film) {
        if youtube::is_youtube(&next.url) || next.url.starts_with("ia:") {
            self.remember_position();
            self.play(&next);
            self.selected = Some(next);
            self.autoplay_next = None;
            self.autoplay_deadline = None;
            return;
        }
        if let Some(prev) = &self.playing {
            self.unfinished.retain(|entry| entry.url != prev.url);
            self.profile.playback_positions.remove(&prev.url);
        }
        let resume = self
            .profile
            .playback_positions
            .get(&next.url)
            .copied()
            .unwrap_or(0.);
        let subtitles = if catalog::is_web(&next.subtitle) {
            next.subtitle.as_str()
        } else {
            ""
        };
        if player::switch(next.quality(self.profile.quality), resume, subtitles) {
            self.profile.seen.insert(next.url.clone());
            self.playing = Some(next.clone());
            self.selected = Some(next);
            self.autoplay_next = None;
            self.autoplay_deadline = None;
            self.autoplay_canceled_for = None;
            self.modified = true;
            self.save();
        }
    }

    #[cfg(target_os = "macos")]
    fn show_player(&mut self, ui: &mut Ui, p: &Palette, frame: &eframe::Frame, film: &Film) {
        let ctx = ui.ctx().clone();
        if !self.player_open {
            let resume = self.play_start_override.take().unwrap_or_else(|| {
                self.profile
                    .playback_positions
                    .get(&Self::tracking_key(film))
                    .copied()
                    .unwrap_or(0.)
            });
            let subtitles = if catalog::is_web(&film.subtitle) {
                film.subtitle.as_str()
            } else {
                ""
            };
            if !player::open(frame, film.quality(self.profile.quality), resume, subtitles) {
                self.status = "Der Player konnte nicht geöffnet werden.".into();
                self.playing = None;
                self.zap_context = None;
                ctx.request_repaint();
                return;
            }
            self.player_open = true;
            self.autoplay_next = None;
            self.autoplay_deadline = None;
            self.autoplay_canceled_for = None;
            ctx.request_repaint();
            if self.page != Page::Personal && !matches!(self.zap_context, Some(ZapContext::Archive { .. })) {
                self.profile.seen.insert(Self::tracking_key(film));
                self.modified = true;
                self.save();
            }
        }

        let next_candidate = self
            .autoplay_next
            .as_ref()
            .and_then(|(_, candidate)| candidate.clone());

        let mut back =
            ctx.input_mut(|input| input.consume_key(egui::Modifiers::NONE, egui::Key::Escape));
        let mut restart = false;
        let mut play_next_now = false;
        let mut cancel_autoplay = false;
        let mut hide_unavailable = false;
        let failed = player::failed();
        let mut zap_delta: isize = ctx.input_mut(|i| {
            if self.zap_context.is_some() {
                if i.consume_key(egui::Modifiers::NONE, egui::Key::PageDown)
                    || i.consume_key(egui::Modifiers::NONE, egui::Key::ArrowDown)
                {
                    1
                } else if i.consume_key(egui::Modifiers::NONE, egui::Key::PageUp)
                    || i.consume_key(egui::Modifiers::NONE, egui::Key::ArrowUp)
                {
                    -1
                } else {
                    0
                }
            } else {
                0
            }
        });

        let is_local_playback =
            film.url.starts_with('/') || film.url.starts_with("file://");

        ui.horizontal_wrapped(|ui| {
            let back_label = match self.zap_context {
                Some(ZapContext::Mediathek { .. }) => "‹  Zum TV-Guide",
                Some(ZapContext::Archive { .. }) => "‹  Zum TV-Guide",
                None if self.page == Page::Personal => "‹  Eigene Filme",
                None if is_local_playback || self.page == Page::Downloads => "‹  Zu Downloads",
                None if self.page == Page::TvGuide => "‹  Zum TV-Guide",
                None if self.page == Page::International => "‹  Zu Internet Archive",
                None if self.page == Page::YouTube => "‹  Zu YouTube",
                None if self.page == Page::Channels => "‹  Zu Meine Kanäle",
                None => "‹  Zur Sendung",
            };
            back |= action(ui, p, back_label, false).clicked();
            if let Some(zap) = self.zap_context {
                if action(ui, p, "‹ Kanal", false)
                    .on_hover_text("Vorheriger 24/7-Kanal (Pfeil hoch)")
                    .clicked()
                {
                    zap_delta = -1;
                }
                let ch_label = match zap {
                    ZapContext::Mediathek { channel_idx } => self
                        .tv_guide
                        .virtual_channels
                        .get(channel_idx)
                        .map(|c| format!("● CH {:02} · {}", c.number, c.name))
                        .unwrap_or_else(|| "● 24/7-Kanal".into()),
                    ZapContext::Archive { channel_idx } => archive::CHANNELS
                        .get(channel_idx)
                        .map(|c| format!("● RETRO CH {:02} · {}", c.number, c.name))
                        .unwrap_or_else(|| "● Retro-TV".into()),
                };
                Frame::new()
                    .fill(p.accent_tint)
                    .stroke(Stroke::new(1., p.accent))
                    .corner_radius(8)
                    .inner_margin(Margin::symmetric(10, 5))
                    .show(ui, |ui| {
                        ui.label(text(ch_label, 12., p.accent).strong());
                    });
                if action(ui, p, "Kanal ›", false)
                    .on_hover_text("Nächster 24/7-Kanal (Pfeil runter)")
                    .clicked()
                {
                    zap_delta = 1;
                }
            }
            restart = action(ui, p, "Von vorn", false).clicked();
            if !is_local_playback
                && action(ui, p, "Herunterladen", false)
                    .on_hover_text("Dieses Video lokal speichern")
                    .clicked()
            {
                self.download(&ctx, film);
            }
            if action(ui, p, "Autoplay", self.profile.autoplay)
                .on_hover_text(
                    "Nächste Folge der Serie oder ähnliche Sendung automatisch abspielen",
                )
                .clicked()
            {
                self.profile.autoplay = !self.profile.autoplay;
                if !self.profile.autoplay {
                    self.autoplay_deadline = None;
                }
                self.save();
            }
            if let Some(next) = &next_candidate {
                if action(ui, p, "Nächste  ›", false)
                    .on_hover_text(format!("{}: {}", next.reason.label(), next.film.title))
                    .clicked()
                {
                    play_next_now = true;
                }
            }
            if failed {
                hide_unavailable = action(ui, p, "Nicht verfügbar · ausblenden", true).clicked();
            }
        });
        ui.add_space(3.);
        program_text(ui, &film.title, 24., p.text, 2, art::heading());
        ui.label(text(program_metadata(film), 13., p.muted));
        if !film.geo.is_empty() {
            if let Some(code) = self.effective_country_display() {
                if !film.available_in(&code) {
                    ui.label(text(
                        format!(
                            "Hinweis: Nur in {} freigegeben (aktueller Standort: {code}) — der Sender blockiert den Stream außerhalb dieser Region.",
                            film.geo
                        ),
                        12.,
                        p.warning,
                    ));
                }
            }
        }
        if let (Some(deadline), Some(next)) = (self.autoplay_deadline, &next_candidate) {
            let remaining = deadline.saturating_duration_since(Instant::now());
            if !remaining.is_zero() {
                let secs = remaining.as_secs_f64().ceil() as u64;
                ui.add_space(6.);
                Frame::new()
                    .fill(p.surface)
                    .stroke(Stroke::new(1., p.accent))
                    .corner_radius(10)
                    .inner_margin(Margin::symmetric(12, 8))
                    .show(ui, |ui| {
                        ui.horizontal_wrapped(|ui| {
                            ui.label(
                                text(
                                    format!(
                                        "{} in {secs} s: „{}“ ({})",
                                        next.reason.label(),
                                        next.film.title,
                                        next.film.channel
                                    ),
                                    13.,
                                    p.text,
                                )
                                .strong(),
                            );
                            if action(ui, p, "Jetzt abspielen", true).clicked() {
                                play_next_now = true;
                            }
                            if action(ui, p, "Abbrechen", false).clicked() {
                                cancel_autoplay = true;
                            }
                        });
                    });
            }
        }
        ui.add_space(8.);
        if cancel_autoplay {
            self.autoplay_deadline = None;
            self.autoplay_canceled_for = Some(film.url.clone());
        }
        if play_next_now {
            if let Some(next) = next_candidate {
                self.switch_player_to(next.film);
                ctx.request_repaint();
                return;
            }
        }
        if restart {
            self.autoplay_deadline = None;
            self.autoplay_canceled_for = None;
            player::restart();
        }
        if hide_unavailable {
            player::close();
            self.player_open = false;
            self.playing = None;
            self.autoplay_next = None;
            self.autoplay_deadline = None;
            self.selected = None;
            self.hide_film(film);
            ctx.request_repaint();
            return;
        }
        if zap_delta != 0 {
            match self.zap_context {
                Some(ZapContext::Mediathek { channel_idx }) => {
                    let total = self.tv_guide.virtual_channels.len();
                    if total > 0 {
                        let next_idx =
                            (channel_idx as isize + zap_delta).rem_euclid(total as isize) as usize;
                        self.tv_guide.active_channel = next_idx;
                        if let Some(slot) = self.tv_guide.live_program(next_idx, &self.films, false)
                        {
                            self.play_at(
                                &slot.film,
                                Some(slot.elapsed_secs as f64),
                                Some(ZapContext::Mediathek {
                                    channel_idx: next_idx,
                                }),
                            );
                            ctx.request_repaint();
                            return;
                        }
                    }
                }
                Some(ZapContext::Archive { channel_idx }) => {
                    let total = archive::CHANNELS.len();
                    if total > 0 {
                        let next_idx =
                            (channel_idx as isize + zap_delta).rem_euclid(total as isize) as usize;
                        self.archive.active_channel = next_idx;
                        if let Some(slot) = self.archive.live_slot(next_idx, false) {
                            self.play_archive_item(
                                &ctx,
                                slot.item,
                                Some(slot.elapsed_secs as f64),
                                Some(next_idx),
                            );
                            ctx.request_repaint();
                            return;
                        }
                    }
                }
                None => {}
            }
        }
        if self.zap_context.is_some() && player::ended() {
            match self.zap_context {
                Some(ZapContext::Mediathek { channel_idx }) => {
                    if let Some(slot) = self.tv_guide.live_program(channel_idx, &self.films, false)
                    {
                        let (next_film, offset) = if slot.film.url != film.url {
                            (slot.film, Some(slot.elapsed_secs as f64))
                        } else if let Some((_, upcoming)) = slot.up_next.first() {
                            (upcoming.clone(), Some(0.))
                        } else {
                            (slot.film, Some(0.))
                        };
                        self.play_at(
                            &next_film,
                            offset,
                            Some(ZapContext::Mediathek { channel_idx }),
                        );
                        ctx.request_repaint();
                        return;
                    }
                }
                Some(ZapContext::Archive { channel_idx }) => {
                    if let Some(slot) = self.archive.live_slot(channel_idx, false) {
                        let current_key = Self::tracking_key(film);
                        let (next_item, offset) = if slot.item.saved_key() != current_key {
                            (slot.item, Some(slot.elapsed_secs as f64))
                        } else if let Some((_, upcoming)) = slot.up_next.first() {
                            (upcoming.clone(), Some(0.))
                        } else {
                            (slot.item, Some(0.))
                        };
                        self.play_archive_item(&ctx, next_item, offset, Some(channel_idx));
                        ctx.request_repaint();
                        return;
                    }
                }
                None => {}
            }
        }
        if back {
            let skip_details = self.zap_context.is_some()
                || is_local_playback
                || matches!(self.page, Page::TvGuide | Page::International | Page::Downloads);
            if !matches!(self.zap_context, Some(ZapContext::Archive { .. })) {
                self.remember_position();
            }
            player::close();
            self.player_open = false;
            self.playing = None;
            self.zap_context = None;
            self.play_start_override = None;
            self.autoplay_next = None;
            self.autoplay_deadline = None;
            if !skip_details {
                self.selected = Some(film.clone());
            }
            ctx.request_repaint();
            return;
        }
        player::layout(ui.available_rect_before_wrap(), ctx.pixels_per_point());
    }

    pub fn download(&mut self, ctx: &Context, film: &Film) {
        if let Some(id) = film.url.strip_prefix("ia:") {
            let item = self.archive_item_from_film(id, film);
            self.download_archive_item(ctx, item);
            return;
        }
        self.download_quality(ctx, film, self.profile.quality);
    }

    fn archive_item_from_film(&self, id: &str, film: &Film) -> archive::ArchiveItem {
        if let Some(existing) = self
            .archive
            .channel_items
            .iter()
            .flatten()
            .find(|it| it.identifier == id)
        {
            return existing.clone();
        }
        archive::ArchiveItem {
            identifier: id.to_owned(),
            title: film.title.clone(),
            description: film.description.clone(),
            year: film.date.clone(),
            collection: "Internet Archive",
            channel_idx: 0,
            seconds: film.seconds,
            downloads: 0,
        }
    }

    pub fn download_quality(&mut self, ctx: &Context, film: &Film, quality: usize) {
        let youtube_url;
        let url = if youtube::is_youtube(&film.url) {
            let height = match quality {
                1 => 1080,
                2 => 480,
                _ => 720,
            };
            youtube_url = format!("{}#h={height}", film.url);
            youtube_url.as_str()
        } else if let Some(proxied) = self.proxied_film(film) {
            youtube_url = proxied.quality(quality).to_owned();
            youtube_url.as_str()
        } else {
            film.quality(quality)
        };
        if !catalog::is_web(url) {
            self.status = "Für Downloads zuerst eine Filmliste laden.".into();
            return;
        }
        // Prevent accidental duplicate downloads when the user clicks Download repeatedly.
        if self.downloads.iter().any(|d| {
            (d.url == url || d.film_url == film.url)
                && (d.state.is_active() || (d.state == DownloadState::Completed && d.file_exists))
        }) {
            self.status = format!("„{}“ ist bereits in den Downloads", film.title);
            self.download_toast = Some((
                "Bereits in Downloads".into(),
                film.title.clone(),
                Instant::now(),
            ));
            return;
        }
        let folder = if self.profile.folder.is_empty() {
            catalog::home().join("Downloads")
        } else {
            PathBuf::from(&self.profile.folder)
        };
        if let Err(e) = fs::create_dir_all(&folder) {
            self.status = e.to_string();
            return;
        }
        let clean_url = url.split('?').next().unwrap_or("");
        let extension = if clean_url.ends_with(".vtt") {
            "vtt"
        } else if clean_url.ends_with(".ttml") {
            "ttml"
        } else {
            "mp4"
        };
        let reserved: Vec<PathBuf> = self.downloads.iter().map(|d| d.file.clone()).collect();
        let file = downloads::unique_destination(&folder, &film.title, extension, &reserved);
        let id = self.next_download_id;
        self.next_download_id += 1;
        self.downloads.push(DownloadItem {
            id,
            title: film.title.clone(),
            channel: film.channel.to_string(),
            topic: film.topic.to_string(),
            date: film.date.clone(),
            seconds: film.seconds,
            description: film.description.clone(),
            website: film.website.clone(),
            file,
            file_exists: false,
            size_bytes: 0,
            added_unix: DownloadItem::now_unix(),
            state: DownloadState::Queued,
            url: url.to_owned(),
            film_url: film.url.clone(),
            cancel: Arc::new(AtomicBool::new(false)),
        });
        self.status = format!("Download gestartet: {}", film.title);
        self.download_toast = Some((
            "Download gestartet".into(),
            film.title.clone(),
            Instant::now(),
        ));
        self.start_downloads(ctx);
    }

    fn queue_subscriptions(&mut self, ctx: &Context) {
        if self.demo || !self.profile.auto_record || self.profile.follows.is_empty() {
            return;
        }
        let films = Arc::clone(&self.films);
        let recorded = self.profile.recorded.clone();
        let follows: Vec<(String, String)> = self
            .profile
            .follows
            .iter()
            .map(|(ch, tp)| (ch.clone(), tp.to_lowercase()))
            .collect();
        let queued: HashSet<_> = self.downloads.iter().map(|d| d.film_url.clone()).collect();
        let (tx, ctx) = (self.tx.clone(), ctx.clone());
        thread::spawn(move || {
            let now = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_secs() as i64;
            let matches: Vec<_> = films
                .iter()
                .filter(|f| {
                    f.timestamp >= now - 7 * 86_400
                        && f.timestamp <= now
                        && !f.live()
                        && !recorded.contains(&f.url)
                        && !queued.contains(&f.url)
                        && follows
                            .iter()
                            .any(|(channel, topic)| f.matches_subscription_lower(channel, topic))
                })
                .take(12)
                .cloned()
                .collect();
            let _ = tx.send(Event::Subscriptions(matches));
            ctx.request_repaint();
        });
    }

    pub fn start_downloads(&mut self, ctx: &Context) {
        let active = self
            .downloads
            .iter()
            .filter(|d| matches!(d.state, DownloadState::Downloading { .. }))
            .count();
        let slots = 2usize.saturating_sub(active);
        for item in self
            .downloads
            .iter_mut()
            .filter(|d| d.state == DownloadState::Queued)
            .take(slots)
        {
            item.state = DownloadState::Downloading {
                downloaded: 0,
                total: None,
            };
            let id = item.id;
            let url = item.url.clone();
            let file = item.file.clone();
            let cancel = Arc::clone(&item.cancel);
            let tx = self.tx.clone();
            let ctx = ctx.clone();
            thread::spawn(move || {
                let progress_tx = tx.clone();
                let progress_ctx = ctx.clone();
                let result = downloads::run_download(id, &url, &file, cancel, |done, total| {
                    let _ = progress_tx.send(Event::DownloadProgress(id, done, total));
                    progress_ctx.request_repaint();
                });
                let _ = tx.send(Event::DownloadDone(id, result));
                ctx.request_repaint();
            });
        }
    }

    pub fn playing_film(&self) -> Option<&Film> {
        #[cfg(target_os = "macos")]
        {
            self.playing.as_ref()
        }
        #[cfg(not(target_os = "macos"))]
        {
            None
        }
    }

    pub fn close_playback(&mut self) {
        #[cfg(target_os = "macos")]
        if self.playing.is_some() || self.inline_playing_url.is_some() {
            if self.playing.is_some() && !matches!(self.zap_context, Some(ZapContext::Archive { .. }))
            {
                self.remember_position();
            }
            player::close();
            self.playing = None;
            self.inline_playing_url = None;
            self.player_open = false;
            self.zap_context = None;
            self.play_start_override = None;
        }
    }

    pub fn current_row(&self) -> Option<usize> {
        let url = &self.selected.as_ref().or(self.playing_film())?.url;
        self.selected_row.filter(|&row| {
            self.detail_revision == self.next_revision
                && self
                    .results
                    .get(row)
                    .is_some_and(|&i| self.films[i].url == *url)
        })
    }

    pub fn open_details(&mut self, row: usize) {
        let Some(&idx) = self.results.get(row) else {
            return;
        };
        self.close_playback();
        self.selected = Some(self.films[idx].clone());
        self.selected_row = Some(row);
        self.detail_revision = self.next_revision;
    }
}

impl eframe::App for App {
    fn logic(&mut self, ctx: &Context, _frame: &mut eframe::Frame) {
        if ctx.input_mut(|input| input.consume_key(egui::Modifiers::COMMAND, egui::Key::Comma)) {
            self.close_playback();
            self.go(Page::Settings);
        }
        if !ctx.egui_wants_keyboard_input() && !self.report.open {
            let nav_cmd = ctx.input_mut(|input| {
                if input.consume_key(egui::Modifiers::COMMAND, egui::Key::OpenBracket)
                    || input.consume_key(egui::Modifiers::COMMAND, egui::Key::ArrowLeft)
                {
                    -1
                } else if input.consume_key(egui::Modifiers::COMMAND, egui::Key::CloseBracket)
                    || input.consume_key(egui::Modifiers::COMMAND, egui::Key::ArrowRight)
                {
                    1
                } else {
                    0
                }
            });
            if nav_cmd < 0 {
                #[cfg(target_os = "macos")]
                if self.playing.is_some() {
                    self.close_playback();
                } else {
                    self.nav_back();
                }
                #[cfg(not(target_os = "macos"))]
                self.nav_back();
            } else if nav_cmd > 0 {
                self.nav_forward();
            }
        }
        self.receive(ctx);
        self.personal_update(ctx);
        #[cfg(target_os = "macos")]
        self.tick_player(ctx);
        self.previews.receive(ctx);

        if let Some(deadline) = self.save_at {
            let remaining = deadline.saturating_duration_since(Instant::now());
            if remaining.is_zero() {
                self.flush_profile();
            } else {
                ctx.request_repaint_after(remaining);
            }
        }
        if self.shot.is_none() {
            if let Some(path) = ctx.input(|input| {
                input
                    .raw
                    .dropped_files
                    .first()
                    .map(|file| file.path().to_path_buf())
            }) {
                if path
                    .extension()
                    .and_then(|ext| ext.to_str())
                    .is_some_and(|ext| {
                        ext.eq_ignore_ascii_case("json") || ext.eq_ignore_ascii_case("xz")
                    })
                {
                    self.load_catalog(ctx, Some(path));
                }
            }
        }
        if let Some(shot_cfg) = self.shot.clone() {
            self.frames += 1;
            if self.frames == 5 && shot_cfg.details && self.results.len() > 2 {
                self.open_details(2);
            }
            if self.frames == 120 {
                let ctx = ctx.clone();
                let path = shot_cfg.path;
                ctx.clone().request_screenshot(move |shot| {
                    let pixels: Vec<u8> = shot.pixels().iter().flat_map(|p| p.to_array()).collect();
                    if let Some(folder) = path.parent().filter(|p| !p.as_os_str().is_empty()) {
                        let _ = fs::create_dir_all(folder);
                    }
                    if let Err(e) = image::save_buffer(
                        &path,
                        &pixels,
                        shot.width() as u32,
                        shot.height() as u32,
                        image::ColorType::Rgba8,
                    ) {
                        eprintln!("Screenshot: {e}");
                    }
                    ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                });
            } else {
                ctx.request_repaint_after(Duration::from_millis(12));
            }
        }
    }

    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
        self.close_playback();
        self.flush_profile();
        if let Some((sender, worker)) = self.profile_writer.take() {
            drop(sender);
            let _ = worker.join();
        }
    }

    fn ui(&mut self, ui: &mut Ui, frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        self.last_ctx = Some(ctx.clone());
        #[cfg(target_os = "macos")]
        {
            self.inline_player_used = false;
        }
        let palette = Palette::resolve(ctx.theme() == egui::Theme::Light, self.profile.accent);
        self.undo_note(&ctx, &palette);
        self.download_toast_note(&ctx, &palette);
        self.report_window(&ctx, &palette);

        let sidebar_width = if ui.available_width() < 960. {
            172.
        } else {
            200.
        };
        egui::Panel::left("nav")
            .exact_size(sidebar_width)
            .resizable(false)
            .frame(
                Frame::new()
                    .fill(palette.sidebar)
                    .inner_margin(Margin::same(16)),
            )
            .show(ui, |ui| self.sidebar(ui, &palette));

        egui::Panel::bottom("status")
            .exact_size(27.)
            .resizable(false)
            .frame(
                Frame::new()
                    .fill(palette.bg)
                    .inner_margin(Margin::symmetric(22, 4)),
            )
            .show(ui, |ui| {
                let active_dl_label: Option<String> = {
                    let active_dls: Vec<&DownloadItem> =
                        self.downloads.iter().filter(|d| d.state.is_active()).collect();
                    if active_dls.is_empty() {
                        None
                    } else if active_dls.len() == 1 {
                        Some(format!(
                            "⬇ {} — {}",
                            active_dls[0].title.chars().take(28).collect::<String>(),
                            active_dls[0].state.label()
                        ))
                    } else {
                        Some(format!("⬇ {} Downloads im Hintergrund aktiv", active_dls.len()))
                    }
                };
                let mut open_downloads = false;
                ui.horizontal(|ui| {
                    ui.label(text(&self.status, 11., palette.muted));
                    if let Some(label) = active_dl_label {
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            let link = ui.add(
                                egui::Label::new(text(label, 11., palette.accent).strong())
                                    .sense(egui::Sense::click()),
                            );
                            if link.hovered() {
                                ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
                            }
                            if link.on_hover_text("Downloads öffnen").clicked() {
                                open_downloads = true;
                            }
                        });
                    }
                });
                if open_downloads {
                    self.close_playback();
                    self.go(Page::Downloads);
                }
            });

        egui::CentralPanel::default()
            .frame(
                Frame::new()
                    .fill(palette.bg)
                    .inner_margin(Margin::symmetric(23, 15)),
            )
            .show(ui, |ui| {
                self.update_banner(ui, &palette);
                #[cfg(target_os = "macos")]
                if let Some(film) = self.playing.clone() {
                    self.rebuild_results(&ctx);
                    self.show_player(ui, &palette, frame, &film);
                    return;
                }
                if !self.profile.sources.mediathek
                    && matches!(self.page, Page::Discover | Page::Library | Page::TvGuide)
                    && self.selected.is_none()
                {
                    self.page = if self.profile.sources.youtube { Page::YouTube } else { Page::Channels };
                }
                if !self.profile.sources.youtube && self.page == Page::YouTube {
                    self.page = Page::Channels;
                }
                if !self.profile.sources.archive && self.page == Page::International {
                    self.page = Page::Channels;
                }
                if let Some(film) = self.selected.clone() {
                    self.rebuild_results(&ctx);
                    self.details(ui, &palette, &film);
                } else if self.page == Page::Settings {
                    #[cfg(target_os = "macos")]
                    let appearance = self.profile.appearance;
                    let mut area = ScrollArea::vertical();
                    if self.shot.as_ref().is_some_and(|s| s.scroll) {
                        area = area.vertical_scroll_offset(900.);
                    }
                    area.show(ui, |ui| self.settings(ui, &palette));
                    #[cfg(target_os = "macos")]
                    if appearance != self.profile.appearance {
                        player::appearance(frame, self.profile.appearance as i32);
                    }
                } else if self.page == Page::Personal {
                    self.personal_page(ui, &palette);
                } else if self.page == Page::Downloads {
                    self.downloads_page(ui, &palette);
                } else if self.page == Page::TvGuide {
                    self.tv_guide_page(ui, &palette, frame);
                } else if self.page == Page::International {
                    self.international_page(ui, &palette, frame);
                } else if self.page == Page::YouTube {
                    self.youtube_page(ui, &palette);
                } else if self.page == Page::Channels {
                    self.channels_page(ui, &palette);
                } else {
                    if self.source_page() == Page::Discover && self.shot.is_none() {
                        self.refresh_discovery(&ctx);
                    }
                    self.toolbar(ui, &palette);
                    ui.add_space(5.);
                    self.rebuild_results(&ctx);
                    self.browse(ui, &palette);
                }
            });
        #[cfg(target_os = "macos")]
        if self.inline_playing_url.is_some() && !self.inline_player_used && self.playing.is_none() {
            self.close_inline_player();
        }
        self.record_nav_if_changed();
    }
}

fn main() -> eframe::Result {
    if std::env::args_os().nth(1).as_deref() == Some(std::ffi::OsStr::new("--match-personal")) {
        let Some(path) = std::env::args_os().nth(2) else {
            eprintln!("--match-personal FREIGABELISTE.json");
            std::process::exit(2);
        };
        match personal::filmdata::reviewed(std::path::Path::new(&path)) {
            Ok(msg) => println!("{msg}"),
            Err(msg) => { eprintln!("{msg}"); std::process::exit(1); }
        }
        return Ok(());
    }
    if std::env::args_os().nth(1).as_deref() == Some(std::ffi::OsStr::new("--index-personal")) {
        let args: Vec<_> = std::env::args().skip(2).collect();
        if args.len() != 2 { eprintln!("--index-personal local|mega|drive PFAD"); std::process::exit(2); }
        match personal::index(&args[0], &args[1]) {
            Ok(n) => println!("{n} Videos erfasst."),
            Err(msg) => { eprintln!("{msg}"); std::process::exit(1); }
        }
        return Ok(());
    }
    if std::env::args_os().nth(1).as_deref() == Some(std::ffi::OsStr::new("--mcp")) {
        mcp::serve();
        return Ok(());
    }
    let mut args = std::env::args_os().skip(1);
    let shot = if args.next().as_deref() == Some(std::ffi::OsStr::new("--screenshot")) {
        let path = PathBuf::from(args.next().unwrap_or_else(|| {
            eprintln!("--screenshot benötigt eine PNG-Datei");
            std::process::exit(2)
        }));
        Some(ShotConfig::from_env(path))
    } else {
        None
    };
    let size = if shot.is_some() {
        ShotConfig::window_size()
    } else {
        [1230., 790.]
    };
    let icon = image::load_from_memory(include_bytes!("../assets/icon.png"))
        .ok()
        .map(|image| {
            let image = image.to_rgba8();
            egui::IconData {
                width: image.width(),
                height: image.height(),
                rgba: image.into_raw(),
            }
        });
    let mut viewport = egui::ViewportBuilder::default()
        .with_title("MyMediathek")
        .with_inner_size(size)
        .with_min_inner_size([680., 520.]);
    let screenshot = shot.is_some();
    if let Some(icon) = icon {
        viewport = viewport.with_icon(icon);
    }
    if screenshot {
        viewport = viewport.with_active(false);
    }
    #[cfg(target_os = "windows")]
    if screenshot {
        viewport = viewport.with_window_level(egui::WindowLevel::AlwaysOnBottom);
    }
    let options = eframe::NativeOptions {
        viewport,
        #[cfg(target_os = "macos")]
        event_loop_builder: if screenshot {
            Some(Box::new(|builder| {
                use winit::platform::macos::EventLoopBuilderExtMacOS;
                builder.with_activate_ignoring_other_apps(false);
            }))
        } else {
            None
        },
        ..Default::default()
    };
    eframe::run_native(
        "MyMediathek",
        options,
        Box::new(|cc| Ok(Box::new(App::new(cc, shot)))),
    )
}
