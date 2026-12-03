//! MCP access to MyMediathek (`my-mediathek --mcp`): an MCP server over
//! stdio (JSON-RPC, one message per line) so AI assistants can search the
//! catalogue and read the watch list. Read-only: it never changes the profile.

use crate::{
    catalog::{self, Film, Filter, LoadOutcome, Profile},
    query::{self, SearchParams, SearchScope, Sort},
};
use serde_json::{json, Value};
use std::{
    collections::{HashMap, HashSet},
    io::{self, BufRead, Write},
};

const PROTOCOL: &str = "2025-06-18";

struct Server {
    profile: Profile,
    films: Option<Result<Vec<Film>, String>>,
}

impl Server {
    fn new() -> Self {
        let storage = catalog::storage_dir();
        let profile = match catalog::load_profile_safe(&storage) {
            LoadOutcome::Loaded(p) | LoadOutcome::RecoveredFromBackup(p, _) => p,
            LoadOutcome::Fresh | LoadOutcome::Corrupted { .. } => Profile::default(),
        };
        Self {
            profile,
            films: None,
        }
    }

    #[cfg(test)]
    fn with_data(profile: Profile, films: Vec<Film>) -> Self {
        Self {
            profile,
            films: Some(Ok(films)),
        }
    }

    /// The catalogue the app itself uses, loaded on first need (already prepared by `catalog::load`).
    fn films(&mut self) -> Result<&[Film], String> {
        if self.films.is_none() {
            let found = catalog::find_catalog(&self.profile, &catalog::storage_dir());
            self.films = Some(match found {
                Some(path) => catalog::load(&path),
                None => Err(
                    "Keine Filmliste gefunden. Öffne MyMediathek einmal und lade die Filmliste."
                        .into(),
                ),
            });
        }
        match self.films.as_ref() {
            Some(Ok(films)) => Ok(films),
            Some(Err(error)) => Err(error.clone()),
            None => Err("Filmliste nicht geladen".into()),
        }
    }

    fn handle(&mut self, message: &Value) -> Option<Value> {
        let id = message.get("id").cloned();
        let method = message.get("method")?.as_str()?;
        let id = id?; // notifications get no answer
        let result = match method {
            "initialize" => Ok(json!({
                "protocolVersion": message["params"]["protocolVersion"].as_str().unwrap_or(PROTOCOL),
                "capabilities": {"tools": {}},
                "serverInfo": {"name": "mymediathek", "version": env!("CARGO_PKG_VERSION")},
                "instructions": "Durchsucht die Filmliste der öffentlich-rechtlichen Mediatheken (ARD, ZDF, ARTE, 3sat, SRF, ORF …) aus MyMediathek und liest Merkliste und Verlauf. Nur lesend."
            })),
            "ping" => Ok(json!({})),
            "tools/list" => Ok(json!({"tools": tools()})),
            "tools/call" => {
                let name = message["params"]["name"].as_str().unwrap_or_default();
                let args = message["params"]["arguments"].clone();
                Ok(match self.call(name, &args) {
                    Ok(value) => json!({
                        "content": [{"type": "text", "text": serde_json::to_string_pretty(&value).unwrap_or_default()}],
                        "structuredContent": value,
                        "isError": false
                    }),
                    Err(error) => {
                        json!({"content": [{"type": "text", "text": error}], "isError": true})
                    }
                })
            }
            _ => Err(json!({"code": -32601, "message": format!("Unbekannte Methode: {method}")})),
        };
        Some(match result {
            Ok(result) => json!({"jsonrpc": "2.0", "id": id, "result": result}),
            Err(error) => json!({"jsonrpc": "2.0", "id": id, "error": error}),
        })
    }

