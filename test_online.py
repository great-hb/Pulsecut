"""Fixture tests for the read-only public online companion."""

import io
import hashlib
import json
import struct
import unittest
from pathlib import Path
from unittest.mock import patch
from urllib.error import HTTPError, URLError
from urllib.request import Request

import online
import scoresaber


class PublicBoardTests(unittest.TestCase):
    def test_hitbloq_details_are_readable(self):
        row = {"rank": 1, "user": 7, "username": "Ann", "score": 100, "accuracy": 90.0, "src": "ss",
               "max_combo": 1200, "missed_notes": 0, "bad_cuts": None, "cr": {"pool": 1234.5}}
        with patch.object(online, "_get_json", return_value=[row]):
            board = online._hb_board("a" * 40, "Standard", 9, 1, {"maxScore": 200})
        self.assertEqual(board["rows"][0]["info"], [["Source", "SS"], ["Max combo", "1,200"],
                         ["Missed notes", "0"], ["pool", "1,234.50 CR"]])
        self.assertEqual(board["info"][:2], [["Mode", "Standard"], ["Difficulty", "Expert+"]])

    def test_details_use_readable_values(self):
        for value, text in ((None, ""), (True, "Yes"), (False, "No"), (0, "0"), (441511, "441,511"), (-1, "-1"),
                            (20967.734, "20,967.73"), (3.8398364, "3.84"), (1000.0, "1,000"), (0.965, "0.965"),
                            (0.0004, "0.0004"), (float("nan"), ""), ("1984", "1984")):
            self.assertEqual(online._shown(value), text)

class ScoreSaberScheduleTests(unittest.TestCase):
    def test_saved_judgments_keep_finalization_order_and_ignore_miss_fields(self):
        rows = bytearray(4 + 2 * 177)
        struct.pack_into("<i", rows, 0, 2)
        struct.pack_into("<ifi", rows, 4+24, 4, 0, 1)
        struct.pack_into("<5f", rows, 4+85, 0.125, 42, 0.5, 0.75, 2.25)
        struct.pack_into("<ifi", rows, 181+24, 1, 0, 3)
        struct.pack_into("<5f", rows, 181+85, float("nan"), 42, 1, 1, 2.0)
        self.assertEqual(scoresaber._judgments(scoresaber.Reader(rows)),
                         [[2.25, 4, 1, 0.125, 0.5, 0.75, 0, 0], [2.0, 1, 3, 0, 0, 0, 0, 0]])
        with self.assertRaises(scoresaber.ReplayError):
            scoresaber._judgments(scoresaber.Reader(rows[:-1]))

    def test_wall_extension_extracts_entry_times(self):
        name = b"scoresaber.wall-events"
        payload = struct.pack("<i", 2) + struct.pack("<f32x", 8.5) + struct.pack("<f32x", 2.0)
        data = b" " + struct.pack("<4i", scoresaber.EXTENSION_MAGIC, 1, 1, len(name)) + name
        data += struct.pack("<ii", 1, len(payload)) + payload
        self.assertEqual(scoresaber._parse_extension(data, 1)["walls"], [2.0, 8.5])

    def test_schedule_reads_ids_and_skips_contact_data(self):
        for version3, stride in [(False, 101), (True, 177)]:
            first = struct.pack("<f5i", 1.5, 2, 1, 0, 8, 3)
            second = struct.pack("<f5i", 1.75, 1, 3, 1, 2, 0)
            data = struct.pack("<i", 2) + first.ljust(stride, b"\xff") + second.ljust(stride, b"\xff")
            rows = scoresaber._schedule(scoresaber.Reader(data), version3)
            self.assertEqual(rows, [[1.5, 1, 2, 0, 3 if version3 else 0], [1.75, 3, 1, 1, 0]])
            with self.assertRaises(scoresaber.ReplayError):
                scoresaber._schedule(scoresaber.Reader(data[:-1]), version3)


V2_INFO = (
    '{"_version":"2.2.0","_difficultyBeatmapSets":['
    '{"_beatmapCharacteristicName":"Standard","_difficultyBeatmaps":['
    '{"_difficulty":"ExpertPlus","_beatmapFilename":"ExpertPlus.dat"}]}]}'
)
V4_INFO = (
    '{"_version":"4.0.0","audio":{"audioDataFilename":"AudioData.dat"},'
    '"difficultyBeatmaps":['
    '{"characteristic":"Standard","difficulty":"ExpertPlus",'
    '"beatmapDataFilename":"ExpertPlus.dat","lightshowDataFilename":"Light.dat"},'
    '{"characteristic":"OneSaber","difficulty":"Hard",'
    '"beatmapDataFilename":"One.dat","lightshowDataFilename":"OneLight.dat"}]}'
)


