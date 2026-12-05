<img src="railworld-studio/icons/icon.png" width="96" alt="Railworld" align="right">

# Railworld

Minecraft-Welten mit einem realistischen deutschen Bahnnetz, auf Knopfdruck. Railworld legt eine Landschaft an,
vermisst sie, plant darauf Bahnhöfe, Hauptstrecken, Schnellfahrstrecken und Nebenbahnen und baut das Netz mit
[Create](https://modrinth.com/mod/create) für **Minecraft 1.21.1 mit NeoForge**: Erdbau, Brücken und Tunnel,
Gleise und Weichen, Signale und Oberleitung. Heraus kommt eine fertige Welt zum Spielen.

## Teile

| Ordner | Was es ist |
|---|---|
| [`railworld-studio/`](railworld-studio) | Die App: Welten bestellen, den Netzplan auf der Karte ansehen und freigeben, die fertige Welt speichern. Rechnet auf diesem Rechner oder auf eigenen Servern. |
| [`railworld/`](railworld) | Der Dienst, der die Welten baut: ein NeoForge-Server je Auftrag, Gelände, Vermessung, Planung, Bau, Zip. Mit Install-Script und Docker-Image für Server. |
| [`railgen/`](railgen) | Der Planer: Bahnhöfe, Trassen, Brücken und Tunnel, Signale und Oberleitung auf dem vermessenen Gelände. |

Gebaut wird die Welt von den Mods Create Optimized Rails (Erdbau, Gleise, Oberleitung) und Create Managed Railways
(Signale), dazu Create: Pantographs & Wires. Die App schickt die Mods selbst an ihre Server.

## Ablauf

1. In der App eine Welt bestellen: Kartengröße, Bahnhöfe, Abstand, Nebenbahnen, Seed.
2. Der Dienst legt die Welt an, vermisst das Gelände und plant das Netz.
3. Die App zeigt den Netzplan auf der Karte: **So bauen** oder **Anderer Seed**. Wer das nicht braucht, lässt die
   Welt ohne Rückfrage durchbauen.
4. Der Dienst baut das Netz. Danach lässt sich die Welt samt Mods aus der App speichern.

## Einen Server einrichten

In der App unter **Einstellungen → Server hinzufügen** stehen beide Befehle mit Token zum Kopieren.

Mit systemd (Ubuntu, Debian, Fedora …):

```sh
curl -fsSL https://raw.githubusercontent.com/Phyroks/railworld/main/railworld/install.sh | sudo sh -s -- --token <token>
```

Mit Docker:

```sh
docker run -d --name railworld --restart unless-stopped -p 7878:7878 \
  -e RAILWORLD_TOKEN=<token> -v railworld:/data ghcr.io/phyroks/railworld:latest
```

Beide geben am Ende die Adresse aus, die in der App einzutragen ist. Die Programme baut der Workflow
[`railworld.yml`](.github/workflows/railworld.yml) bei jedem Push ins Release `railworld-latest` und nach ghcr.io.

## Herkunft

Railworld ist aus [Arnis](https://github.com/louis-e/arnis) hervorgegangen, das Minecraft-Welten aus OpenStreetMap
erzeugt. Dessen Code liegt weiter in diesem Repository (`src/`, die Arnis-App und ihr Import von Bahnstrecken aus
OpenStreetMap); seine Beschreibung steht in [README-arnis.md](README-arnis.md).
