#!/usr/bin/env python3
"""Read local ScoreSaber replay files and emit the Pulsecut JSON shape."""

import json
import lzma
import math
import re
import struct
import sys
from functools import lru_cache
from pathlib import Path


# Layout references: chroviewer-main/src/core/replay/parse-scoresaber.ts,
# scoresaber-mod-main/src/Features/Replays/Format/ReplayFileReader.cs, and
# target/pair.py (the older local "ScoreSaber Replay\r\n" .dat wrapper).
NEW_HEADER = "ScoreSaber Replay 👌🤠\r\n".encode("utf-8")
OLD_HEADER = b"ScoreSaber Replay\r\n"
LEGACY_LZMA_MAGIC = b"\x5d\x00\x00\x80"
EXTENSION_MAGIC = 0x31585353  # SSX1
MAX_FILE_BYTES = 128 * 1024 * 1024
MAX_REPLAY_BYTES = 128 * 1024 * 1024
MAX_LZMA_MEMORY = 96 * 1024 * 1024
MAX_ITEMS = 500_000
MAX_LIST_FILES = 10_000
MAX_STRING_BYTES = 1024 * 1024
MAX_PROFILE_BYTES = 32 * 1024


class ReplayError(ValueError):
    pass


class Reader:
    def __init__(self, data, start=0, end=None):
        self.data = data
        self.pos = start
        self.end = len(data) if end is None else end
        if start < 0 or self.end < start or self.end > len(data):
            raise ReplayError("invalid replay section bounds")

    def need(self, size):
        if size < 0 or self.pos + size > self.end:
            raise ReplayError("truncated replay data")

    def unpack(self, fmt):
        size = struct.calcsize(fmt)
        self.need(size)
        values = struct.unpack_from(fmt, self.data, self.pos)
        self.pos += size
        return values

    def i32(self):
        return self.unpack("<i")[0]

    def u8(self):
        return self.unpack("<B")[0]

    def f32(self):
        value = self.unpack("<f")[0]
        if not math.isfinite(value):
            raise ReplayError("replay contains a non-finite number")
        return value

    def string(self):
        length = self.i32()
        if length < 0 or length > MAX_STRING_BYTES:
            raise ReplayError("invalid replay string length")
        self.need(length)
        try:
            value = self.data[self.pos:self.pos + length].decode("utf-8", "strict")
        except UnicodeDecodeError as exc:
            raise ReplayError("replay contains invalid UTF-8") from exc
        self.pos += length
        return value

    def count(self, minimum_item_bytes=0):
        count = self.i32()
        if count < 0 or count > MAX_ITEMS:
            raise ReplayError("invalid replay item count")
        if minimum_item_bytes and count * minimum_item_bytes > self.end - self.pos:
            raise ReplayError("truncated replay list")
        return count


def _decompress(stream):
    if len(stream) < 13:
        raise ReplayError("truncated LZMA stream")
    declared = int.from_bytes(stream[5:13], "little")
    unknown_size = 0xFFFFFFFFFFFFFFFF
    if declared != unknown_size and declared > MAX_REPLAY_BYTES:
        raise ReplayError("replay expands beyond the size limit")
    size = None if declared == unknown_size else declared
    try:
        try:
            return _expand(stream, size)
        except lzma.LZMAError:
            if size is None:
                raise
            # Older recordings store the size and also write an end marker,
            # which the decoder only accepts when the size is left open.
            return _expand(stream[:5] + b"\xff" * 8 + stream[13:], size)
    except lzma.LZMAError as exc:
        raise ReplayError("invalid or over-limit LZMA stream") from exc


