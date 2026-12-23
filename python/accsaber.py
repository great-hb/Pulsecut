"""Read public AccSaber chart scores."""
import json
import math
import os
from pathlib import Path
import re
import tempfile
import time
import urllib.error
import urllib.parse
import urllib.request

API = "https://api.accsaber.com/v1/"
DIFFICULTIES = {1: "EASY", 3: "NORMAL", 5: "HARD", 7: "EXPERT", 9: "EXPERT_PLUS"}
CATEGORIES = {"b0000000-0000-0000-0000-00000000000" + n: label for n, label in
              [("1", "True Acc"), ("2", "Standard Acc"), ("3", "Tech Acc"), ("5", "Overall")]}
PAGE_SIZE = 10
CATALOG = (Path(os.environ["LOCALAPPDATA"]) / "Pulsecut" / "accsaber-difficulties.json"
           if os.environ.get("LOCALAPPDATA") else None)
CATALOG_TTL = 30 * 60


class Error(Exception):
    """Only these messages may reach the menu."""


def _request(path, *, optional=False):
    headers = {"Accept": "application/json", "User-Agent": "Pulsecut/0.1"}
    req = urllib.request.Request(API + path, headers=headers)
    limit = 2 * 1024 * 1024
    try:
        with urllib.request.urlopen(req, timeout=12) as response:
            if response.status == 204 and optional:
                return None
            raw = response.read(limit + 1)
            if len(raw) > limit:
                raise Error("AccSaber response was too large.")
            data = json.loads(raw)
            if not isinstance(data, list if path == "maps/difficulties/all" else dict):
                raise Error("Unexpected AccSaber response.")
            return data
    except urllib.error.HTTPError as exc:
        exc.close()
        if optional and exc.code == 404:
            return None
        if exc.code == 429:
            raise Error("AccSaber is rate limiting requests. Try again later.") from None
        raise Error(f"AccSaber returned HTTP {exc.code}.") from None
    except (OSError, urllib.error.URLError):
        raise Error("Could not reach AccSaber. Check your connection.") from None
    except (ValueError, RecursionError):
        raise Error("Unexpected AccSaber response.") from None


def _player(value):
    if not re.fullmatch("[0-9]{1,24}", str(value)):
        raise Error("Invalid AccSaber player.")
    return str(value)


def _number(value, digits=2):
    return round(value, digits) if type(value) in (int, float) and math.isfinite(value) else None


def _text(value):
    if type(value) is int:
        return "{:,}".format(value)
    if type(value) is float:
        return "{:,.2f}".format(value).rstrip("0").rstrip(".")
    return value


def _fields(*pairs):
    return [[k, _text(v)] for k, v in pairs if type(v) in (str, int, float) and v != ""]


def _row(score, diff_id, song):
    if (not isinstance(score, dict) or score.get("mapDifficultyId") != diff_id or str(score.get("songHash", "")).lower() != song
            or type(score.get("rank")) is not int or score["rank"] < 1):
        raise Error("Unexpected score for this AccSaber chart.")
    pid = _player(score.get("userId"))
    misses = [score.get(k) or 0 for k in ("misses", "badCuts", "bombHits", "wallHits")]
    mistakes = sum(misses)
    accuracy = _number(score.get("accuracy"), 10)
    if accuracy is None or not 0 <= accuracy <= 1:
        raise Error("Invalid AccSaber accuracy.")
    date = str(score.get("timeSet") or "")
    clan = score.get("clan") or {}
    replay = None
    for source, field in (("bl", "blScoreId"), ("ss", "ssScoreId")):
        ref = str(score.get(field))
        if re.fullmatch("[1-9][0-9]{0,23}", ref):
            replay = source + ":" + ref
            break
    info = _fields(("AP when weighted", _number(score.get("weightedAp"))),
                   ("Rank when set", score.get("rankWhenSet")), ("Max combo", score.get("maxCombo")),
                   ("Best 115 streak", score.get("maxStreak115", score.get("streak115"))),
                   ("Misses", misses[0]), ("Bad cuts", misses[1]), ("Bomb hits", misses[2]),
                   ("Wall hits", misses[3]), ("Pauses", score.get("pauses")), ("Headset", score.get("hmd")),
                   ("Plays", score.get("playCount")), ("XP earned", _number(score.get("xpGained"))))
    return {"id": score.get("id"), "rank": score["rank"], "name": score.get("userName") or pid,
            "playerId": pid, "country": score.get("country"), "avatar": score.get("avatarUrl"),
            "clan": clan.get("tag"), "score": score.get("scoreNoMods", score.get("score")),
            "modified": score.get("score"), "accuracy": round(accuracy * 100, 6), "ap": _number(score.get("ap")),
            "fc": mistakes == 0 and not score.get("partial"), "mistakeCount": mistakes,
            "device": score.get("hmd"), "streak": score.get("maxStreak115"), "timestamp": date,
            "date": date[:10], "replay": replay, "info": info}


