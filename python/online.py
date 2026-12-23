"""Read-only leaderboards and replay access for local charts."""

from __future__ import annotations

import hashlib
import json
import math
import os
import re
import sys
import time
import urllib.error
import urllib.parse
import urllib.request
from pathlib import Path
from typing import Any, Dict, Iterable, List, Optional, Sequence, Set, Tuple


ROWS_PER_PAGE = 6
MAX_PAGE = 1_000_000
HTTP_TIMEOUT_SECONDS = 12
MAX_JSON_BYTES = 2 * 1024 * 1024
MAX_REPLAY_BYTES = 64 * 1024 * 1024

SS_API_HOSTS = frozenset(("scoresaber.com",))
BL_API_HOSTS = frozenset(("api.beatleader.com",))
BL_STATS_HOSTS = BL_API_HOSTS | {"scorestats.d0948d7b481a0ed6ef183a99a8434a2e.r2.cloudflarestorage.com"}
BL_REPLAY_HOSTS = frozenset(
    (
        "api.beatleader.com",
        "cdn.beatleader.com",
        "cdn.beatleader.xyz",
        "cdn.replays.beatleader.com",
        "generated-replays.cdn.dzramen.com",
        "replay.beatleader.com",
        "replay.beatleader.xyz",
    )
)
DIFFICULTIES = {
    "easy": 1,
    "normal": 3,
    "hard": 5,
    "expert": 7,
    "expert+": 9,
    "expertplus": 9,
}


class OnlineError(Exception):
    """A concise error safe to show on stderr."""


def _check_https_url(url: str, allowed_hosts: Set[str]) -> urllib.parse.SplitResult:
    try:
        parsed = urllib.parse.urlsplit(url)
        host = (parsed.hostname or "").lower()
        port = parsed.port
    except ValueError:
        raise OnlineError("blocked URL")
    if (
        parsed.scheme.lower() != "https"
        or host not in allowed_hosts
        or parsed.username is not None
        or parsed.password is not None
        or port not in (None, 443)
        or not parsed.path.startswith("/")
    ):
        raise OnlineError("blocked URL")
    return parsed


class _SafeRedirectHandler(urllib.request.HTTPRedirectHandler):
    def __init__(self, allowed_hosts: Set[str]) -> None:
        super().__init__()
        self.allowed_hosts = allowed_hosts

    def redirect_request(self, req: Any, fp: Any, code: int, msg: str, headers: Any, newurl: str) -> Any:
        _check_https_url(newurl, self.allowed_hosts)
        return super().redirect_request(req, fp, code, msg, headers, newurl)


def _get_bytes(url: str, allowed_hosts: Set[str], max_bytes: int) -> bytes:
    dest = _check_https_url(url, allowed_hosts)
    request = urllib.request.Request(url, headers={"Accept": "application/json, application/octet-stream",
                                                  "User-Agent": "Pulsecut/0.1"}, method="GET")
    opener = urllib.request.build_opener(_SafeRedirectHandler(allowed_hosts))
    try:
        with opener.open(request, timeout=HTTP_TIMEOUT_SECONDS) as response:
            final_url = response.geturl()
            _check_https_url(final_url, allowed_hosts)
            body = response.read(max_bytes + 1)
    except OnlineError:
        raise
    except urllib.error.HTTPError as exc:
        exc.close()
        if exc.code == 404:
            raise OnlineError("No public result was found for this chart or replay.") from exc
        if exc.code == 429:
            raise OnlineError("The service is rate limiting requests. Please try again later.") from exc
        raise OnlineError("The service returned HTTP {}.".format(exc.code)) from exc
    except (urllib.error.URLError, OSError, ValueError) as exc:
        reason = getattr(exc, "reason", exc)
        if isinstance(reason, TimeoutError):
            raise OnlineError("The service timed out. Try again later.") from exc
        if isinstance(reason, PermissionError):
            raise OnlineError("Network access is blocked on this computer.") from exc
        raise OnlineError("Could not connect. Check the network and try again.") from exc
    if len(body) > max_bytes:
        raise OnlineError("public response too large")
    return body


