"""Richer public ScoreSaber leaderboard and score data for Pulsecut.

This file is exec'd in online.py's globals. Keep all implementation helpers
prefixed with _ss_ so embedding cannot collide with the existing provider.
"""

from datetime import datetime as _ss_datetime
from functools import lru_cache as _ss_cache

_ss_ROWS_PER_PAGE = 10
_ss_NO_SCORE_MESSAGE = "No public result was found for this chart or replay."


def _ss_get_json(url):
    return _get_json(url, set(SS_API_HOSTS))


def _ss_validate_page(page):
    if isinstance(page, bool):
        raise OnlineError("invalid page")
    try:
        number = int(page)
    except (TypeError, ValueError, OverflowError):
        raise OnlineError("invalid page")
    if number != page or number < 1 or number > MAX_PAGE:
        raise OnlineError("invalid page")
    return number


def _ss_truth(value):
    if isinstance(value, bool):
        return value
    if isinstance(value, str):
        normalized = value.casefold()
        if normalized in ("true", "1", "yes", "on"):
            return True
        if normalized in ("false", "0", "no", "off", ""):
            return False
    raise OnlineError("invalid ScoreSaber boolean option")


def _ss_options(options):
    if not isinstance(options, dict):
        raise OnlineError("invalid board options")
    scope = options.get("scope", "global")
    if not isinstance(scope, str):
        raise OnlineError("invalid ScoreSaber scope")
    scope = scope.casefold()
    if scope not in ("global", "country"):
        raise OnlineError("invalid ScoreSaber scope")

    hide_na = _ss_truth(options.get("hideNA", False))
    country = options.get("country")
    if country is not None:
        if not isinstance(country, str) or re.fullmatch(r"[A-Za-z]{2}", country) is None:
            raise OnlineError("invalid country code")
        country = country.upper()
    if scope == "country" and country is None:
        raise OnlineError("Enter a two-letter country code in Filters.")
    realm_id = options.get("realmId")
    if realm_id is not None:
        if isinstance(realm_id, bool) or re.fullmatch(r"\d+", str(realm_id)) is None:
            raise OnlineError("invalid realm id")
        realm_id = str(realm_id)

    sort = options.get("sort", "rank")
    if not isinstance(sort, str):
        raise OnlineError("invalid ScoreSaber sort")
    sort = sort.casefold()
    direction = options.get("sortDirection", "desc")
    if not isinstance(direction, str) or direction.casefold() not in ("asc", "desc"):
        raise OnlineError("invalid ScoreSaber sort direction")
    direction = direction.casefold()
    if sort not in ("rank", "score", "time", "date", "timeset"):
        raise OnlineError("invalid ScoreSaber sort")

    return {
        "scope": scope,
        "hideNA": hide_na,
        "country": country,
        "realmId": realm_id,
        "sort": sort,
        "sortDirection": direction,
    }


def _ss_add_query(url, values):
    query = urllib.parse.urlencode([(key, value) for key, value in values if value is not None])
    return url + ("&" if "?" in url else "?") + query if query else url


def _ss_entries_for_options(hash_value, options):
    realm_id = options["realmId"]
    if realm_id is None:
        return _ss_map_entries(hash_value)
    url = "https://scoresaber.com/api/v2/leaderboards/hash/" + urllib.parse.quote(hash_value, safe="")
    data = _ss_get_json(_ss_add_query(url, [("realmId", realm_id)]))
    if not isinstance(data, list) or any(not isinstance(item, dict) for item in data):
        raise OnlineError("invalid ScoreSaber map response")
    return data


def _ss_display(value):
    if isinstance(value, (list, dict)):
        try:
            return json.dumps(value, ensure_ascii=False, separators=(",", ":"), allow_nan=False)
        except (TypeError, ValueError):
            return ""
    return _shown(value)


def _ss_chart(raw):
    """Split a raw name such as _ExpertPlus_SoloStandard into difficulty and mode."""
    name, _, mode = str(raw or "").strip("_").partition("_Solo")
    return name.replace("ExpertPlus", "Expert+"), mode


def _ss_status(value):
    return str(value or "").replace("_", " ").capitalize()