def _expand(stream, size):
    decoder = lzma.LZMADecompressor(
        format=lzma.FORMAT_ALONE, memlimit=MAX_LZMA_MEMORY
    )
    output = bytearray()
    pending = stream
    while True:
        room = MAX_REPLAY_BYTES + 1 - len(output)
        if room <= 0:
            raise ReplayError("replay expands beyond the size limit")
        chunk = decoder.decompress(pending, max_length=room)
        output.extend(chunk)
        if len(output) > MAX_REPLAY_BYTES:
            raise ReplayError("replay expands beyond the size limit")
        if decoder.eof:
            if decoder.unused_data:
                raise ReplayError("trailing data after LZMA stream")
            break
        if decoder.needs_input:
            raise ReplayError("truncated LZMA stream")
        pending = b""
    if size is not None and len(output) != size:
        raise ReplayError("LZMA size does not match replay payload")
    return bytes(output)


def _version_tuple(version):
    match = re.match(r"^(\d+)\.(\d+)\.(\d+)(?:\.|$)", version)
    if not match:
        raise ReplayError("invalid ScoreSaber replay version")
    return tuple(int(part) for part in match.groups())


def _parse_metadata(reader):
    version = reader.string()
    parts = _version_tuple(version)
    if parts > (3, 1, 0):
        raise ReplayError("unsupported ScoreSaber replay version")
    level_id = reader.string()
    difficulty = reader.i32()
    characteristic = reader.string()
    reader.string()  # Environment
    modifiers = [reader.string() for _ in range(reader.count(4))]
    # InitData.noteJumpValue can be a fixed duration or a beat offset.
    # Use it only when the independent jump distance confirms its units.
    spawn_value = reader.f32()
    left_handed = bool(reader.u8())
    initial_height = reader.f32()
    reader.f32()  # Room rotation
    room_center = reader.unpack("<3f")
    if not all(math.isfinite(value) for value in room_center):
        raise ReplayError("replay metadata contains a non-finite number")
    fail_time = reader.f32()
    if parts >= (3, 1, 0):
        reader.string()  # Game version
        reader.string()  # Plugin version
        reader.string()  # Platform
    return {
        "version": version,
        "fail_time": fail_time,
        "level_id": level_id,
        "difficulty": difficulty,
        "characteristic": characteristic,
        "modifiers": modifiers,
        "height": initial_height,
        "spawnValue": spawn_value if math.isfinite(spawn_value) else None,
        "left_handed": left_handed,
        "version3_events": parts != (2, 0, 0),
    }


def _hsv_binary(payload):
    """Decode the scoresaber.hsv-config v1 extension (HsvReplayConfigCodec)."""
    if not 7 <= len(payload) <= 8192:
        raise ReplayError("invalid HSV size")
    r = Reader(payload)

    def u16():
        return r.unpack("<H")[0]

    def string():
        n = u16()
        if n > 512:
            raise ReplayError("HSV string too long")
        r.need(n)
        r.pos += n
        return payload[r.pos - n:r.pos].decode("utf-8", "strict")

    def color():
        return {k: r.u8() / 255 for k in "rgba"}

    def colored():
        return {"text": string(), "color": color()}

    def judgment():
        return {"threshold": u16(), **colored(), "fade": bool(r.u8())}

    def array(decode):
        n = r.u8()
        if n > 32:
            raise ReplayError("too many HSV entries")
        return [decode() for _ in range(n)]

    out = {"majorVersion": r.u8(), "minorVersion": r.u8(), "patchVersion": r.u8(),
           "displayMode": r.u8()}
    flags = r.u8()
    for mask, key in ((1, "fixedPosition"), (2, "targetPositionOffset")):
        if flags & mask:
            out[key] = {axis: r.f32() for axis in "xyz"}
    out["doIntermediateUpdates"] = bool(flags & 4)
    out["assumeMaxPostSwing"] = bool(flags & 8)
    out["randomizeBadCutDisplays"] = bool(flags & 32)
    out["randomizeMissDisplays"] = bool(flags & 64)
    out["timeDependenceDecimalPrecision"] = r.u8()
    out["timeDependenceDecimalOffset"] = r.u8()
    out["judgments"] = array(judgment)
    out["chainHeadJudgments"] = array(judgment)
    if flags & 16:
        out["chainLinkDisplay"] = colored()
    for key in ("beforeCutAngleJudgments", "accuracyJudgments", "afterCutAngleJudgments"):
        out[key] = array(lambda: {"threshold": u16(), "text": string()})
    out["timeDependenceJudgments"] = array(lambda: {"threshold": r.f32(), "text": string()})
    out["badCutDisplays"] = array(lambda: {**colored(), "type": r.u8()})
    out["missDisplays"] = array(colored)
    if r.pos != r.end:
        raise ReplayError("unexpected bytes in HSV")
    return out