def _get_json(url: str, allowed_hosts: Set[str]) -> Any:
    body = _get_bytes(url, allowed_hosts, MAX_JSON_BYTES)
    try:
        return json.loads(body.decode("utf-8"))
    except (UnicodeDecodeError, json.JSONDecodeError):
        raise OnlineError("invalid public response")


def _read_chart(chart_folder: str) -> Tuple[Path, str, Dict[str, Any]]:
    try:
        root = Path(chart_folder).expanduser().resolve(strict=True)
        if not root.is_dir():
            raise OnlineError("invalid chart folder")
        info_path = root / "Info.dat"
        info_path.resolve(strict=True).relative_to(root)
        raw_bytes = info_path.read_bytes()
        # .NET ReadAllText (used by SongCore) consumes a UTF-8 BOM before
        # retaining the source text. Preserve every other source byte.
        info_text = raw_bytes.decode("utf-8-sig")
        info = json.loads(info_text)
    except OnlineError:
        raise
    except (OSError, ValueError, UnicodeDecodeError, json.JSONDecodeError):
        raise OnlineError("cannot read chart Info.dat")
    if not isinstance(info, dict):
        raise OnlineError("invalid chart Info.dat")
    return root, info_text, info


def _pick(obj: Any, *names: str) -> Any:
    if not isinstance(obj, dict):
        return None
    for name in names:
        if name in obj:
            return obj[name]
    return None


def _safe_chart_file(root: Path, name: Any) -> Optional[Path]:
    if not isinstance(name, str) or not name or "\x00" in name:
        return None
    relative = Path(name)
    if relative.is_absolute() or any(part == ".." for part in relative.parts):
        raise OnlineError("unsafe chart file path")
    candidate = root / relative
    try:
        resolved = candidate.resolve(strict=True)
        resolved.relative_to(root)
        if not resolved.is_file():
            return None
        return resolved
    except FileNotFoundError:
        return None
    except (OSError, ValueError):
        raise OnlineError("unsafe chart file path")


def _level_files(info: Dict[str, Any], root: Path) -> Tuple[List[Path], bool]:
    version = str(_pick(info, "_version", "version") or "")
    try:
        major = int(version.split(".", 1)[0])
    except ValueError:
        major = 0
    v4_sets = _pick(info, "difficultyBeatmaps", "_difficultyBeatmaps")
    is_v4 = major >= 4 or isinstance(v4_sets, list)
    result: List[Path] = []

    def append_existing(name: Any) -> None:
        path = _safe_chart_file(root, name)
        if path is not None:
            result.append(path)

    if is_v4:
        audio = _pick(info, "audio", "_audio")
        append_existing(_pick(audio, "audioDataFilename", "_audioDataFilename"))
        entries = v4_sets
        if not isinstance(entries, list):
            raise OnlineError("invalid v4 chart metadata")
        for entry in entries:
            if not isinstance(entry, dict):
                continue
            append_existing(_pick(entry, "beatmapDataFilename", "_beatmapDataFilename"))
            append_existing(_pick(entry, "lightshowDataFilename", "_lightshowDataFilename"))
    else:
        sets = _pick(info, "_difficultyBeatmapSets", "difficultyBeatmapSets")
        if not isinstance(sets, list):
            raise OnlineError("invalid v2 chart metadata")
        for beatmap_set in sets:
            entries = _pick(beatmap_set, "_difficultyBeatmaps", "difficultyBeatmaps")
            if not isinstance(entries, list):
                continue
            for entry in entries:
                if isinstance(entry, dict):
                    append_existing(_pick(entry, "_beatmapFilename", "beatmapFilename"))
    return result, is_v4


def compute_song_hash(chart_folder: str) -> str:
    """Compute SongCore's custom-level SHA-1 for v2 or v4 chart folders."""
    root, info_text, info = _read_chart(chart_folder)
    files, _ = _level_files(info, root)
    digest = hashlib.sha1()
    digest.update(info_text.encode("utf-8"))
    for path in files:
        try:
            digest.update(path.read_bytes())
        except OSError:
            raise OnlineError("cannot read chart data")
    return digest.hexdigest()


