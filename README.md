# MyMediathek Release

Die Landingpage folgt AInauten Voice mit violetter Typografie, Nauti im Header und einer klaren Downloadaktion. Ein Screenshot mit Beispieldaten zeigt die App. Die Landingpage muss bei schmalen und breiten Fenstern ohne horizontales Scrollen funktionieren. Der Dank an MediathekView und der Spendenlink stehen in einem eigenen Abschnitt.

## Veröffentlichung

Cloudflare Pages veröffentlicht nur `site/` per Direct Upload. Der öffentliche Einstieg `https://learn.ainauten.com/MyMediathek` soll per 302 auf die tatsächlich zugewiesene `pages.dev`-URL zeigen. Die Kleinbuchstaben-Variante soll dasselbe Ziel erreichen, sofern die bestehende Weiterleitung Groß- und Kleinschreibung unterscheidet. Vor Aktivierung beide Pfade und die Zielseite prüfen. Bei Rückbau die beiden neuen Pfade entfernen und bei Bedarf das vorherige Pages-Deployment aktivieren.

Das öffentliche Repo enthält den geprüften App-Quellcode samt GPL-Lizenz, Build-Anleitung und Landingpage. Craft-Anything-Sitzungsdaten, Entwicklungs-Builds und private Konfigurationen bleiben im Arbeitsordner. Als Vorlage für das Paket dient die Build-Anleitung unter `native/packaging/README.md`.

Den Download erst aktivieren, wenn App und DMG mit Developer ID signiert sind, das fertige DMG von Apple notarisiert wurde und das Ticket angeheftet und geprüft ist. Das DMG und seine SHA-256-Prüfsumme dem GitHub-Release des exakt zugehörigen Quellstands hinzufügen. Den öffentlichen Download mit der Prüfsumme vergleichen, dann den Downloadlink in der Landingpage ergänzen.

## Aus dem Quellcode bauen

Die native App liegt in `native/`. Auf macOS baut `cd native && bash packaging/macos.sh` die App und das lokale DMG. Voraussetzungen sind Rust und die Xcode Command Line Tools. Weitere Optionen stehen in der [Build-Anleitung](native/packaging/README.md).