def _wall_penalties(contacts):
    """Entry times that cost combo, given (enter, exit) for every wall.

    Walls entered before the head left the previous ones share a penalty.
    """
    result, last = [], None
    for enter, leave in sorted(contacts):
        if last is None or (enter >= last[1] and enter != last[0]):
            result.append(enter)
            last = enter, leave
        else:
            last = last[0], max(last[1], leave)
    return result


def _parse_extension(data, offset):
    result = {"jump": 0.0, "hsv": False, "profile": None}
    if offset == 0:
        return result
    reader = Reader(data, offset)
    if reader.i32() != EXTENSION_MAGIC or reader.i32() != 1:
        return result
    count = reader.count(12)
    if count > 128:
        raise ReplayError("too many replay extensions")
    for _ in range(count):
        ident = reader.string()
        version = reader.i32()
        length = reader.i32()
        if length < 0:
            raise ReplayError("invalid replay extension length")
        reader.need(length)
        payload = data[reader.pos:reader.pos + length]
        reader.pos += length
        if version != 1:
            continue
        if ident == "scoresaber.play-settings" and length >= 8:
            jump = struct.unpack_from("<f", payload, 4)[0]
            if math.isfinite(jump):
                result["jump"] = jump
        elif ident == "scoresaber.wall-events":
            walls = Reader(payload)
            contacts = []
            for _ in range(walls.count(36)):
                contacts.append((walls.f32(), walls.f32()))
                walls.pos += 28
            result["walls"] = _wall_penalties(contacts)
        elif ident == "scoresaber.pause-events" and length >= 4:
            pause = Reader(payload)
            events = []
            for _ in range(pause.count(28)):
                time, ms, _, _ = pause.unpack("<fqqq")
                if math.isfinite(time) and 0 < ms <= 86400000:
                    events.append([time, ms / 1000])
            result["pauses"] = sorted(events)
        elif ident == "scoresaber.hsv-config":
            result["hsv"] = True
            if 0 < length <= MAX_PROFILE_BYTES:
                try:
                    profile = (json.loads(payload.decode("utf-8-sig", "strict"))
                               if payload.lstrip().startswith(b"{") else _hsv_binary(payload))
                    if isinstance(profile, dict):
                        result["profile"] = profile
                except (UnicodeDecodeError, json.JSONDecodeError, ReplayError, RecursionError):
                    pass
    return result


def _schedule(reader, version3):
    # The fixed-size note ID includes the scheduled beat. Skip the contact,
    # swing ratings and outcome, which are not inputs to the simulation.
    stride = 177 if version3 else 101
    out = []
    for _ in range(reader.count(stride)):
        start = reader.pos
        beat = reader.f32()
        y, x, color, _direction = reader.unpack("<4i")
        gameplay = reader.i32() if version3 else 0
        out.append([beat, x, y, color, gameplay])
        reader.pos = start + stride
    return out


def _judgments(reader):
    # V3 has a 32-byte note ID and a 145-byte event. Keep file order,
    # including stacks whose follow-through finishes in a different frame.
    notes = []
    for _ in range(reader.count(177)):
        start = reader.pos
        beat = reader.f32()
        reader.pos = start + 12
        hand = reader.i32()
        reader.pos = start + 24
        kind = reader.i32()
        reader.pos = start + 32
        event = reader.i32()
        if not 1 <= event <= 4:
            raise ReplayError("unsupported ScoreSaber judgment")
        reader.pos = start + 85
        if event == 1:
            distance = reader.f32()
            reader.pos += 4  # Direction deviation.
            before, after = reader.f32(), reader.f32()
        else:
            distance = before = after = 0.0
            reader.pos += 16
        time = reader.f32()
        notes.append([time, kind, event, distance, before, after, beat, hand])
        reader.pos = start + 177
    return notes


