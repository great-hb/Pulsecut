using System;
using System.IO;
using System.Linq;
using System.Net.Http;
using System.Threading.Tasks;
using Newtonsoft.Json;
using NotCounters.Core.Pp;
using NotCounters.Core.Leaderboards;

// The game reads UTF-8, which is not the console default.
Console.SetOut(TextWriter.Synchronized(new StreamWriter(Console.OpenStandardOutput()) { AutoFlush = true }));
// Read public ratings only. Sample more densely near perfect accuracy.
var level = new LevelIdentity(args[0], args[1], args[2]);
if (!level.IsValid) return;
var mods = JsonConvert.DeserializeObject<ModifierSet>(args[3])!;
using var client = new HttpClient { Timeout = TimeSpan.FromSeconds(6) };
client.DefaultRequestHeaders.UserAgent.ParseAdd("Pulsecut/1.0");
async Task<string?> Get(string? url) {
    if (url == null) return null;
    try { return await client.GetStringAsync(url); }
    catch (Exception) { return null; }
}
void Send(int provider, string title, Func<double,bool,double?> calc) {
    var samples = new[]{false,true}.Select(failed => Enumerable.Range(0,1001).Select(i =>
        calc(1-Math.Pow(1-i/1000d, 2),failed)).ToArray()).ToArray();
    Console.WriteLine(JsonConvert.SerializeObject(new {provider,title,samples}));
}
async Task Bl() {
    if (BeatLeaderApiParser.TryParseLeaderboard(await Get(new BeatLeaderApi().LeaderboardUrl(level)),out var map,out _)
        && map.StatusKind == BeatLeaderStatus.Ranked)
        Send(0,$"BL {map.Stars:F2}★",(a,f)=>BeatLeaderPpCalculator.Calculate(a,mods.ToBeatLeaderCodes(false,f),map).Pp);
}
async Task Ss() {
    var api=new ScoreSaberApi();
    if (ScoreSaberApiParser.TryParseLeaderboardV2(await Get(api.LeaderboardUrl(level)),out var map,out _)
        && map.IsRanked && ScoreSaberApiParser.TryParseCurves(await Get(api.PpCurveUrl(2,map.Id)),out var curves,out _))
        Send(1,$"SS {map.Stars:F2}★",(a,f)=>ScoreSaberPpCalculator.LivePp(a,mods.ToScoreSaberCodes(f),map,curves));
}
async Task Acc() {
    if (AccSaberApi.TryParseMap(await Get(AccSaberApi.MapUrl(level)),level,out var map,out _) && map != null
        && AccSaberApi.TryParseCurve(await Get(AccSaberApi.CurveUrl),out var curve,out _))
        Send(2,$"{map.Category}  {map.Complexity:F2}",(a,f)=>curve.Calculate(a,map,mods,f));
}
await Task.WhenAll(Bl(),Ss(),Acc());
