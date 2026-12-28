<p align="center">
  <img src="site/assets/mymediathek.png" width="84" height="84" alt="MyMediathek Icon">
</p>

<h1 align="center">MyMediathek</h1>

<p align="center">
  <strong>Deine öffentlich-rechtlichen Mediatheken in einer schnellen, modernen Mac-App.</strong><br>
  Durchsuche über 700.000 Sendungen von ARD, ZDF, ARTE, 3sat, SRF, ORF und weiteren Sendern auf Basis der Filmliste von MediathekView — mit nativer Wiedergabe, flexiblen Filtern, Personalisierung, MediathekView-Import und lokalem KI-Zugang (MCP).
</p>

<p align="center">
  <a href="https://github.com/MediaPublishing/MyMediathek/releases/download/v0.4.0/MyMediathek-0.4.0.dmg"><strong>⬇ Mac-Download (v0.4.0 · Universal: Apple Silicon &amp; Intel · Notarized DMG)</strong></a>
  &nbsp;·&nbsp;
  <a href="https://github.com/MediaPublishing/MyMediathek/releases/tag/v0.4.0">Release-Hinweise &amp; SHA-256</a>
  &nbsp;·&nbsp;
  <a href="#funktionen-im-überblick">Screenshots</a>
  &nbsp;·&nbsp;
  <a href="#aus-dem-quellcode-bauen">Selbst bauen</a>
</p>

---

<p align="center">
  <img src="site/assets/overview.webp" alt="MyMediathek Gesamtübersicht mit Highlights, Weiterschauen und Sendungen">
</p>

## Download & Installation (macOS)