    fn call(&mut self, name: &str, args: &Value) -> Result<Value, String> {
        let text = |key: &str| args[key].as_str().unwrap_or_default().trim().to_owned();
        let number = |key: &str| args[key].as_u64();
        let limit = number("limit").unwrap_or(20).clamp(1, 100) as usize;
        match name {
            "search_programs" => {
                let channel = text("channel");
                let filter = Filter {
                    query: text("query"),
                    channels: if channel.is_empty() {
                        Vec::new()
                    } else {
                        vec![channel]
                    },
                    topic: text("topic"),
                    min: number("min_minutes").unwrap_or(0) as u32,
                    max: number("max_minutes").unwrap_or(0) as u32,
                    hd: args["hd"].as_bool().unwrap_or(false),
                    subtitles: args["subtitles"].as_bool().unwrap_or(false),
                    ..Filter::default()
                };
                let params = SearchParams {
                    scope: SearchScope::All,
                    sort: Sort::Recent,
                    filter,
                    saved_urls: HashSet::new(),
                    saved_topics: HashSet::new(),
                    seen_urls: HashSet::new(),
                    follows: Vec::new(),
                    favorites: HashSet::new(),
                    hidden_urls: HashSet::new(),
                    blacklist_titles: Vec::new(),
                    active_country: None,
                    current_url: None,
                };
                let films = self.films()?;
                let found = query::execute_search(films, &params, None);
                if !found.error.is_empty() {
                    return Err(found.error);
                }
                let total = found.results.len();
                let out: Vec<Value> = found
                    .results
                    .into_iter()
                    .take(limit)
                    .map(|idx| describe(&films[idx]))
                    .collect();
                Ok(json!({"total": total, "shown": out.len(), "programs": out}))
            }
            "list_channels" => {
                let mut counts: HashMap<&str, usize> = HashMap::new();
                for film in self.films()? {
                    *counts.entry(film.channel.as_ref()).or_default() += 1;
                }
                let mut channels: Vec<_> = counts.into_iter().collect();
                channels.sort_by(|a, b| a.0.cmp(b.0));
                Ok(json!({
                    "channels": channels
                        .into_iter()
                        .map(|(name, count)| json!({"name": name, "programs": count}))
                        .collect::<Vec<_>>()
                }))
            }
            "list_series" => {
                let query_lower = text("query").to_lowercase();
                let channel_lower = text("channel").to_lowercase();
                let mut counts: HashMap<(&str, &str), usize> = HashMap::new();
                for film in self.films()? {
                    if !film.topic.is_empty()
                        && (channel_lower.is_empty()
                            || film.channel.eq_ignore_ascii_case(&channel_lower))
                        && (query_lower.is_empty() || film.topic_lower().contains(&query_lower))
                    {
                        *counts
                            .entry((film.channel.as_ref(), film.topic.as_ref()))
                            .or_default() += 1;
                    }
                }
                let mut series: Vec<_> = counts.into_iter().collect();
                series.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(&b.0)));
                series.truncate(limit);
                Ok(json!({
                    "series": series
                        .into_iter()
                        .map(|((channel, topic), count)| json!({"channel": channel, "series": topic, "programs": count}))
                        .collect::<Vec<_>>()
                }))
            }
            "get_watchlist" => {
                let mut saved: Vec<_> = self.profile.saved.values().collect();
                saved.sort_by_key(|film| std::cmp::Reverse(film.timestamp));
                Ok(json!({
                    "programs": saved.into_iter().take(limit).map(describe).collect::<Vec<_>>()
                }))
            }
            "get_history" => {
                let seen = self.profile.seen.clone();
                let films = self.films()?;
                let watched: Vec<_> = films
                    .iter()
                    .filter(|f| seen.contains(&f.url))
                    .take(limit)
                    .map(describe)
                    .collect();
                Ok(json!({"total_seen": seen.len(), "programs": watched}))
            }
            _ => Err(format!("Unbekanntes Werkzeug: {name}")),
        }
    }
}

fn describe(film: &Film) -> Value {
    json!({
        "title": film.title,
        "channel": film.channel.as_ref(),
        "series": film.topic.as_ref(),
        "date": film.date,
        "time": film.time,
        "minutes": film.seconds / 60,
        "description": film.description.chars().take(600).collect::<String>(),
        "video": film.url,
        "video_hd": film.hd,
        "page": film.website,
        "subtitles": film.subtitle,
        "hd": film.has_hd(),
    })
}

