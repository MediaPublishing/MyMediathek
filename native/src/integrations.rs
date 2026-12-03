//! One-click setup of the local MCP access for AI assistants. Everything runs
//! on the person's own computer: the assistant starts this program with
//! `--mcp`; no server or account of ours is involved.

use serde_json::{json, Value};
use std::{
    fs,
    path::{Path, PathBuf},
};
use toml_edit::{Array, DocumentMut, Item, Table};

const NAME: &str = "mymediathek";

pub fn program() -> String {
    std::env::current_exe()
        .map(|path| path.display().to_string())
        .unwrap_or_else(|_| "my-mediathek".into())
}

/// Started from the mounted DMG or a temporary folder: the path would break later.
pub fn temporary_location() -> bool {
    let path = program();
    path.starts_with("/Volumes/")
        || path.contains("/AppTranslocation/")
        || path.contains("/target/debug/")
}

pub fn claude_desktop_config() -> Option<PathBuf> {
    let home = crate::catalog::home();
    if cfg!(target_os = "macos") {
        Some(home.join("Library/Application Support/Claude/claude_desktop_config.json"))
    } else if cfg!(target_os = "windows") {
        std::env::var_os("APPDATA")
            .map(|dir| PathBuf::from(dir).join("Claude/claude_desktop_config.json"))
    } else {
        Some(home.join(".config/Claude/claude_desktop_config.json"))
    }
}

pub fn entry() -> Value {
    json!({"command": program(), "args": ["--mcp"]})
}

pub fn generic_config() -> String {
    serde_json::to_string_pretty(&json!({"mcpServers": {NAME: entry()}})).unwrap_or_default()
}

pub fn claude_code_command() -> String {
    format!("claude mcp add {NAME} -- \"{}\" --mcp", program())
}

/// Cached status snapshot for all assistants so the Settings UI never performs disk I/O per frame.
#[derive(Clone)]
pub struct AssistantStates {
    states: [DesktopState; 3],
    pub generic_json: String,
    pub temporary: bool,
}

impl AssistantStates {
    pub fn refresh() -> Self {
        Self {
            states: [
                Assistant::Claude.state(),
                Assistant::ChatGpt.state(),
                Assistant::Gemini.state(),
            ],
            generic_json: generic_config(),
            temporary: temporary_location(),
        }
    }

    pub fn get(&self, assistant: Assistant) -> DesktopState {
        match assistant {
            Assistant::Claude => self.states[0],
            Assistant::ChatGpt => self.states[1],
            Assistant::Gemini => self.states[2],
        }
    }
}

/// The assistants MyMediathek can be connected to with one click.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Assistant {
    Claude,
    ChatGpt,
    Gemini,
}

impl Assistant {
    pub const ALL: [Assistant; 3] = [Assistant::Claude, Assistant::ChatGpt, Assistant::Gemini];

    pub fn name(self) -> &'static str {
        match self {
            Self::Claude => "Claude",
            Self::ChatGpt => "ChatGPT",
            Self::Gemini => "Gemini",
        }
    }

    pub fn hint(self) -> &'static str {
        match self {
            Self::Claude => "Claude Desktop. Danach Claude einmal neu starten.",
            Self::ChatGpt => "Codex-App und Codex CLI von OpenAI (gleiches Konto wie ChatGPT). Die ChatGPT-App selbst verbindet nur Online-Dienste.",
            Self::Gemini => "Gemini CLI von Google. Danach Gemini neu starten.",
        }
    }

    /// The command to set it up by hand in a terminal.
    pub fn command(self) -> String {
        match self {
            Self::Claude => claude_code_command(),
            Self::ChatGpt => format!("codex mcp add {NAME} -- \"{}\" --mcp", program()),
            Self::Gemini => format!("gemini mcp add {NAME} \"{}\" --mcp", program()),
        }
    }

    fn config(self) -> Option<PathBuf> {
        let home = crate::catalog::home();
        match self {
            Self::Claude => claude_desktop_config(),
            Self::ChatGpt => Some(
                std::env::var_os("CODEX_HOME")
                    .map_or(home.join(".codex"), PathBuf::from)
                    .join("config.toml"),
            ),
            Self::Gemini => Some(home.join(".gemini/settings.json")),
        }
    }

    pub fn state(self) -> DesktopState {
        let Some(path) = self.config() else {
            return DesktopState::Missing;
        };
        if !path.parent().is_some_and(|dir| dir.is_dir()) {
            return DesktopState::Missing;
        }
        if self == Self::ChatGpt {
            return toml_state(&path);
        }
        match read_json(&path, self.name()) {
            Ok(config) => match config.get("mcpServers").and_then(|s| s.get(NAME)) {
                None => DesktopState::NotSet,
                Some(current) if *current == entry() => DesktopState::Ready,
                Some(_) => DesktopState::Outdated,
            },
            Err(_) => DesktopState::NotSet,
        }
    }

    pub fn set(self, enabled: bool) -> Result<(), String> {
        let path = self.config().ok_or("Einstellungsordner nicht gefunden")?;
        if self == Self::ChatGpt {
            set_toml(&path, enabled)
        } else {
            set_json_entry(&path, self.name(), enabled)
        }
    }
}

