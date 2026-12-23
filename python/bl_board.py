"""Richer public BeatLeader board and score detail data for Pulsecut."""

import datetime as _bl_datetime


def _bl_rich_text(value):
    if value is None or isinstance(value, bool):
        return ""
    return str(value).strip()


def _bl_rich_int(value):
    if isinstance(value, bool) or value is None:
        return None
    try:
        number = float(value)
    except (TypeError, ValueError, OverflowError):
        return None
    if not math.isfinite(number):
        return None
    return int(number)


def _bl_rich_date(value):
    timestamp = _bl_rich_int(value)
    if timestamp is None or timestamp <= 0:
        return ""
    if timestamp > 100000000000:
        timestamp //= 1000
    try:
        return _bl_datetime.datetime.fromtimestamp(
            timestamp, _bl_datetime.timezone.utc
        ).strftime("%Y-%m-%d")
    except (OverflowError, OSError, ValueError):
        return ""


def _bl_rich_pairs(items):
    result = []
    for label, value in items:
        if value is None or value == "":
            continue
        result.append([str(label), _shown(value)])
    return result


def _bl_rich_mods(value):
    if isinstance(value, str):
        return value.strip()
    if isinstance(value, (list, tuple)):
        parts = [str(part).strip() for part in value if isinstance(part, str) and part.strip()]
        return ", ".join(parts)
    if isinstance(value, dict):
        parts = []
        for key, enabled in value.items():
            if enabled is True:
                parts.append(str(key))
        return ", ".join(parts)
    return ""


def _bl_rich_clan(score, player):
    value = _pick(player, "clans", "clan")
    if value is None:
        value = _pick(score, "clans", "clan")
    if isinstance(value, dict):
        return _bl_rich_text(_pick(value, "tag", "tagName", "name"))
    if isinstance(value, (list, tuple)):
        tags = []
        for clan in value:
            if isinstance(clan, dict):
                tag = _bl_rich_text(_pick(clan, "tag", "tagName", "name"))
                if tag:
                    tags.append(tag)
            elif isinstance(clan, str) and clan.strip():
                tags.append(clan.strip())
        return ", ".join(tags)
    return _bl_rich_text(value)


def _bl_rich_mistakes(score, full_combo):
    if full_combo:
        return "FC"
    labels = (
        ("missedNotes", "misses"),
        ("badCuts", "bad cuts"),
        ("bombCuts", "bomb cuts"),
        ("wallsHit", "walls hit"),
    )
    parts = []
    for field, label in labels:
        number = _bl_rich_int(score.get(field))
        if number is not None:
            parts.append("{} {}".format(max(0, number), label))
    return ", ".join(parts)


def _bl_rich_row(score, index):
    row = _row_bl(score, index)
    player = score.get("player") if isinstance(score.get("player"), dict) else {}
    score_id = _safe_id(score.get("id"))
    modified = _bl_rich_int(_pick(score, "modifiedScore", "score"))
    if modified is None:
        modified = _bl_rich_int(score.get("baseScore"))
    full_combo = score.get("fullCombo") is True
    country = _bl_rich_text(_pick(score, "country") or _pick(player, "country")).upper()
    modifiers = _bl_rich_mods(_pick(score, "modifiers", "mods"))
    pauses = _bl_rich_int(score.get("pauses"))
    date = _bl_rich_date(_pick(score, "timeSet", "timeset"))
    avatar = _bl_rich_text(_pick(player, "avatar", "profilePicture", "avatarUrl"))
    clan = _bl_rich_clan(score, player)
    headset = _bl_rich_text(_pick(score, "headsetName", "hmdName"))
    controller = _bl_rich_text(_pick(score, "controllerName"))
    fc_accuracy = _pick(score, "fcAccuracy", "fcAcc")
    fc_pp = _pick(score, "fcPp", "fcPP")
    info = _bl_rich_pairs(
        (
            ("Modified score", modified),
            ("FC accuracy", "{:.2f}%".format(_accuracy_percent(fc_accuracy)) if fc_accuracy is not None else None),
            ("FC PP", "{:.2f}".format(_finite_number(fc_pp)) if fc_pp is not None else None),
            ("Modifiers", modifiers),
            ("With PP", "Yes" if score.get("withPp") is True else "No" if score.get("withPp") is False else None),
            ("Misses", score.get("missedNotes")),
            ("Bad cuts", score.get("badCuts")),
            ("Bomb cuts", score.get("bombCuts")),
            ("Walls hit", score.get("wallsHit")),
            ("Pauses", pauses),
            ("Headset", headset or _pick(score, "hmd")),
            ("Controller", controller or score.get("controller") or None),
            ("Max combo", score.get("maxCombo")),
            ("115 streak", score.get("maxStreak")),
            ("Player rank", player.get("rank")),
            ("Country rank", player.get("countryRank")),
            ("Player PP", player.get("pp")),
            ("Prestige", player.get("prestige")),
            ("Level", player.get("level")), ("Experience", player.get("experience")),
            ("Roles", _bl_rich_text(player.get("role")).strip(", ")),
            ("Profile message", (player.get("profileSettings") or {}).get("message")),
            ("Pass PP", score.get("passPP")),
            ("Accuracy PP", score.get("accPP")),
            ("Tech PP", score.get("techPP")),
            ("Bonus PP", score.get("bonusPp")),
            ("Weight", score.get("weight")),
            ("Replay views", score.get("replaysWatched")),
            ("Play count", score.get("playCount")),
            ("Platform", score.get("platform")),
            ("Clan", clan),
        )
    )
    row.update(
        {
            "id": score_id,
            "modified": modified if modified is not None else 0,
            "country": country,
            "mods": modifiers,
            "fc": full_combo,
            "mistakes": _bl_rich_mistakes(score, full_combo),
            "mistakeCount": sum(max(0, _bl_rich_int(score.get(key)) or 0)
                                for key in ("missedNotes", "badCuts", "bombCuts", "wallsHit")),
            "date": date,
            "timestamp": _bl_timestamp(_pick(score, "timeSet", "timeset")),
            "clan": clan,
            "avatar": avatar,
            "pauses": pauses,
            "info": info,
        }
    )
    return row