fn tools() -> Value {
    let limit = json!({"type": "integer", "minimum": 1, "maximum": 100, "description": "Höchstens so viele Einträge (Standard 20)"});
    json!([
        {
            "name": "search_programs",
            "title": "Sendungen suchen",
            "description": "Sucht Sendungen in der Filmliste nach Stichworten (Titel, Sender, Thema, Beschreibung) mit optionalen Filtern. Liefert Titel, Sender, Reihe, Datum, Dauer, Beschreibung, Video- und Seitenlinks.",
            "inputSchema": {"type": "object", "properties": {
                "query": {"type": "string", "description": "Stichworte, alle müssen vorkommen"},
                "channel": {"type": "string", "description": "Genauer Sendername, z. B. ARD, ZDF, ARTE.DE"},
                "topic": {"type": "string", "description": "Teil des Reihen- oder Themennamens"},
                "min_minutes": {"type": "integer", "minimum": 0},
                "max_minutes": {"type": "integer", "minimum": 0},
                "hd": {"type": "boolean", "description": "Nur mit HD-Fassung"},
                "subtitles": {"type": "boolean", "description": "Nur mit Untertiteln"},
                "limit": limit
            }},
            "annotations": {"readOnlyHint": true}
        },
        {
            "name": "list_channels",
            "title": "Sender auflisten",
            "description": "Alle Sender der Filmliste mit der Zahl ihrer Sendungen.",
            "inputSchema": {"type": "object", "properties": {}},
            "annotations": {"readOnlyHint": true}
        },
        {
            "name": "list_series",
            "title": "Reihen finden",
            "description": "Sendereihen und Themen mit der Zahl ihrer Folgen, die größten zuerst.",
            "inputSchema": {"type": "object", "properties": {
                "query": {"type": "string", "description": "Teil des Reihennamens"},
                "channel": {"type": "string"},
                "limit": limit
            }},
            "annotations": {"readOnlyHint": true}
        },
        {
            "name": "get_watchlist",
            "title": "Merkliste lesen",
            "description": "Die gemerkten Sendungen aus MyMediathek.",
            "inputSchema": {"type": "object", "properties": {"limit": limit}},
            "annotations": {"readOnlyHint": true}
        },
        {
            "name": "get_history",
            "title": "Verlauf lesen",
            "description": "Als gesehen markierte Sendungen aus MyMediathek.",
            "inputSchema": {"type": "object", "properties": {"limit": limit}},
            "annotations": {"readOnlyHint": true}
        }
    ])
}

/// Run the MCP server on stdin/stdout until stdin closes.
pub fn serve() {
    let mut server = Server::new();
    let stdin = io::stdin();
    let mut stdout = io::stdout().lock();
    for line in stdin.lock().lines() {
        let Ok(line) = line else { break };
        if line.trim().is_empty() {
            continue;
        }
        let answer = match serde_json::from_str::<Value>(&line) {
            Ok(message) => server.handle(&message),
            Err(_) => Some(
                json!({"jsonrpc": "2.0", "id": null, "error": {"code": -32700, "message": "Ungültiges JSON"}}),
            ),
        };
        if let Some(answer) = answer {
            let _ = writeln!(stdout, "{answer}");
            let _ = stdout.flush();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::demo;

    #[test]
    fn handles_initialize_list_and_search() {
        let mut server = Server::with_data(Profile::default(), demo::films());

        let init = server
            .handle(&json!({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {"protocolVersion": "2025-06-18"}}))
            .unwrap();
        assert_eq!(init["result"]["serverInfo"]["name"], "mymediathek");

        let list = server
            .handle(&json!({"jsonrpc": "2.0", "id": 2, "method": "tools/list"}))
            .unwrap();
        assert_eq!(list["result"]["tools"].as_array().unwrap().len(), 5);

        let found = server
            .handle(&json!({
                "jsonrpc": "2.0",
                "id": 3,
                "method": "tools/call",
                "params": {"name": "search_programs", "arguments": {"query": "Ozeane", "channel": "zdf"}}
            }))
            .unwrap();
        assert_eq!(found["result"]["isError"], false);
        assert_eq!(found["result"]["structuredContent"]["total"], 1);

        // Notifications return None.
        assert!(server
            .handle(&json!({"jsonrpc": "2.0", "method": "notifications/initialized"}))
            .is_none());

        // Unknown methods return JSON-RPC -32601.
        let unknown = server
            .handle(&json!({"jsonrpc": "2.0", "id": 4, "method": "does/not/exist"}))
            .unwrap();
        assert_eq!(unknown["error"]["code"], -32601);
    }
}
