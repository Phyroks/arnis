# Bahnnetz-Welten auf Knopfdruck – Plan

Stand 2026-12-05. Ziel: eine eigene App, mit der man neue Minecraft-Welten mit realistischem Bahnnetz bestellt,
statt eine Karte von Hand mit Skripten zu bauen. Später ersetzt sie die arnis-GUI.

## Entscheidungen

- **Rechenort wählbar:** derselbe Generator-Dienst läuft lokal (von der App gestartet) oder auf einem Server.
- **Eigene App**, nicht ein Modus der arnis-GUI.
- **Nur Minecraft 1.21.1 NeoForge** (COR und CMR auf `rail-network-generator-1.21.1`).

## Die Kette, die ein Auftrag durchläuft

| Schritt | heute | Dauer (große Karte) |
|---|---|---|
| 1. Welt anlegen | Seed, Datapack `railgen_terrain` aus dem Minecraft-Jar (`terrain/make_datapack.py`), `level-type=large_biomes` | Sekunden |
| 2. Gelände vermessen | `/cor survey` im laufenden Server → `rail_survey.json` | Minuten |
| 3. Netz planen | `railgen <welt> --stations --spacing --branches` → `rail_works.json`, `create_rails.json`, `rail_catenary.json` | ~1 min |
| 4. Bauen | `/cor works`, `/cor import arnis`, `/cmr signals arnis`, `/cor catenary` | ~60 min |
| 5. Ausliefern | Welt als Zip, Mod-Jars, Zahlen und Vorschaubilder | Minuten |

## Bausteine

### 1. Generator-Dienst `railworld` (Rust, neues Binary neben railgen)

- **Auftrag:** Seed, Kartengröße, Zahl der Bahnhöfe, Nebenbahnen, Schnellfahrstrecken, Bahnhofsabstand.
- **Arbeitsordner je Auftrag** mit eigenem NeoForge-Server, eigenen Ports (Spiel, RCON); Server-Installation und
  Mods werden einmal zwischengespeichert. Mehrere Aufträge laufen parallel, so viele wie Rechenkerne/Speicher tragen.
- **Ablauf** wie oben, Schritt für Schritt mit Fortschritt aus dem Server-Log; bricht bei Fehlern sauber ab und
  behält das Log.
- **Schnittstelle:** HTTP mit Token (Aufträge anlegen, Liste, Fortschritt als Event-Stream, Abbruch, Download) und
  eine Kommandozeile für dieselben Aufträge ohne App.
- **Lokal:** die App startet den Dienst als Begleitprozess. **Remote:** der Dienst läuft als Systemdienst; die App
  verbindet sich per HTTPS oder über einen SSH-Tunnel.
- Das Datapack baut der Dienst selbst (Port von `make_datapack.py` nach Rust), damit lokal kein Python nötig ist.

### 2. railgen-Parameter

- **Kartengröße** als eigener Parameter (heute folgt sie aus Bahnhöfen × Abstand); Vermessung und Planung bleiben
  in diesem Rechteck.
- **Zahl der Schnellfahrstrecken** (heute genau eine).
- **Zusammenfassung als JSON** (Bahnhöfe, Strecken, Brücken, Tunnel, Kennzahlen) für die Vorschau der App.

### 3. App `railworld-studio` (Tauri 2, Web-Frontend)

- Formular mit den Parametern und einer Abschätzung von Dauer und Größe.
- Wahl des Rechenorts: lokal oder ein eingetragener Server.
- Auftragsliste mit Fortschritt je Schritt, Log bei Fehlern.
- Vorschau des Plans als Karte (Bahnhöfe, Strecken, Schnellfahrstrecken, Brücken, Tunnel) sobald Schritt 3 fertig ist.
- Download von Zip und Mods; Anleitung zum Einspielen.

## Reihenfolge

1. `railworld` mit Kommandozeile: ein Auftrag läuft lokal und remote ohne Handarbeit durch.
2. HTTP-Schnittstelle und Fortschritt.
3. railgen: Kartengröße, Zahl der Schnellfahrstrecken, JSON-Zusammenfassung.
4. App: Formular, Auftragsliste, Download.
5. App: Kartenvorschau, Vorschaubilder.