def _bl_timestamp(value):
    seconds = _bl_rich_int(value)
    if not seconds or not _bl_rich_date(seconds):
        return ""
    if seconds > 100000000000:
        seconds //= 1000
    return _bl_datetime.datetime.fromtimestamp(seconds, _bl_datetime.timezone.utc).strftime("%Y-%m-%d %H:%M:%S")


def _bl_clan_row(score, index):
    clan = score.get("clan") or {}
    pct = clan.get("rankedPoolPercentCaptured")
    return {
        "rank": _bl_rich_int(score.get("rank")) or index,
        "clan": _bl_rich_text(clan.get("tag")), "name": _bl_rich_text(clan.get("name")),
        "avatar": _bl_rich_text(_pick(clan, "avatar", "icon")), "modified": _bl_rich_int(score.get("modifiedScore")),
        "accuracy": _accuracy_percent(score.get("accuracy")), "pp": _finite_number(score.get("pp")),
        "date": _bl_rich_date(score.get("timepost")), "timestamp": _bl_timestamp(score.get("timepost")),
        "clanRank": clan.get("rank"), "clanPP": clan.get("pp"), "captures": clan.get("captureLeaderboardsCount"),
        "info": _bl_rich_pairs([
            ("Clan", clan.get("name")), ("Tag", clan.get("tag")), ("Global clan rank", clan.get("rank")),
            ("Total clan PP", clan.get("pp")), ("Captured maps", clan.get("captureLeaderboardsCount")),
            ("Ranked pool captured", "{:.2%}".format(pct) if pct is not None else None),
            ("Combined score", score.get("modifiedScore")), ("Map PP", score.get("pp")),
        ]),
    }


def _bl_rich_contexts():
    url = "https://api.beatleader.com/mod/leaderboardContexts"
    try:
        data = _get_json(url, set(BL_API_HOSTS))
    except OnlineError:
        return None
    if isinstance(data, dict):
        data = _pick(data, "contexts", "data", "leaderboardContexts")
    if not isinstance(data, list):
        return None
    result = []
    for item in data:
        if isinstance(item, str):
            key = item.strip()
            label = key
        elif isinstance(item, (list, tuple)) and len(item) >= 2:
            key = _bl_rich_text(item[0])
            label = _bl_rich_text(item[1]) or key
        elif isinstance(item, dict):
            key = _bl_rich_text(_pick(item, "key", "context", "value", "id"))
            label = _bl_rich_text(_pick(item, "displayName", "display", "name", "label")) or key
        else:
            continue
        if re.fullmatch(r"[a-zA-Z0-9_-]{1,48}", key) and not any(existing[0] == key for existing in result):
            # Some names arrive joined, such as SlowerSong.
            result.append([key, re.sub(r"(?<=[a-z])(?=[A-Z])", " ", label)])
    return result


