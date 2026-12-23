"""Build the original First Light exercise. No downloaded music or charts."""
import json
import math
from array import array
from pathlib import Path
import random
import subprocess

RATE = 24000
BEATS = 80


def synth(folder):
    samples = array("h")
    rng = random.Random(41)
    for i in range(BEATS * RATE // 2):
        beat, tick = divmod(i, RATE // 2)
        t = tick / RATE
        bass = [55, 82.407, 65.406, 73.416][beat // 4 % 4]
        step = [0, 7, 12, 15, 19, 15, 12, 7][beat * 2 % 8 + int(t >= .25)]
        u = t % .25
        kick = math.sin(math.tau * (47 * t + 2 * (1 - math.exp(-60*t))))
        noise = rng.uniform(-1, 1)
        lead = 4 * bass * 2 ** (step / 12)
        tone = math.sin(math.tau * lead * u) + .23 * math.sin(math.tau * lead * 2 * u)
        value = .36 * kick * math.exp(-16*t)
        value += .22 * math.sin(math.tau * bass*t) * math.exp(-8*t)
        value += .17 * tone * math.exp(-13*u) * min(1, u * 250)
        value += noise * (.09 * math.exp(-95*u) + (beat % 2)*.16*math.exp(-25*t))
        samples.append(int(30000 * value * min(1, (BEATS - i*2/RATE)/6)))
    subprocess.run(["ffmpeg", "-v", "error", "-f", "s16le", "-ar", str(RATE),
                    "-ac", "1", "-i", "pipe:0", "-c:a", "libvorbis", "-q:a", "5",
                    str(folder/"first.ogg")], input=samples.tobytes(), check=True)


def demo(folder: Path):
    folder.mkdir(parents=True)
    synth(folder)
    charts = []
    for difficulty, rank, stride in (("Easy", 1, 2), ("Hard", 5, 1)):
        notes, walls = [], []
        for i in range(128 // stride):
            hand = i % 2
            pair = i // 2
            lane = [1, 0, 0, 1, 1, 0, 1, 1][pair % 8]
            if hand:
                lane = 3 - lane
            notes.append(dict(_time=8+i*stride/2, _lineIndex=lane,
                              _lineLayer=pair % 2, _type=hand,
                              _cutDirection=8 if stride == 2 else (1 - pair % 2)))
        if stride == 1:
            for beat in (8, 24, 40, 56):
                walls.append(dict(_time=beat, _lineIndex=0, _type=0, _duration=1.25, _width=1))
        file = difficulty + ".dat"
        (folder/file).write_text(json.dumps(dict(_version="2.2.0", _notes=notes,
                                 _obstacles=walls, _events=[])))
        charts.append(dict(_difficulty=difficulty, _difficultyRank=rank, _beatmapFilename=file,
                           _noteJumpMovementSpeed=10, _noteJumpStartBeatOffset=0))
    info = dict(_version="2.1.0", _songName="First Light", _songSubName="",
                _songAuthorName="Pulsecut", _levelAuthorName="Pulsecut", _beatsPerMinute=120,
                _songFilename="first.ogg", _songTimeOffset=0, _previewStartTime=4,
                _previewDuration=16, _environmentName="DefaultEnvironment",
                _difficultyBeatmapSets=[dict(_beatmapCharacteristicName="Standard",
                                             _difficultyBeatmaps=charts)])
    (folder/"Info.dat").write_text(json.dumps(info, indent=2))