def _parse_structured(data, include_frames, judgments=False):
    if len(data) < 36:
        raise ReplayError("replay pointer table is truncated")
    pointers = struct.unpack_from("<9i", data, 0)
    if pointers[0] < 36 or any(p < 0 or p > len(data) for p in pointers[:8]):
        raise ReplayError("replay pointer is out of bounds")
    if any(pointers[i] < pointers[i - 1] for i in range(1, 8)):
        raise ReplayError("replay pointers are not ordered")
    if pointers[8] != 0 and not (pointers[7] <= pointers[8] < len(data)):
        raise ReplayError("replay extension pointer is out of bounds")

    metadata = _parse_metadata(Reader(data, pointers[0], pointers[1]))
    if judgments:
        if not metadata["version3_events"]:
            raise ReplayError("score audit requires ScoreSaber v3 note types")
        metadata["judgments"] = _judgments(Reader(data, pointers[3], pointers[4]))
    poses_reader = Reader(data, pointers[1], pointers[2])
    pose_count = poses_reader.count(92)
    frames = [] if include_frames else None
    pose_times = []
    for _ in range(pose_count):
        vals = poses_reader.unpack("<21fif")
        coords = vals[:21]
        time = vals[22]
        if not all(math.isfinite(value) for value in coords) or not math.isfinite(time):
            raise ReplayError("replay pose contains a non-finite number")
        pose_times.append(time)
        if include_frames:
            frames.append([time, *coords])

    heights_reader = Reader(data, pointers[2], pointers[3])
    height_count = heights_reader.count(8)
    heights = []
    height_times = []
    for _ in range(height_count):
        height, time = heights_reader.unpack("<ff")
        if not math.isfinite(height) or not math.isfinite(time):
            raise ReplayError("replay height contains a non-finite number")
        height_times.append(time)
        if include_frames:
            heights.append([time, height])

    # Built-in level IDs lack a custom chart hash. A schedule can resolve
    # duplicate titles against user-supplied conversions of the same level.
    if include_frames and (metadata["version3_events"] or not metadata["level_id"].lower().startswith("custom_level_")):
        metadata["schedule"] = _schedule(Reader(data, pointers[3], pointers[4]), metadata["version3_events"])
    if include_frames and metadata["version3_events"]:
        metadata["cuts"] = _judgments(Reader(data, pointers[3], pointers[4]))
    score_reader = Reader(data, pointers[4], pointers[5])
    score_count = score_reader.count(12 if metadata["version3_events"] else 8)
    if judgments and not score_count:
        raise ReplayError("missing recorded score")
    scores = []
    score_values = []
    score_times = []
    score_fmt = "<ifi" if metadata["version3_events"] else "<if"
    for _ in range(score_count):
        values = score_reader.unpack(score_fmt)
        score, time = values[0], values[1]
        if not math.isfinite(time):
            raise ReplayError("replay score contains a non-finite time")
        score_values.append(score)
        score_times.append(time)
        if include_frames:
            scores.append([time, score])

    extension = _parse_extension(data, pointers[8])
    metadata.update(extension)
    metadata["frames"] = frames
    metadata["heights"] = heights
    metadata["scores"] = scores
    metadata["score"] = score_values[-1] if score_values else 0
    metadata["start"] = pose_times[0] if pose_times else 0.0
    all_times = pose_times + height_times + score_times
    end_time = max(all_times) if all_times else metadata["start"]
    metadata["duration"] = max(0.0, end_time - metadata["start"])
    return metadata