def _ss_add_info(info, label, value):
    text = _ss_display(value)
    if text:
        info.append([str(label), text])


def _ss_short_date(value):
    if not isinstance(value, str):
        return ""
    return value[:10] if re.match(r"^\d{4}-\d{2}-\d{2}", value) else value


def _ss_compact_mods(value):
    if isinstance(value, list):
        return "+".join(str(mod) for mod in value if isinstance(mod, str) and mod)
    if isinstance(value, str):
        return value.strip()
    return ""


def _ss_row(item, leaderboard_id, index):
    if isinstance(item.get("score"), dict):
        item = item["score"]
    row = _row_ss(item, leaderboard_id, index)
    player = item.get("player") if isinstance(item.get("player"), dict) else {}
    device = item.get("device") if isinstance(item.get("device"), dict) else {}
    score_id = row["replay"].split(":", 1)[-1] if row["replay"] else _safe_id(item.get("id"))
    row["id"] = score_id
    row["modified"] = max(0, int(_finite_number(item.get("modifiedScore", item.get("unmodifiedScore")))))
    row["country"] = str(player.get("country") or "")
    row["mods"] = _ss_compact_mods(item.get("mods"))
    row["outcome"] = str(item.get("playOutcome") or "CLEAR").upper()
    row["fc"] = item.get("fullCombo") is True and row["outcome"] == "CLEAR"
    bad_cuts = max(0, int(_finite_number(item.get("badCuts"))))
    misses = max(0, int(_finite_number(item.get("missedNotes"))))
    row["mistakeCount"] = bad_cuts + misses
    row["mistakes"] = "FC" if row["fc"] else "{} bad cuts, {} misses".format(bad_cuts, misses)
    row["date"] = _ss_short_date(item.get("createdAt"))
    row["timestamp"] = str(item.get("createdAt") or "")
    fc_accuracy = item.get("fcAcc", item.get("fullComboAccuracy"))
    if fc_accuracy is not None:
        row["fcAccuracy"] = _accuracy_percent(fc_accuracy)
    clan = player.get("clan") or player.get("clanTag") or player.get("clanName") or ""
    row["clan"] = str(clan) if isinstance(clan, (str, int)) else ""
    row["avatar"] = str(player.get("avatar") or "")
    row["device"] = str(device.get("hmd") or "")

    info = []
    _ss_add_info(info, "Modified score", row["modified"])
    _ss_add_info(info, "Mods", row["mods"])
    _ss_add_info(info, "Full combo", row["fc"])
    if "fcAccuracy" in row:
        _ss_add_info(info, "Full combo accuracy", "{:.2f}%".format(row["fcAccuracy"]))
    _ss_add_info(info, "Bad cuts", bad_cuts)
    _ss_add_info(info, "Misses", misses)
    _ss_add_info(info, "Max combo", item.get("maxCombo"))
    _ss_add_info(info, "Outcome", _ss_status(item.get("playOutcome")))
    _ss_add_info(info, "Outcome time (s)", item.get("playOutcomeTime"))
    _ss_add_info(info, "Personal best", item.get("personalBest"))
    _ss_add_info(info, "Replay views", item.get("replayViewCount"))
    _ss_add_info(info, "Game version", item.get("version"))
    _ss_add_info(info, "Weight", item.get("weight"))
    _ss_add_info(info, "Player name in game", player.get("playerNameInGame"))
    _ss_add_info(info, "Player role", player.get("role"))
    _ss_add_info(info, "Headset", device.get("hmd"))
    _ss_add_info(info, "Left controller", device.get("controllerLeft"))
    _ss_add_info(info, "Right controller", device.get("controllerRight"))
    row["info"] = info
    return row