def rich_bl_board(hash_value, mode, difficulty, page, options):
    if not isinstance(options, dict) or type(page) is not int or not 1 <= page <= MAX_PAGE:
        raise OnlineError("invalid BeatLeader request")
    if not re.fullmatch("[a-fA-F0-9]{40}|[A-Za-z0-9]{1,39}", hash_value):
        raise OnlineError("invalid chart hash")
    scope = options.get("scope", "global")
    if scope not in ("global", "clan", "clans"):
        raise OnlineError("unsupported BeatLeader scope")
    context = _safe_id(options.get("context") or "modifiers", r"[A-Za-z0-9_-]{1,48}")
    params = {"count": 10}
    params["page"] = page
    segment = scope
    if scope == "clan":
        segment = "clan_" + _safe_id(options.get("clanTag"), r"[A-Za-z0-9_-]{1,12}")
        params["primaryClan"] = "true"

    entries = _bl_map_entries(hash_value)
    leaderboard_id = _select_bl_leaderboard(entries, mode, difficulty)
    entry = next(e for e in entries if str(_pick(e, "leaderboardId", "id")) == leaderboard_id)
    diff = entry["difficulty"]
    song = entry.get("song") or {}
    name = diff.get("difficultyName") or {1:"Easy", 3:"Normal", 5:"Hard", 7:"Expert", 9:"ExpertPlus"}[difficulty]
    parts = (hash_value, name, mode, context, segment, "page")
    endpoint = "v3/scores/"
    if scope == "clans":
        parts = (hash_value, name, mode, "page")
        endpoint = "v1/clanScores/"
        params = {"count": 10, "page": page}
    path = "/".join(urllib.parse.quote(s, safe="") for s in parts)
    response = _get_json("https://api.beatleader.com/" + endpoint + path + "?" +
                         urllib.parse.urlencode(params), BL_API_HOSTS)
    raw, _ = _rows_from_bl(response)
    meta = response.get("metadata") or {}
    actual = max(1, _bl_rich_int(meta.get("page")) or page)
    total = _bl_rich_int(meta.get("total"))
    pages = math.ceil(total / 10) if total is not None else None
    make_row = _bl_clan_row if scope == "clans" else _bl_rich_row
    scores = [make_row(s, (actual - 1) * 10 + i) for i,s in enumerate(raw, 1)]
    statuses = ("Unranked", "Nominated", "Qualified", "Ranked", "Unrankable", "Outdated", "Event", "OST")
    code = _bl_rich_int(diff.get("status"))
    status = statuses[code] if code is not None and 0 <= code < len(statuses) else None
    contexts = _bl_rich_contexts() if options.get("includeContexts", True) else []
    label = next((title for key, title in contexts or [] if key == context), context)
    if scope == "clans":
        label = "Clan standings"
    summary = [status]
    if diff.get("stars"):
        summary.append("{:.2f}★".format(_finite_number(diff["stars"])))
    if diff.get("maxScore"):
        summary.append("Max {:,}".format(int(diff["maxScore"])))
    if total is not None:
        summary.append(("{:,} clans" if scope == "clans" else "{:,} scores").format(total))
    owner = entry.get("clan") or {}
    if owner.get("tag"):
        summary.append("Captured by " + str(owner["tag"]))
    mask = _bl_rich_int(diff.get("type")) or 0
    map_types = [name for i, name in enumerate(("Acc", "Tech", "Midspeed", "Speed",
                                                "Fitbeat", "Linear", "Bomb Avoidance")) if mask & (1 << i)]
    if mask >> 7:
        map_types.append("Other ({})".format(mask & ~127))
    info = _bl_rich_pairs([
        ("Song", song.get("name")), ("Mapper", song.get("mapper")),
        ("Mode", mode), ("Difficulty", name.replace("ExpertPlus", "Expert+")), ("Status", status), ("Context", label),
        ("Map types", ", ".join(map_types)), ("Ranked (UTC)", _bl_timestamp(diff.get("rankedTime"))),
        ("Qualified (UTC)", _bl_timestamp(diff.get("qualifiedTime"))),
        ("Nominated (UTC)", _bl_timestamp(diff.get("nominatedTime"))),
        ("Maximum score", diff.get("maxScore")), ("Clans" if scope == "clans" else "Scores", total), ("BPM", song.get("bpm")),
        ("Captor clan", owner.get("name")), ("Contested", entry.get("clanRankingContested")),
        ("Length", "{}:{:02d}".format(*divmod(int(_finite_number(diff["duration"])), 60)) if diff.get("duration") else None),
        ("Stars", diff.get("stars") or None),
        ("Predicted accuracy", "{:.2%}".format(diff["predictedAcc"]) if diff.get("predictedAcc") else None),
        ("Pass rating", diff.get("passRating")), ("Accuracy rating", diff.get("accRating")),
        ("Tech rating", diff.get("techRating")), ("Notes per second", diff.get("nps")),
        ("Note jump speed", diff.get("njs")), ("Jump offset", diff.get("noteJumpStartBeatOffset")),
        ("Notes", diff.get("notes")), ("Chains", diff.get("chains")), ("Arcs", diff.get("sliders")),
        ("Bombs", diff.get("bombs")), ("Walls", diff.get("walls")),
        ("Peak sustained eBPM", diff.get("peakSustainedEBPM")),
        ("Linear swings", "{:.2%}".format(diff["linearPercentage"]) if diff.get("linearPercentage") is not None else None),
        ("Clan", options.get("clanTag") if scope == "clan" else None),
    ])
    qualification = entry.get("qualification")
    if isinstance(qualification, dict):
        criteria = {1: "Passed", 2: "Failed", 3: "On hold"}.get(qualification.get("criteriaMet"), "Awaiting check")
        info += _bl_rich_pairs([
            ("Criteria", criteria), ("Qualification approved", qualification.get("approved")),
            ("Criteria notes", qualification.get("criteriaCommentary")),
            ("Criteria checked (UTC)", _bl_timestamp(qualification.get("criteriaTimeset"))),
            ("Approval (UTC)", _bl_timestamp(qualification.get("approvalTimeset"))),
        ])
    modifiers = diff.get("modifierValues") or {}
    changes = ["{} {:+.1%}".format(k.upper(), v) for k, v in modifiers.items()
               if k != "modifierId" and isinstance(v, (int, float))]
    for start in range(0, len(changes), 4):
        info.append(["Map modifier values", ", ".join(changes[start:start+4])])
    for prefix, title in (("ss","Slower"), ("fs","Faster"), ("sf","Super Fast"), ("bfs","Better Faster"), ("bsf","Better Super Fast")):
        ratings = diff.get("modifiersRating") or {}
        values = [ratings.get(prefix + k) for k in ("Stars", "PassRating", "AccRating", "TechRating")]
        if all(v is not None for v in values):
            info.append([title + " ratings (stars, pass, accuracy, tech)", ", ".join("{:.2f}".format(v) for v in values)])
    result = {
        "rows": scores, "page": actual, "pages": pages, "contexts": contexts,
        "more": actual < pages if pages is not None else len(scores) == 10,
        "summary": ", ".join(s for s in summary if s), "info": info,
    }
    return result


