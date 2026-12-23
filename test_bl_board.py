"""Offline fixtures for the richer public BeatLeader provider."""

import unittest
from unittest.mock import patch
from urllib.parse import parse_qs, urlsplit

import online


LEADERBOARD_ID = "151"
PLAYER_ID = "123401"


def score(score_id, rank, player_id=PLAYER_ID, **overrides):
    result = {
        "id": score_id,
        "rank": rank,
        "baseScore": 299000 - rank,
        "modifiedScore": 299000 - rank,
        "accuracy": 0.98,
        "fcAccuracy": 0.98,
        "pp": 420.5,
        "fcPp": 420.5,
        "withPp": True,
        "modifiers": "FS",
        "badCuts": 0,
        "missedNotes": 0,
        "bombCuts": 0,
        "wallsHit": 0,
        "pauses": 1,
        "fullCombo": True,
        "hmd": 16,
        "controller": 0,
        "headsetName": "Quest 3",
        "controllerName": "Touch",
        "timeSet": 1757015450,
        "platform": "oculuspc",
        "player": {
            "id": player_id,
            "name": "Fixture Player",
            "country": "CA",
            "avatar": "https://cdn.assets.beatleader.com/avatar.png",
            "clans": [{"tag": "CRAB"}],
        },
    }
    result.update(overrides)
    return result


def leaderboard_entry():
    return {
        "id": LEADERBOARD_ID,
        "difficulty": {"difficultyName": "Hard", "modeName": "Standard", "value": 5},
    }


class RichBeatLeaderBoardTests(unittest.TestCase):
    def setUp(self):
        entry = leaderboard_entry()
        entry["difficulty"].update(stars=5.88496, status=0, maxScore=302795)
        self.map_patch = patch.object(online, "_bl_map_entries", return_value=[entry])
        self.map_patch.start()
        self.addCleanup(self.map_patch.stop)

    def fetch(self, options, scores, page=1, selected=None):
        data = {"data": scores, "metadata": {"page": page, "itemsPerPage": 10, "total": 1874}, "selection": selected}
        with patch.object(online, "_get_json", side_effect=[data, [{"key":"modifiers", "name":"General"}]]) as get:
            result = online.rich_bl_board("a"*40, "Standard", 5, 1, options)
        path = urlsplit(get.call_args_list[0].args[0])
        return result, path.path, parse_qs(path.query)

    def test_global_uses_game_endpoint_and_map_status_instead_of_inferred_ranked(self):
        result, path, query = self.fetch({}, [score(26267610+i, i+1) for i in range(10)])
        self.assertTrue(path.endswith("/Hard/Standard/modifiers/global/page"))
        self.assertEqual(query, {"page":["1"], "count":["10"]})
        self.assertEqual(len(result["rows"]), 10)
        self.assertEqual(result["pages"], 188)
        self.assertIn("Unranked", result["summary"])
        self.assertIn("5.88", result["summary"])
        self.assertEqual(result["contexts"], [["modifiers","General"]])
        row = result["rows"][0]
        self.assertEqual((row["rank"],row["score"],row["modified"],row["accuracy"]), (1,298999,298999,98))
        self.assertEqual((row["country"],row["clan"],row["mods"],row["mistakes"]), ("CA","CRAB","FS","FC"))
        self.assertIn(["Headset","Quest 3"], row["info"])

    def test_public_timestamp_and_map_classification(self):
        row = score(77, 1)
        row["timeset"] = str(row.pop("timeSet"))
        entry = leaderboard_entry()
        entry["difficulty"].update(type=10, modifierValues={"modifierId": 4, "fs": 0.4, "no": -0.2})
        entry["qualification"] = {"criteriaMet": 3, "approved": False}
        with patch.object(online, "_bl_map_entries", return_value=[entry]):
            result, _, _ = self.fetch({}, [row])
        self.assertEqual(result["rows"][0]["timestamp"], "2025-09-04 19:50:50")
        self.assertIn(["Map types", "Tech, Speed"], result["info"])
        self.assertIn(["Criteria", "On hold"], result["info"])
        self.assertIn(["Map modifier values", "FS +40.0%, NO -20.0%"], result["info"])
        self.assertFalse(any(" / " in value or "•" in value or "·" in value
                             for row in result["info"] for value in row))
        self.assertFalse(any(marker in result["summary"] for marker in ("•", "·")))

    def test_joined_context_names_are_split(self):
        names = [["modifiers", "General"], ["slowerSong", "SlowerSong"], ["bsf", "BetterSuperFast"], ["scpm", "SCPM"]]
        with patch.object(online, "_get_json", return_value=names):
            self.assertEqual([label for _, label in online._bl_rich_contexts()],
                             ["General", "Slower Song", "Better Super Fast", "SCPM"])
    def test_clan_members(self):
        _,path,query=self.fetch({"scope":"clan","clanTag":"CRAB"}, [score(43,7)])
        self.assertTrue(path.endswith("/clan_CRAB/page"))
        self.assertEqual(query["primaryClan"],["true"])

    def test_clan_standings_keep_team_totals_separate_from_replays(self):
        result,path,query=self.fetch({"scope":"clans"},
            [{"id":12,"rank":3,"accuracy":0.92,"modifiedScore":1357911,"pp":1000,
              "clan":{"name":"My Team","tag":"AB","rank":15,"pp":22334,"captureLeaderboardsCount":14}}])
        self.assertIn("/v1/clanScores/",path)
        self.assertNotIn("player",query)
        row=result["rows"][0]
        self.assertEqual((row["clan"],row["rank"],row["clanRank"],row["captures"]),("AB",3,15,14))
        self.assertNotIn("replay",row)
        self.assertNotIn("id",row)

    def test_invalid_profile_or_context_stops_before_network(self):
        for options in ({"scope":"around"}, {"scope":"friends"}, {"scope":"country"}, {"context":"../"}, {"scope":"clan","clanTag":"a/b"}):
            with self.assertRaises(online.OnlineError):
                online.rich_bl_board("a"*40, "Standard", 5, 1, options)