def _ss_board_url(hash_value, mode, difficulty, page, options):
    mode_path = urllib.parse.quote("Solo" + mode, safe="")
    url = "https://scoresaber.com/api/v2/leaderboards/hash/{}/{}/{}/scores".format(
        urllib.parse.quote(hash_value, safe=""), mode_path, difficulty
    )
    api_sort = "timeSet" if options["sort"] in ("time", "date", "timeset") else "score"
    api_scope = None
    if options["scope"] == "country":
        api_scope = options["country"] if options["country"] else "country"
    query = [
        ("page", page),
        ("limit", _ss_ROWS_PER_PAGE),
        ("sort", api_sort),
        ("sortDirection", options["sortDirection"]),
        ("scope", api_scope),
        ("hideNA", "true" if options["hideNA"] else None),
        ("realmId", options["realmId"]),
    ]
    return _ss_add_query(url, query)


def _ss_leaderboard_details(leaderboard_id, options):
    root = "https://scoresaber.com/api/v2/leaderboards/" + leaderboard_id
    details = _ss_get_json(_ss_add_query(root, [("realmId", options["realmId"])]))
    if not isinstance(details, dict):
        details = {}
    plays = {}
    try:
        result = _ss_get_json(_ss_add_query(root + "/play-stats", [("realmId", options["realmId"])]))
        if isinstance(result, dict):
            plays = result
    except OnlineError:
        pass
    return details, plays


def _ss_board_info(leaderboard, play_stats):
    info = []
    map_data = leaderboard.get("map") if isinstance(leaderboard.get("map"), dict) else {}
    difficulty = leaderboard.get("difficulty") if isinstance(leaderboard.get("difficulty"), dict) else {}
    realm = leaderboard.get("realm") if isinstance(leaderboard.get("realm"), dict) else {}
    name, mode = _ss_chart(difficulty.get("rawDifficulty"))
    for label, value in (
        ("Song", map_data.get("songName")),
        ("Subtitle", map_data.get("songSubName")),
        ("Artist", map_data.get("songAuthorName")),
        ("Mapper", map_data.get("levelAuthorName")),
        ("BPM", map_data.get("bpm")),
        ("Mode", mode),
        ("Difficulty", name),
        ("Stars", realm.get("stars") or None),
        ("Realm", realm.get("realmName")),
        ("Ranked since", _ss_short_date(realm.get("rankedAt"))),
        ("Positive modifiers", realm.get("positiveModifiers")),
        ("Status", _ss_status(realm.get("leaderboardStatus"))),
        ("Max score", leaderboard.get("maxScore")),
        ("Legacy max score", leaderboard.get("legacyMaxScore")),
        ("Scores", leaderboard.get("totalScores")),
        ("Daily scores", leaderboard.get("dailyScores")),
        ("Plays", play_stats.get("totalPlays")),
        ("Clears", play_stats.get("clearPlays")),
        ("Fails", play_stats.get("failPlays")),
        ("Quits", play_stats.get("quitPlays")),
        ("Restarts", play_stats.get("restartPlays")),
    ):
        _ss_add_info(info, label, value)
    summary = []
    if realm.get("stars"):
        summary.append("{}★".format(_ss_display(realm["stars"])))
    if realm.get("leaderboardStatus"):
        summary.append(_ss_status(realm["leaderboardStatus"]))
    if leaderboard.get("maxScore") is not None:
        summary.append("Max {:,}".format(max(0, int(_finite_number(leaderboard["maxScore"])))))
    if leaderboard.get("totalScores") is not None:
        summary.append("{:,} scores".format(max(0, int(_finite_number(leaderboard["totalScores"])))))
    if play_stats.get("totalPlays") is not None:
        summary.append("{:,} plays".format(max(0, int(_finite_number(play_stats["totalPlays"])))))
    return ", ".join(summary), info


def _ss_metadata_pages(metadata):
    return _page_total(metadata)