1. Lade [**MyMediathek-0.4.0.dmg**](https://github.com/MediaPublishing/MyMediathek/releases/download/v0.4.0/MyMediathek-0.4.0.dmg) herunter (Universal für Apple Silicon & Intel, macOS 11 oder neuer).
2. Öffne das DMG und ziehe **MyMediathek.app** in den Ordner **Programme**.
3. Starte MyMediathek — App und DMG sind mit Apple Developer ID signiert, von Apple notarisiert und mit Gatekeeper-Ticket gestapelt (keine Sicherheitswarnung). Künftige Releases prüft die App automatisch und installiert sie auf Wunsch direkt per Klick (inkl. SHA-256- und Apple-Notarisierungsprüfung).

> **Prüfsumme (SHA-256):** `ccadb11450befed0810823c065c578423c6ada4cb3ffc1ca3670cdf1a07892cf`
> Überprüfen im Terminal: `shasum -a 256 MyMediathek-0.4.0.dmg`

## Neu in 0.4.0

- Unter **Meine Medien → Eigene Filme** kannst du lokale Ordner und externe Laufwerke hinzufügen. Für MEGA brauchst du eine bestehende Anmeldung über MEGAcmd, für Google Drive eine eingerichtete rclone-Verbindung. Cloud-Videos werden zur Wiedergabe auf deinen Mac kopiert.
- Serien und Unterordner erscheinen als Sammlungen. Der private Index bleibt auf deinem Mac und ist vom MCP-Katalog getrennt.
- Der optionale Filmdatenabgleich sendet Suchbegriffe an Cinemeta. Unter **AI-Abgleich** kannst du mehrere Titel markieren. Die App übergibt die angezeigten Suchbegriffe und gegebenenfalls das Jahr an Codex mit ChatGPT. Websuche und Cover-Erstellung nutzen dein Kontingent. Prüfe die Vorschläge vor der Übernahme.
- Im Schwebefenster liegt die Deckkraft über dem Bild. Oberhalb von 2× lässt sich die Geschwindigkeit in Viertelschritten bis 3× einstellen.

## Neu in 0.3.0

- „Frisch“ zeigt die neuesten passenden Sendungen, deren Sendetermin erreicht ist. In der aktiven Ansicht wird der Standardkatalog nach drei Stunden im Hintergrund aktualisiert. Eigene Katalogdateien bleiben unverändert.
- Beim ersten Start nach dem Update erscheint „Was ist neu?“ in der Seitenleiste. Unter **Einstellungen → Versionsverlauf anzeigen** kannst du die Änderungen später offline nachlesen.
- Autoplay wechselt auch bei minimiertem Hauptfenster zur nächsten Folge im Schwebefenster. Das zuletzt gewählte Tempo bleibt erhalten. In der Detailansicht blendet das Auge neben der Folgenzahl gesehene Sendungen aus.
- Der TV-Guide, eigene Kanäle und weitere Quellen wie YouTube und das Internet Archive ergänzen die Mediatheken. YouTube benötigt ein lokal installiertes yt-dlp.

## Funktionen im Überblick

- **Schnelle Entdecken-Ansicht im Streaming-Stil:** Rotierendes Highlight-Karussell, „Weiterschauen“-Leiste mit Fortschrittsbalken, per Drag & Drop sortierbare Tabs (*Frisch, Merkliste, Verlauf, Abos*), Kachel- und Listenansicht sowie konfigurierbare Kachelgröße.
- **Sofortsuche & durchdachte Filter:** Live-Suche über Titel, Sender, Thema und Beschreibung mit Vorschlägen, Tastatursteuerung (`⌘F`, `/`, Pfeiltasten, `Esc`, `Backspace` zum Entfernen des letzten Filters), regulären Ausdrücken und speicherbaren Suchprofilen.
- **Personalisierung („Für mich“):** Bevorzugte Sender, abonnierte Sendereihen, Merklisten-Themen und Ungesehen-Status fließen kombiniert in die persönliche Sortierung ein; unerwünschte Sendungen lassen sich per Klick (mit Rückgängig-Hinweis) ausblenden.
- **Nativer macOS-Videoplayer (AVKit):** Direktes Abspielen in der App mit Bild-in-Bild (PiP), Geschwindigkeit (0,5× bis 3,0× in 0,1er-Schritten), ±10-Sekunden-Sprüngen, automatischer Fortsetzen-Position sowie Untertiteln (TTML inkl. `dur`, WebVTT, SRT).
- **Downloads mit Fortschritt & Abos:** Direkte Downloads mit Fortschrittsbalken, Abbrechen und Wiederholen (inkl. optionaler automatischer Aufnahme neuer Folgen abonnierter Reihen).
- **MediathekView-Import:** Übernimmt bestehende Filterprofile (`settings.xml`), Abos, Sperrlisten und Downloadordner (`mediathek.xml`), Merklisten inkl. alter SHA-256-Hashes (`bookmarks.json`) sowie den Verlauf (`history.db`) — sicher und ohne jemals fremde Programmkommandos auszuführen.
- **Keine externen Werkzeuge für den Kernbetrieb nötig:** Entpackt `Filmliste-akt.xz` nativ in Rust, speichert Vorschaubilder im begrenzten lokalen Disk-Cache (max. 150 MB) und schützt dein Profil über atomares Schreiben und automatische `.bak`-Sicherungen.
- **Automatische Standort- & Länderfreigabe (Geoblocking):** Erkennt dein Land automatisch und blendet Sendungen aus, die an deinem Standort ohnehin blockiert wären — inklusive manueller Länderauswahl in den Einstellungen und klarem Hinweis in den Filmdetails.
- **Automatische In-App-Updates:** Prüft beim Start automatisch auf neue GitHub-Releases, verifiziert Download-Prüfsumme (SHA-256), Apple-Notarisierung und Developer-ID-Team und aktualisiert MyMediathek auf Wunsch mit einem Klick.
- **Einfaches Feedback ohne GitHub-Konto:** Sendet Fehlerberichte oder Ideen wahlweise per vorausgefüllter E-Mail im eigenen Mailprogramm, über GitHub oder per Zwischenablage.
- **Lokaler KI-Zugang über MCP (`--mcp`):** Verbindet Claude Desktop, OpenAI Codex und Gemini CLI per Ein-Klick-Einrichtung rein lokal und nur lesend mit deiner Filmliste, Merkliste und deinem Verlauf.

---

## Screenshots

### Gezielt filtern nach Sender, Dauer, Format & Barrierefreiheit
Wähle mehrere Sender, Laufzeiten, HD, Untertitel, Live-Streams, Hörfassung, Gebärdensprache oder blende Trailer und Doppelte aus — und speichere Kombinationen als eigene Suche in der Seitenleiste.

<img src="site/assets/filters.webp" alt="Filterpanel für Sender, Dauer, Thema, Status, Format und Barrierefreiheit">

### Alle Filmdetails, Aktionen & weitere Folgen auf einen Blick
Klare Aktionen für *Abspielen / Weiterschauen*, *Merken*, *Download* (mit Qualitätswahl), *Abo*, Untertitel- und Senderseite, Links zu Wikipedia/IMDb/TMDB sowie weitere Folgen derselben Reihe.

<img src="site/assets/details.webp" alt="Detailansicht einer Sendung mit Vorschaubild, Metadaten und Aktionen">

### Erscheinungsbild, MediathekView-Import & bevorzugte Sender
Hell-, Dunkel- oder System-Modus, fünf Akzentfarben (*Koralle, Türkis, Violett, Blau, Grau*), Ein-Klick-Import aus einer bestehenden MediathekView-Installation und Auswahl bevorzugter Sender.

<img src="site/assets/settings.webp" alt="Einstellungen für Erscheinungsbild, MediathekView-Import, Wiedergabe und bevorzugte Sender">

### Mit KI lokal in deiner Filmliste suchen (MCP)
Komplett lokal auf deinem Rechner, ohne Server und ohne Konto (nur lesend). Werkzeuge: `search_programs`, `list_channels`, `list_series`, `get_watchlist`, `get_history`.

<img src="site/assets/mcp.webp" alt="MCP-Einstellungen für Claude Desktop, Codex und Gemini CLI">

---

## Architektur & Projektstruktur

| Pfad | Inhalt |
|---|---|
| `native/` | Rust-Desktop-App (`eframe`/`egui` + nativer macOS-AVKit-Player in `src/player.m`, eingebetteter MCP-Server in `src/mcp.rs`) |
| `native/packaging/` | Build-, Signierungs-, Notarisierungs- und DMG-Skript (`macos.sh`) sowie Icon-Generator |
| `site/` | Statische Landingpage inkl. WebP-Screenshots |

## Aus dem Quellcode bauen

Voraussetzungen auf macOS: **Rust** (Edition 2021) und die **Xcode Command Line Tools**.

```bash
cd native
cargo test
bash packaging/macos.sh
```

Erzeugt `native/dist/MyMediathek.app` und `native/dist/MyMediathek-0.4.0.dmg` (mit `UNIVERSAL=1` für Apple Silicon und Intel in einer App).

Für signierte und notarisierte Releases:

```bash
cd native
UNIVERSAL=1 NOTARY_PROFILE="<keychain-profil>" bash packaging/macos.sh
```

Weitere Optionen (z. B. Universal-Build für Apple Silicon + Intel, Windows/Linux-Hinweise) stehen in [native/packaging/README.md](native/packaging/README.md).

---

## Danke, MediathekView!

MyMediathek ist ein eigenständiges Open-Source-Projekt (nicht verbunden mit MediathekView oder den Sendern), das auf der großartigen offenen Filmliste von **[MediathekView](https://mediathekview.de/)** aufbaut. Wenn dir das Angebot hilft, unterstütze das MediathekView-Team gerne mit einer [Spende](https://mediathekview.de/spenden/).

## Lizenz

Freie Software unter der **GNU General Public License v3.0 or later** ([LICENSE](LICENSE)). Sendungen, Beschreibungen und Vorschaubilder gehören den jeweiligen öffentlich-rechtlichen Sendern.
