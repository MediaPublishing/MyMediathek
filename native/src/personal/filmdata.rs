//! Explicit matches only. Neither the private index nor paths enter a request.
use super::{key, prepare, storage, Library, Movie, Res};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{
    collections::{HashMap, HashSet},
    fs,
    path::{Path, PathBuf},
    sync::atomic::{AtomicBool, AtomicUsize, Ordering},
    time::Duration,
};

#[derive(Clone, Default, Serialize, Deserialize, Debug)]
pub(super) struct Info {
    pub id: String,
    pub title: String,
    pub year: String,
    pub plot: String,
    pub rating: Option<f32>,
    pub genres: String,
    pub cover: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ai_source: Option<String>,
}

#[derive(Default)]
pub(super) struct Progress {
    pub done: AtomicUsize,
    pub stop: AtomicBool,
}

#[derive(Clone, Default, Deserialize, Serialize)]
pub(super) struct Database(pub HashMap<String, Info>);

#[derive(Clone)]
pub(super) struct Job {
    pub title: String,
    pub year: String,
    pub keys: Vec<String>,
}

pub(super) fn root() -> PathBuf {
    storage().join("Filmdata")
}

pub(super) fn identity(m: &Movie) -> String {
    key(&format!("{}\0{}\0{}", m.path, m.id, m.bytes))
}

fn valid_id(s: &str) -> bool {
    (9..=12).contains(&s.len()) && s.starts_with("tt") && s[2..].bytes().all(|n| n.is_ascii_digit())
}

pub(super) fn poster(dir: &Path, id: &str) -> Option<PathBuf> {
    (valid_id(id)
        || id
            .strip_prefix("ai-")
            .is_some_and(|v| uuid::Uuid::parse_str(v).is_ok()))
    .then(|| dir.join(format!("{id}.jpg")))
}

pub(super) fn atomic(path: &Path, bytes: &[u8]) -> Res<()> {
    let tmp = path.with_extension(uuid::Uuid::new_v4().to_string());
    fs::write(&tmp, bytes)
        .and_then(|_| fs::rename(tmp, path))
        .map_err(|_| "Filmdaten konnten nicht gespeichert werden.".into())
}
impl Database {
    pub fn read(dir: &Path) -> Res<Self> {
        match fs::read(dir.join("matches.json")) {
            Ok(data) => serde_json::from_slice(&data)
                .map_err(|_| "Zuordnungen sind beschädigt. Die Datei bleibt unverändert.".into()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Self::default()),
            _ => Err("Kein Zugriff auf die Filmdaten.".into()),
        }
    }
    pub fn save(&self, dir: &Path) -> Res<()> {
        prepare(dir)?;
        atomic(
            &dir.join("matches.json"),
            &serde_json::to_vec(self).map_err(|_| "Ungültige Daten.")?,
        )
    }
    pub fn jobs<'a>(&self, movies: impl Iterator<Item = &'a Movie>) -> Vec<Job> {
        let mut jobs: Vec<Job> = vec![];
        for m in movies {
            if m.group != "Filme"
                || !m.episode.is_empty()
                || !matches!(m.year.parse::<u16>(), Ok(1888..=2099))
            {
                continue;
            }
            let id = identity(m);
            if self.0.contains_key(&id) {
                continue;
            }
            let title = clean(&m.title);
            if !safe_title(&title) {
                continue;
            }
            if let Some(j) = jobs
                .iter_mut()
                .find(|j| j.title.eq_ignore_ascii_case(&title) && j.year == m.year)
            {
                j.keys.push(id);
            } else {
                jobs.push(Job {
                    title,
                    year: m.year.clone(),
                    keys: vec![id],
                });
            }
        }
        jobs.sort_by_cached_key(|j| j.title.to_lowercase());
        jobs
    }
}

pub(super) fn clean(raw: &str) -> String {
    let name = raw.split(" (").next().unwrap_or(raw).trim();
    let name = name.strip_prefix("pfa-").unwrap_or(name);
    let name = name
        .split_once(' ')
        .filter(|(tag, _)| {
            tag.len() == 4 && tag.starts_with("WS") && tag[2..].bytes().all(|n| n.is_ascii_digit())
        })
        .map_or(name, |(_, v)| v);
    name.split_whitespace().collect::<Vec<_>>().join(" ")
}
pub(super) fn safe_title(t: &str) -> bool {
    !t.is_empty()
        && t.len() <= 150
        && !t.contains([
            '/', '\\', '@', '?', '#', '%', '=', '<', '>', '[', ']', '{', '}',
        ])
        && !t.chars().any(char::is_control)
        && !t.split(|c: char| !c.is_ascii_digit()).any(|s| s.len() > 6)
        && !["www.", ".mp4", ".mkv", ".avi", ".mov", "http:", "https:"]
            .iter()
            .any(|pat| t.to_lowercase().contains(pat))
}
fn normalized(t: &str) -> String {
    t.to_lowercase()
        .replace('&', "and")
        .chars()
        .filter(|c| c.is_alphanumeric())
        .collect()
}