def _mode_difficulty(spec: str) -> Tuple[str, int]:
    if not isinstance(spec, str) or " " not in spec.strip():
        raise OnlineError("chart must be 'mode difficulty'")
    mode, difficulty_name = spec.strip().rsplit(" ", 1)
    key = difficulty_name.casefold().replace(" ", "")
    if not mode or key not in DIFFICULTIES:
        raise OnlineError("invalid chart mode or difficulty")
    return mode, DIFFICULTIES[key]


def _verify_chart_selection(chart_folder: str, mode: str, difficulty: int) -> str:
    root, _, info = _read_chart(chart_folder)
    entries, is_v4 = _level_files(info, root)
    if is_v4:
        beatmaps = _pick(info, "difficultyBeatmaps", "_difficultyBeatmaps")
        matched = any(
            isinstance(entry, dict)
            and str(_pick(entry, "characteristic", "_characteristic") or "").casefold() == mode.casefold()
            and _difficulty_value(_pick(entry, "difficulty", "_difficulty")) == difficulty
            for entry in beatmaps
        )
    else:
        sets = _pick(info, "_difficultyBeatmapSets", "difficultyBeatmapSets")
        matched = False
        for beatmap_set in sets:
            characteristic = _pick(beatmap_set, "_beatmapCharacteristicName", "beatmapCharacteristicName")
            if str(characteristic or "").casefold() != mode.casefold():
                continue
            beatmaps = _pick(beatmap_set, "_difficultyBeatmaps", "difficultyBeatmaps")
            if any(
                isinstance(entry, dict)
                and _difficulty_value(_pick(entry, "_difficulty", "difficulty")) == difficulty
                for entry in beatmaps
            ):
                matched = True
                break
    if not matched:
        raise OnlineError("selected chart difficulty was not found")
    if not entries:
        raise OnlineError("chart has no readable beatmap data")
    if info.get("builtIn") is True:
        return root.name
    return compute_song_hash(chart_folder)


def _board_id(service: str, level: str) -> str:
    """Name a chart the way each service does. Built-in songs have a level ID, no hash."""
    if service == "bl" or re.fullmatch("[a-fA-F0-9]{40}", level):
        return level
    if service == "ss":
        return "ost_" + level
    raise OnlineError("Built-in songs have no {} leaderboard.".format("AccSaber" if service == "acc" else "Hitbloq"))


def _difficulty_value(value: Any) -> Optional[int]:
    if isinstance(value, bool):
        return None
    if isinstance(value, int):
        return value if value in (1, 3, 5, 7, 9) else None
    if isinstance(value, float) and value.is_integer():
        rating = int(value)
        return rating if rating in (1, 3, 5, 7, 9) else None
    key = str(value or "").casefold().replace(" ", "").replace("_", "")
    return DIFFICULTIES.get(key)


def _normal_mode(value: Any) -> str:
    text = str(value or "")
    if text.casefold().startswith("solo"):
        text = text[4:]
    return text.casefold()


def _finite_number(value: Any, fallback: float = 0.0) -> float:
    if isinstance(value, bool):
        return fallback
    try:
        number = float(value)
    except (TypeError, ValueError):
        return fallback
    return number if math.isfinite(number) else fallback


def _fill_accuracy(result: Dict[str, Any], maximum: Any) -> None:
    """ScoreSaber has no maximum score for built-in songs and reports their accuracy as 0."""
    maximum = _finite_number(maximum)
    for row in [*result["rows"], result.get("self")]:
        if maximum > 0 and row and not row.get("accuracy"):
            row["accuracy"] = _accuracy_percent(row["score"] / maximum)


def _accuracy_percent(value: Any) -> float:
    accuracy = _finite_number(value)
    if 0.0 <= accuracy <= 1.0:
        accuracy *= 100.0
    return min(100.0, max(0.0, accuracy))


def _safe_id(value: Any, pattern: str = r"\d+") -> str:
    if isinstance(value, bool):
        raise OnlineError("invalid public score")
    if isinstance(value, int):
        text = str(value)
    elif isinstance(value, str):
        text = value
    elif isinstance(value, float) and value.is_integer():
        text = str(int(value))
    else:
        raise OnlineError("invalid public score")
    if not re.fullmatch(pattern, text):
        raise OnlineError("invalid public score")
    return text


