"""Pulsecut Discover worker. One JSON request per isolated process."""

import sys, json, re, random, sqlite3, time, tempfile, zipfile, io, os
from pathlib import Path
from urllib.request import Request, urlopen
from urllib.parse import urlencode, quote
from urllib.error import HTTPError, URLError
from concurrent.futures import ThreadPoolExecutor
from datetime import datetime

WORKERS = Path(__file__).resolve().parent
BASE = WORKERS.parent
sys.path.insert(0, str(WORKERS))
from online import compute_song_hash, _hb_accuracy, _hb_maximum, _hb_names

BS = "https://api.beatsaver.com/"
HB = "https://hitbloq.com/"
BL = "https://api.beatleader.xyz/"
SS = "https://scoresaber.com/api/"
# The endings of Hitbloq's chart IDs for each characteristic.
MODES = {"s": "Standard", "sll": "Lawless", "sna": "NoArrows"}
CACHE = BASE / "target" / "discover"
CACHE.mkdir(parents=True, exist_ok=True)


def read(url, limit=16000000):
    req = Request(
        url,
        headers={"User-Agent": "Pulsecut/1.0", "Content-Type": "application/json"},
    )
    with urlopen(req, timeout=15) as res:
        b = res.read(limit + 1)
        if len(b) > limit:
            raise ValueError("File too large")
        return b


def get(url, ttl=0):
    import hashlib

    file = CACHE / hashlib.sha256(url.encode()).hexdigest()
    if ttl and file.exists() and time.time() - file.stat().st_mtime < ttl:
        return json.loads(file.read_bytes())
    b = read(url)
    result = json.loads(b)
    if ttl:
        tmp = file.with_suffix("." + str(os.getpid()))
        tmp.write_bytes(b)
        tmp.replace(file)
    return result


def valid(s, pattern=r"[A-Za-z0-9_-]{1,90}"):
    if not re.fullmatch(pattern, s):
        raise ValueError("Invalid identifier")
    return s


def digest(h):
    return valid(h.lower(), r"[a-f0-9]{40}")


def inventory(root):
    import hashlib

    file = CACHE / (
        "levels-"
        + hashlib.sha256(str(root.resolve()).encode()).hexdigest()[:12]
        + ".json"
    )
    if not file.exists() and (CACHE / "levels.json").exists():
        legacy = json.loads((CACHE / "levels.json").read_bytes())
        if any(Path(k).parent == root for k in legacy):
            file.write_text(json.dumps(legacy))
    try:
        db = json.loads(file.read_bytes())
    except Exception:
        db = {}
    result = {}
    for p in root.iterdir():
        try:
            if not (p / "Info.dat").is_file():
                continue
            stamp = max(f.stat().st_mtime_ns for f in p.glob("*.dat"))
            key = str(p)
            if db.get(key, [None])[0] != stamp:
                db[key] = [stamp, compute_song_hash(key)]
            result[db[key][1]] = key
        except Exception:
            continue
    tmp = file.with_suffix("." + str(os.getpid()))
    tmp.write_text(json.dumps(db))
    tmp.replace(file)
    return result


def install(root, h, title):
    h = digest(h)
    raw = read("https://cdn.beatsaver.com/" + h + ".zip", limit=150000000)
    with tempfile.TemporaryDirectory(dir=root.parent) as temp, zipfile.ZipFile(
        io.BytesIO(raw)
    ) as z:
        if len(z.filelist) > 500 or sum(i.file_size for i in z.filelist) > 400000000:
            raise ValueError("Map too large")
        folder = Path(temp) / "song"
        folder.mkdir()
        for i in z.filelist:
            name = i.filename
            if i.is_dir():
                continue
            if re.search(r'[/\\:*?"<>|\x00-\x1f]', name) or (
                os.path.isreserved(name)
                if hasattr(os.path, "isreserved")
                else Path(name).is_reserved()
            ):
                raise ValueError("Unsafe map path")
            if Path(name).suffix.lower() in (
                ".dat",
                ".ogg",
                ".egg",
                ".wav",
                ".mp3",
                ".jpg",
                ".jpeg",
                ".png",
                ".webp",
                ".json",
                ".bpm",
            ):
                with (folder / name).open("xb") as f:
                    f.write(z.read(i))
        info = json.loads((folder / "Info.dat").read_bytes())

        def check(v):
            if isinstance(v, dict):
                for k, x in v.items():
                    if (
                        k.lower().endswith("filename")
                        and x
                        and re.search(r"[/\\:]|\.\.", x)
                    ):
                        raise ValueError("Invalid map file reference")
                    check(x)
            elif isinstance(v, list):
                for x in v:
                    check(x)

        check(info)
        if compute_song_hash(str(folder)) != h:
            raise ValueError("Map hash mismatch")
        dest = root / (
            "PC "
            + h[:10]
            + " "
            + (re.sub(r"[^\w .()-]", "", title)[:65].strip(" .") or "Map")
        )
        folder.rename(dest)
        return str(dest)


