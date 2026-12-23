# Pulsecut

[![Windows build](https://github.com/great-hb/Pulsecut/actions/workflows/windows.yml/badge.svg)](https://github.com/great-hb/Pulsecut/actions/workflows/windows.yml)   [Windows builds](https://github.com/great-hb/Pulsecut/actions/workflows/windows.yml)   [Controls](#controls)   [Replay export](#local-replays)   [Gallery](#gallery)   [Credits](NOTICE.md)

Pulsecut is a standalone Windows rhythm game built in Rust with OpenXR and OpenGL. Play custom charts with tracked controllers, practice a difficult pattern at reduced speed or watch a replay on the desktop. The package includes **First Light**, a 40-second track with Easy and Hard charts.

![Four seconds of a BeatLeader replay rendered in Pulsecut](docs/replay.gif)

**sink to the deep sea world** mapped by Oddloop (Expert+). The first burst reaches 13 notes in one second.

![First Light in the Pulsecut song library, with setup controls on the left and the leaderboard on the right](docs/screenshots/browse.png)

**Scores stay local.** You can browse public scores and replays from the song screen. This edition has no BeatLeader, ScoreSaber or AccSaber sign-in, account linking or score submission.

**Scoring parity.** Pulsecut aims for 1:1 scoring with Beat Saber on supported charts. Two limits matter when comparing results.

- **Noodle Extensions.** Pulsecut supports player root motion. It skips individual head and hand track targets and animation points that depend on live `base…` values. Objects on maps using these features can move differently.
- **Motion verification.** In tests with variable jump speed, five chain links across *Badly* and *KILLSHOT* registered one frame early when Pulsecut reconstructed cuts from recorded poses. The cause is unresolved. This comparison alone cannot establish a live scoring difference. Normal replay viewing uses the saved judgments when available.

Score submission would be possible in principle with provider approval and a separate integration. It is outside this project's scope.

## Get playing

1. Use **64-bit Windows** with current graphics drivers. Install [Python 3.13 x64](https://www.python.org/downloads/windows/) and [FFmpeg](https://ffmpeg.org/download.html) with the libvorbis encoder. Make sure `python` and `ffmpeg` work in a new terminal. For VR, enable your headset's PC OpenXR runtime. For the optional rating counters, install the [.NET 10 runtime](https://dotnet.microsoft.com/download/dotnet/10.0).
2. Download **Pulsecut-windows-x64.zip** from [Releases](https://github.com/great-hb/Pulsecut/releases/latest) and extract it to a writable folder. For development builds, open [Windows builds](https://github.com/great-hb/Pulsecut/actions/workflows/windows.yml), choose a successful **main** run and download **Pulsecut-windows-x64** under Artifacts. GitHub requires repository access. Extract the artifact and then the enclosed ZIP to a writable location. Keep the files together.
3. In the extracted Pulsecut folder, run `python -m pip install -r requirements.txt` for artwork and catalog support. Install into the Python used to run the game. Isolated workers ignore user-site packages. A virtual environment works when launching from its activated terminal.
4. Start **Pulsecut.exe** for VR or **Play Desktop.cmd** for mouse and keyboard. Select **First Light**, pick a difficulty and press **Play**. If another library appears, use the first command below.

```powershell
.\Pulsecut.exe --desktop --levels .\CustomLevels
.\Pulsecut.exe --levels "C:\Maps\CustomLevels"
.\Pulsecut.exe --check --levels .\CustomLevels
```

The last command parses and simulates charts without opening a headset session. To verify the ZIP, compare `Get-FileHash .\Pulsecut-windows-x64.zip` with the supplied SHA-256 file.

## Build from source

Install [Git](https://git-scm.com/download/win), [stable Rust](https://rustup.rs/) for x64 MSVC and Visual Studio Build Tools with **Desktop development with C++** and a Windows SDK. Install the Python and FFmpeg prerequisites above. Use the [.NET 10 SDK](https://dotnet.microsoft.com/download/dotnet/10.0) for the full build.

```powershell
git clone https://github.com/great-hb/Pulsecut.git
cd Pulsecut
python -m pip install -r requirements.txt
.\build.cmd
```

Extract **`target\Pulsecut-windows-x64.zip`** to play. The build uses Cargo.lock, publishes the rating helper, verifies a pinned Khronos OpenXR loader download, generates First Light and runs both demo charts through the game. It stages only distribution files. Use `.\build.cmd --skip-counters` to build without .NET. The first build needs internet access.

Rust sources live in `src/`, Python workers in `python/`, Python tests in `tests/` and packaging scripts in `tools/`. Keep the packaged `python/` folder beside the executable.

For development, run `cargo fmt --check`, `cargo test --locked` and `python -B -m unittest discover`. Hardware-dependent checks are opt-in. [Contributing](CONTRIBUTING.md) covers testing and version tags.

## Songs and practice

- **Library** reads extracted song folders. Each should contain Info.dat, the chart data and audio. Pulsecut prefers a populated Steam Beat Saber custom library when detected. Override it with `--levels`.
- **Discover** searches BeatSaver, recommends ranked charts by star target and play style, checks for updates and browses Hitbloq pools. Downloads go into the selected library. Install only content you trust and have permission to use.
- **Play** supports Standard, One Saber, 90° and 360° charts, arcs, chains, variable jump speed and selected Mapping Extensions and Noodle Extensions features. Some custom effects and unusual chart mechanics differ from the original game.
- **Practice** lets you choose a starting beat, adjust speed and try a section again from the pause menu. Use the lane preview to line up the start with the pattern.
- **Optional local integration** reads supported profiles and replay folders from an existing installation. Set `$env:PULSECUT_GAME` to the folder containing Beat Saber.exe to override Steam detection. Set `$env:PULSECUT_OST` to an installed 1.47.0 game folder to read supported built-in packs. Cached indexes and previews live under `%LOCALAPPDATA%\Pulsecut`. The repository contains no commercial song packs.

## Sabers

The built-in saber uses a tapered blade and a metal grip. Put custom models in `CustomSabers` beside the executable. Pulsecut selects `BigThinSabre.saber` on first launch if present. See [ModelSaber](https://modelsaber.com/Sabers/?filter=name:BigThinSabre) for community models.

For supported custom sabers, Pulsecut reads the trail length and width from the adjacent installation’s Saber Factory cache or the model itself. Use **Sabers → Trail** to adjust them. Reset restores the model defaults. Custom shaders and particle systems are omitted.

## Controls

| Action | Input |
| --- | --- |
| Select in VR | Point and squeeze the trigger |
| Scroll a list | Aim at it and move the thumbstick, use the mouse wheel or drag the scrollbar |
| Desktop sabers | Move the mouse and hold the left or right button for the corresponding saber |
| Lean or duck on desktop | A and D to lean, S or left Ctrl to duck |
| Pause | Space or Esc during play |
| Review a replay | Left and right arrow keys seek ten seconds |

## Local replays

BeatLeader and ScoreSaber playback use recorded judgments where available and the saved final score. Older files without judgments can use simulated hits.

Enable **Player → Record replays** and finish a manual VR run. A clear or failure with recorded judgments and a chart identifier saves a **.bsor** beside the native **.pcut** in `PulsecutReplays`. Practice and autoplay do not produce these exports. Desktop runs can record PCUT only.

- Open **Replays** to review the native recording, or run `.\Pulsecut.exe --desktop --replay ".\PulsecutReplays\example.bsor"` with the matching chart installed.
- To view the export externally, open [BeatLeader's replay viewer](https://replayer.beatleader.com/) and choose the local BSOR file. The viewer needs the matching map. A generated or private chart may be unavailable by hash. A sample export passed the previous viewer’s decoder. Playback in the new viewer is unverified.
- The export identifies the recorder as Pulsecut and the player as **Local Player** with ID **0**. Treat both formats as private. Motion, timestamps, equipment, settings and chart information can still identify you. Opening a file with another service is your choice.

**Network use.** Selecting a chart can request public standings, artwork and ratings automatically. Discover sends search terms and map identifiers to external services. Network providers can see your IP address. Local scores and recordings stay on this PC. See [security notes](SECURITY.md).

## Gallery

The gallery uses simulated headset and controller poses with 4× MSAA. The replay GIF uses recorded movements. New installs default to 2× MSAA. The sabers shown are **BigThinSabre by BigKitten**, loaded locally with `--saber`. The model is not bundled. Select any image to see it at full resolution.

### First Light on Hard

![Red and blue BigThinSabre blades beside a wall and approaching notes on First Light](docs/screenshots/play.png)

### Find a section and practice it

Search without losing sight of the library. Move the start beat to preview the notes, then adjust tempo and note speed independently.

| VR search keyboard | Practice with a lane preview |
| --- | --- |
| ![Keyboard below the song library](docs/screenshots/keyboard.png) | ![Practice settings beside the upcoming pattern](docs/screenshots/practice.png) |
| **Modifiers** | **Reaction time and handedness** |
| ![Speed, energy and visibility options](docs/screenshots/modifiers.png) | ![Player settings and recording controls](docs/screenshots/player.png) |

### Arrange the HUD

Choose the counters you want, drag them around the sample notes and save a profile.

| Element list | Layout controls |
| --- | --- |
| ![Scrollable list of HUD counters](docs/screenshots/elements.png) | ![Selected combo counter with session and profile options](docs/screenshots/layout.png) |
| **Note and wall colors** | **Display settings** |
| ![Classic palette, accuracy dots and glow](docs/screenshots/colors.png) | ![Anti-aliasing, camera smoothing and menu size](docs/screenshots/display.png) |

### Set up your play space

Calibrate the controller end before setting floor level. Use Recenter to set your standing position and forward direction.

| Controller offsets | Room calibration |
| --- | --- |
| ![Independent left and right grip settings](docs/screenshots/offsets.png) | ![Standing position, direction and floor controls](docs/screenshots/reset-view.png) |

## Credits and license

Thanks to **Umbranox and the ChroViewer community**, **Caeden117 and ChroMapper contributors**, **NotNic and NotCounters contributors**, the Beat Saber modding community and everyone who builds the maps and tools behind this project. See [credits and attribution](NOTICE.md) for the full list of references, adapted components and license notices.

Pulsecut is an independent community project. [GPL-2.0-only](LICENSE) applies to the game source. Third-party materials retain their own licenses.