def _ss_map_entries(hash_value: str) -> List[Dict[str, Any]]:
    url = "https://scoresaber.com/api/v2/leaderboards/hash/" + hash_value
    data = _get_json(url, set(SS_API_HOSTS))
    if not isinstance(data, list) or any(not isinstance(item, dict) for item in data):
        raise OnlineError("invalid ScoreSaber map response")
    return data


def _select_ss_leaderboard(entries: Sequence[Dict[str, Any]], mode: str, difficulty: int) -> Dict[str, Any]:
    for item in entries:
        if _normal_mode(item.get("gameMode")) == mode.casefold() and _difficulty_value(item.get("difficulty")) == difficulty:
            return item
    raise OnlineError("chart is not ranked on ScoreSaber")


def _row_ss(item: Dict[str, Any], leaderboard_id: str, index: int) -> Dict[str, Any]:
    score_id = _safe_id(item.get("id"))
    player = item.get("player") if isinstance(item.get("player"), dict) else {}
    try:
        rank = int(_finite_number(item.get("rank"), index))
    except (TypeError, ValueError):
        rank = index
    has_replay = item.get("hasReplay") is True
    pp = item.get("PP")
    if pp is None:
        pp = item.get("pp")
    return {
        "rank": max(1, rank),
        "name": str(player.get("name") or "Unknown"),
        "score": max(0, int(_finite_number(item.get("unmodifiedScore")))),
        "accuracy": _accuracy_percent(item.get("accuracy")),
        "pp": max(0.0, _finite_number(pp)),
        "playerId": str(player.get("id") or ""),
        "replay": "ss:" + score_id if has_replay else "",
    }


def _rows_from_ss(data: Any) -> Tuple[List[Dict[str, Any]], Any]:
    if not isinstance(data, dict) or not isinstance(data.get("data"), list):
        raise OnlineError("invalid ScoreSaber scores response")
    if any(not isinstance(item, dict) for item in data["data"]):
        raise OnlineError("invalid ScoreSaber scores response")
    return data["data"], data.get("metadata")


def _page_total(metadata: Any) -> Optional[int]:
    if not isinstance(metadata, dict):
        return None
    for key in ("totalPages", "totalPagesCount", "pages"):
        if key in metadata:
            value = _finite_number(metadata[key], -1)
            if value >= 0:
                return int(value)
    return None


def _ss_board(hash_value: str, mode: str, difficulty: int, page: int) -> Dict[str, Any]:
    leaderboard = _select_ss_leaderboard(_ss_map_entries(hash_value), mode, difficulty)
    leaderboard_id = _safe_id(leaderboard.get("id"))
    query = urllib.parse.urlencode({"page": page, "limit": ROWS_PER_PAGE})
    url = "https://scoresaber.com/api/v2/leaderboards/hash/{}/{}/{}/scores?{}".format(
        hash_value, urllib.parse.quote("Solo" + mode, safe=""), difficulty, query
    )
    response = _get_json(url, set(SS_API_HOSTS))
    raw_rows, metadata = _rows_from_ss(response)
    rows = [_row_ss(item, leaderboard_id, (page - 1) * ROWS_PER_PAGE + index) for index, item in enumerate(raw_rows, 1)]
    total = _page_total(metadata)
    if total is not None:
        more = page < total
    elif len(raw_rows) == ROWS_PER_PAGE:
        next_query = urllib.parse.urlencode({"page": page + 1, "limit": ROWS_PER_PAGE})
        next_url = url.rsplit("?", 1)[0] + "?" + next_query
        next_rows, _ = _rows_from_ss(_get_json(next_url, set(SS_API_HOSTS)))
        more = bool(next_rows)
    else:
        more = False
    return {
        "more": more,
        "rows": rows,
    }