fn request(url: &str, max: u64) -> Res<Vec<u8>> {
    use std::io::Read;
    let agent = crate::net::build_agent(Duration::from_secs(12), true);
    let response = agent
        .get(url)
        .header("User-Agent", "MyMediathek/0.4 (private library)")
        .call()
        .map_err(|_| "Filmdatenbank nicht erreichbar. Bitte später erneut versuchen.")?;
    if response.status().as_u16() == 429 {
        return Err("Anfragelimit erreicht. Bitte später fortsetzen.".into());
    }
    if !response.status().is_success() {
        return Err(format!(
            "Filmdatenbank meldet HTTP {}.",
            response.status().as_u16()
        ));
    }
    let mut bytes = vec![];
    response
        .into_body()
        .into_reader()
        .take(max + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| "Antwort unvollständig.")?;
    if bytes.len() as u64 > max {
        return Err("Antwort zu groß.".into());
    }
    Ok(bytes)
}
fn json(url: &str) -> Res<Value> {
    serde_json::from_slice(&request(url, 1_500_000)?)
        .map_err(|_| "Filmdatenbank liefert ungültige Daten.".into())
}
fn parse(v: &Value) -> Option<Info> {
    let id = v["id"].as_str()?;
    let title = v["name"].as_str()?.trim();
    if !valid_id(id) || title.is_empty() || title.len() > 350 || v["type"] != "movie" {
        return None;
    }
    let year = v["releaseInfo"]
        .as_str()
        .and_then(|y| y.get(..4))
        .and_then(|s| s.parse::<u16>().ok())
        .or_else(|| v["year"].as_u64().and_then(|n| u16::try_from(n).ok()))
        .or_else(|| v["year"].as_str()?.parse::<u16>().ok())
        .filter(|n| (1888..=2099).contains(n))?;
    let rating = v["imdbRating"]
        .as_str()
        .and_then(|n| n.parse::<f32>().ok())
        .or_else(|| v["imdbRating"].as_f64().map(|n| n as f32))
        .filter(|&n| n > 0. && n <= 10.);
    Some(Info {
        id: id.into(),
        title: title.into(),
        year: year.to_string(),
        rating,
        plot: v["description"]
            .as_str()
            .unwrap_or("")
            .chars()
            .take(1800)
            .collect(),
        genres: v["genres"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .take(3)
            .collect::<Vec<_>>()
            .join(" · ")
            .chars()
            .take(100)
            .collect(),
        cover: false,
        ai_source: None,
    })
}
fn search_url(title: &str) -> Res<String> {
    if !safe_title(title) {
        return Err("Bitte nur einen Filmtitel ohne Pfad, Link oder Dateiendung eingeben.".into());
    }
    let encoded: String = url::form_urlencoded::byte_serialize(title.as_bytes()).collect();
    Ok(format!(
        "https://v3-cinemeta.strem.io/catalog/movie/top/search={}.json",
        encoded.replace('+', "%20")
    ))
}
pub(super) fn search(title: &str, year: &str) -> Res<Vec<Info>> {
    let data = json(&search_url(title)?)?;
    let mut ids = HashSet::new();
    let mut hits: Vec<_> = data["metas"]
        .as_array()
        .ok_or("Keine Trefferliste erhalten.")?
        .iter()
        .filter_map(parse)
        .filter(|v| ids.insert(v.id.clone()))
        .collect();
    hits.sort_by_key(|v| (v.year != year, normalized(&v.title) != normalized(title)));
    Ok(hits)
}
fn exact<'a>(hits: &'a [Info], job: &Job) -> Option<&'a Info> {
    let name = normalized(&job.title);
    if name.is_empty() {
        return None;
    }
    let mut matches = hits
        .iter()
        .filter(|v| v.year == job.year && normalized(&v.title) == name);
    let first = matches.next()?;
    matches.next().is_none().then_some(first)
}