def _read_nrbf_string(reader):
    length = shift = 0
    for _ in range(5):
        byte = reader.u8()
        length |= (byte & 0x7F) << shift
        if not byte & 0x80:
            if length > MAX_STRING_BYTES:
                raise ReplayError("invalid legacy replay string length")
            reader.need(length)
            try:
                value = reader.data[reader.pos:reader.pos + length].decode("utf-8", "strict")
            except UnicodeDecodeError as exc:
                raise ReplayError("legacy replay contains invalid UTF-8") from exc
            reader.pos += length
            return value
        shift += 7
    raise ReplayError("invalid legacy replay string length")


def _legacy_keyframe(reader):
    right_pos = reader.unpack("<3f")
    left_pos = reader.unpack("<3f")
    head_pos = reader.unpack("<3f")
    right_rot = reader.unpack("<4f")
    left_rot = reader.unpack("<4f")
    head_rot = reader.unpack("<4f")
    time = reader.f32()
    combo = reader.i32()
    score = reader.i32()
    floats = (*right_pos, *left_pos, *head_pos, *right_rot, *left_rot, *head_rot)
    if not all(math.isfinite(value) for value in floats):
        raise ReplayError("legacy replay pose contains a non-finite number")
    return time, head_pos, head_rot, left_pos, left_rot, right_pos, right_rot, combo, score


def _skip_nrbf_type_info(reader, member_type):
    if member_type in (0, 7):
        reader.u8()
    elif member_type == 3:
        _read_nrbf_string(reader)
    elif member_type == 4:
        _read_nrbf_string(reader)
        reader.i32()


def _parse_legacy(data, include_frames):
    reader = Reader(data)
    keyframes = []
    keyframe_class_id = -1
    while reader.pos < reader.end:
        record_type = reader.u8()
        if record_type == 0:
            reader.need(16)
            reader.pos += 16
        elif record_type == 1:
            reader.need(4)
            reader.pos += 4
            class_id = reader.i32()
            if class_id == keyframe_class_id:
                keyframes.append(_legacy_keyframe(reader))
        elif record_type == 5:
            object_id = reader.i32()
            class_name = _read_nrbf_string(reader)
            member_count = reader.i32()
            if member_count < 0 or member_count > 256:
                raise ReplayError("invalid legacy replay class")
            for _ in range(member_count):
                _read_nrbf_string(reader)
            member_types = [reader.u8() for _ in range(member_count)]
            for member_type in member_types:
                _skip_nrbf_type_info(reader, member_type)
            reader.i32()
            if "KeyframeSerializable" in class_name:
                if member_count != 24:
                    raise ReplayError("unsupported legacy replay keyframe")
                keyframe_class_id = object_id
                keyframes.append(_legacy_keyframe(reader))
        elif record_type == 6:
            reader.i32()
            _read_nrbf_string(reader)
        elif record_type == 7:
            reader.i32()
            array_type = reader.u8()
            rank = reader.i32()
            if rank < 1 or rank > 32:
                raise ReplayError("invalid legacy replay array")
            lengths = [reader.i32() for _ in range(rank)]
            if any(length < 0 or length > MAX_ITEMS for length in lengths):
                raise ReplayError("invalid legacy replay array")
            if 3 <= array_type <= 5:
                reader.need(rank * 4)
                reader.pos += rank * 4
            _skip_nrbf_type_info(reader, reader.u8())
        elif record_type in (9, 14):
            reader.i32()
        elif record_type == 10:
            pass
        elif record_type == 11:
            if not keyframes:
                raise ReplayError("legacy replay has no keyframes")
            break
        elif record_type == 12:
            reader.i32()
            _read_nrbf_string(reader)
        elif record_type == 13:
            reader.u8()
        elif record_type == 16:
            reader.i32()
            length = reader.i32()
            if length < 0 or length > MAX_ITEMS:
                raise ReplayError("invalid legacy replay array")
        else:
            raise ReplayError("unsupported legacy replay record")
        if len(keyframes) > MAX_ITEMS:
            raise ReplayError("legacy replay has too many keyframes")

    frames = []
    scores = []
    previous_score = None
    for time, head_pos, head_rot, left_pos, left_rot, right_pos, right_rot, _, score in keyframes:
        if include_frames and time != 0 and (not frames or time != frames[-1][0]):
            frames.append([time, *head_pos, *head_rot, *left_pos, *left_rot, *right_pos, *right_rot])
        if score != previous_score:
            scores.append([time, score])
            previous_score = score
    times = [item[0] for item in keyframes]
    start = times[0] if times else 0.0
    end_time = max(times) if times else start
    first_height = keyframes[0][1][1] if keyframes else 0.0
    return {
        "version": "ScoreSaberLegacy",
        "level_id": "",
        "difficulty": -1,
        "characteristic": "",
        "modifiers": [],
        "height": first_height,
        "left_handed": False,
        "jump": 0.0,
        "hsv": False,
        "profile": None,
        "frames": frames if include_frames else None,
        "heights": [],
        "scores": scores if include_frames else [],
        "score": scores[-1][1] if scores else 0,
        "start": start,
        "duration": max(0.0, end_time - start),
    }