def _bl_map_entries(hash_value: str) -> List[Dict[str, Any]]:
    url = "https://api.beatleader.com/leaderboards/hash/" + hash_value
    data = _get_json(url, set(BL_API_HOSTS))
    if isinstance(data, dict) and isinstance(data.get("leaderboards"), list):
        entries = data["leaderboards"]
        if isinstance(data.get("song"), dict):
            for entry in entries:
                if isinstance(entry, dict):
                    entry.setdefault("song", data["song"])
    elif isinstance(data, list):
        entries = data
    elif isinstance(data, dict):
        entries = [data]
    else:
        raise OnlineError("invalid BeatLeader map response")
    if any(not isinstance(item, dict) for item in entries):
        raise OnlineError("invalid BeatLeader map response")
    return entries


def _select_bl_leaderboard(entries: Sequence[Dict[str, Any]], mode: str, difficulty: int) -> str:
    for item in entries:
        diff = item.get("difficulty") if isinstance(item.get("difficulty"), dict) else {}
        if _normal_mode(diff.get("modeName")) == mode.casefold() and _difficulty_value(diff.get("value")) == difficulty:
            return _safe_id(item.get("leaderboardId", item.get("id")), r"[A-Za-z0-9_-]{1,64}")
    raise OnlineError("chart is not ranked on BeatLeader")


def _rows_from_bl(data: Any) -> Tuple[List[Dict[str, Any]], Any]:
    if not isinstance(data, dict):
        raise OnlineError("invalid BeatLeader scores response")
    rows = data.get("scores")
    if rows is None:
        rows = data.get("data")
    if isinstance(rows, dict):
        rows = rows.get("data")
    if not isinstance(rows, list) or any(not isinstance(row, dict) for row in rows):
        raise OnlineError("invalid BeatLeader scores response")
    return rows, data


def _row_bl(item: Dict[str, Any], index: int) -> Dict[str, Any]:
    score_id = _safe_id(item.get("id"))
    player = item.get("player") if isinstance(item.get("player"), dict) else {}
    try:
        rank = int(_finite_number(item.get("rank"), index))
    except (TypeError, ValueError):
        rank = index
    return {
        "rank": max(1, rank),
        "name": str(player.get("name") or "Unknown"),
        "score": max(0, int(_finite_number(item.get("baseScore", item.get("score"))))),
        "accuracy": _accuracy_percent(item.get("accuracy")),
        "pp": max(0.0, _finite_number(item.get("pp", item.get("PP")))),
        "playerId": str(player.get("id") or ""),
        "replay": "bl:" + score_id,
    }


def _bl_total_pages(container: Any) -> Optional[int]:
    if not isinstance(container, dict):
        return None
    for source in (container, container.get("metadata")):
        if not isinstance(source, dict):
            continue
        value = source.get("totalPages", source.get("pages"))
        if value is not None:
            number = _finite_number(value, -1)
            if number >= 0:
                return int(number)
        total = source.get("total", source.get("totalScores"))
        if total is not None:
            number = _finite_number(total, -1)
            if number >= 0:
                return int(math.ceil(number / ROWS_PER_PAGE))
    return None


def _bl_leaderboard_url(leaderboard_id: str, page: int) -> str:
    query = urllib.parse.urlencode({"page": page, "count": ROWS_PER_PAGE})
    return "https://api.beatleader.com/leaderboard/{}?{}".format(leaderboard_id, query)


def _bl_board(hash_value: str, mode: str, difficulty: int, page: int) -> Dict[str, Any]:
    leaderboard_id = _select_bl_leaderboard(_bl_map_entries(hash_value), mode, difficulty)
    raw_rows, container = _rows_from_bl(_get_json(_bl_leaderboard_url(leaderboard_id, page), set(BL_API_HOSTS)))
    rows = [_row_bl(item, (page - 1) * ROWS_PER_PAGE + index) for index, item in enumerate(raw_rows, 1)]
    total = _bl_total_pages(container)
    if total is not None:
        more = page < total
    elif len(raw_rows) == ROWS_PER_PAGE:
        next_rows, _ = _rows_from_bl(
            _get_json(_bl_leaderboard_url(leaderboard_id, page + 1), set(BL_API_HOSTS))
        )
        more = bool(next_rows)
    else:
        more = False
    return {
        "more": more,
        "rows": rows,
    }