def row(name, sub="", **kwargs):
    return dict(name=name, sub=sub, **kwargs)


def amount(n, noun):
    return f"{n:,} {noun}" + ("" if n == 1 else "s")


def song(m, owned):
    v = next(x for x in m["versions"] if x["state"] == "Published")
    h = digest(v["hash"])
    a = m["metadata"]
    stats = m["stats"]
    length = f"{int(a['duration'])//60}:{int(a['duration'])%60:02}"
    voted = stats.get("upvotes", 0) + stats.get("downvotes", 0)
    liked = f"{stats['score']:.0%}" if voted else "–"
    diffs = [d for d in v["diffs"] if d["characteristic"] == "Standard"] or v["diffs"]
    return row(
        a["songName"],
        a["songAuthorName"],
        mapper=a["levelAuthorName"],
        h=h,
        path=owned.get(h),
        note=f"{round(a['bpm'])} BPM    {length}    {liked}    #{m['id']}",
        cells=[length, liked],
        labels=[
            d["characteristic"] + " " + d["difficulty"].replace("Plus", "+")
            for d in diffs
        ],
        lines=[
            f"{d['difficulty'].replace('Plus','+')}    {d['nps']:.1f} NPS    {d['njs']:g} NJS"
            for d in diffs
        ],
        label=diffs[-1]["characteristic"]
        + " "
        + diffs[-1]["difficulty"].replace("Plus", "+"),
    )


def pool_list(pid):
    return get(HB + "static/hashlists/" + valid(pid) + ".bplist", 600)


def suitability(d, style, proximity):
    tech, ps = d.get("techRating"), d.get("passRating")
    if not tech or not ps:
        return 0
    balance = (tech - ps) / (tech + ps)
    if style == 0:
        weight = max(0, 1 - abs(balance) / 0.15)
    else:
        s = balance if style == 1 else -balance
        weight = min(1, 0.5 + s / 0.6) if s >= 0 else max(0, 0.5 + 5 * s)
    if not weight:
        return 0
    score = 0.6 * weight + 0.4 * proximity
    return score


def pick(r, owned):
    bl = r["provider"] == 0
    target = [2, 4, 6, 8, 10][r["level"]]
    candidates = {}
    for width in [0.45, 1, 2]:
        lo, hi = max(0, target - width), target + width
        url = (
            BL
            + f"leaderboards?type=ranked&count=100&stars_from={lo}&stars_to={hi}&sortBy=plays"
            if bl
            else SS + f"leaderboards?ranked=true&minStar={lo}&maxStar={hi}&limit=100"
        )
        choices = []
        for l in get(url, 120)["data" if bl else "leaderboards"]:
            d = l["difficulty"]
            h = (l["song"]["hash"] if bl else l["songHash"]).lower()
            s = d["stars"] if bl else l["stars"]
            if (
                not s
                or not lo <= s <= hi
                or h in r["seen"]
                or (r["fresh"] and h in owned)
            ):
                continue
            if d["modeName"] != "Standard" if bl else d["gameMode"] != "SoloStandard":
                continue
            label = (
                d["difficultyName"]
                if bl
                else {1: "Easy", 3: "Normal", 5: "Hard", 7: "Expert", 9: "ExpertPlus"}[
                    d["difficulty"]
                ]
            )
            w = 1 - abs(s - target) / (s + target) / 1.5
            if bl:
                w = suitability(d, r["style"], w)
                if w <= 0:
                    continue
            choices.append((h, s, label, w))
        for c in choices:
            candidates.setdefault(c[0], c)
        if len(candidates) >= 12:
            break
    batch = []
    while candidates and len(batch) < 12:
        pool = list(candidates.values())
        choice = random.choices(pool, [c[-1] for c in pool])[0]
        batch.append(candidates.pop(choice[0]))

    def resolve(choice):
        h, s, label, _ = choice
        try:
            item = song(get(BS + "maps/hash/" + digest(h), 3600), owned)
        except Exception:
            return None
        level = label.replace("Plus", "+")
        chart = "Standard " + level
        item.update(
            h=h,
            path=owned.get(h),
            label=chart,
            target=f"{target:.2f}★",
            cells=[level, f"{s:.2f}★"],
            lines=[
                line + (f"    {s:.2f}★" if name == chart else "")
                for name, line in zip(item["labels"], item["lines"])
            ],
        )
        return item

    with ThreadPoolExecutor(4) as workers:
        picks = list(filter(None, workers.map(resolve, batch)))
    if picks:
        return picks
    raise ValueError("No matches. Try another challenge or set history to All maps.")