def _bl_rich_numbers(value):
    if not isinstance(value, (list, tuple)):
        return None
    result = []
    for item in value:
        if isinstance(item, bool):
            continue
        try:
            number = float(item)
        except (TypeError, ValueError, OverflowError):
            continue
        if math.isfinite(number):
            result.append(number)
    return result or None


def _bl_rich_detail_info(score):
    player = score.get("player") if isinstance(score.get("player"), dict) else {}
    full_combo = score.get("fullCombo") is True
    country = _bl_rich_text(_pick(score, "country") or _pick(player, "country")).upper()
    return _bl_rich_pairs(
        (
            ("FC accuracy", "{:.2f}%".format(_accuracy_percent(_pick(score, "fcAccuracy", "fcAcc"))) if _pick(score, "fcAccuracy", "fcAcc") is not None else None),
            ("Modified score", _bl_rich_int(_pick(score, "modifiedScore", "score"))),
            ("Modifiers", _bl_rich_mods(_pick(score, "modifiers", "mods"))),
            ("FC PP", "{:.2f}".format(_finite_number(_pick(score, "fcPp", "fcPP"))) if _pick(score, "fcPp", "fcPP") is not None else None),
            ("Full combo", "Yes" if full_combo else "No" if score.get("fullCombo") is False else None),
            ("Misses", score.get("missedNotes")),
            ("Bad cuts", score.get("badCuts")),
            ("Bomb cuts", score.get("bombCuts")),
            ("Walls hit", score.get("wallsHit")),
            ("Pauses", score.get("pauses")),
            ("Headset", _pick(score, "headsetName", "hmdName", "hmd")),
            ("Controller", score.get("controllerName") or score.get("controller") or None),
            ("Platform", score.get("platform")),
            ("Country", country),
            ("Date", _bl_rich_date(_pick(score, "timeSet", "timeset"))),
            ("Clan", _bl_rich_clan(score, player)),
        )
    )