def _hb_maximum(digest, mode, level, fetch):
    try:
        m = fetch("https://api.beatsaver.com/maps/hash/"+digest.lower())
        for v in m["versions"]:
            if v["hash"].lower() == digest.lower():
                for diff in v["diffs"]:
                    if diff["characteristic"] == mode and diff["difficulty"] == level:
                        return diff.get("maxScore")
    except (OnlineError, OSError, KeyError, TypeError, ValueError):
        pass
    return None


def _hb_accuracy(x, maximum):
    # Hitbloq sometimes divides by a placeholder maximum of 9,999,999.
    if maximum and maximum > 0 and 0 <= x["score"] <= maximum:
        return round(100 * x["score"] / maximum, 2)
    return x.get("accuracy")


def _hb_names():
    """Hitbloq playlist names by ID, from the copy Discover also uses."""
    url = "https://hitbloq.com/api/map_pools_detailed"
    if globals().get("__file__") in (None, "<stdin>"):
        root = Path(os.environ.get("PULSECUT_WORKER_ROOT", "."))
    else:
        root = Path(__file__).resolve().parents[1]
    file = root / "target" / "discover" / hashlib.sha256(url.encode()).hexdigest()
    try:
        try:
            body = file.read_bytes() if time.time() - file.stat().st_mtime < 86400 else None
        except OSError:
            body = None
        if body is None:
            body = _get_bytes(url, {"hitbloq.com"}, MAX_JSON_BYTES)
            file.parent.mkdir(parents=True, exist_ok=True)
            part = file.with_suffix("." + str(os.getpid()))
            part.write_bytes(body)
            part.replace(file)
        return {x["id"]: x["title"] for x in json.loads(body)}
    except (OnlineError, OSError, KeyError, TypeError, ValueError):
        return {}


def _hb_board(digest, mode, difficulty, page, options):
    base = "https://hitbloq.com/api/"
    hosts = {"hitbloq.com"}
    level = {1:"Easy", 3:"Normal", 5:"Hard", 7:"Expert", 9:"ExpertPlus"}[difficulty]
    spec = digest.upper() + "|_" + level + "_Solo" + mode
    url = base + "leaderboard/" + urllib.parse.quote(spec, safe="") + "/"
    data = _get_json(url+"scores_extended/"+str(page-1), hosts)
    if not isinstance(data, list):
        raise OnlineError("No Hitbloq leaderboard for this chart")
    rows = []
    pools = set()
    names = _hb_names() if data else {}
    maximum = options.get("maxScore")
    if data and not maximum:
        maximum = _hb_maximum(digest, mode, level, lambda url: _get_json(url, {"api.beatsaver.com"}))
    for x in data:
        cr = x.get("cr") or {}
        pools.update(cr)
        info = [[k, _shown(v)] for k, v in (("Source", str(x.get("src") or "").upper()),
                ("Max combo", x.get("max_combo")), ("Missed notes", x.get("missed_notes")),
                ("Bad cuts", x.get("bad_cuts"))) if v is not None]
        info.extend([names.get(k, k), f"{v:,.2f} CR"] for k,v in cr.items() if isinstance(v,(float,int)))
        rows.append(dict(rank=x["rank"], name=x.get("username") or str(x["user"]),
                         playerId=str(x["user"]), score=x["score"], accuracy=_hb_accuracy(x, maximum),
                         avatar=x.get("profile_pic"), date=x.get("date_set"), mods=x.get("modifiers"),
                         mistakeCount=(x.get("missed_notes") or 0)+(x.get("bad_cuts") or 0),
                         combo=x.get("max_combo"), device=str(x.get("src") or "").upper(), info=info))
    return {"rows":rows,"more":len(rows)==10,"page":page,
            "info":[["Mode", mode], ["Difficulty", level.replace("ExpertPlus", "Expert+")],
                    ["Pools",", ".join(sorted((names.get(k, k) for k in pools), key=str.casefold)) or "None"]]}