def _catalog():
    # Board requests run in separate, isolated helpers. Share only public map
    # metadata between them and publish a complete file in one rename.
    if CATALOG:
        try:
            if 0 <= time.time() - CATALOG.stat().st_mtime < CATALOG_TTL:
                with CATALOG.open("rb") as stream:
                    items = json.loads(stream.read(2 * 1024 * 1024))
                if isinstance(items, list) and items and all(isinstance(d, dict) for d in items):
                    return items
        except (OSError, ValueError, RecursionError):
            pass
    items = _request("maps/difficulties/all")
    if not items or not all(isinstance(d, dict) and d.get("songHash") and d.get("id") for d in items):
        raise Error("Unexpected AccSaber map list.")
    if CATALOG:
        try:
            CATALOG.parent.mkdir(parents=True, exist_ok=True)
            with tempfile.TemporaryDirectory(dir=CATALOG.parent) as folder:
                path = Path(folder) / "maps.json"
                path.write_text(json.dumps(items, separators=(",", ":")), encoding="utf-8")
                path.replace(CATALOG)
        except OSError:
            pass
    return items


def _chart(song, mode, difficulty):
    # Like the plugin, rule out unranked charts using the public catalog.
    # Compact entries omit the characteristic, so verify a non-Standard
    # match against the detailed map before displaying its scores.
    try:
        candidates = [d for d in _catalog() if str(d.get("songHash")).lower() == song
                      and d.get("difficulty") == difficulty]
    except Error:
        pass  # A catalog outage needn't prevent an individual map lookup.
    else:
        for d in candidates:
            if str(d.get("characteristic") or "Standard").casefold() == mode.casefold():
                return d
        if not any(not d.get("characteristic") for d in candidates):
            return None
    chart = _request(f"maps/hash/{song}?difficulty={difficulty}", optional=True)
    if not chart:
        return None
    if str(chart.get("songHash", "")).lower() != song:
        raise Error("AccSaber returned a different map.")
    return next((d for d in chart.get("difficulties", []) if d.get("difficulty") == difficulty
                 and str(d.get("characteristic")).casefold() == mode.casefold()), None)


def board(digest, mode, difficulty, page, options):
    song = digest.lower()
    if (not re.fullmatch("[a-f0-9]{40}", song) or difficulty not in DIFFICULTIES
            or type(page) is not int or page < 1):
        raise Error("Invalid AccSaber chart selection.")
    name = DIFFICULTIES[difficulty]
    scope = options.get("scope", "global")
    info = {"rows": [], "page": page, "more": False}
    chart = _chart(song, mode, name)
    if not chart:
        info["message"] = "This difficulty is not on AccSaber."
        return info
    diff_id = chart.get("id")
    if not re.fullmatch("[0-9a-fA-F-]{36}", str(diff_id)):
        raise Error("Invalid AccSaber difficulty.")
    code = str(chart.get("categoryCode") or "").replace("_", " ").title()
    category = CATEGORIES.get(chart.get("categoryId"), code or "AccSaber")
    status = (chart.get("status") or "Ranked").title()
    complexity = _number(chart.get("complexity"))
    stats = chart.get("statistics") or {}
    info["summary"] = ", ".join(filter(None, (category, f"{complexity:g} complexity" if complexity else "", status)))
    info["info"] = _fields(("Song", chart.get("songName")), ("Difficulty", name.replace("_PLUS", "+").title()),
                           ("Category", category), ("Status", status), ("Complexity", complexity),
                           ("Mapper", chart.get("mapAuthor")), ("Ranked", (chart.get("rankedAt") or "")[:10]),
                           ("Notes per second", chart.get("nps")), ("Max score", chart.get("maxScore")),
                           ("Max combo", chart.get("maxCombo")), ("Scores", stats.get("totalScores")),
                           ("Average AP", _number(stats.get("averageAp"))), ("Top AP", _number(stats.get("maxAp"))))
    params = {}
    if scope not in ("global", "country"):
        raise Error("Unknown AccSaber filter.")
    if scope == "country":
        country = options.get("country") or ""
        if not re.fullmatch("[a-zA-Z]{2}", country):
            raise Error("Choose a country in Filters.")
        params["country"] = country.upper()
    params.update(page=page - 1, size=PAGE_SIZE)
    data = _request(f"maps/difficulties/{diff_id}/scores?" + urllib.parse.urlencode(params))
    items = data.get("content")
    if (not isinstance(items, list) or len(items) > PAGE_SIZE or data.get("number") != page - 1
            or not all(isinstance(v, dict) for v in items)):
        raise Error("Unexpected AccSaber leaderboard page.")
    pages = data.get("totalPages", 0)
    if "totalScores" not in stats and scope == "global":
        info["info"].extend(_fields(("Scores", data.get("totalElements"))))
    if items and not chart.get("mapAuthor"):
        info["info"].extend(_fields(("Mapper", items[0].get("mapAuthor"))))
    info.update(page=page, pages=pages, more=page < pages, rows=[_row(v, diff_id, song) for v in items])
    return info
