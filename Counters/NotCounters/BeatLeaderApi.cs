using System;
using System.Globalization;

namespace NotCounters.Core.Leaderboards
{
    public sealed class BeatLeaderApi
    {
        public const string DefaultBaseUrl = "https://api.beatleader.com";

        public BeatLeaderApi(string? baseUrl = null)
        {
            BaseUrl = ApiUrl.NormalizeBase(baseUrl, DefaultBaseUrl);
        }

        public string BaseUrl { get; }

        public string? LeaderboardUrl(LevelIdentity? level)
        {
            if (level == null || !level.IsValid) return null;
            return ApiUrl.Join(BaseUrl, "/leaderboard/", ApiUrl.Segment(level.Hash), "/", ApiUrl.Segment(level.BeatLeaderDifficultySegment),
                "/", ApiUrl.Segment(level.BeatLeaderModeSegment));
        }

    }
}