def _acc_board(digest, mode, difficulty, page, options):
    import accsaber
    try:
        return accsaber.board(digest, mode, difficulty, page, options)
    except accsaber.Error as exc:
        raise OnlineError(str(exc)) from None


def board(service: str, chart_folder: str, spec: str, page: int) -> Dict[str, Any]:
    service = service.casefold()
    if service not in ("ss", "bl", "acc", "hb"):
        raise OnlineError("service must be ss, bl or acc")
    if isinstance(page, bool) or page < 1 or page > MAX_PAGE:
        raise OnlineError("invalid page")
    mode, difficulty = _mode_difficulty(spec)
    hash_value = _board_id(service, _verify_chart_selection(chart_folder, mode, difficulty))
    if service == "hb":
        return _hb_board(hash_value, mode, difficulty, page, {})
    if service == "acc":
        return _acc_board(hash_value, mode, difficulty, page, {})
    if service == "ss":
        return _ss_board(hash_value, mode, difficulty, page)
    return _bl_board(hash_value, mode, difficulty, page)


def _ss_replay(score_id: str) -> bytes:
    metadata_url = "https://scoresaber.com/api/v2/scores/{}?includeScoreStats=false".format(score_id)
    metadata = _get_json(metadata_url, set(SS_API_HOSTS))
    score = metadata.get("score") if isinstance(metadata, dict) else None
    if not isinstance(score, dict) or str(score.get("id", "")) != score_id or score.get("hasReplay") is not True:
        raise OnlineError("public replay is unavailable")
    url = "https://scoresaber.com/api/v2/scores/{}/replay".format(score_id)
    return _get_bytes(url, set(SS_API_HOSTS), MAX_REPLAY_BYTES)


def _bl_replay(score_id: str) -> bytes:
    metadata_url = "https://api.beatleader.com/score/{}".format(score_id)
    metadata = _get_json(metadata_url, set(BL_API_HOSTS))
    if not isinstance(metadata, dict) or str(metadata.get("id", "")) != score_id:
        raise OnlineError("public replay is unavailable")
    replay_url = metadata.get("replay")
    if not isinstance(replay_url, str) or not replay_url:
        raise OnlineError("public replay is unavailable")
    _check_https_url(replay_url, set(BL_REPLAY_HOSTS))
    return _get_bytes(replay_url, set(BL_REPLAY_HOSTS), MAX_REPLAY_BYTES)


def download(service: str, replay: str) -> bytes:
    service = service.casefold()
    match = re.fullmatch(r"(ss|bl):(\d+)", replay)
    if service not in ("ss", "bl") or match is None or match.group(1) != service:
        raise OnlineError("invalid replay reference")
    score_id = match.group(2)
    return _ss_replay(score_id) if service == "ss" else _bl_replay(score_id)


def _shown(value):
    """Text for one value in a list of details."""
    if value is None:
        return ""
    if isinstance(value, bool):
        return "Yes" if value else "No"
    if isinstance(value, int):
        return "{:,}".format(value)
    if isinstance(value, float):
        if not math.isfinite(value):
            return ""
        if value and abs(value) < 0.001:
            return format(value, ".3g")
        return "{:,.{}f}".format(value, 2 if abs(value) >= 1000 else 3).rstrip("0").rstrip(".")
    return str(value)


def _rank_change(change):
    if not isinstance(change, int) or isinstance(change, bool):
        return None
    if change == 0:
        return "No change"
    return "{} {:,}".format("Up" if change > 0 else "Down", abs(change))


def _avatars(urls):
    """Optional artwork is isolated from leaderboard data and replay requests."""
    import io
    from concurrent.futures import ThreadPoolExecutor
    from PIL import Image, ImageOps
    hosts = {"cdn.scoresaber.com", "cdn.assets.beatleader.com", "cdn.beatleader.com",
             "cdn.beatleader.xyz", "assets.beatleader.com", "avatars.steamstatic.com",
             "avatars.akamai.steamstatic.com"}
    if not isinstance(urls, list) or len(urls) > 22:
        raise OnlineError("invalid avatar list")
    def decode(url):
        try:
            data = _get_bytes(url, hosts, 3 * 1024 * 1024)
            with Image.open(io.BytesIO(data), formats=["PNG", "WEBP", "JPEG", "GIF"]) as img:
                if img.width * img.height <= 4096 * 4096:
                    return ImageOps.fit(img.convert("RGBA"), (64, 64)).tobytes("raw", "BGRA")
        except Exception:
            pass
        return bytes(64 * 64 * 4)
    with ThreadPoolExecutor(max_workers=6) as pool:
        for image in pool.map(decode, urls):
            sys.stdout.buffer.write(image)


