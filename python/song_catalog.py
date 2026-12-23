"""Search SongDetailsCache v3 with chart-level filters and a reusable SQLite index."""

import math, json, os, sqlite3, time, datetime, re, gzip
from pathlib import Path
from contextlib import closing

MODES = [
    "Custom",
    "Standard",
    "OneSaber",
    "NoArrows",
    "90Degree",
    "360Degree",
    "Lightshow",
    "Lawless",
]
LEVELS = ["Easy", "Normal", "Hard", "Expert", "Expert+"]


def decode(blob):
    from google.protobuf import descriptor_pb2 as pb, descriptor_pool, message_factory

    schema = pb.FileDescriptorProto(name="songs.proto", syntax="proto2")
    for name, fields in [
        ("Chart", "mode=1 level=4 starsSkip ss bl njs bombs notes walls mods"),
        (
            "Song",
            "bpm:f up down uploaded id length name:s artist:s mapper:s uploader:s charts:Chart ranked states tags flags",
        ),
        ("Catalog", "version timestamp hashes:b songs:Song tags:s"),
    ]:
        msg = schema.message_type.add(name=name)
        for n, spec in enumerate(fields.split(), 1):
            key, _, kind = spec.partition(":")
            if key == "starsSkip":
                continue
            f = msg.field.add(
                name=key.split("=")[0],
                number=n,
                type={"f": 2, "s": 9, "b": 12, "": 4}.get(kind, 11),
                label=(
                    3
                    if kind in ("Chart", "Song")
                    or (name == "Catalog" and key == "tags")
                    else 1
                ),
            )
            if f.type == 11:
                f.type_name = kind
            if "=" in key:
                f.default_value = key.split("=")[1]
    pool = descriptor_pool.DescriptorPool()
    pool.Add(schema)
    db = message_factory.GetMessageClass(
        pool.FindMessageTypeByName("Catalog")
    ).FromString(blob)
    if db.version != 3 or len(db.hashes) != 20 * len(db.songs) or not db.songs:
        raise ValueError("Incompatible song catalog")
    return db


def build(path, blob):
    db = decode(blob)
    hashes = db.hashes
    tmp = path.with_suffix(f".{os.getpid()}.tmp")
    with closing(sqlite3.connect(tmp)) as con:
        con.execute("pragma journal_mode=off")
        con.execute(
            "create table songs(id integer primary key,h,name,artist,mapper,uploader,bpm,length,votes,rating,uploaded,ranked,states,tags,flags,words)"
        )
        con.execute("create table charts(id,mode,level,ss,bl,njs,nps,mods)")
        con.execute("create table tags(name)")
        con.executemany("insert into tags values(?)", [(v,) for v in db.tags])
        for i, s in enumerate(db.songs):
            votes = s.up + s.down
            ratio = s.up / max(1, votes)
            rating = (
                ratio - (ratio - 0.5) * 2 ** (-math.log10(votes + 1)) if votes else 0
            )
            con.execute(
                "insert into songs values(?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?)",
                (
                    s.id,
                    hashes[i * 20 : i * 20 + 20].hex(),
                    s.name,
                    s.artist,
                    s.mapper,
                    s.uploader.casefold(),
                    round(s.bpm),
                    s.length,
                    votes,
                    rating,
                    s.uploaded,
                    s.ranked,
                    s.states,
                    s.tags & ((1 << 62) - 1),
                    s.flags,
                    " ".join([s.name, s.artist, s.mapper, s.uploader]).casefold(),
                ),
            )
            con.executemany(
                "insert into charts values(?,?,?,?,?,?,?,?)",
                [
                    (
                        s.id,
                        c.mode,
                        c.level,
                        c.ss / 100,
                        c.bl / 100,
                        (c.njs if c.njs < 2**31 else c.njs - 2**32) / 100,
                        c.notes / max(1, s.length),
                        c.mods,
                    )
                    for c in s.charts
                ],
            )
        con.execute("create index chart_song on charts(id)")
        con.commit()
    tmp.replace(path)


