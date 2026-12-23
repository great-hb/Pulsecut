# Pulsecut

[![Windows build](https://github.com/great-hb/Pulsecut/actions/workflows/windows.yml/badge.svg)](https://github.com/great-hb/Pulsecut/actions/workflows/windows.yml)   [Download](https://github.com/great-hb/Pulsecut/releases/latest)   [Build from source](#build-from-source)   [Controls](#controls)   [Replay export](#local-replays)   [Gallery](#gallery)   [Credits](NOTICE.md)

Pulsecut is a standalone Windows rhythm game built in Rust with OpenXR and OpenGL. Play custom charts with tracked controllers, practice a difficult pattern at reduced speed or watch a replay on the desktop. The package includes **First Light**, a 40-second track with Easy and Hard charts.

![Peak difficulty countdown, blue arcs and walls in Rift on Expert+](docs/replay.gif)

**Rift** mapped by VoltageO (Expert+).

![First Light in the Pulsecut song library, with setup controls on the left and the leaderboard on the right](docs/screenshots/browse.png)

**Scores and recordings stay local.** Pulsecut can display public leaderboards and play replays without signing in. It does not submit scores.

## Installation

### Requirements

- Windows x64 with current graphics drivers
- [Python 3.13 x64](https://www.python.org/downloads/windows/) and [FFmpeg](https://ffmpeg.org/download.html) with libvorbis support, both on `PATH`
- For VR, an active OpenXR runtime for your headset
- For rating counters, the [.NET 10 runtime](https://dotnet.microsoft.com/download/dotnet/10.0)

### Quick start

1. Download [**Pulsecut-windows-x64.zip**](https://github.com/great-hb/Pulsecut/releases/latest) and extract it to a writable folder.
2. Open PowerShell in the folder containing `Pulsecut.exe` and run `python -m pip install -r requirements.txt`.
3. Launch **Pulsecut.exe** for VR or **Play Desktop.cmd** for keyboard and mouse.
4. Select **First Light**, choose a difficulty and press **Play**.

If Pulsecut opens an existing song library, run `.\Pulsecut.exe --desktop --levels .\CustomLevels` to try the bundled charts.

Pulsecut's Python workers ignore user-site packages. If you use a virtual environment, launch the game from the same activated terminal.

### Development builds

Download the **Pulsecut-windows-x64** artifact from a successful [Windows build on main](https://github.com/great-hb/Pulsecut/actions/workflows/windows.yml?query=branch%3Amain). Extract the artifact, then follow the installation steps with the ZIP inside.

To verify a release, compare the output of `Get-FileHash .\Pulsecut-windows-x64.zip` with the published SHA-256 checksum.

## Build from source

Install [Git](https://git-scm.com/download/win), [stable Rust](https://rustup.rs/) for x64 MSVC and Visual Studio Build Tools with **Desktop development with C++** and a Windows SDK. Install the Python and FFmpeg prerequisites above. Use the [.NET 10 SDK](https://dotnet.microsoft.com/download/dotnet/10.0) for the full build.

```powershell
git clone https://github.com/great-hb/Pulsecut.git
cd Pulsecut
python -m pip install -r requirements.txt
.\build.cmd
```

The first build requires internet access. The build script verifies the Khronos OpenXR loader, builds the rating helper and tests both **First Light** charts. Extract `target\Pulsecut-windows-x64.zip` to play. Use `.\build.cmd --skip-counters` to omit the .NET dependency.

See [Contributing](CONTRIBUTING.md) for tests and release instructions.

## Songs and practice

- **Library** reads extracted song folders. Each should contain Info.dat, the chart data and audio. Pulsecut prefers a populated Steam Beat Saber custom library when detected. Override it with `--levels`.
- **Discover** searches BeatSaver, recommends ranked charts by star target and play style, checks for updates and browses Hitbloq pools. Downloads go into the selected library. Install only content you trust and have permission to use.
- **Play** supports Standard, One Saber, 90° and 360° charts, arcs, chains, variable jump speed and selected Mapping Extensions and Noodle Extensions features. Some custom effects and unusual chart mechanics differ from the original game.
- **Practice** lets you choose a starting beat, adjust speed and try a section again from the pause menu. Use the lane preview to line up the start with the pattern.
- **Optional local integration** reads supported profiles and replay folders from an existing installation. Set `$env:PULSECUT_GAME` to the folder containing Beat Saber.exe to override Steam detection. Set `$env:PULSECUT_OST` to an installed 1.47.0 game folder to read supported built-in packs. Cached indexes and previews live under `%LOCALAPPDATA%\Pulsecut`.

To open a specific library or validate its charts without a headset, use these commands.

```powershell
.\Pulsecut.exe --levels "C:\Maps\CustomLevels"
.\Pulsecut.exe --check --levels "C:\Maps\CustomLevels"
```

### Chart compatibility

**Environments are not implemented.** All charts use the same play space.

Pulsecut targets the same scoring as Beat Saber on supported charts. Two limitations can affect comparisons.

- **Noodle Extensions.** Pulsecut supports player root motion. It skips individual head and hand track targets and animation points that depend on live `base…` values. Objects on maps using these features can move differently.
- **Motion verification.** In tests with variable jump speed, five chain links across *Badly* and *KILLSHOT* registered one frame early when Pulsecut reconstructed cuts from recorded poses. This discrepancy has only been observed during replay reconstruction. Normal replay viewing uses the saved judgments when available.

### 1.47.0 rules

**Player → 1.47.0 rules** controls when early rotation events take effect. For example, if a chart places a note and an early 30° right turn on beat 16, the switch determines where that note appears.

| Setting | Note on beat 16 |
| --- | --- |
| Off (default, Beat Saber 1.44.1) | The note stays in the original direction. The turn applies after beat 16. |
| On (Beat Saber 1.47.0) | The note appears 30° to the right. The turn includes beat 16. |

Late rotations apply after their beat in both modes. A clockwise opening turn at beat zero also applies to objects on beat zero in both modes. Charts without rotation events play the same either way. Both modes support variable note jump speed and higher walls in version 4 charts.

Built-in songs added after 1.44.1 and the updated 90° and 360° Expert+ charts for *POP/STARS* always use 1.47.0 rules, even with the switch off.

## Sabers

The built-in saber uses a tapered blade and a metal grip. Put custom models in `CustomSabers` beside the executable. The screenshots use **BigThinSabre by BigKitten**. If you have a copy, place it at `CustomSabers\BigThinSabre.saber` before first launch to select it automatically. You can find other community models on [ModelSaber](https://modelsaber.com/Sabers/).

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
- To view the export externally, open [BeatLeader's replay viewer](https://replayer.beatleader.com/) and choose the local BSOR file. The viewer needs the matching map. A generated or private chart may be unavailable by hash. Compatibility with the current web viewer is unverified.
- The export identifies the recorder as Pulsecut and the player as **Local Player** with ID **0**.

**Network use.** Selecting a chart can request public standings, artwork and ratings automatically. Discover sends search terms and map identifiers to external services. Network providers can see your IP address. Local scores and recordings stay on this PC. See [security notes](SECURITY.md).

## Gallery

The gallery uses simulated headset and controller poses with 4× MSAA. The replay GIF uses recorded movements. New installs default to 2× MSAA. Screenshots feature **BigThinSabre by BigKitten**, loaded locally with `--saber`. The model is not bundled.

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

## How I used AI

I used AI throughout development to write code, track down bugs and build tests. A lot of the work went into small details, like figuring out why a chain link registered a frame early in a replay. Being able to test ideas against hundreds of recordings made that kind of investigation practical. Without AI, I wouldn't have had enough time to build Pulsecut at this scale on my own.

## Credits and license

Thanks to **Umbranox and the ChroViewer community**, **Caeden117 and ChroMapper contributors**, **NotNic and NotCounters contributors**, the Beat Saber modding community and everyone who builds the maps and tools behind this project. See [credits and attribution](NOTICE.md) for the full list of references, adapted components and license notices.

Pulsecut is an independent community project. [GPL-2.0-only](LICENSE) applies to the game source. Third-party materials retain their own licenses.
