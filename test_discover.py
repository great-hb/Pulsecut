import io
import tempfile
import unittest
import zipfile
from pathlib import Path
from unittest.mock import patch
import discover

# One map with two charts. Omitted modes and levels mean Standard and Expert+.
CATALOG = bytes.fromhex(
    "08031a14"
    + "ab" * 20
    + "2216"
    + "280130643a0141"
    + "5a05100230e807"
    + "5a0630d00f408c05"
)


class DiscoverTests(unittest.TestCase):
    def test_hitbloq_uses_chart_maximum_and_keeps_each_pool_rating(self):
        import online

        score = dict(
            rank=1,
            score=441511,
            accuracy=4.42,
            user=42,
            username="test",
            cr={"pool1": 100, "pool2": 150},
        )
        with patch.object(
            online, "_get_json", return_value=[score]
        ) as fetch, patch.object(online, "_hb_names", return_value={"pool1": "Ace"}):
            result = online._hb_board("a" * 40, "Standard", 5, 2, {"maxScore": 443555})
        self.assertTrue(
            fetch.call_args.args[0].endswith("%7C_Hard_SoloStandard/scores_extended/1")
        )
        self.assertEqual(result["rows"][0]["accuracy"], 99.54)
        self.assertEqual(
            result["rows"][0]["info"][-2:],
            [["Ace", "100.00 CR"], ["pool2", "150.00 CR"]],
        )
        self.assertEqual(result["info"][-1], ["Pools", "Ace, pool2"])

    def test_search_requires_one_chart_to_match_all_conditions(self):
        import song_catalog as catalog

        with tempfile.TemporaryDirectory() as tmp:
            path = Path(tmp) / "index.sqlite"
            catalog.build(path, CATALOG)
            db = catalog.sqlite3.connect(path)
            self.addCleanup(db.close)
            try:
                request = dict(q="A", page=0, advanced=[0] * 22, genres={}, uploader="")
                request["advanced"][5] = 3
                request["advanced"][12] = 30
                self.assertFalse(catalog.query(db, request, {}, Path(tmp))["rows"])
                request["advanced"][5] = 5
                rows = catalog.query(db, request, {}, Path(tmp))["rows"]
                self.assertEqual(rows[0]["labels"], ["Standard Expert+"])
                # Nobody has voted for this map.
                self.assertEqual(rows[0]["cells"], ["1:40", "–"])
            finally:
                db.close()

    def test_new_catalog_replaces_older_ones(self):
        import song_catalog as catalog

        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp) / "Beat Saber_Data" / "CustomLevels"
            cache = Path(tmp) / "cache"
            data = Path(tmp) / "UserData"
            for folder in (root, cache, data):
                folder.mkdir(parents=True)
            (data / "SongDetailsCache.proto").write_bytes(CATALOG)
            for name in ("search-1.sqlite", "search-v2-1.sqlite"):
                (cache / name).write_bytes(b"old")
            catalog.catalog(root, cache, None).close()
            left = [p.name for p in cache.iterdir()]
            self.assertEqual(len(left), 1)
            self.assertNotEqual(left, ["search-v2-1.sqlite"])

    def test_hitbloq_maps_open_the_ranked_chart(self):
        import song_catalog as catalog

        def ranked(song, mode, level):
            return dict(
                song_id=song * 20 + "_ep_" + mode,
                song_difficulty=level,
                song_stars=5.5,
                song_name="Named by Hitbloq",
            )

        data = [
            ranked("AB", "s", "Hard"),
            ranked("AB", "sll", "Hard"),
            ranked("CD", "sna", "ExpertPlus"),
        ]
        with tempfile.TemporaryDirectory() as tmp, patch.object(
            discover, "CACHE", Path(tmp)
        ), patch.object(discover, "get", return_value=data), patch.object(
            discover, "inventory", return_value={}
        ):
            request = dict(root=tmp, op="maps", pool="test")
            plain = discover.run(request)["rows"]
            catalog.build(Path(tmp) / "search-v2-1.sqlite", CATALOG)
            rows = discover.run(request)["rows"]
        for found in (plain, rows):
            self.assertEqual(
                [x["label"] for x in found],
                ["Standard Hard", "Lawless Hard", "NoArrows Expert+"],
            )
            self.assertEqual(
                [x["cells"] for x in found],
                [
                    ["Hard", "5.50★"],
                    ["Lawless Hard", "5.50★"],
                    ["NoArrows Expert+", "5.50★"],
                ],
            )
        self.assertEqual({x["name"] for x in plain}, {"Named by Hitbloq"})
        # Only the chart that the catalog knows gets its details.
        self.assertEqual(
            [x["name"] for x in rows], ["A", "Named by Hitbloq", "Named by Hitbloq"]
        )
        self.assertEqual(
            rows[0]["lines"],
            [
                "Standard Hard   0.0 NPS   10 NJS   5.50★",
                "Standard Expert+   6.5 NPS   20 NJS",
            ],
        )

    def test_ranks_stay_apart_from_player_names(self):
        ladder = {"ladder": [dict(username="#1 fan", cr=1234.5, rank=1042)]}
        score = dict(
            username="#1 fan",
            user=7,
            score=441511,
            accuracy=4.42,
            rank=3,
            date_set="2 days ago",
            cr={"ace": 1100.25},
        )
        with patch.object(discover, "get", return_value=ladder):
            rows = discover.run(dict(root=".", op="ladder", pool="test"))["rows"]
        self.assertEqual(rows, [dict(name="#1 fan", sub="1,234.50 CR", rank=1042)])
        item = dict(h="a" * 40, label="Standard Hard")
        with patch.object(discover, "get", return_value=[score]), patch.object(
            discover, "_hb_maximum", return_value=443555
        ), patch.object(discover, "_hb_names", return_value={"ace": "Ace"}):
            rows = discover.run(dict(root=".", op="scores", item=item))["rows"]
        self.assertEqual(
            rows,
            [
                dict(
                    name="#1 fan",
                    sub="2 days ago",
                    rank=3,
                    cells=["441,511", "99.54%"],
                    lines=["Ace    1,100.25 CR"],
                )
            ],
        )

    def test_zip_never_publishes_traversal_or_mismatched_charts(self):
        for name in ["../escape.dat", "safe.dat", "D:music.dat", "a\\b.dat"]:
            raw = io.BytesIO()
            with zipfile.ZipFile(raw, "w") as z:
                z.writestr("Info.dat", "{}")
                z.writestr(name, "data")
            with tempfile.TemporaryDirectory() as tmp, patch.object(
                discover, "read", return_value=raw.getvalue()
            ), patch.object(discover, "compute_song_hash", return_value="a" * 40):
                root = Path(tmp) / "levels"
                root.mkdir()
                with self.assertRaises(ValueError):
                    discover.install(root, "b" * 40, "song")
                self.assertFalse(list(root.iterdir()))
                self.assertFalse((root.parent / "escape.dat").exists())

    def test_recommendations_use_chart_ratings_without_a_profile(self):
        chart = {"techRating": 6, "passRating": 3}
        self.assertGreater(discover.suitability(chart, 1, .9), discover.suitability(chart, 2, .9))
        self.assertEqual(discover.suitability({}, 0, .9), 0)


    def test_playlist_deduplicates_and_preserves_existing_maps(self):
        data = {"songs": [{"hash": v * 40} for v in "abb"]}
        with tempfile.TemporaryDirectory() as tmp, patch.object(
            discover, "BASE", Path(tmp)
        ), patch.object(discover, "pool_list", return_value=data), patch.object(
            discover, "inventory", return_value={"a" * 40: "existing"}
        ), patch.object(
            discover, "install"
        ) as install:
            discover.run(dict(root=tmp, op="pack", pool="test"))
            install.assert_called_once_with(Path(tmp), "b" * 40, "test")
            self.assertEqual(len(list((Path(tmp) / "Playlists").glob("*.bplist"))), 1)

    def test_playlist_messages_count_songs(self):
        songs = [{"hash": v * 40} for v in "abc"]
        cases = [
            ("playlist", "ab", None, "Playlist saved. 1 song not downloaded yet"),
            ("playlist", "abc", None, "Playlist saved"),
            ("pack", "a", None, "Added 2 songs"),
            ("pack", "a", OSError, "Added 0 songs. 2 could not be downloaded"),
            ("pack", "abc", None, "You already have every song"),
        ]
        for op, have, error, message in cases:
            with self.subTest(message), tempfile.TemporaryDirectory() as tmp:
                owned = {v * 40: "existing" for v in have}
                with patch.object(discover, "BASE", Path(tmp)), patch.object(
                    discover, "pool_list", return_value={"songs": songs}
                ), patch.object(
                    discover, "inventory", return_value=owned
                ), patch.object(discover, "install", side_effect=error):
                    out = discover.run(dict(root=tmp, op=op, pool="test"))
                self.assertEqual(out["message"], message)