def rich_ss_board(hash_value, mode, difficulty, page, options):
    page = _ss_validate_page(page)
    options = _ss_options(options)
    if not isinstance(hash_value, str) or re.fullmatch(r"[A-Fa-f0-9]{40}|ost_[A-Za-z0-9]{1,39}", hash_value) is None:
        raise OnlineError("invalid chart hash")
    if not isinstance(mode, str) or not isinstance(difficulty, int) or isinstance(difficulty, bool):
        raise OnlineError("invalid chart difficulty")

    entries = _ss_entries_for_options(hash_value, options)
    leaderboard = _select_ss_leaderboard(entries, mode, difficulty)
    leaderboard_id = _safe_id(leaderboard.get("id"))
    details, play_stats = _ss_leaderboard_details(leaderboard_id, options)
    summary, board_info = _ss_board_info(details, play_stats)
    actual_page = page
    response = _ss_get_json(_ss_board_url(hash_value, mode, difficulty, actual_page, options))
    raw_rows, metadata = _rows_from_ss(response)
    if isinstance(metadata, dict) and str(metadata.get("page", "")).isdecimal():
        actual_page = max(1, int(metadata["page"]))
    rows = [_ss_row(item, leaderboard_id, (actual_page - 1) * _ss_ROWS_PER_PAGE + index) for index, item in enumerate(raw_rows, 1)]
    pages = _ss_metadata_pages(metadata)
    more = actual_page < pages if pages is not None else len(raw_rows) == _ss_ROWS_PER_PAGE
    result = {
        "page": actual_page,
        "rows": rows,
        "more": more,
        "pages": pages,
        "summary": summary,
        "info": board_info,
    }
    return result


def _ss_detail_label(key):
    spaced = re.sub(r"([a-z0-9])([A-Z])", r"\1 \2", str(key)).replace("_", " ")
    return spaced[:1].upper() + spaced[1:]


def _ss_detail_value(value):
    if isinstance(value, dict):
        return ", ".join("{}: {}".format(key, _ss_display(child)) for key, child in value.items() if child is not None)
    if isinstance(value, list):
        return ", ".join(_ss_display(child) for child in value)
    return _ss_display(value)


def _ss_graph(values, normalize_cut_score=False):
    if not isinstance(values, list):
        return None
    graph = []
    for value in values:
        number = _finite_number(value, float("nan"))
        if not math.isfinite(number):
            return None
        graph.append(number / 115.0 if normalize_cut_score else number)
    return graph


def rich_ss_detail(score_id):
    score_id = _safe_id(score_id, r"[0-9]{1,24}")
    url = "https://scoresaber.com/api/v2/scores/{}?includeScoreStats=true".format(score_id)
    response = _ss_get_json(url)
    if not isinstance(response, dict) or not isinstance(response.get("score"), dict):
        raise OnlineError("invalid ScoreSaber score response")
    score = response["score"]
    if str(score.get("id", "")) != score_id:
        raise OnlineError("invalid ScoreSaber score response")
    stats = response.get("scoreStats")
    if not isinstance(stats, dict):
        stats = {}
        try:
            fetched = _ss_get_json("https://scoresaber.com/api/v2/scores/{}/stats".format(score_id))
            if isinstance(fetched, dict):
                stats = fetched
        except OnlineError:
            pass

    info = []
    leaderboard = response.get("leaderboard") if isinstance(response.get("leaderboard"), dict) else {}
    map_data = leaderboard.get("map") if isinstance(leaderboard.get("map"), dict) else {}
    difficulty = leaderboard.get("difficulty") if isinstance(leaderboard.get("difficulty"), dict) else {}
    realm = leaderboard.get("realm") if isinstance(leaderboard.get("realm"), dict) else {}
    player = score.get("player") or {}
    pid = str(player.get("id", ""))
    if re.fullmatch("[0-9]{1,24}", pid):
        profile_url = _ss_add_query("https://scoresaber.com/api/v2/players/" + pid, [("realmId", realm.get("realmId"))])
        try:
            profile = _ss_get_json(profile_url)
        except OnlineError:
            profile = {}
        if isinstance(profile, dict) and str(profile.get("id")) == pid:
            ranks = profile.get("stats") or {}
            for key, title in (("rank","Player rank"), ("countryRank","Country rank"),
                    ("totalPP","Player PP"), ("plusOnePP","PP for +1"),
                    ("averageAccuracy","Average accuracy (%)"), ("totalPlayedRankedLeaderboards","Ranked maps played"),
                    ("totalSubmittedPlays","Submitted plays"), ("realmName","Player realm")):
                _ss_add_info(info, title, ranks.get(key))
            _ss_add_info(info, "Rank change", _rank_change(ranks.get("rankChange")))
            _ss_add_info(info, "Followers", profile.get("followers"))
    name, mode = _ss_chart(difficulty.get("rawDifficulty"))
    for label, value in (
        ("Song", map_data.get("songName")),
        ("Artist", map_data.get("songAuthorName")),
        ("Mapper", map_data.get("levelAuthorName")),
        ("Mode", mode),
        ("Difficulty", name),
        ("BPM", map_data.get("bpm")),
        ("Stars", realm.get("stars") or None),
        ("Leaderboard status", _ss_status(realm.get("leaderboardStatus"))),
        ("Leaderboard max score", leaderboard.get("maxScore")),
        ("Leaderboard scores", leaderboard.get("totalScores")),
        ("PP weight", score.get("weight")),
        ("Replay views", score.get("replayViewCount")),
    ):
        _ss_add_info(info, label, value)

    result = _ss_stats(stats, info)
    result["mods"] = _ss_compact_mods(score.get("mods"))
    return result


