using System;
using System.Globalization;

namespace NotCounters.Core.Leaderboards
{
    public sealed class ScoreSaberApi
    {
        public const string DefaultBaseUrl = "https://scoresaber.com";

        public const int Ppv3Realm = 2;
        public const int DefaultRealm = 1;

        public int RealmId { get; }

        private string RealmQuery => "realmId=" + RealmId.ToString(CultureInfo.InvariantCulture);

        public ScoreSaberApi(string? baseUrl = null, bool usePpv3 = true)
        {
            RealmId = usePpv3 ? Ppv3Realm : DefaultRealm;
            BaseUrl = ApiUrl.NormalizeBase(baseUrl, DefaultBaseUrl);
        }

        public string BaseUrl { get; }

        public string? LeaderboardUrl(LevelIdentity? level, int? realmId = null)
        {
            if (level == null || !level.IsValid || level.ScoreSaberGameMode == null) return null;
            string? url = ApiUrl.Join(BaseUrl, "/api/v2/leaderboards/hash/", ApiUrl.Segment(level.Hash), "/",
                ApiUrl.Segment(level.ScoreSaberGameMode), "/", level.ScoreSaberDifficulty.ToString(CultureInfo.InvariantCulture));
            if (url == null) return null;
            return url + "?realmId=" + (realmId ?? RealmId).ToString(CultureInfo.InvariantCulture);
        }

        public string? LeaderboardInfoV1Url(LevelIdentity? level)
        {
            if (level == null || !level.IsValid || level.ScoreSaberGameMode == null) return null;
            return ApiUrl.Join(BaseUrl, "/api/leaderboard/by-hash/", ApiUrl.Segment(level.Hash), "/info?difficulty=",
                level.ScoreSaberDifficulty.ToString(CultureInfo.InvariantCulture), "&gameMode=", ApiUrl.Segment(level.ScoreSaberGameMode));
        }

        public string PpCurveUrl(int realmId, long leaderboardId) =>
            BaseUrl + "/api/v2/realms/" + realmId.ToString(CultureInfo.InvariantCulture) + "/pp-curve?leaderboardId="
            + leaderboardId.ToString(CultureInfo.InvariantCulture);

    }
}