def run(r):
    op = r["op"]
    page = r.get("page", 0)
    q = r.get("q", "").strip()
    root = Path(r["root"])
    item = r.get("item") or {}
    if op == "covers":

        def cover(h):
            try:
                url = r.get("icons", {}).get(h)
                if url:
                    if not re.fullmatch(
                        r"https://(?:hitbloq[.]com|i[.]imgur[.]com)/[^ ]+", url
                    ):
                        return
                    f = CACHE / (valid(h) + ".jpg")
                else:
                    f = CACHE / (digest(h) + ".jpg")
                if not f.exists():
                    b = read(
                        url or "https://cdn.beatsaver.com/" + h + ".jpg", limit=4000000
                    )
                    tmp = f.with_suffix("." + str(os.getpid()))
                    tmp.write_bytes(b)
                    tmp.replace(f)
            except Exception:
                pass

        list(ThreadPoolExecutor(5).map(cover, set(r["hashes"])))
        return {}
    if op == "pools":
        pools = sorted(
            get(HB + "api/map_pools_detailed", 900),
            key=lambda x: x.get("player_count") or 0,
            reverse=True,
        )
        return dict(
            rows=[
                row(
                    x["title"],
                    amount(x.get("player_count") or 0, "player"),
                    mapper=x.get("author") or "",
                    pool=x["id"],
                    art="pool-"
                    + __import__("hashlib")
                    .sha1((x.get("image") or "").encode())
                    .hexdigest(),
                    icon=x.get("image"),
                    note=x.get("short_description") or "",
                )
                for x in pools
                if q.lower()
                in (x["title"] + " " + x["id"] + " " + str(x.get("author"))).lower()
            ]
        )
    if op == "ladder":
        data = get(
            HB
            + "api/ladder/"
            + valid(r["pool"])
            + "/players/" + str(page)
        )["ladder"]
        return dict(
            rows=[
                row(x["username"], f"{x['cr']:,.2f} CR", rank=x["rank"])
                for x in data
            ],
            more=bool(data),
        )
    if op == "scores":
        spec = (
            digest(item["h"]).upper()
            + "|_"
            + item["label"].split()[-1].replace("+", "Plus")
            + "_Solo"
            + item["label"].split()[0]
        )
        data = get(
            HB
            + "api/leaderboard/"
            + quote(spec, safe="")
            + (
                "/scores_extended/" + str(page)
            )
        )
        mode, level = item["label"].rsplit(" ", 1)
        maximum = (
            _hb_maximum(
                item["h"], mode, level.replace("+", "Plus"), lambda url: get(url, 3600)
            )
            if data
            else None
        )
        names = _hb_names()
        return dict(
            rows=[
                row(
                    str(x.get("username", x.get("user"))),
                    x["date_set"],
                    rank=x["rank"],
                    cells=[
                        f"{x['score']:,}",
                        (
                            f"{acc:.2f}%"
                            if (acc := _hb_accuracy(x, maximum)) is not None
                            else "–"
                        ),
                    ],
                    lines=[
                        f"{names.get(k,k)}    {v:,.2f} CR"
                        for k, v in (x.get("cr") or {}).items()
                    ],
                )
                for x in data
            ],
            more=bool(data),
        )
    if op == "search":
        if "advanced" in r:
            import song_catalog

            try:
                return song_catalog.search(r, root, CACHE, read, inventory(root))
            except (ImportError, ValueError):
                if any(r["advanced"]) or r["genres"] or r["uploader"]:
                    raise ValueError(
                        "Filters require SongDetailsCache and Python protobuf"
                    )
        args = {
            "q": q,
            "sortOrder": [
                "Relevance" if q else "Latest",
                "Rating",
                "Latest",
                "Curated",
            ][r["sort"]],
        }
        if r["sort"] == 3:
            args.update(curated="true", sortOrder="Latest")
        if r["rank"]:
            args["leaderboard"] = ["", "ScoreSaber", "BeatLeader"][r["rank"]]
        if r["nps"]:
            args.update(
                minNps=[0, 0, 3, 5, 8][r["nps"]], maxNps=[0, 3, 5, 8, 100][r["nps"]]
            )
        if re.fullmatch("#[a-fA-F0-9]+", q):
            maps = [get(BS + "maps/id/" + q[1:])]
        else:
            maps = get(BS + "search/text/" + str(page) + "?" + urlencode(args), 90)[
                "docs"
            ]
        owned = inventory(root)
        return dict(
            rows=[
                song(m, owned)
                for m in maps
                if any(v["state"] == "Published" for v in m["versions"])
            ],
            more=len(maps) >= 20,
        )
    owned = inventory(root)
    if op == "pick":
        return dict(rows=pick(r, owned))
    if op == "maps":
        data = get(
            HB + "api/ranked_list_detailed/" + valid(r["pool"]) + "/" + str(page), 300
        )
        charts = []
        for x in data:
            h, _, mode = x["song_id"].split("_")
            label = f"{MODES.get(mode, 'Standard')} {x['song_difficulty'].replace('Plus', '+')}"
            charts.append((digest(h), label, x["song_stars"]))
        try:
            import song_catalog

            songs = song_catalog.known(CACHE, charts, owned)
        except (ImportError, sqlite3.Error):
            songs = [None] * len(charts)
        rows = []
        for x, (h, label, stars), found in zip(data, charts, songs):
            stars = f"{stars:.2f}★"
            item = found or row(
                x["song_name"], h=h, path=owned.get(h), note=f"{label}    {stars}"
            )
            item.update(
                label=label, cells=[label.removeprefix("Standard "), stars]
            )
            rows.append(item)
        return dict(rows=rows, more=bool(rows))
    if op == "download":
        h = digest(item["h"])
        return dict(
            path=owned.get(h) or install(root, h, item["name"]), message="In library"
        )
    if op in ("playlist", "pack"):
        pid = valid(r["pool"])
        data = pool_list(pid)
        songs = data["songs"]
        missing = {
            digest(x["hash"]): x.get("songName") or pid
            for x in songs
            if x.get("hash") and x["hash"].lower() not in owned
        }
        folder = BASE / "Playlists"
        folder.mkdir(exist_ok=True)
        file = folder / ("Pulsecut-Hitbloq-" + pid + ".bplist")
        tmp = file.with_suffix(".tmp")
        tmp.write_text(json.dumps(data), encoding="utf8")
        tmp.replace(file)
        if op == "playlist":
            left = amount(len(missing), "song") + " not downloaded yet"
            return dict(
                message="Playlist saved" + (". " + left if missing else ""),
                changed=True,
            )

        def fetch(pair):
            try:
                install(root, *pair)
                return 1
            except Exception:
                return 0

        with ThreadPoolExecutor(3) as pool:
            added = sum(pool.map(fetch, missing.items()))
        message = "Added " + amount(added, "song")
        if added < len(missing):
            message += f". {len(missing)-added:,} could not be downloaded"
        return dict(
            message=message if missing else "You already have every song",
            changed=True,
        )
    if op == "updates":
        hashes = list(owned)
        rows = {}
        for i in range(0, len(hashes), 50):
            batch = hashes[i : i + 50]
            data = get(BS + "maps/hash/" + ",".join(batch), 1800)
            for m in [data] if "versions" in data else data.values():
                if not m or not isinstance(m, dict) or "versions" not in m:
                    continue
                try:
                    x = song(m, owned)
                except StopIteration:
                    continue
                if not x["path"]:
                    rows[x["h"]] = x
        checked = f"Checked {amount(len(hashes), 'song')}"
        return dict(
            rows=list(rows.values()),
            message=checked if rows else checked + ". Everything is up to date",
        )
    raise ValueError("Unknown request")


if __name__ == "__main__":
    request = {}
    try:
        request = json.loads(sys.stdin.buffer.read())
        out = run(request)
    except HTTPError as e:
        scores = request.get("op") == "scores"
        out = dict(
            error={
                404: "No Hitbloq scores for this chart" if scores else "Nothing found",
                429: "Too many requests. Try again shortly.",
            }.get(e.code, f"The service had a problem ({e.code}). Try again later.")
        )
    except (URLError, TimeoutError, ConnectionError):
        out = dict(error="Could not connect. Check the network and try again.")
    except Exception as e:
        import traceback

        (CACHE / "last-error.txt").write_text(traceback.format_exc(), encoding="utf8")
        # Only a plain ValueError carries a message written for the player.
        plain = type(e) is ValueError
        out = dict(error=str(e)[:85] if plain else "Something went wrong. Try again.")
    print("\n" + json.dumps(out))