def _parse_file(path, include_frames, judgments=False):
    if path.is_symlink() or not path.is_file():
        raise ReplayError("replay path is not a regular file")
    try:
        with path.open("rb") as handle:
            data = handle.read(MAX_FILE_BYTES + 1)
    except OSError as exc:
        raise ReplayError("cannot read replay file") from exc
    if len(data) > MAX_FILE_BYTES:
        raise ReplayError("replay file exceeds the size limit")
    if data.startswith(NEW_HEADER):
        raw = _decompress(data[len(NEW_HEADER):])
        return _parse_structured(raw, include_frames, judgments)
    if data.startswith(OLD_HEADER):
        raw = _decompress(data[len(OLD_HEADER):])
        return _parse_structured(raw, include_frames, judgments)
    if data.startswith(LEGACY_LZMA_MAGIC):
        if judgments:
            raise ReplayError("legacy ScoreSaber has no saved judgments")
        raw = _decompress(data)
        return _parse_legacy(raw, include_frames)
    raise ReplayError("unsupported ScoreSaber replay format")


def _level_hash(level_id):
    prefix = "custom_level_"
    if level_id.lower().startswith(prefix):
        return level_id[len(prefix):]
    return level_id


@lru_cache(maxsize=32)
def _song_hash_data(folder):
    path = Path(folder)
    candidates = []
    for ancestor in (path, *path.parents):
        if ancestor.name.casefold() == "userdata":
            candidates.append(ancestor / "SongCore" / "SongHashData.dat")
        candidates.append(ancestor / "SongCore" / "SongHashData.dat")
    for cache_file in candidates:
        try:
            if cache_file.is_symlink() or not cache_file.is_file() or cache_file.stat().st_size > 32 * 1024 * 1024:
                continue
            with cache_file.open("r", encoding="utf-8-sig") as handle:
                data = json.load(handle)
            if not isinstance(data, dict):
                continue
            result = {}
            for map_path, value in data.items():
                if not isinstance(map_path, str) or not isinstance(value, dict):
                    continue
                song_hash = next((item for key, item in value.items() if key.casefold() == "songhash"), None)
                if isinstance(song_hash, str) and song_hash:
                    result.setdefault(song_hash.casefold(), (cache_file, map_path))
            return result
        except (OSError, UnicodeError, json.JSONDecodeError):
            continue
    return {}


@lru_cache(maxsize=4096)
def _title_for(folder, level_hash):
    if not level_hash:
        return ""
    cached = _song_hash_data(folder).get(level_hash.casefold())
    if cached is None:
        return level_hash
    cache_file, map_path = cached
    folder_path = Path(map_path)
    if not folder_path.is_absolute():
        bases = (cache_file.parent.parent.parent, cache_file.parent.parent, cache_file.parent)
        folder_path = next((base / folder_path for base in bases if (base / folder_path).exists()), bases[0] / folder_path)
    if folder_path.is_file():
        folder_path = folder_path.parent
    for name in ("Info.dat", "info.dat"):
        info = folder_path / name
        try:
            if info.is_symlink() or not info.is_file() or info.stat().st_size > 4 * 1024 * 1024:
                continue
            with info.open("r", encoding="utf-8-sig") as handle:
                obj = json.load(handle)
            title = obj.get("_songName", obj.get("songName", "")) if isinstance(obj, dict) else ""
            if not title and isinstance(obj, dict) and isinstance(obj.get("song"), dict):
                title = obj["song"].get("title")
            if isinstance(title, str) and title.strip():
                return title.strip()[:512]
        except (OSError, UnicodeError, json.JSONDecodeError):
            continue
    return level_hash