def catalog(root, cache, read):
    local = root.parent.parent / "UserData/SongDetailsCache.proto"
    cached = cache / "songs.proto"
    sources = [p for p in (local, cached) if p.exists()]
    src = max(sources, key=lambda p: p.stat().st_mtime, default=None)
    if not src or time.time() - src.stat().st_mtime > 86400:
        try:
            blob = gzip.decompress(
                read(
                    "https://cdn.jsdelivr.net/gh/kinsi55/BeatSaberScrappedData/songDetails2_v3.gz",
                    limit=32000000,
                )
            )
            decode(blob)
            tmp = cached.with_suffix(f".{os.getpid()}")
            tmp.write_bytes(blob)
            tmp.replace(cached)
            src = cached
        except Exception:
            if not src:
                raise ValueError("Song catalog unavailable. Try again later.")
    path = cache / f"search-v2-{src.stat().st_mtime_ns}.sqlite"
    if not path.exists():
        build(path, src.read_bytes())
        for old in cache.glob("search-*.sqlite"):
            if old != path:
                try:
                    old.unlink()
                except OSError:
                    pass  # Another worker still reads it.
    return sqlite3.connect(path)


FIELDS = "s.id,h,name,artist,mapper,bpm,length,rating,votes"


def entry(con, song, where, stars, owned):
    """One Discover row with the charts selected by where."""
    id, h, name, artist, mapper, bpm, length, rating, votes = song
    lines = []
    labels = []
    for mode, lv, ss, bl, njs, nps in con.execute(
        f"select mode,level,ss,bl,njs,nps from charts where {where} order by mode!=1,mode,level"
    ):
        label = MODES[mode] + " " + LEVELS[lv]
        star = stars(label, ss, bl)
        labels.append(label)
        lines.append(
            f"{label}   {nps:.1f} NPS   {njs:g} NJS"
            + (f"   {star:.2f}★" if star else "")
        )
    time = f"{length//60}:{length%60:02}"
    liked = f"{rating:.0%}" if votes else "–"
    return dict(
        name=name,
        sub=artist,
        mapper=mapper,
        h=h,
        path=owned.get(h),
        note=f"{bpm} BPM    {time}    {liked}    #{id:x}",
        cells=[time, liked],
        labels=labels,
        lines=lines,
        label=labels[0] if labels else "",
    )


def known(cache, charts, owned):
    """Rows for (hash, label, stars) charts, or None for each one not found.

    Reads the newest local catalog and never downloads one.
    """
    files = sorted(cache.glob("search-v2-*.sqlite"), key=lambda p: p.stat().st_mtime_ns)
    if not files or not charts:
        return [None] * len(charts)
    with closing(sqlite3.connect(files[-1])) as con:
        hashes = list({h for h, _, _ in charts})
        songs = {
            s[1]: s
            for s in con.execute(
                f"select {FIELDS} from songs s where h in ({','.join('?' * len(hashes))})",
                hashes,
            )
        }
        rows = []
        for h, label, stars in charts:
            found = None
            if h in songs:
                found = entry(
                    con,
                    songs[h],
                    f"id={songs[h][0]}",
                    lambda name, ss, bl: stars if name == label else 0,
                    owned,
                )
            rows.append(found if found and label in found["labels"] else None)
        return rows


def passed(root):
    result = set()
    for path, key in [
        (root.parent.parent / "UserData/BestAccuracies.json.dat", "bestRecords"),
        (
            Path.home()
            / "AppData/LocalLow/Hyperbolic Magnetism/Beat Saber/PlayerData.dat",
            "localPlayers",
        ),
    ]:
        try:
            rows = json.loads(path.read_bytes())[key]
            if key == "localPlayers":
                rows = [x for x in rows[0]["levelsStatsData"] if x.get("validScore")]
            result.update(
                x["levelId"][13:].lower()
                for x in rows
                if x.get("levelId", "").startswith("custom_level_")
            )
        except (OSError, KeyError, ValueError, IndexError):
            pass
    return result


def search(r, root, cache, read, owned):
    with closing(catalog(root, cache, read)) as con:
        return query(con, r, owned, root)