fn toml_state(path: &Path) -> DesktopState {
    let text = match fs::read_to_string(path) {
        Ok(text) => text,
        Err(_) => return DesktopState::NotSet,
    };
    let Ok(doc) = text.parse::<DocumentMut>() else {
        return DesktopState::NotSet;
    };
    let Some(entry) = doc.get("mcp_servers").and_then(|s| s.get(NAME)) else {
        return DesktopState::NotSet;
    };
    let cmd_ok = entry
        .get("command")
        .and_then(|v| v.as_str())
        .is_some_and(|cmd| cmd == program());
    let args_ok = entry
        .get("args")
        .and_then(|v| v.as_array())
        .is_some_and(|arr| arr.len() == 1 && arr.get(0).and_then(|v| v.as_str()) == Some("--mcp"));
    if cmd_ok && args_ok {
        DesktopState::Ready
    } else {
        DesktopState::Outdated
    }
}

/// Safely edits Codex `config.toml` using `toml_edit` (CRLF-safe, preserves comments & sub-tables).
fn set_toml(path: &Path, enabled: bool) -> Result<(), String> {
    let text = match fs::read_to_string(path) {
        Ok(text) => text,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => String::new(),
        Err(e) => return Err(e.to_string()),
    };
    let mut doc: DocumentMut = text.parse().map_err(|_| {
        "Die Einstellungsdatei von Codex (config.toml) ist nicht lesbar; sie bleibt unverändert."
            .to_owned()
    })?;

    if enabled {
        let servers = doc
            .entry("mcp_servers")
            .or_insert_with(|| {
                let mut t = Table::new();
                t.set_implicit(true);
                Item::Table(t)
            })
            .as_table_like_mut()
            .ok_or("Unerwarteter Aufbau von [mcp_servers]")?;
        let mut table = Table::new();
        table["command"] = toml_edit::value(program());
        let mut args = Array::new();
        args.push("--mcp");
        table["args"] = toml_edit::value(args);
        servers.insert(NAME, Item::Table(table));
    } else if let Some(servers) = doc
        .get_mut("mcp_servers")
        .and_then(|s| s.as_table_like_mut())
    {
        servers.remove(NAME);
    }

    if path.is_file() {
        fs::copy(path, path.with_extension("toml.mymediathek-backup"))
            .map_err(|e| e.to_string())?;
    }
    let tmp = path.with_extension("toml.tmp");
    fs::write(&tmp, doc.to_string()).map_err(|e| e.to_string())?;
    fs::rename(&tmp, path).map_err(|e| e.to_string())
}

#[derive(PartialEq, Eq, Clone, Copy, Debug)]
pub enum DesktopState {
    /// Assistant isn't installed (no settings folder).
    Missing,
    NotSet,
    /// Set up, but pointing at another copy of the program.
    Outdated,
    Ready,
}