fn image(dir: &Path, id: &str) -> Res<()> {
    let path = poster(dir, id).ok_or("Ungültige Film-ID.")?;
    if path.is_file() {
        return Ok(());
    }
    let data = request(
        &format!("https://images.metahub.space/poster/small/{id}/img"),
        3_000_000,
    )?;
    save_poster(&path, data)
}
pub(super) fn save_poster(path: &Path, data: Vec<u8>) -> Res<()> {
    let mut reader = image::ImageReader::new(std::io::Cursor::new(data))
        .with_guessed_format()
        .map_err(|_| "Kein Bild.")?;
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(1800);
    limits.max_image_height = Some(2700);
    limits.max_alloc = Some(32 * 1024 * 1024);
    reader.limits(limits);
    let img = reader.decode().map_err(|_| "Poster unlesbar.")?;
    let mut jpeg = vec![];
    image::codecs::jpeg::JpegEncoder::new_with_quality(&mut jpeg, 90)
        .encode_image(&img.thumbnail(360, 540).to_rgb8())
        .map_err(|_| "Poster nicht speicherbar.")?;
    atomic(path, &jpeg)
}
// The catalog and the detail endpoint can use different regional release dates.
// The catalog year was checked before fetching the record by its unique ID.
fn verified_details(value: &Value, hit: &Info) -> Res<Info> {
    let mut info = parse(value)
        .filter(|i| i.id == hit.id)
        .ok_or("Details passen nicht zum Treffer.")?;
    info.year.clone_from(&hit.year);
    Ok(info)
}

pub(super) fn details(dir: &Path, hit: &Info) -> Res<Info> {
    if !valid_id(&hit.id) {
        return Err("Ungültige Film-ID.".into());
    }
    let v = json(&format!(
        "https://v3-cinemeta.strem.io/meta/movie/{}.json",
        hit.id
    ))?;
    let mut info = verified_details(&v["meta"], hit)?;
    prepare(dir)?;
    info.cover = image(dir, &info.id).is_ok();
    Ok(info)
}
pub(super) fn batch(dir: &Path, jobs: &[Job], progress: &Progress) -> Res<(Database, String)> {
    let mut db = Database::read(dir)?;
    let mut matched = 0;
    let mut failed = 0;
    let mut reason = String::new();
    let mut streak = 0;
    for (n, j) in jobs.iter().enumerate() {
        if progress.stop.load(Ordering::Relaxed) {
            reason = "Abgebrochen.".into();
            break;
        }
        let result = search(&j.title, &j.year)
            .and_then(|hits| exact(&hits, j).map(|hit| details(dir, hit)).transpose());
        match result {
            Ok(Some(info)) => {
                for k in &j.keys {
                    db.0.entry(k.clone()).or_insert_with(|| info.clone());
                }
                db.save(dir)?;
                matched += 1;
                streak = 0;
            }
            Ok(None) => streak = 0,
            Err(e) => {
                failed += 1;
                streak += 1;
                if streak >= 4 || e.starts_with("Anfragelimit") {
                    reason = e;
                    break;
                }
            }
        }
        progress.done.store(n + 1, Ordering::Relaxed);
        if n % 20 == 19 {
            eprintln!(
                "Filmdaten · {} geprüft, {matched} Treffer, {failed} Fehler",
                n + 1
            );
        }
        std::thread::sleep(Duration::from_millis(280));
    }
    Ok((
        db,
        format!(
            "{matched} von {} Titeln zugeordnet. {failed} Abruffehler. {reason}",
            jobs.len()
        ),
    ))
}

// A headless run also needs an explicit local allowlist of reviewed title/year pairs.
pub(crate) fn reviewed(path: &Path) -> Res<String> {
    let allow: HashSet<(String, String)> =
        serde_json::from_slice(&fs::read(path).map_err(|_| "Freigabeliste nicht lesbar.")?)
            .map_err(|_| "Ungültige Freigabeliste.")?;
    let lib = Library::read(&storage())?;
    let mut jobs =
        Database::read(&root())?.jobs(lib.sources.iter().flat_map(|(_, entries)| entries));
    jobs.retain(|j| allow.contains(&(j.title.clone(), j.year.clone())));
    eprintln!("{} freigegebene Suchanfragen", jobs.len());
    batch(&root(), &jobs, &Progress::default()).map(|(_, msg)| msg)
}

#[cfg(test)]
mod tests {
    use super::super::identify;
    use super::*;
    use serde_json::json;
    fn film(id: &str, year: &str) -> Info {
        parse(&json!({"type":"movie","id":id,"name":"Meine Reise!","releaseInfo":year,"imdbRating":"7.5","description":"Handlung","genres":["Drama"]})).unwrap()
    }