def query(con, r, owned, root):
    f = r["advanced"]
    args = []
    conditions = []

    def add(expr, *vals):
        conditions.append(expr)
        args.extend(vals)

    q = r["q"].strip().casefold()
    if re.fullmatch("#[0-9a-f]+", q):
        add("s.id=?", int(q[1:], 16))
    else:
        for word in q.split():
            add("instr(words,?)", word)
    for table, idx in [("owned", 1), ("passed", 2)]:
        if f[idx]:
            con.execute(f"create temp table {table}(hash text primary key)")
            con.executemany(
                f"insert into {table} values(?)",
                [(k,) for k in (owned if idx == 1 else passed(root))],
            )
            add(
                f"h in (select hash from {table})"
                if f[idx] == 2
                else f"h not in (select hash from {table})"
            )
    if f[3]:
        add("states & ?", 1 << (f[3] - 1))
    if f[4]:
        add("mode=?", f[4] - 1)
    if f[5]:
        add("level=?", f[5] - 1)
    if f[6]:
        add("mods & ?", 1 << (f[6] - 1))
    if f[7]:
        add("flags & 1")
    if f[8]:
        add("flags & 2")
    stars = (
        "bl"
        if f[3] in (2, 4) or (not f[3] and f[9])
        else "ss" if f[3] or f[9] == 0 else "max(ss,bl)"
    )
    if f[3] in (1, 2):
        add(stars + ">0")
    for i, (col, step) in enumerate(
        [("length", 15), ("njs", 0.5), ("nps", 0.5), (stars, 0.2)]
    ):
        lo, hi = f[10 + 2 * i : 12 + 2 * i]
        if lo:
            add(col + ">=?", round(lo * step, 2))
        if hi:
            add(col + "<=?", round(hi * step, 2))
    if f[18]:
        add("rating>=?", f[18] / 100)
    if f[19]:
        add("votes>=?", f[19])
    if f[20]:
        add(
            "uploaded>=?",
            datetime.datetime(
                2018 + f[20] // 12, 1 + f[20] % 12, 1, tzinfo=datetime.timezone.utc
            ).timestamp(),
        )
    tags = {v: 1 << i for i, (v,) in enumerate(con.execute("select name from tags"))}
    if f[21]:
        add(
            "tags & ?",
            tags.get(
                [
                    "",
                    "accuracy",
                    "balanced",
                    "challenge",
                    "dance-style",
                    "fitness",
                    "speed",
                    "tech",
                ][f[21]],
                0,
            ),
        )
    for state in (1, 2):
        mask = sum(tags.get(t, 0) for t, v in r["genres"].items() if v == state)
        if mask:
            add("(tags & ?) " + ("!=0" if state == 1 else "=0"), mask)
    u = r["uploader"].strip().casefold()
    names = [x.strip() for x in u.lstrip("!").split(",") if x.strip()]
    if names:
        add(
            "uploader "
            + ("not " if u.startswith("!") else "")
            + "in ("
            + ",".join("?" * len(names))
            + ")",
            *names,
        )
    order = [
        "uploaded desc",
        "uploaded",
        "ranked desc",
        f"max({stars}) desc",
        f"coalesce(min(nullif({stars},0)),999)",
        "rating desc",
        "coalesce(nullif(rating,0),2)",
    ][f[0]]
    if q and not q.startswith("#"):
        order = "(instr(words,?)=1) desc,(instr(words,?)>0) desc," + order
        args.extend([q, q])
    cond = " and ".join(conditions) or "1"
    sql = f"""select {FIELDS},group_concat(c.rowid)
        from songs s join charts c on s.id=c.id where {cond} group by s.id order by {order},s.id desc limit 201 offset ?"""
    matches = con.execute(sql, args + [r["page"] * 200]).fetchall()
    rows = [
        entry(
            con,
            song,
            f"rowid in ({ids})",
            lambda name, ss, bl: bl if stars == "bl" else ss,
            owned,
        )
        for *song, ids in matches[:200]
    ]
    return dict(rows=rows, more=len(matches) > 200)