def main(argv: Optional[Sequence[str]] = None) -> int:
    args = list(sys.argv[1:] if argv is None else argv)
    try:
        if len(args) == 2 and args[0] == "avatars":
            _avatars(json.loads(args[1]))
            return 0
        if len(args) == 2 and args[0] == "hash":
            sys.stdout.write(compute_song_hash(args[1]) + "\n")
            return 0
        if len(args) == 3 and args[0] == "ss-local-stats":
            stats = _ss_local_json("LocalPlays/Stats", args[1])
            if stats:
                result = _ss_stats(stats, [])
            elif args[2]:
                result = rich_ss_detail(args[2])
            else:
                raise OnlineError("Local statistics unavailable")
            print(json.dumps(result, allow_nan=False))
            return 0
        if len(args) == 3 and args[0] == "detail" and args[1] in ("bl", "ss"):
            score_id = _safe_id(args[2], r"[0-9]{1,24}")
            result = (rich_bl_detail if args[1] == "bl" else rich_ss_detail)(score_id)
            print(json.dumps(result, allow_nan=False))
            return 0
        if len(args) in (5, 6) and args[0] == "board":
            try:
                page = int(args[4], 10)
            except ValueError:
                raise OnlineError("invalid page")
            if len(args) == 5:
                result = board(args[1], args[2], args[3], page)
            else:
                if args[1] not in ("bl", "ss", "acc", "hb") or not 1 <= page <= MAX_PAGE:
                    raise OnlineError("invalid board")
                options = json.loads(args[5])
                if not isinstance(options, dict):
                    raise OnlineError("invalid board options")
                mode, difficulty = _mode_difficulty(args[3])
                digest = _board_id(args[1], _verify_chart_selection(args[2], mode, difficulty))
                fetch = {"bl": rich_bl_board, "ss": rich_ss_board, "acc": _acc_board, "hb": _hb_board}[args[1]]
                result = fetch(digest, mode, difficulty, page, options)
                if digest.startswith("ost_"):
                    _fill_accuracy(result, options.get("maxScore"))
                if args[1] == "ss" and options.get("includeRealms"):
                    try:
                        realms = _get_json("https://scoresaber.com/api/v2/realms", SS_API_HOSTS)
                        if isinstance(realms, list):
                            result["realms"] = [[str(r["id"]), str(r["name"])] for r in realms
                                if isinstance(r, dict) and str(r.get("id", "")).isdecimal() and r.get("name")]
                    except OnlineError:
                        pass
            sys.stdout.write(json.dumps(result, ensure_ascii=False, separators=(",", ":")) + "\n")
            return 0
        if len(args) == 3 and args[0] == "download":
            content = download(args[1], args[2])
            sys.stdout.buffer.write(content)
            sys.stdout.buffer.flush()
            return 0
        raise OnlineError("usage: hash <chart-folder> | board <ss|bl|acc|hb> <chart-folder> <mode difficulty> <page> | download <ss|bl> <replay>")
    except OnlineError as exc:
        message = str(exc)
        sys.stderr.write("online: {}\n".format(message[:120]))
        return 1
    except (OSError, ValueError, TypeError, OverflowError):
        sys.stderr.write("online: operation failed\n")
        return 1


# The executable embeds the providers and entry point in its stdin script.
if globals().get("__file__") not in (None, "<stdin>"):
    for _provider in ("bl_board.py", "ss_board.py"):
        _path = Path(__file__).with_name(_provider)
        if _path.exists():
            exec(compile(_path.read_bytes(), str(_path), "exec"))
if __name__ == "__main__" and globals().get("__file__") != "<stdin>":
    raise SystemExit(main())