class RichBeatLeaderDetailTests(unittest.TestCase):
    def test_detail_returns_info_graph_sides_and_twelve_cell_accuracy_grid(self):
        detail_score = score(26267610, 1)
        stats = {
            "accuracyTracker": {"gridAcc": [100 + index for index in range(12)]},
            "winTracker": {"jumpDistance": 14.392, "averageHeadPosition":{"x":0.1,"y":1.2,"z":0.3}},
            "hitTracker": {"leftTiming":0.12,"rightTiming":0.15},
            "scoreGraphTracker": {
                "graph": [0.8, 0.9, 0.98],
                "graphLeft": [0.79, 0.89, 0.97],
                "graphRight": [0.81, 0.91, 0.99],
            },
        }
        with patch.object(online, "_get_json", side_effect=[detail_score, stats]):
            result = online.rich_bl_detail("26267610")

        self.assertEqual(result["graph"], [0.8, 0.9, 0.98])
        self.assertEqual(result["graphLeft"], [0.79, 0.89, 0.97])
        self.assertEqual(result["graphRight"], [0.81, 0.91, 0.99])
        self.assertEqual(len(result["grid"]), 12)
        self.assertAlmostEqual(result["grid"][0], 108 / 115)
        self.assertAlmostEqual(result["grid"][11], 103 / 115)
        self.assertIn(["Jump distance (m)", "14.392"], result["info"])
        self.assertIn(["FC accuracy", "98.00%"], result["info"])
        self.assertIn(["Pauses", "1"], result["info"])
        self.assertIn(["Timing", "Left 120 ms, right 150 ms"], result["info"])
        self.assertIn(["Average head position (m)", "X 0.100, Y 1.200, Z 0.300"], result["info"])
        self.assertFalse(any(" / " in value or "•" in value or "·" in value
                             for row in result["info"] for value in row))

    def test_detail_keeps_score_info_if_statistics_are_blocked(self):
        with patch.object(
            online,
            "_get_json",
            side_effect=[score(26267610, 1), online.OnlineError("blocked URL")],
        ):
            result = online.rich_bl_detail("26267610")
        self.assertTrue(result["info"])
        self.assertNotIn("graph", result)
        self.assertNotIn("grid", result)

    def test_detail_rejects_non_numeric_score_ids(self):
        with self.assertRaises(online.OnlineError):
            online.rich_bl_detail("not-a-score")


if __name__ == "__main__":
    unittest.main()