    #[test]
    fn detail_year_can_differ_but_public_id_must_match() {
        let hit = film("tt1234567", "1998");
        let v = json!({"type":"movie","id":"tt1234567","name":"Meine Reise!","releaseInfo":"1999"});
        assert_eq!(verified_details(&v, &hit).unwrap().year, "1998");
        assert!(verified_details(&v, &film("tt1234568", "1999")).is_err());
    }

    #[test]
    fn only_an_unambiguous_title_with_the_same_year_matches() {
        let job = Job {
            title: "Meine Reise".into(),
            year: "1998".into(),
            keys: vec![],
        };
        let mut hits = vec![film("tt1234567", "2020")];
        assert!(exact(&hits, &job).is_none());
        hits.push(film("tt1234568", "1998"));
        assert_eq!(exact(&hits, &job).unwrap().id, "tt1234568");
        hits.push(film("tt1234569", "1998"));
        assert!(exact(&hits, &job).is_none());
        hits[1].title = "Meine Reise II".into();
        assert_eq!(exact(&hits, &job).unwrap().id, "tt1234569");
    }

    #[test]
    fn public_request_never_uses_paths_or_year_filter() {
        assert!(search_url("/Movies/Private.mp4").is_err());
        assert!(search_url("someone@example.com").is_err());
        assert!(search_url("https://example.org").is_err());
        assert_eq!(
            search_url("A & B").unwrap(),
            "https://v3-cinemeta.strem.io/catalog/movie/top/search=A%20%26%20B.json"
        );
        assert!(poster(Path::new("/tmp"), "../../private").is_none());
        assert!(parse(
            &json!({"id":"tt1234567","type":"series","name":"Test","releaseInfo":"1997"})
        )
        .is_none());
    }

    #[test]
    fn group_duplicates_but_skip_unknown_dates_series_and_saved_matches() {
        let a = identify("/Movies/Meine.Reise.1998.mp4", String::new(), 100);
        let b = identify("/Volumes/Karte/Meine.Reise.1998.mkv", String::new(), 200);
        let c = identify("/Movies/Meine.Reise.S02E01.1998.mp4", String::new(), 300);
        let d = identify("/Movies/Meine.Reise.mp4", String::new(), 300);
        let mut data = Database::default();
        let jobs = data.jobs([&a, &b, &c, &d].into_iter());
        assert_eq!(jobs.len(), 1);
        assert_eq!(jobs[0].keys.len(), 2);
        data.0.insert(identity(&b), film("tt1234568", "1998"));
        assert_eq!(data.jobs([&a, &b].into_iter())[0].keys, vec![identity(&a)]);
    }
    #[test]
    fn offline_metadata_survives_reload_without_touching_index() {
        let root = std::env::temp_dir().join(uuid::Uuid::new_v4().to_string());
        let mut db = Database::default();
        let mut m = identify("/Movies/Meine.Reise.1998.mp4", String::new(), 100);
        let before = serde_json::to_vec(&m).unwrap();
        db.0.insert(identity(&m), film("tt1234567", "1998"));
        db.save(&root).unwrap();
        let mut restored = Database::read(&root).unwrap();
        m.info = restored.0.remove(&identity(&m));
        assert_eq!(m.info.as_ref().unwrap().rating, Some(7.5));
        assert_eq!(m.info.as_ref().unwrap().plot, "Handlung");
        assert_eq!(before, serde_json::to_vec(&m).unwrap());
        restored.save(&root).unwrap();
        assert!(Database::read(&root).unwrap().0.is_empty());
        fs::remove_file(root.join("matches.json")).unwrap();
        fs::remove_dir(root).unwrap();
    }
    #[test]
    fn cancellation_keeps_prior_links_and_bad_indexes_are_not_overwritten() {
        let root = std::env::temp_dir().join(uuid::Uuid::new_v4().to_string());
        let mut data = Database::default();
        data.0.insert("saved".into(), film("tt1234567", "1998"));
        data.save(&root).unwrap();
        let progress = Progress::default();
        progress.stop.store(true, Ordering::Relaxed);
        let job = Job {
            title: "Andere Reise".into(),
            year: "1995".into(),
            keys: vec!["next".into()],
        };
        assert_eq!(batch(&root, &[job], &progress).unwrap().0 .0.len(), 1);
        fs::write(root.join("matches.json"), b"broken").unwrap();
        assert!(batch(&root, &[], &progress).is_err());
        assert_eq!(fs::read(root.join("matches.json")).unwrap(), b"broken");
        fs::remove_file(root.join("matches.json")).unwrap();
        fs::remove_dir(root).unwrap();
    }
}