def _ss_stats(stats, info):
    ignored = {"scoreGraph", "gridCutDetails", "accuracyTimeline", "totalScore", "fcAcc",
               "handSummary", "accuracyDistribution", "underswingStats"}
    fc_accuracy = stats.get("fcAcc")
    if fc_accuracy is not None:
        _ss_add_info(info, "Full combo accuracy", "{:.2f}%".format(_accuracy_percent(fc_accuracy)))
    for key, value in stats.items():
        if key in ignored or value is None:
            continue
        title = _ss_detail_label(key)
        if key in ("leftTiming", "rightTiming"):
            value = "{:.3f} ms".format(_finite_number(value) * 1000)
        elif key.endswith(("Preswing", "Postswing")):
            value = "{:.2%}".format(_finite_number(value))
        elif key.endswith("AverageCut"):
            title += " before, center, after"
        _ss_add_info(info, title, _ss_detail_value(value))
    for stat in stats.get("handSummary") or []:
        if isinstance(stat, dict):
            for side in ("left","right"):
                hand = stat.get(side)
                if isinstance(hand, dict):
                    _ss_add_info(info, side.title() + " " + str(stat.get("label", "")),
                        "{} cuts    {:.2f} avg    {:.3f} TD".format(hand.get("count",0),
                            _finite_number(hand.get("avgScore")), _finite_number(hand.get("avgTd"))))
    for key, value in (stats.get("underswingStats") or {}).items():
        _ss_add_info(info, "Underswing " + _ss_detail_label(key), value)

    result = {"info": info, "endTime": stats.get("endTime"),
              "jump": stats.get("jumpDistance")}
    distribution = stats.get("accuracyDistribution") or {}
    for side in ("left","right"):
        values = distribution.get(side+"Count")
        if isinstance(values,list) and len(values)==16:
            result[side+"Distribution"] = values
    graph = _ss_graph(stats.get("scoreGraph"))
    if graph is not None:
        result["graph"] = graph
    timeline = stats.get("accuracyTimeline")
    if isinstance(timeline, dict):
        for hand, output_key in (("left", "graphLeft"), ("right", "graphRight")):
            hand_data = timeline.get(hand)
            values = hand_data.get("actual") if isinstance(hand_data, dict) else None
            if values is None and isinstance(hand_data, dict):
                values = hand_data.get("fullSwing")
            hand_graph = _ss_graph(values, normalize_cut_score=True)
            if hand_graph is not None:
                result[output_key] = hand_graph
    grid_details = stats.get("gridCutDetails")
    cells = grid_details.get("grid") if isinstance(grid_details, dict) else None
    if isinstance(cells, list) and len(cells) == 12:
        grid = []
        for cell in cells:
            if not isinstance(cell, dict):
                grid = []
                break
            number = _finite_number(cell.get("avgScore"), float("nan"))
            if not math.isfinite(number):
                grid = []
                break
            grid.append(number / 115.0)
        if len(grid) == 12:
            result["grid"] = grid
            result["groups"] = grid_details.get("summaryGrids", [])
            result["cells"] = [{"count": c.get("count")} for c in cells]
    return result
