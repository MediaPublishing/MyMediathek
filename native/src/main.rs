mod art;
mod catalog;
mod demo;
mod downloads;
mod home;
mod integrations;
mod mcp;
mod net;
#[cfg(target_os = "macos")]
mod player;
mod preview;
mod query;
mod report;
mod search;
mod shot;
mod ui;
mod updater;

use catalog::{CatalogData, Film, Filter, ImportBundle, LoadOutcome, Profile};
use downloads::{DownloadItem, DownloadState};
use egui::{Color32, Context, Frame, Margin, ScrollArea, Stroke, Ui, Vec2};
use query::{SearchOutput, SearchParams, SearchScope, Sort};
use shot::ShotConfig;
use std::{
    collections::HashSet,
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
    Saved,
    History,
    Follows,
    Downloads,
    Settings,
}

impl Page {
    pub fn label(self) -> &'static str {
        match self {
            Self::Discover => "Entdecken",
            Self::Library => "Alle Sendungen",
            Self::Saved => "Merkliste",
            Self::History => "Verlauf",
            Self::Follows => "Abos",
            Self::Downloads => "Downloads",
            Self::Settings => "Einstellungen",
        }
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
}

pub struct App {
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
    pub previews: preview::Previews,
    #[cfg(target_os = "macos")]
    playing: Option<Film>,
    #[cfg(target_os = "macos")]
    player_open: bool,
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
            page: Page::Discover,
            #[cfg(target_os = "macos")]
            playing: None,
            #[cfg(target_os = "macos")]
            player_open: false,
            films: demo_catalog.films,
            unfinished: demo_catalog.unfinished,
            demo: true,
            filter,
            results: Vec::new(),
            archived_saved: Vec::new(),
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
        };

        if let Some(cfg) = &shot {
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
        } else {
            self.detected_country.as_deref()
        }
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

    pub fn refresh_geo_filter(&mut self) {
        let country = self.active_country().map(str::to_owned);
        self.highlights = home::pick_highlights(&self.films, country.as_deref());
        self.hero_index = 0;
        self.modified = true;
    }

    pub fn load_catalog(&mut self, ctx: &Context, path: Option<PathBuf>) {
        if self.busy || self.shot.is_some() {
            return;
        }
        self.busy = true;
        self.status = "Filmliste wird geladen …".into();
        let tx = self.tx.clone();
        let ctx = ctx.clone();
        let storage = self.storage.clone();
        let started: HashSet<String> = self.profile.playback_positions.keys().cloned().collect();
        let country = self.active_country().map(str::to_owned);
        thread::spawn(move || {
            let result = match path {
                Some(path) => catalog::load(&path),
                None => catalog::refresh(&storage),
            };
            let _ =
                tx.send(Event::Catalog(result.map(|films| {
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
                            self.hero_index = 0;
                            self.results.clear();
                            self.modified = true;
                            self.search_at = None;
                            self.status =
                                format!("{} Sendungen geladen", group_digits(self.films.len()));
                            self.restore_bookmarks(ctx);
                            self.queue_subscriptions(ctx);
                        }
                        Err(e) => self.status = e,
                    }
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
                    if let Some(item) = self.downloads.iter_mut().find(|d| d.id == id) {
                        match result {
                            Ok(final_path) => {
                                item.file = final_path;
                                item.state = DownloadState::Completed;
                                self.profile.recorded.insert(item.film_url.clone());
                            }
                            Err(e) if e == "Abgebrochen" => {
                                item.state = DownloadState::Cancelled;
                            }
                            Err(e) => {
                                item.state = DownloadState::Failed(e);
                            }
                        }
                    }
                    self.save();
                    self.start_downloads(ctx);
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
            self.page = page;
            self.modified = true;
            self.search_at = None;
        }
    }

    pub fn hide_film(&mut self, film: &Film) {
        self.profile.hidden.insert(film.url.clone());
        let films = Arc::clone(&self.films);
        self.results.retain(|&i| films[i].url != film.url);
        self.highlights.retain(|&i| films[i].url != film.url);
        self.undo_hide = Some((film.url.clone(), film.title.clone(), Instant::now()));
        self.save();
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
        if let Some(&seconds) = self.profile.playback_positions.get(&film.url) {
            return (seconds > 0. && film.seconds > 0)
                .then(|| (seconds / f64::from(film.seconds)).clamp(0., 0.99) as f32);
        }
        self.profile.seen.contains(&film.url).then_some(1.)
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
                self.hide_film(&film);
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
        let url = film.quality(self.profile.quality);
        if !catalog::is_web(url) {
            self.status = "Beispielsendung · Für die Wiedergabe eine Filmliste laden.".into();
            return;
        }
        #[cfg(target_os = "macos")]
        {
            self.playing = Some(film.clone());
        }
        #[cfg(not(target_os = "macos"))]
        self.play_external(film, url);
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
            self.unfinished.retain(|entry| entry.url != film.url);
            if seconds == 0. {
                self.profile.playback_positions.remove(&film.url);
            } else {
                self.unfinished.insert(0, film.clone());
                self.profile
                    .playback_positions
                    .insert(film.url.clone(), seconds);
            }
            self.save();
        }
    }

    #[cfg(target_os = "macos")]
    fn show_player(&mut self, ui: &mut Ui, p: &Palette, frame: &eframe::Frame, film: &Film) {
        let ctx = ui.ctx().clone();
        if !self.player_open {
            let resume = self
                .profile
                .playback_positions
                .get(&film.url)
                .copied()
                .unwrap_or(0.);
            let subtitles = if catalog::is_web(&film.subtitle) {
                film.subtitle.as_str()
            } else {
                ""
            };
            if !player::open(frame, film.quality(self.profile.quality), resume, subtitles) {
                self.status = "Der Player konnte nicht geöffnet werden.".into();
                self.playing = None;
                ctx.request_repaint();
                return;
            }
            self.player_open = true;
            self.profile.seen.insert(film.url.clone());
            self.modified = true;
            self.save();
        }

        let mut back =
            ctx.input_mut(|input| input.consume_key(egui::Modifiers::NONE, egui::Key::Escape));
        let mut restart = false;
        ui.horizontal_wrapped(|ui| {
            back |= action(ui, p, "‹  Zur Sendung", false).clicked();
            restart = action(ui, p, "Von Anfang", false).clicked();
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
        ui.add_space(8.);
        if restart {
            player::restart();
        }
        if back {
            self.remember_position();
            player::close();
            self.player_open = false;
            self.playing = None;
            self.selected = Some(film.clone());
            ctx.request_repaint();
            return;
        }
        player::layout(ui.available_rect_before_wrap(), ctx.pixels_per_point());
        ctx.request_repaint_after(Duration::from_millis(250));
    }

    pub fn download(&mut self, ctx: &Context, film: &Film) {
        self.download_quality(ctx, film, self.profile.quality);
    }

    pub fn download_quality(&mut self, ctx: &Context, film: &Film, quality: usize) {
        let url = film.quality(quality);
        if !catalog::is_web(url) {
            self.status = "Für Downloads zuerst eine Filmliste laden.".into();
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
            file,
            state: DownloadState::Queued,
            url: url.to_owned(),
            film_url: film.url.clone(),
            cancel: Arc::new(AtomicBool::new(false)),
        });
        self.status = "Download hinzugefügt".into();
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
        if self.playing.is_some() {
            self.remember_position();
            player::close();
            self.playing = None;
            self.player_open = false;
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
        self.receive(ctx);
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
        let palette = Palette::resolve(ctx.theme() == egui::Theme::Light, self.profile.accent);
        self.undo_note(&ctx, &palette);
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
                ui.label(text(&self.status, 11., palette.muted));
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
                } else if self.page == Page::Downloads {
                    self.downloads_page(ui, &palette);
                } else {
                    self.toolbar(ui, &palette);
                    ui.add_space(5.);
                    self.rebuild_results(&ctx);
                    self.browse(ui, &palette);
                }
            });
    }
}

fn main() -> eframe::Result {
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