fn read_json(path: &Path, assistant_name: &str) -> Result<Value, String> {
    match fs::read_to_string(path) {
        Ok(text) if text.trim().is_empty() => Ok(json!({})),
        Ok(text) => serde_json::from_str(&text).map_err(|_| {
            format!("Die Einstellungsdatei von {assistant_name} ist nicht lesbar; sie bleibt unverändert.")
        }),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(json!({})),
        Err(e) => Err(e.to_string()),
    }
}

fn set_json_entry(path: &Path, assistant_name: &str, enabled: bool) -> Result<(), String> {
    let mut config = read_json(path, assistant_name)?;
    let object = config
        .as_object_mut()
        .ok_or("Unerwarteter Aufbau der Einstellungsdatei")?;
    let servers = object.entry("mcpServers").or_insert_with(|| json!({}));
    let servers = servers
        .as_object_mut()
        .ok_or("Unerwarteter Aufbau von mcpServers")?;
    if enabled {
        servers.insert(NAME.into(), entry());
    } else {
        servers.remove(NAME);
    }
    if path.is_file() {
        fs::copy(path, path.with_extension("json.mymediathek-backup"))
            .map_err(|e| e.to_string())?;
    }
    let text = serde_json::to_string_pretty(&config).map_err(|e| e.to_string())?;
    let tmp = path.with_extension("json.tmp");
    fs::write(&tmp, text + "\n").map_err(|e| e.to_string())?;
    fs::rename(&tmp, path).map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keeps_other_settings_and_backs_up() {
        let dir =
            std::env::temp_dir().join(format!("mymediathek-mcp-test-{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join("settings.json");
        fs::write(
            &path,
            r#"{"theme":"dark","mcpServers":{"other":{"command":"x"}}}"#,
        )
        .unwrap();
        set_json_entry(&path, "Gemini", true).unwrap();
        let config: Value = serde_json::from_str(&fs::read_to_string(&path).unwrap()).unwrap();
        assert_eq!(config["theme"], "dark");
        assert_eq!(config["mcpServers"]["other"]["command"], "x");
        assert_eq!(config["mcpServers"][NAME], entry());
        assert!(path.with_extension("json.mymediathek-backup").is_file());
        set_json_entry(&path, "Gemini", false).unwrap();
        let config: Value = serde_json::from_str(&fs::read_to_string(&path).unwrap()).unwrap();
        assert!(config["mcpServers"].get(NAME).is_none());
        assert_eq!(config["mcpServers"]["other"]["command"], "x");
        // An unreadable file is never overwritten, and the error names the actual assistant.
        fs::write(&path, "{kaputt").unwrap();
        let err = set_json_entry(&path, "Gemini", true).unwrap_err();
        assert!(err.contains("Gemini"));
        assert_eq!(fs::read_to_string(&path).unwrap(), "{kaputt");
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn codex_toml_handles_crlf_comments_and_subtables() {
        let dir =
            std::env::temp_dir().join(format!("mymediathek-codex-test-{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join("config.toml");
        // CRLF line endings + umlauts + existing sub-table + multiline string with '['
        let content = "# Kommentar mit Umlauten: äöü\r\nmodel = \"gpt-5\"\r\nnote = \"\"\"\r\n[nicht_ein_header]\r\n\"\"\"\r\n\r\n[mcp_servers.other]\r\ncommand = \"x\"\r\n\r\n[mcp_servers.mymediathek]\r\ncommand = \"old\"\r\n[mcp_servers.mymediathek.env]\r\nFOO = \"bar\"\r\n";
        fs::write(&path, content).unwrap();

        set_toml(&path, true).unwrap();
        let text = fs::read_to_string(&path).unwrap();
        assert!(text.contains("# Kommentar mit Umlauten: äöü"));
        assert!(text.contains("[mcp_servers.other]"));
        assert!(text.contains("[nicht_ein_header]"));
        assert_eq!(toml_state(&path), DesktopState::Ready);

        // Removing cleans up the entire table cleanly without touching other sections.
        set_toml(&path, false).unwrap();
        let text = fs::read_to_string(&path).unwrap();
        assert!(!text.contains("mymediathek"));
        assert!(text.contains("[mcp_servers.other]"));
        assert_eq!(toml_state(&path), DesktopState::NotSet);

        let _ = fs::remove_dir_all(&dir);
    }
}
