# Pulsecut

[![Windows build](https://github.com/great-hb/Pulsecut/actions/workflows/windows.yml/badge.svg)](https://github.com/great-hb/Pulsecut/actions/workflows/windows.yml)   [Download](https://github.com/great-hb/Pulsecut/releases/latest)   [Build from source](#build-from-source)   [Controls](#controls)   [Replay export](#local-replays)   [Gallery](#gallery)   [Credits](NOTICE.md)

Pulsecut is a standalone Windows rhythm game built in Rust with OpenXR and OpenGL. Play custom charts with tracked controllers, practice a difficult pattern at reduced speed or watch a replay on the desktop. The package includes **Demo song**, a 40-second track with Easy and Hard charts.

![Peak difficulty countdown, blue arcs and walls in Rift on Expert+](docs/replay.gif)

**Rift** mapped by VoltageO (Expert+).

![Demo song in the Pulsecut song library, with setup controls on the left and the leaderboard on the right](docs/screenshots/browse.png)

**Scores and recordings stay local.** Pulsecut can display public leaderboards and play replays without signing in. It does not submit scores.

## Installation

### Requirements

- Windows 10 or 11 x64 with current graphics drivers
- For VR, an active OpenXR runtime for your headset

Everything else is included in the ZIP.

### Quick start

1. Download [**Pulsecut-windows-x64.zip**](https://github.com/great-hb/Pulsecut/releases/latest) and extract it to a writable folder.
2. Launch **Pulsecut.exe** for VR or **Play Desktop.cmd** for keyboard and mouse.
3. Select a song, choose a difficulty and press **Play**.

Pulsecut opens a detected Beat Saber library or starts with **Demo song**. To switch folders, use **Settings → Songs**. If you have no playlists yet, **Open library** takes you there directly. Choose **Pulsecut songs** for the bundled charts.

### Development builds

Download the **Pulsecut-windows-x64** artifact from a successful [Windows build on main](https://github.com/great-hb/Pulsecut/actions/workflows/windows.yml?query=branch%3Amain). Extract the artifact, then follow the installation steps with the ZIP inside.

To verify a release, compare the output of `Get-FileHash .\Pulsecut-windows-x64.zip` with the published SHA-256 checksum.

## Build from source

Install [Git](https://git-scm.com/download/win), [Rust](https://rustup.rs/) for x64 MSVC and Visual Studio Build Tools with **Desktop development with C++** and a Windows SDK.

```powershell
git clone https://github.com/great-hb/Pulsecut.git
cd Pulsecut
.\build.cmd
```

The first build requires internet access. The build script downloads and verifies the Khronos OpenXR loader and tests both **Demo song** charts. Extract `target\Pulsecut-windows-x64.zip` to play.

See [Contributing](CONTRIBUTING.md) for tests and release instructions.

## Songs and practice

- **Library** reads extracted song folders. Each should contain Info.dat, the chart data and audio. **Settings → Songs** lists the libraries it finds from Steam, Meta and BSManager. Select **Browse** to open any other folder. Pulsecut remembers your choice.
- **New playlist** starts a playlist with the selected song. Once you have playlists, open **Playlists** to create another or edit your own. Select a cover above the library to play the songs in playlist order.
- **Discover** searches BeatSaver, recommends ranked charts by star target and play style, checks for updates and browses Hitbloq pools. Drag either end of a range to narrow the results. Downloads go into the selected library.
- **Leaderboards** scroll independently of the song list. Select a score for a breakdown or use its play button to watch the replay. Returning from playback keeps your place.
- **Play** supports Standard, One Saber, 90° and 360° charts, arcs, chains, variable jump speed and selected Mapping Extensions and Noodle Extensions features. Some custom effects and unusual chart mechanics differ from the original game.
- **Practice** lets you choose a starting beat, adjust speed and try a section again from the pause menu. Use the lane preview to line up the start with the pattern.
- **Hit sounds** play when you cut a note. In **Settings → Audio**, choose **On beat** under **Hit sounds** to follow the chart timing. The default offset is 185 ms. Increase it to play the sound earlier.
- **Optional local integration** reads player settings and replay folders from an existing installation. Set `$env:PULSECUT_GAME` to the folder containing Beat Saber.exe to override Steam detection. Set `$env:PULSECUT_OST` to an installed 1.47.0 game folder to read supported built-in packs. Cached indexes and previews live under `%LOCALAPPDATA%\Pulsecut`.

To open a library for one launch or validate its charts without a headset, use these commands.

```powershell
.\Pulsecut.exe --levels "C:\Maps\CustomLevels"
.\Pulsecut.exe --check --levels "C:\Maps\CustomLevels"
```

### Chart compatibility

**Environments are not implemented.** All charts use the same play space.

### Scoring and hitboxes

Pulsecut aims for 1:1 scoring with Beat Saber on supported charts. Cuts are judged with the same boxes as Beat Saber 1.44.1, and changing the size of the note model doesn't change them.

| Object | Good cut (width × height × depth) | Bad cut |
| --- | --- | --- |
| Arrow notes | 0.8 × 0.5 × 1.0 m, reaching 0.75 m toward the player and 0.25 m behind the note | 0.35 m cube |
| Dot notes | 0.8 × 0.8 × 1.0 m, with the same reach | 0.35 m cube |
| Chain links | 0.8 × 0.2 × 1.0 m, with the same reach | 0.35 × 0.1 × 0.35 m |
| Notes in Pro Mode | 0.5 m cubes at the note, 0.5 m in front of it and along the path it moved since the last frame | The same cubes without the one in front |
| Bombs | | Within 0.18 m of the center |

- A cut needs a saber speed above 2 m/s. Its direction must be within 60° of the arrow, or 40° with Strict Angles. Dot notes and chain links accept any direction.
- The path of the blade between two frames is tested, so a fast swing can't skip over a note.
- Small Notes scales the boxes to 75%, and the bad cut box of chain links to 50%.
- A wall counts as hit when the player's head is inside it.
- In charts with variable jump speed, chain links get deeper boxes as the speed changes. Beat Saber reuses link objects without resetting those boxes, and Pulsecut reproduces that too.

### Known differences

For Noodle Extensions maps, Pulsecut supports player root motion. It skips individual head and hand track targets and animation points that depend on live `base…` values. Objects on maps using these features can move differently.

### 1.47.0 rules

**Player → 1.47.0 rules** controls when early rotation events take effect. For example, if a chart places a note and an early 30° right turn on beat 16, the switch determines where that note appears.

| Setting | Note on beat 16 |
| --- | --- |
| Off (default, Beat Saber 1.44.1) | The note stays in the original direction. The turn applies after beat 16. |
| On (Beat Saber 1.47.0) | The note appears 30° to the right. The turn includes beat 16. |

Late rotations apply after their beat in both modes. A clockwise opening turn at beat zero also applies to objects on beat zero in both modes. Charts without rotation events play the same either way. Both modes support variable note jump speed and higher walls in version 4 charts.

Built-in songs added after 1.44.1 and the updated 90° and 360° Expert+ charts for *POP/STARS* always use 1.47.0 rules. While one of them is selected, the switch is gray and stays on.

## Performance

Pulsecut and Beat Saber 1.44.1 played the same replay on the same PC, at the same headset resolution and with Beat Saber's lowest graphics settings. Both held 120 Hz. The numbers are averages per headset frame over 60 seconds of *Cinderella* on Expert+. Each row is the mean of three runs.

| | CPU time | GPU time | Memory |
| --- | --- | --- | --- |
| Beat Saber, lowest settings | 9.35 ms | 0.65 ms | 2,311 MB |
| Pulsecut, no antialiasing, desktop mirror off | 2.93 ms | 0.22 ms | 163 MB |
| Pulsecut, 2× MSAA, desktop mirror on | 3.53 ms | 0.42 ms | 181 MB |
| Pulsecut, 2× MSAA, desktop mirror off (default) | 3.06 ms | 0.30 ms | 164 MB |

At its default settings, Pulsecut used about 67% less CPU time, 54% less GPU time and 93% less memory than Beat Saber.

Part of the difference comes from what each game draws. Beat Saber's lowest settings still include the environment, lights, particles and a desktop window.

CPU time is added up over all threads, so it can exceed the 8.33 ms between frames. Memory is the peak working set.

<details>
<summary>Test setup</summary>

- RTX 4070 SUPER, Core i5-13500 and a Quest headset over Link at 120 Hz, 2720 × 2736 pixels per eye
- Desktop windows at 1920 × 1080 where shown
- Beat Saber with antialiasing, mirrors, bloom, smoke and screen distortion off, walls on low and environment effects set to No Effects. The HUD, arcs and short saber trails stayed on.
- A Beat Saber install with BeatLeader for replay playback, the libraries it needs and a small measurement plugin. No performance mods were installed.
- Fixed camera facing the notes in both games
- CPU and GPU time read from Windows for each game's process

</details>

## Sabers and hit score profiles

The built-in saber uses a tapered blade and a metal grip. Pulsecut creates two folders beside the executable for your own files. Restart after adding files.

| Files | Folder | Where to choose |
| --- | --- | --- |
| Sabers (`.saber`, `.whacker`) | `CustomSabers` | **Sabers → Saber** |
| HitScoreVisualizer profiles (`.json`) | `HitScoreVisualizer` | **Player → Hit score profile** |

To use other folders, close Pulsecut and set `saberFolder` or `hsvFolder` in `pulsecut-settings.json`, which is created when you first change a setting. Write each backslash twice.

```json
"saberFolder": "D:\\Beat Saber\\CustomSabers",
"hsvFolder": "D:\\Beat Saber\\UserData\\HitScoreVisualizer"
```

You can find community sabers on [ModelSaber](https://modelsaber.com/Sabers/).

For supported custom sabers, Pulsecut reads the trail length and width from the model, or from the Saber Factory cache when the models are in a Beat Saber installation. Use **Sabers → Trail** to adjust them while the preview shows the saber with its trail. Reset restores the model defaults. Custom shaders and particle systems are omitted.

## Controls

| Action | Input |
| --- | --- |
| Select in VR | Point and squeeze the trigger |
| Scroll a list | Aim at it and move the thumbstick, use the mouse wheel or drag the scrollbar |
| Start or stop a song preview | Point at the selected song’s cover and select the playback icon |
| Show VR on the monitor | Turn on **Settings → Display → Mirror headset** or toggle **Mirror** while paused |
| Desktop sabers | Move the mouse and hold the left or right button for the corresponding saber |
| Lean or duck on desktop | A and D to lean, S or left Ctrl to duck |
| Pause | Space or Esc during play |
| Review a replay | Left and right arrow keys seek ten seconds |

## Local replays

BeatLeader and ScoreSaber playback use recorded judgments where available and the saved final score. Older files without judgments can use simulated hits.

Enable **Player → Record replays** and finish a manual VR run. A clear or failure with recorded judgments and a chart identifier saves a **.bsor** beside the native **.pcut** in `PulsecutReplays`. Practice and autoplay do not produce these exports. Desktop runs can record PCUT only.

- Open **Replays** to review the native recording, or run `.\Pulsecut.exe --desktop --replay ".\PulsecutReplays\example.bsor"` with the matching chart installed.
- To view the export externally, open [BeatLeader's replay viewer](https://replayer.beatleader.com/) and choose the local BSOR file. The viewer needs the matching map.
- The export identifies the recorder as Pulsecut and the player as **Local Player** with ID **0**.

Score submission would be possible in principle with provider approval and a separate integration. It is outside this project's scope.

**Network use.** Selecting a chart can request public standings, artwork and ratings automatically. Discover sends search terms and map identifiers to external services. See [security notes](SECURITY.md).

## Gallery

The saber in the screenshots is **BigThinSabre by BigKitten**, which is not bundled.

### Demo song on Hard

![Red and blue BigThinSabre blades beside a wall and approaching notes on Demo song](docs/screenshots/play.png)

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
| ![Classic palette, RGB sliders and accuracy dots](docs/screenshots/colors.png) | ![Headset quality, menu size, desktop mirror and camera smoothing](docs/screenshots/display.png) |

### Tune sabers and sounds

Watch the trail change as you adjust it, and choose when you hear your hits.

| Saber and trail preview | Audio settings |
| --- | --- |
| ![Trail controls beside a hologram of the saber](docs/screenshots/sabers.png) | ![Output device, music volume and hit sound timing](docs/screenshots/audio.png) |

### Set up your play space

Calibrate the controller end before setting floor level. Use Recenter to set your standing position and forward direction.

| Controller offsets | Room calibration |
| --- | --- |
| ![Independent left and right grip settings](docs/screenshots/offsets.png) | ![Standing position, direction and floor controls](docs/screenshots/reset-view.png) |

## How I used AI

I used AI heavily throughout the project. It wouldn't be possible to make this and rapidly prototype without it.

## Credits and license

Thanks to **Umbranox and the ChroViewer community**, **Caeden117 and ChroMapper contributors**, **NotNic and NotCounters contributors**, the Beat Saber modding community and everyone who builds the maps and tools behind this project. See [credits and attribution](NOTICE.md) for the full list of references, adapted components and license notices.

Pulsecut is an independent community project. [GPL-2.0-only](LICENSE) applies to the game source. Third-party materials retain their own licenses.