def rich_bl_detail(score_id):
    score_id = _safe_id(score_id, r"[0-9]{1,24}")
    data = _get_json("https://api.beatleader.com/score/" + score_id, set(BL_API_HOSTS))
    score = data.get("score") if isinstance(data, dict) and isinstance(data.get("score"), dict) else data
    if not isinstance(score, dict) or str(score.get("id", "")) != score_id:
        raise OnlineError("invalid BeatLeader score response")
    result = {"info": _bl_rich_detail_info(score)}
    try:
        stats = _get_json("https://api.beatleader.com/score/statistic/" + score_id, BL_STATS_HOSTS)
    except OnlineError:
        stats = None
        result["message"] = "BeatLeader has no accessible statistics for this score."
    if isinstance(stats, dict):
        accuracy_tracker = _pick(stats, "accuracyTracker")
        graph_tracker = _pick(stats, "scoreGraphTracker")
        if not isinstance(accuracy_tracker, dict):
            accuracy_tracker = {}
        if not isinstance(graph_tracker, dict):
            graph_tracker = {}
        graph = _bl_rich_numbers(_pick(graph_tracker, "graph") or _pick(stats, "graph"))
        graph_left = _bl_rich_numbers(_pick(graph_tracker, "graphLeft") or _pick(stats, "graphLeft"))
        graph_right = _bl_rich_numbers(_pick(graph_tracker, "graphRight") or _pick(stats, "graphRight"))
        grid = _bl_rich_numbers(_pick(accuracy_tracker, "gridAcc") or _pick(stats, "grid"))
        if graph is not None:
            result["graph"] = graph
        if graph_left is not None:
            result["graphLeft"] = graph_left
        if graph_right is not None:
            result["graphRight"] = graph_right
        if grid is not None and len(grid) == 12:
            # BeatLeader starts at floor level, ScoreSaber at the highest row.
            result["grid"] = [x / 115 for x in grid[8:] + grid[4:8] + grid[:4]]
        hit = stats.get("hitTracker") or {}
        win = stats.get("winTracker") or {}
        result["endTime"] = win.get("endTime")
        result["jump"] = win.get("jumpDistance")
        result["mods"] = _bl_rich_mods(_pick(score, "modifiers", "mods"))
        def pair(source, key, scale=1, unit=""):
            values = [source.get(hand + key) for hand in ("left", "right")]
            if any(v is None for v in values):
                return None
            return "Left {}, right {}".format(
                "{:g}{}".format(round(values[0] * scale, 3), unit),
                "{:g}{}".format(round(values[1] * scale, 3), unit),
            )

        extra = [("Max combo", hit.get("maxCombo")), ("115 streak", hit.get("maxStreak"))]
        for side in ("Left", "Right"):
            cuts = accuracy_tracker.get(side.lower() + "AverageCut")
            extra.append((side + " average cut", accuracy_tracker.get("acc" + side)))
            if isinstance(cuts, list) and len(cuts) == 3:
                extra.append((side + " average cut values", ", ".join("{:.2f}".format(c) for c in cuts)))
        extra.extend([
            ("Timing", pair(hit, "Timing", 1000, " ms")),
            ("Time dependence", pair(accuracy_tracker, "TimeDependence")),
            ("Pre-swing", pair(accuracy_tracker, "Preswing", 100, "%")),
            ("Post-swing", pair(accuracy_tracker, "Postswing", 100, "%")),
            ("Misses", pair(hit, "Miss")), ("Bad cuts", pair(hit, "BadCuts")),
            ("Bomb cuts", pair(hit, "Bombs")), ("Jump distance (m)", win.get("jumpDistance")),
            ("Average height (m)", win.get("averageHeight")), ("Paused (s)", win.get("totalPauseDuration")),
            ("End time (s)", win.get("endTime")), ("Maximum score", win.get("maxScore")),
            ("Passed", win.get("won")), ("Failure time (s)", win.get("failTime") or None),
        ])
        head = win.get("averageHeadPosition")
        if isinstance(head, dict):
            extra.append(("Average head position (m)", ", ".join(
                "{} {:.3f}".format(k.upper(), head.get(k, 0)) for k in "xyz"
            )))
        result["info"] = _bl_rich_pairs(extra) + result["info"]
    return result
