import json
import tempfile
from pathlib import Path
import unittest
import urllib.parse
from unittest.mock import patch

import online


class RichScoreSaberTests(unittest.TestCase):
    def setUp(self):
        self.entries = [{"id":9, "difficulty":5, "gameMode":"SoloStandard"}]
        self.items = [
            {"id":57636596+i, "rank":i+1, "unmodifiedScore":299554-i, "modifiedScore":299554-i,
             "accuracy":0.989296, "hasReplay":True, "fullCombo":True, "createdAt":"2025-09-04T19:53:27.000Z",
             "player":{"id":str(97531+i),"name":"Player","country":"CA"},"device":{"hmd":"Rift S"}}
            for i in range(10)]
        self.response = {"data":self.items,"metadata":{"totalPages":1294,"itemsPerPage":10,"page":1}}
        self.hash = "FDA568FC27C20D21F8DC6F3709B49B5CC96723BE"
        self.detail = {
            "id": 9,
            "map": {"songName": "me & u", "songAuthorName": "succducc", "levelAuthorName": "Kami", "bpm": 160},
            "difficulty": {"rawDifficulty": "_Hard_SoloStandard"},
            "maxScore": 302795,
            "totalScores": 12934,
            "realm": {"stars": 4.9, "leaderboardStatus": "RANKED"},
        }

    def _mock_get_json(self, url, hosts):
        parsed = urllib.parse.urlsplit(url)
        query = urllib.parse.parse_qs(parsed.query)
        self.calls.append((url, query, False))
        if parsed.path.endswith("/leaderboards/hash/" + self.hash):
            return self.entries
        if parsed.path.endswith("/play-stats"):
            return {"totalPlays": 27, "clearPlays": 23, "failPlays": 4}
        if parsed.path == "/api/v2/leaderboards/9":
            return self.detail
        if parsed.path.endswith("/scores") and "/players/" not in parsed.path:
            response = dict(self.response)
            return response
        raise AssertionError("unexpected URL: " + url)

    def _install_board_mocks(self):
        self.calls = []
        return (
            patch.object(online, "_ss_map_entries", return_value=self.entries),
            patch.object(online, "_get_json", side_effect=self._mock_get_json),
        )

    def test_global_board_enriches_original_rows_and_uses_ten_per_page(self):
        first, second = self._install_board_mocks()
        with first, second:
            result = online.rich_ss_board(self.hash, "Standard", 5, 1, {})
        row = result["rows"][0]
        self.assertEqual(result["pages"], 1294)
        self.assertEqual(len(result["rows"]),10)
        self.assertTrue(result["more"])
        self.assertEqual(row["id"], "57636596")
        self.assertEqual(row["score"], 299554)
        self.assertEqual(row["device"], "Rift S")
        self.assertEqual(row["mistakeCount"], 0)
        self.assertEqual(row["timestamp"], "2025-09-04T19:53:27.000Z")
        self.assertEqual(row["date"], "2025-09-04")
        self.assertTrue(row["fc"])
        self.assertIn("4.9★", result["summary"])
        for field in (["Mode", "Standard"], ["Difficulty", "Hard"], ["Status", "Ranked"]):
            self.assertIn(field, result["info"])
        score_call = next(call for call in self.calls if call[1].get("limit") == ["10"])
        self.assertEqual(score_call[1]["limit"], ["10"])

    def test_country_scope_uses_explicit_public_country_code_and_realm(self):
        first, second = self._install_board_mocks()
        with first, second:
            result = online.rich_ss_board(self.hash, "Standard", 5, 1, {"scope": "country", "country": "ca", "realmId": "1", "hideNA": True})
        score_call = next(call for call in self.calls if call[1].get("scope"))
        self.assertEqual(score_call[1]["scope"], ["CA"])
        self.assertEqual(score_call[1]["realmId"], ["1"])
        self.assertEqual(score_call[1]["hideNA"], ["true"])
        self.assertEqual(len(result["rows"]), len(self.items))

    def test_detail_exposes_score_graph_hands_grid_and_advanced_stats(self):
        score = self.items[0]
        stats = {
            "fcAcc": 0.989296,
            "max115Streak": 5,
            "scoreGraph": [0.99, 0.98],
            "gridCutDetails": {"grid": [{"avgScore": 115.0} for _ in range(12)]},
            "accuracyTimeline": {
                "left": {"actual": [115.0, 100.0]},
                "right": {"actual": [110.0, 115.0]},
            },
            "leftAverageCut": 0.95,
            "handSummary": [{"label":"Head", "left":{"count":3,"avgScore":110,"avgTd":0.9}}],
            "underswingStats": {"leftRatio":0.12},
        }

        def get_json(url, hosts):
            if url.endswith("includeScoreStats=true"):
                return {"score": score, "leaderboard": self.detail, "scoreStats": stats}
            if url.endswith("/players/97531"):
                return {"id":"97531","stats":{"rank":123,"countryRank":7,"totalPP":6928.8}}
            raise AssertionError("unexpected URL: " + url)

        with patch.object(online, "_get_json", side_effect=get_json):
            result = online.rich_ss_detail("57636596")
        self.assertEqual(result["graph"], [0.99, 0.98])
        self.assertEqual(result["graphLeft"], [1.0, 100.0 / 115.0])
        self.assertEqual(result["graphRight"], [110.0 / 115.0, 1.0])
        self.assertEqual(result["grid"], [1.0] * 12)
        self.assertIn(["Country rank","7"], result["info"])
        self.assertTrue(any(row[0] == "Full combo accuracy" for row in result["info"]))
        self.assertTrue(any(row[0] == "Max115 Streak" for row in result["info"]))
        self.assertIn(["Left Head", "3 cuts    110.00 avg    0.900 TD"], result["info"])
        self.assertIn(["Underswing Left Ratio", "0.12"], result["info"])
        self.assertTrue(all(" / " not in row[0] and " / " not in row[1] for row in result["info"]))

    def test_unranked_board_leaves_out_empty_stars(self):
        summary, info = online._ss_board_info({"maxScore": 443555, "totalScores": 1200,
            "difficulty": {"rawDifficulty": "_ExpertPlus_SoloOneSaber"},
            "realm": {"stars": 0, "leaderboardStatus": "UNRANKED"}}, {})
        self.assertEqual(summary, "Unranked, Max 443,555, 1,200 scores")
        self.assertEqual(info, [["Mode", "OneSaber"], ["Difficulty", "Expert+"], ["Status", "Unranked"],
                                ["Max score", "443,555"], ["Scores", "1,200"]])

    def test_scope_validation_requires_real_filter_inputs(self):
        with self.assertRaises(online.OnlineError):
            online.rich_ss_board(self.hash, "Standard", 5, 1, {"scope": "country"})
        with self.assertRaises(online.OnlineError):
            online.rich_ss_board(self.hash, "Standard", 5, 1, {"scope": "around"})


if __name__ == "__main__":
    unittest.main()