def _public_metadata(parsed, file_path):
    level_hash = _level_hash(parsed.get("level_id", ""))
    difficulty_names = {1: "Easy", 3: "Normal", 5: "Hard", 7: "Expert", 9: "Expert+"}
    difficulty = difficulty_names.get(parsed.get("difficulty"), "")
    characteristic = parsed.get("characteristic", "")
    label = " ".join(part for part in (characteristic, difficulty) if part)
    mods = ",".join(str(mod)[:128] for mod in parsed.get("modifiers", [])[:256])
    title = _title_for(str(file_path.parent), level_hash) if level_hash else ""
    return {
        "file": str(file_path.resolve()),
        "title": title,
        "hash": level_hash,
        "label": label,
        "score": int(parsed.get("score", 0)),
        "mods": mods,
        "duration": float(parsed.get("duration", 0.0)),
        "hsv": bool(parsed.get("hsv", False)),
        "left_handed": bool(parsed.get("left_handed", False)),
    }


def _list_replays(folder):
    root = Path(folder)
    if root.is_symlink() or not root.is_dir():
        raise ReplayError("replay folder is not a directory")
    files = []
    try:
        for entry in root.iterdir():
            if entry.suffix.lower() == ".dat" and not entry.is_symlink() and entry.is_file():
                files.append(entry)
                if len(files) > MAX_LIST_FILES:
                    raise ReplayError("too many replay files in folder")
    except OSError as exc:
        raise ReplayError("cannot read replay folder") from exc
    output = []
    for path in sorted(files, key=lambda item: item.name.casefold()):
        try:
            parsed = _parse_file(path, include_frames=False)
            output.append(_public_metadata(parsed, path))
        except (ReplayError, OSError, OverflowError, struct.error):
            continue
    return output


def _read_replay(path):
    file_path = Path(path)
    parsed = _parse_file(file_path, include_frames=True)
    result = _public_metadata(parsed, file_path)
    result.update({
        "frames": parsed["frames"] or [],
        "cuts": parsed.get("cuts", []),
        "walls": parsed.get("walls", []),
        "schedule": parsed.get("schedule", []),
        "heights": parsed["heights"] or [],
        "height": float(parsed.get("height", 0.0)),
        "jump": float(parsed.get("jump", 0.0)),
        "spawnValue": parsed.get("spawnValue"),
        "start": float(parsed.get("start", 0.0)),
        "profile": parsed.get("profile"),
        "scores": parsed.get("scores") or [],
        "pauses": parsed.get("pauses") or [],
    })
    return result


def main(argv=None):
    argv = sys.argv if argv is None else argv
    try:
        if len(argv) < 3:
            raise ReplayError("usage: scoresaber.py list FOLDER | read FILE | judgments FILE")
        if argv[1] == "list":
            value = _list_replays(argv[2])
        elif argv[1] == "read":
            value = _read_replay(argv[2])
        elif argv[1] == "judgments":
            data = _parse_file(Path(argv[2]), False, judgments=True)
            value = [data["version"], data["score"], data["fail_time"],
                     data["judgments"], data.get("walls", [])]
        else:
            raise ReplayError("unknown command")
        sys.stdout.write(json.dumps(value, ensure_ascii=False, separators=(",", ":"), allow_nan=False))
        return 0
    except (ReplayError, OSError, ValueError) as exc:
        sys.stderr.write("scoresaber: " + str(exc) + "\n")
        return 2


if __name__ == "__main__":
    raise SystemExit(main())