def ss_row(score_id, rank):
    return {
        "id": score_id,
        "rank": rank,
        "unmodifiedScore": 123456,
        "accuracy": 0.9875,
        "PP": 321.5,
        "hasReplay": True,
        "player": {"id": "123400", "name": "Fixture Player"},
    }


class OnlineFixtureTests(unittest.TestCase):
    def test_difficulty_names_and_ratings_use_scoresaber_ranks(self):
        for name, rating in (("Easy", 1), ("Normal", 3), ("Hard", 5), ("Expert", 7), ("Expert+", 9)):
            self.assertEqual(online._mode_difficulty("Standard " + name), ("Standard", rating))
            self.assertEqual(online._difficulty_value(rating), rating)
        self.assertIsNone(online._difficulty_value(0))
        self.assertIsNone(online._difficulty_value(4))

    def test_local_v2_difficulty_selection_matches_expert_plus_rating(self):
        info = json.loads(V2_INFO)
        with patch("online._read_chart", return_value=(Path("fixture"), V2_INFO, info)), patch(
            "online._level_files", return_value=([Path("ExpertPlus.dat")], False)
        ), patch("online.compute_song_hash", return_value="a" * 40):
            self.assertEqual(online._verify_chart_selection("fixture", "Standard", 9), "a" * 40)

    def test_built_in_songs_use_their_level_id_on_each_service(self):
        info = dict(json.loads(V2_INFO), builtIn=True)
        with patch("online._read_chart", return_value=(Path("Crystallized"), "", info)), patch(
            "online._level_files", return_value=([Path("ExpertPlus.dat")], False)
        ), patch("online.compute_song_hash", side_effect=AssertionError("built-in songs have no hash")):
            self.assertEqual(online._verify_chart_selection("fixture", "Standard", 9), "Crystallized")
        self.assertEqual(online._board_id("bl", "Crystallized"), "Crystallized")
        self.assertEqual(online._board_id("ss", "Crystallized"), "ost_Crystallized")
        for service in ("bl", "ss", "acc", "hb"):
            self.assertEqual(online._board_id(service, "A" * 40), "A" * 40)
        for service, name in (("acc", "AccSaber"), ("hb", "Hitbloq")):
            with self.assertRaisesRegex(online.OnlineError, "no " + name + " leaderboard"):
                online._board_id(service, "Crystallized")

    def test_missing_built_in_accuracy_comes_from_the_chart_maximum(self):
        result = {"rows": [{"score": 900, "accuracy": 0.0}, {"score": 900, "accuracy": 91.5}],
                  "self": {"score": 500, "accuracy": 0.0}}
        online._fill_accuracy(result, 1000)
        self.assertEqual([row["accuracy"] for row in result["rows"]], [90.0, 91.5])
        self.assertEqual(result["self"]["accuracy"], 50.0)
        empty = {"rows": [{"score": 900, "accuracy": 0.0}], "self": None}
        online._fill_accuracy(empty, None)
        self.assertEqual(empty["rows"][0]["accuracy"], 0.0)

    def test_v2_hash_uses_info_text_then_declared_beatmap_bytes(self):
        contents = {"ExpertPlus.dat": b'{"_notes":[{"_time":1}]}' }
        expected = hashlib.sha1(V2_INFO.encode("utf-8") + contents["ExpertPlus.dat"]).hexdigest()
        with patch("online._read_chart", return_value=(Path("fixture"), V2_INFO, json.loads(V2_INFO))), patch(
            "online._safe_chart_file", side_effect=lambda root, name: Path(name)
        ), patch.object(Path, "read_bytes", new=lambda path: contents[path.name]):
            self.assertEqual(online.compute_song_hash("fixture"), expected)

    def test_v4_hash_uses_audio_then_each_beatmap_and_lightshow(self):
        contents = {
            "AudioData.dat": b"audio-v4",
            "ExpertPlus.dat": b"standard-beatmap",
            "Light.dat": b"standard-lightshow",
            "One.dat": b"onesaber-beatmap",
            "OneLight.dat": b"onesaber-lightshow",
        }
        ordered = ("AudioData.dat", "ExpertPlus.dat", "Light.dat", "One.dat", "OneLight.dat")
        expected = hashlib.sha1(V4_INFO.encode("utf-8") + b"".join(contents[name] for name in ordered)).hexdigest()
        with patch("online._read_chart", return_value=(Path("fixture"), V4_INFO, json.loads(V4_INFO))), patch(
            "online._safe_chart_file", side_effect=lambda root, name: Path(name)
        ), patch.object(Path, "read_bytes", new=lambda path: contents[path.name]):
            self.assertEqual(online.compute_song_hash("fixture"), expected)

    def test_hash_command_writes_only_the_hash(self):
        output = io.StringIO()
        digest = "0123456789abcdef0123456789abcdef01234567"
        with patch("online.compute_song_hash", return_value=digest), patch("sys.stdout", output):
            self.assertEqual(online.main(["hash", "fixture"]), 0)
        self.assertEqual(output.getvalue(), digest + "\n")

    def test_chart_file_traversal_is_rejected(self):
        with self.assertRaises(online.OnlineError):
            online._safe_chart_file(Path("fixture"), "../outside.dat")

    def test_scoresaber_board_fixture_shapes_rows_and_replay_id(self):
        score_page = {
            "data": [ss_row(8100 + index, index + 1) for index in range(6)],
            "metadata": {"page": 1, "itemsPerPage": 6, "totalItems": 7, "totalPages": 2},
        }
        with patch("online._verify_chart_selection", return_value="a" * 40), patch(
            "online._get_json",
            side_effect=[
                [{"id": 471, "difficulty": 9, "gameMode": "SoloStandard"}],
                score_page,
            ],
        ) as get_json:
            result = online.board("ss", "fixture", "Standard Expert+", 1)
        self.assertEqual(get_json.call_count, 2)
        self.assertIn("/SoloStandard/9/scores?", get_json.call_args_list[1].args[0])
        self.assertTrue(result["more"])
        self.assertEqual(len(result["rows"]), 6)
        row = result["rows"][0]
        self.assertEqual(row["replay"], "ss:8100")
        self.assertEqual(row["accuracy"], 98.75)
        self.assertEqual(row["score"], 123456)

    def test_scoresaber_pp_fallback_and_hidden_unavailable_replay_links(self):
        row = online._row_ss(
            {
                "id": 8101,
                "rank": 1,
                "unmodifiedScore": 123,
                "accuracy": 0.8,
                "pp": 17.25,
                "hasReplay": False,
                "player": {"id": "123400", "name": "Fixture Player"},
            },
            "471",
            1,
        )
        self.assertEqual(row["pp"], 17.25)
        self.assertEqual(row["replay"], "")

    def test_beatleader_board_uses_global_public_url(self):
        leader = {
            "scores": [
                {
                    "id": 9100,
                    "rank": 1,
                    "baseScore": 220000,
                    "accuracy": 0.95,
                    "pp": 555.25,
                    "player": {"id": "123401", "name": "Fixture Player"},
                }
            ],
            "metadata": {"page": 1, "totalPages": 1},
        }
        with patch("online._verify_chart_selection", return_value="a" * 40), patch(
            "online._get_json",
            side_effect=[
                [{"id": "x471", "difficulty": {"value": 9, "modeName": "Standard"}}],
                leader,
            ],
        ):
            result = online.board("bl", "fixture", "Standard Expert+", 1)
        self.assertFalse(result["more"])
        self.assertEqual(result["rows"][0]["replay"], "bl:9100")
        self.assertEqual(result["rows"][0]["accuracy"], 95.0)

    def test_scoresaber_download_writes_exact_binary_stdout(self):
        payload = b"ScoreSaber Replay fixture\r\n\x00\xff"
        metadata = {"score": {"id": 12345, "hasReplay": True}}

        class BinaryStdout:
            def __init__(self):
                self.buffer = io.BytesIO()

        output = BinaryStdout()
        with patch("online._get_json", return_value=metadata), patch("online._get_bytes", return_value=payload), patch(
            "sys.stdout", output
        ):
            self.assertEqual(online.main(["download", "ss", "ss:12345"]), 0)
        self.assertEqual(output.buffer.getvalue(), payload)

    def test_beatleader_replay_url_must_be_allowlisted_https(self):
        with patch(
            "online._get_json",
            return_value={"id": 12345, "replay": "https://evil.example/replay.dat"},
        ), patch("online._get_bytes") as get_bytes:
            with self.assertRaises(online.OnlineError):
                online.download("bl", "bl:12345")
        get_bytes.assert_not_called()

    def test_public_failures_have_distinct_messages(self):
        url = "https://scoresaber.com/api/v2/scores/1"
        for error, expected in (
            (HTTPError(url, 429, "", {}, None), "rate limiting"),
            (HTTPError(url, 404, "", {}, None), "No public result"),
            (HTTPError(url, 503, "", {}, None), "HTTP 503"),
            (URLError(PermissionError()), "blocked"),
            (URLError(TimeoutError()), "timed out"),
            (URLError("test"), "Could not connect"),
        ):
            with self.subTest(expected=expected), patch("online.urllib.request.build_opener") as opener:
                opener.return_value.open.side_effect = error
                with self.assertRaisesRegex(online.OnlineError, expected):
                    online._get_bytes(url, {"scoresaber.com"}, 32)

    def test_redirect_to_unlisted_host_is_blocked(self):
        handler = online._SafeRedirectHandler(set(online.SS_API_HOSTS))
        request = Request("https://scoresaber.com/api/v2/scores/1/replay")
        with self.assertRaises(online.OnlineError):
            handler.redirect_request(request, None, 302, "Found", {}, "https://evil.example/file")


if __name__ == "__main__":
    unittest.main()
