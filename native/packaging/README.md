# MyMediathek verpacken

## macOS: App und DMG zum Hineinziehen

```bash
packaging/macos.sh
```

Ergebnis in `dist/`:

- `MyMediathek.app` mit eigenem Symbol (aus `assets/icon.png`)
- `MyMediathek-<Version>.dmg`: Beim Öffnen erscheinen die App und ein Ordner „Programme“. Die App wird einfach hineingezogen.

Optionen:

- `UNIVERSAL=1 packaging/macos.sh` baut eine App für Apple Silicon und Intel. Vorher einmal: `rustup target add aarch64-apple-darwin x86_64-apple-darwin`.
- `SIGN_ID="Developer ID Application: Name (TEAMID)" packaging/macos.sh` signiert mit einem Apple-Entwicklerzertifikat.

### Damit andere Macs die App ohne Warnung öffnen

Ohne Apple-Entwicklerkonto ist die App nur „ad hoc“ signiert. Auf dem eigenen Mac läuft sie, auf anderen Macs meldet Gatekeeper beim ersten Start eine Warnung (Rechtsklick → Öffnen umgeht sie einmalig).

Für eine Weitergabe ohne Warnung braucht es:

1. ein Apple-Developer-Konto (99 USD pro Jahr) mit „Developer ID Application“-Zertifikat,
2. das Skript mit `SIGN_ID=…`,
3. die Beglaubigung durch Apple (Notarisierung):
   `xcrun notarytool submit dist/MyMediathek-<Version>.dmg --keychain-profile <Profil> --wait`
   und danach `xcrun stapler staple dist/MyMediathek-<Version>.dmg`.

## Windows und Linux

Der Code ist für alle drei Systeme geschrieben. Unterschied: Auf dem Mac spielt die App Videos im eigenen Fenster ab (AVKit). Unter Windows und Linux öffnet sie die Sendung im Standard-Player des Systems.

Gebaut und getestet wurde bisher nur auf macOS. Für die anderen Systeme auf dem jeweiligen Rechner:

- **Windows:** `cargo build --release` erzeugt `target\release\my-mediathek.exe`. Für einen Installer eignet sich [cargo-wix](https://github.com/volks73/cargo-wix) (MSI) oder Inno Setup.
- **Linux:** `cargo build --release` erzeugt `target/release/my-mediathek`. Als Paket eignen sich AppImage, `cargo deb` (Debian/Ubuntu) oder Flatpak. Für die Ordnerauswahl wird `zenity` genutzt.

Das Symbol neu zeichnen: `python3 -I packaging/make_icon.py assets/icon.png` (braucht Pillow).
