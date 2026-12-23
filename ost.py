"""Read the songs that come with an installed copy of Beat Saber.

"import" writes the charts, covers and short previews to a cache folder.
"audio" decodes one full song straight from the game's own file.
"""
import base64
import gzip
import json
import lzma
import os
import re
import shutil
import struct
import subprocess
import sys
import zlib
from concurrent.futures import ThreadPoolExecutor

RATE = 44100
DIFFICULTIES = ("Easy", "Normal", "Hard", "Expert", "ExpertPlus")
# The game leaves out the Vorbis setup header, which is the same for every
# song. This is the one libvorbis writes for stereo 44.1 kHz at quality 9.
SETUP_CRC = 0x6D39BF3E
SETUP = zlib.decompress(base64.b85decode(
    "c-qBQZ%|WL7QY}uf=D9-"
    "43?z{2FOEj4F=b^(20?MiGc7R3Q=~200OaHA;3tt&O`~6gh&wrg$J?_NH7SDpt0ia&QNOtibMhe+U-oWD)?t-"
    "XRF=m?zcTJ0czV1&VJfA_ubr+d+xjU{Lb&3d)8O}p)9Xhu}!$|pbMfPgt*B}i*lw>f)EX%qioE(xln`|bUmD^HeC`qvg}Z"
    "|>C_g6Ov|;dc1&KrA3|<O$)Ps%E{RHP{9}x;hO%ycaq8}VriUi|A)k8VU!k%OjaQ8F4{cZoWn=bwgj|sziB&_#$u6&sRm*"
    "_xlfbe`R)1%iXZVHgGoDeC%<AN*=Y7qod!AqDZP@dIb7e-jA@a(sIGH<tP&WKm_neOvHvV$wN=J3r!GyC2-"
    "2?JzLJIl$I?UKs2A^`8#Y9Rl6D6Lbi$>^EBZ1R)_JLOs>AunSo$(o&DH3=pat>7%ELK)5R-"
    "Vdkt2un_RQ9!+!}n`)eyGW1)ULFDpZewpvN=p=x}ff@{MN^qK6s1%TfTmss&>#7<&%&wsZGIHQ?JNaSTbDPakc2;)eojdB"
    "c?{Z94g2KRLG~hm@xjL6=t^<yuAsECc}{cu$(9joG4|-"
    "<LrsD2oDFslL&k&z#}YWyhH_WLJ<Qku{`dUE_wR<<abt`KyjQvzzwvN2HpZR@W{Ec=tGLwMMcUYKp}bSbJ_tc7{WSV*jl2"
    "b>}<?+z(NAe=%MWMa_$5Qbv;j*#0>Fzn(s|K?KaUn=Dtv8c7%<Y+BzH_JZ=kk3~t13w_Cc~X9$H&<V6^qqbi>ck0H}6i~^"
    "QBy{!ScpjSLgc$gk!!P@K@V(G#d9Y$(hN0@mmv*S%#n10u3`-1-nM(VFR<YUwv82u-"
    "|^B>dHN1eZ<j{uIEd!J!Fe};Lg!99=8GP0V3%0KmP?&eNneL-"
    "g%62zwJG&~^8P=02GQb<L^*QgAggUU`8_cdw4Z*wl+iJFQayTLDQdtP4plD5x_3oMR^1{R++FLfz~`AKqvc|p3(pu@$O!5"
    "LBDRAzqTUiSd!N88G7WBm{nZ#wRu?7N$OWq+gH{Vp)wCj^>3Dl%hdtRz!%sPcpC&no`*c}>p!if<NAeY1G>_nT{fPNTKRK"
    "@c=5hatK=Eq9``I#ozL{gcQkrB9p-ymgMff0Ugv8!`Qgci=V8?i-"
    ")ZOUdxdvHMlb`4?pD%9)EUn3ELDR~9_DT5$ODQ`uKn0%oNxR=g28WQYXw8y+V$x&0V9-"
    "JFJRcQ<SmHL<gsLaSPjsR>hi*K?EJ^JkG$r0H+d^w(*Y>l!%f)?zg=Fs46#d-"
    "&z`x3;y&Ni1VSgUE?5W4{qO<J`b~5KW^IDX*P2#@YeU^7zd^jhyjDul<fZl8#5t<I(eYq$D%;twA%-"
    "OPS*Vuq_A$0DmkVJzCtS`JVLeUu0>x6odOyZVkP<RW;Ejyq%t^mwB?D?&zQ8*J{swmFL+WCCvUVwo=RbB$jbr_>Aoi&T~W"
    "Q2)T=bMeJLzV)TjMN8Ej^j@hJqQpG#FEb2;peKH7%zCRh1(j0Sc+0JtT0KMV$7xu8Wxhi+Npn7&ykmyxR6D&xfvox(nb<k"
    "bk_^wb*+#IimXf;*^gGhvFlGCGeiLPhup>yRDqiNtsb}Q@8U13D%TxJf4`G;CrQ-Ddtft@Ktp@uijQ|pUw@FJ%{3?){@*z"
    "`<tZE}WWZ20AkidcK5ME|1*XG`iTB$bN^%qM<MRV*crImIG}_>uA1K=PcVT|a>5EY`gINN>6hYt_bqG6{&ljhSS7g<5~nC"
    "tgxO413Pc$IXHG!XXZ9koZY5D%*`Oqf!<P1H&60_@&IZtccf#Hym<DE06L5F?xrW^I7rr?ei5m*M^G*R>eatAcBI62SkML"
    "Z2>^&qU0b{4+Ji#3Yvh>cpU@GC6=n#w?+ZZ+-xFLGs6P_i-=`)Fi9Qc83;eeXLMPC-"
    "6RPFNl0laCDo^2$Ju!)%}<h=j8$FBfY(5{h@@Z)ET7AiwB~2SclAZYz`*rO<lhi?aAOq_Mzx+p7zeIz=cT-kOQ)w~NOCr>"
    "Xuh~U>J@Xq@z){=?@u3yqrlzp!`K@ZAo0)brEU&Vt`bVgt>aqSay`XZ2v4&Y3(--"
    "8Nv1xXC@Ips5XHeDVTBm39F*Sf>s!F(?YetX`4B>v)_K6Yp~qoY5JJ_BI9VseCt+5Gq9M4CF4OW8H{lxYa%ZnD+`>@U(#0"
    ")#TK+P}Am&=z6gnJ=iaUI<NvGv51sWWp7P2B#8=(kY7>7JHo^WoOnsCN*V>T7_xuV^H6M*v^*cdV~5^>j&jHXH>rW`;t7Z"
    "ejt9H(Y^P7saHS8&OkC()M7zk!MidPwy~g7v!w8&2Rn|E!`(F=DO*B-"
    "~l~UcyO+iYzNsG#`X^JcKIgs4#%T%MU?~o=CvxrORw0ktr$xTW0EJr3H<+Z7;`QF2oF-"
    ")lIm38W;1!LJSK87Eqlg77s<YM7j6qbW*uZO%sZTEcZKoSt^~heuN(;!!R>LrbxBocnR0K)R{4C_LogV0d_<lX_an3f}#@"
    "${q|CBg{oOUG7j!?MO6qj;$pHOOU4XjX=c=sxVL49F$bRgfID}o(^0c2Y>vW>zw9XCI-"
    "R1;DZ))iE`!wSN)r6t_+4QPYB*^l4N?Z<OPvCY3Tg3VS()Xe6%q<Sqk?lrLg7bY>A+Ass8C4D>IZ7lfIEf-"
    "X?bKhE*6>0j9y)^3eGuXW}F9Wn_wB3r#1B5lWMuUmh&S(IZrzR_py8kOdgu%FCUR(R~hmTZ2bN|9_KD($>FyC)8YCd5{4a"
    "BCy-KnskFAG@A3`%LkA9HE=Y@$mag3DA_JJqCw&Hv(}~FmrwfIg0GRM_PN>qv&(|j4?6dr3=8CI@n1QrsMGqIRj-Uf_3fD"
    "xqx7Q|EaE(*f^f(5c&&osyYy@RAxrcKjAU63?%()SKkJGdI0gPORt!^a7R(ErZ$lcP`^k7+t%7@%&ZNj;c;~21c5BPH(>C"
    "dg<kvCI!4#&7A(xZ|EHMN6oXcqF(zCj3PfE>Dw`08lLoPe#4pfj0&ocO<V`>|CV{`b!1{`z;lm3H3*AN*Lr!7Zhasf^%82"
    "Vsg`Ai9AtjB=V7BFvKoo=+8q4_W+Wsz#s$hoodZ_oO$8_AGv!Yt4!wSwm8nA@dp~DGsSHPiyvnKzaaZ&s~sKL;L}|hvu_n"
    "gBFIbI0?|py94jXgCT}{Kyho9oNK*G$JLQAI%{U+YD<PJS+b##1&D+jE&h2Luvih9K#?ixN!kyO`R8iwV=dB>v!GJ{Ybzs"
    "HJ{WC<>|tSSRb4V)-6EfkUWB5}N_kHP-uzlY2DPe@YuzHZjUnaN6c2QB{Z^{!ve&k=*S>S}+LYA8x`>nvq+}sg-YB3zC2N"
    "9%m$qHLQqp_P)cluc)#G91Hw*J84VibI#LaAtzLytrzsK+EhwG1$mmZ2j=w|jbf1-"
    "2SlRoqPk_bQC8`65^B=afTB8|$YRo}~dL6552TVg8r3UCXtX6~u+sy-sy)+6(lUK}y_?12hO$wcD<)g3q2^=U^T&wA5*`j"
    "GO5>%NH-"
    "n`n*uCpkMffxb3T|3)OB1@DXt&f_K}UvSrGo};6sr&;fzDBiBw?c2Mj(B|^e#nZGiG!@g|BTeAyoqFw&`ZqC;+{2#HTlUZ"
    "#shxsOLT#~2SyxoJw0lp?`vPHHLXtQ+H4V>n7LzpeK0-}?%wVFO-"
    "{Ae}JB_q+o0@!@eRXsw(*($INzeqy)zx+7s(?G(^}lfP`?C"
))


# Unity files
def _lz4(data, size):
    out = bytearray()
    at = 0
    while at < len(data):
        token = data[at]
        at += 1
        count = token >> 4
        if count == 15:
            while True:
                more = data[at]
                at += 1
                count += more
                if more != 255:
                    break
        out += data[at : at + count]
        at += count
        if at >= len(data):
            break
        back = data[at] | data[at + 1] << 8
        at += 2
        count = token & 15
        if count == 15:
            while True:
                more = data[at]
                at += 1
                count += more
                if more != 255:
                    break
        count += 4
        start = len(out) - back
        if start < 0 or back == 0:
            raise ValueError("Damaged game file")
        if back >= count:
            out += out[start : start + count]
        else:
            piece = bytes(out[start:])
            out += (piece * (count // back + 1))[:count]
    if len(out) != size:
        raise ValueError("Damaged game file")
    return bytes(out)


def _unpack(data, size, kind):
    if kind == 0:
        return data
    if kind in (2, 3):
        return _lz4(data, size)
    if kind != 1:
        raise ValueError("Unknown compression")
    props = data[0]
    chosen = {
        "id": lzma.FILTER_LZMA1,
        "dict_size": struct.unpack_from("<I", data, 1)[0],
        "lc": props % 9,
        "lp": props // 9 % 5,
        "pb": props // 45,
    }
    return lzma.LZMADecompressor(lzma.FORMAT_RAW, filters=[chosen]).decompress(data[5:], size)


def _header(path):
    with open(path, "rb") as file:
        data = file.read()
    if data[:8] != b"UnityFS\0":
        raise ValueError("Not a readable game file")
    (version,) = struct.unpack_from(">I", data, 8)
    at = 12
    for _ in range(2):
        at = data.index(b"\0", at) + 1
    _, packed, size, flags = struct.unpack_from(">QIII", data, at)
    at += 20
    if version >= 7:
        at = (at + 15) & ~15
    if flags & 0x80:
        info = data[len(data) - packed :]
    else:
        info = data[at : at + packed]
        at += packed
    if flags & 0x200:
        at = (at + 15) & ~15
    info = _unpack(info, size, flags & 63)
    (count,) = struct.unpack_from(">I", info, 16)
    pos = 20
    blocks = []
    for _ in range(count):
        blocks.append(struct.unpack_from(">IIH", info, pos))
        pos += 10
    (count,) = struct.unpack_from(">I", info, pos)
    pos += 4
    names = []
    for _ in range(count):
        start, length, _ = struct.unpack_from(">QQI", info, pos)
        end = info.index(b"\0", pos + 20)
        names.append((info[pos + 20 : end].decode(), start, length))
        pos = end + 1
    return data, at, blocks, names


def _files(path):
    data, at, blocks, names = _header(path)
    out = []
    for size, packed, flags in blocks:
        out.append(_unpack(data[at : at + packed], size, flags & 63))
        at += packed
    out = b"".join(out)
    return {name: out[start : start + length] for name, start, length in names}


# Names Unity stores by offset instead of repeating them in every file.
_COMMON = (
    "AABB AnimationClip AnimationCurve AnimationState Array Base BitField bitset bool char "
    "ColorRGBA Component data deque double dynamic_array FastPropertyName first float Font "
    "GameObject Generic~Mono GradientNEW GUID GUIStyle int list long~long map Matrix4x4f MdFour "
    "MonoBehaviour MonoScript m_ByteSize m_Curve m_EditorClassIdentifier m_EditorHideFlags "
    "m_Enabled m_ExtensionPtr m_GameObject m_Index m_IsArray m_IsStatic m_MetaFlag m_Name "
    "m_ObjectHideFlags m_PrefabInternal m_PrefabParentObject m_Script m_StaticEditorFlags m_Type "
    "m_Version Object pair PPtr<Component> PPtr<GameObject> PPtr<Material> PPtr<MonoBehaviour> "
    "PPtr<MonoScript> PPtr<Object> PPtr<Prefab> PPtr<Sprite> PPtr<TextAsset> PPtr<Texture> "
    "PPtr<Texture2D> PPtr<Transform> Prefab Quaternionf Rectf RectInt RectOffset second set short "
    "size SInt16 SInt32 SInt64 SInt8 staticvector string TextAsset TextMesh Texture Texture2D "
    "Transform TypelessData UInt16 UInt32 UInt64 UInt8 unsigned~int unsigned~long~long "
    "unsigned~short vector Vector2f Vector3f Vector4f m_ScriptingClassIdentifier Gradient Type* "
    "int2_storage int3_storage BoundsInt m_CorrespondingSourceObject m_PrefabInstance "
    "m_PrefabAsset FileSize Hash128 RenderingLayerMask "
).replace(" ", "\0").replace("~", " ").encode()
_NUMBERS = {
    "bool": "?", "char": "B", "SInt8": "b", "UInt8": "B", "short": "h", "SInt16": "h",
    "unsigned short": "H", "UInt16": "H", "int": "i", "SInt32": "i", "unsigned int": "I",
    "UInt32": "I", "Type*": "I", "long long": "q", "SInt64": "q", "unsigned long long": "Q",
    "UInt64": "Q", "FileSize": "Q", "float": "f", "double": "d",
}


class _Asset:
    """One serialized file with its objects, read through their type trees."""

    def __init__(self, data):
        self.data = data
        _, _, version, base = struct.unpack_from(">IIII", data)
        at = 20
        if version >= 22:
            _, _, base, _ = struct.unpack_from(">IQQQ", data, 20)
            at = 48
        at = data.index(b"\0", at) + 1
        if not data[at + 4]:
            raise ValueError("Game file has no type information")
        at += 5
        (count,) = struct.unpack_from("<i", data, at)
        at += 4
        self.types = []
        for _ in range(count):
            (kind,) = struct.unpack_from("<i", data, at)
            at += 7 + (32 if kind == 114 else 16)
            nodes, text = struct.unpack_from("<ii", data, at)
            at += 8
            strings = data[at + nodes * 32 : at + nodes * 32 + text]
            tree = []
            for i in range(nodes):
                _, level, _, typed, named, _, _, meta, _ = struct.unpack_from(
                    "<HBBIIiiiQ", data, at + i * 32
                )
                tree.append((level, self._name(strings, typed), self._name(strings, named), meta))
            at += nodes * 32 + text
            (extra,) = struct.unpack_from("<i", data, at)
            at += 4 + 4 * extra
            children = [[] for _ in tree]
            above = []
            for i, node in enumerate(tree):
                del above[node[0] :]
                if above:
                    children[above[-1]].append(i)
                above.append(i)
            self.types.append((kind, tree, children))
        (count,) = struct.unpack_from("<i", data, at)
        at += 4
        self.objects = {}
        for _ in range(count):
            at = (at + 3) & ~3
            key, start, size, typed = struct.unpack_from("<qqIi", data, at)
            at += 24
            self.objects[key] = (base + start, size, self.types[typed])
        (count,) = struct.unpack_from("<i", data, at)
        at += 4
        for _ in range(count):
            at = ((at + 7) & ~3) + 8
        (count,) = struct.unpack_from("<i", data, at)
        at += 4
        self.links = []
        for _ in range(count):
            at = data.index(b"\0", at) + 21
            end = data.index(b"\0", at)
            self.links.append(data[at:end].decode())
            at = end + 1

    @staticmethod
    def _name(strings, at):
        if at >> 31:
            strings, at = _COMMON, at & 0x7FFFFFFF
        # Newer Unity names missing from the list above only occur in unused types.
        return strings[at:].split(b"\0", 1)[0].decode()

    def kind(self, key):
        return self.objects[key][2][0]

    def text(self, key):
        start, _, _ = self.objects[key]
        (size,) = struct.unpack_from("<i", self.data, start)
        at = (start + 4 + size + 3) & ~3
        (size,) = struct.unpack_from("<i", self.data, at)
        raw = self.data[at + 4 : at + 4 + size]
        return gzip.decompress(raw) if raw[:2] == b"\x1f\x8b" else raw

    def value(self, key):
        start, _, (_, tree, children) = self.objects[key]
        data = self.data

        def read(i, at):
            _, typed, _, meta = tree[i]
            inside = children[i]
            if typed in _NUMBERS and not inside:
                code = "<" + _NUMBERS[typed]
                (out,) = struct.unpack_from(code, data, at)
                at += struct.calcsize(code)
            elif typed in ("string", "TypelessData"):
                (size,) = struct.unpack_from("<i", data, at)
                out = data[at + 4 : at + 4 + size]
                if typed == "string":
                    out = out.decode("utf-8", "replace")
                at = (at + 4 + size + 3) & ~3
            elif inside and tree[inside[0]][1] == "Array":
                (size,) = struct.unpack_from("<i", data, at)
                at += 4
                item = children[inside[0]][1]
                if tree[item][1] in ("UInt8", "char"):
                    out = data[at : at + size]
                    at += size
                else:
                    out = []
                    for _ in range(size):
                        entry, at = read(item, at)
                        out.append(entry)
                if tree[inside[0]][3] & 0x4000:
                    at = (at + 3) & ~3
            else:
                out = {}
                for child in inside:
                    out[tree[child][2]], at = read(child, at)
            if meta & 0x4000:
                at = (at + 3) & ~3
            return out, at

        return read(0, start)[0]


def _open(path):
    files = _files(path)
    name = next(n for n in files if not n.lower().endswith((".ress", ".resource")))
    return files, _Asset(files[name])


def _slice(files, source, offset, size):
    data = files[source.split("/")[-1]]
    return data[offset : offset + size]


# Audio
class _Vorbis:
    def __init__(self, bank):
        magic, _, songs, headers, names, size, mode = struct.unpack_from("<4s6I", bank)
        if magic != b"FSB5" or songs != 1 or mode != 15:
            raise ValueError("Unknown song format")
        (sample,) = struct.unpack_from("<Q", bank, 60)
        self.samples = sample >> 34
        if sample >> 1 & 15 != 8 or sample >> 5 & 3 != 1:
            raise ValueError("Unknown song format")
        at = 68
        more = sample & 1
        crc = None
        while more:
            (chunk,) = struct.unpack_from("<I", bank, at)
            more = chunk & 1
            if chunk >> 25 == 11:
                (crc,) = struct.unpack_from("<I", bank, at + 4)
            at += 4 + (chunk >> 1 & 0xFFFFFF)
        if crc != SETUP_CRC:
            raise ValueError("Unknown song format")
        at = 60 + headers + names
        end = at + size
        self.packets = []
        while at + 2 <= end:
            (length,) = struct.unpack_from("<H", bank, at)
            if length in (0, 0xFFFF):
                break
            self.packets.append(bank[at + 2 : at + 2 + length])
            at += 2 + length
        # Each packet adds a quarter of its own block and the one before it.
        blocks = [2048 if p[0] & 2 else 256 for p in self.packets]
        self.starts = [0]
        for before, after in zip(blocks, blocks[1:]):
            self.starts.append(self.starts[-1] + (before + after) // 4)

    def ogg(self, first=0, last=None):
        """Return a stream from packet first and the song sample it begins at."""
        packets = self.packets[first:last]
        begin = self.starts[first]
        ends = [min(v, self.samples) - begin for v in self.starts[first : first + len(packets)]]
        out = []
        identity = b"\x01vorbis" + struct.pack("<IBIiiiBB", 0, 2, RATE, 0, 0, 0, 0xB8, 1)
        comment = b"\x03vorbis" + struct.pack("<I", 8) + b"Pulsecut" + struct.pack("<IB", 0, 1)
        _page(out, [identity], 0, 2)
        _page(out, [comment, SETUP], 0, 0)
        group, segments = [], 0
        for i, packet in enumerate(packets):
            need = len(packet) // 255 + 1
            if group and segments + need > 120:
                _page(out, group, ends[i - 1], 0)
                group, segments = [], 0
            group.append(packet)
            segments += need
        _page(out, group, ends[-1], 4)
        return b"".join(out), begin


_FLIP = bytes(int(f"{i:08b}"[::-1], 2) for i in range(256))


def _page(out, packets, position, flags):
    lacing = b"".join(b"\xff" * (len(p) // 255) + bytes([len(p) % 255]) for p in packets)
    head = struct.pack("<4sBBqIII", b"OggS", 0, flags, position, 1, len(out), 0)
    page = head + bytes([len(lacing)]) + lacing + b"".join(packets)
    # Ogg reads its checksum bits in the opposite order from zlib.
    crc = zlib.crc32(page.translate(_FLIP), 0xFFFFFFFF) ^ 0xFFFFFFFF
    crc = int(f"{crc:032b}"[::-1], 2)
    out.append(page[:22] + struct.pack("<I", crc) + page[26:])


def _song_asset(asset):
    for key in asset.objects:
        if asset.kind(key) == 114:
            value = asset.value(key)
            if "_difficultyBeatmapSets" in value and "_audioClip" in value:
                return value
    raise ValueError("No song in this game file")


def _song_audio(files, asset, song):
    where = asset.value(song["_audioClip"]["m_PathID"])["m_Resource"]
    return _Vorbis(_slice(files, where["m_Source"], where["m_Offset"], where["m_Size"]))


def audio(stub):
    with open(stub, encoding="utf-8") as file:
        source = json.load(file)["source"]
    files, asset = _open(source)
    stream, _ = _song_audio(files, asset, _song_asset(asset)).ogg()
    command = "ffmpeg -v error -f ogg -i pipe:0 -map 0:a:0 -f s16le -ac 2 -ar 48000 pipe:1"
    return subprocess.run(command.split(), input=stream, creationflags=0x08000000).returncode


# Pictures
def _cover(path, texture, files, rect):
    """Keep one picture in the game's own compression, bottom row first."""
    if texture["m_TextureFormat"] != 25:
        raise ValueError("Unknown picture format")
    data = texture["image data"]
    if not data:
        stream = texture["m_StreamData"]
        data = _slice(files, stream["path"], stream["offset"], stream["size"])
    x, y, w, h = rect
    across = (texture["m_Width"] + 3) // 4
    left, right = x // 4, (x + w + 3) // 4
    out = [struct.pack("<5I", right - left, x % 4, y % 4, w, h)]
    for row in range(y // 4, (y + h + 3) // 4):
        out.append(data[(row * across + left) * 16 : (row * across + right) * 16])
    _write(path, b"".join(out))


def _write(path, data):
    with open(path, "wb") as file:
        file.write(data)


# Import
class _Game:
    def __init__(self, assets):
        self.folder = os.path.join(assets, "aa", "StandaloneWindows64")
        self.names = sorted(n for n in os.listdir(self.folder) if n.endswith(".bundle"))
        self.where = {}
        self.cache = {}

    def open(self, name):
        if name not in self.cache:
            self.cache[name] = _open(os.path.join(self.folder, name))
        return self.cache[name]

    def follow(self, name, ref):
        if ref["m_FileID"]:
            link = self.open(name)[1].links[ref["m_FileID"] - 1].split("/")[-1].lower()
            if not self.where:
                with ThreadPoolExecutor(8) as pool:
                    paths = [os.path.join(self.folder, n) for n in self.names]
                    for found, (_, _, _, inside) in zip(self.names, pool.map(_header, paths)):
                        for entry in inside:
                            self.where[entry[0].lower()] = found
            name = self.where[link]
        return name, self.open(name)[1].value(ref["m_PathID"])

    def sprite(self, name, ref):
        at, sprite = self.follow(name, ref)
        render = sprite["m_RD"]
        if sprite["m_SpriteAtlas"]["m_PathID"]:
            at, atlas = self.follow(at, sprite["m_SpriteAtlas"])
            key = sprite["m_RenderDataKey"]
            render = next(e["second"] for e in atlas["m_RenderDataMap"] if e["first"] == key)
        at, texture = self.follow(at, render["texture"])
        rect = render["textureRect"]
        return at, texture, [round(rect[k]) for k in ("x", "y", "width", "height")]


# Name these songs the way Beat Saber 1.44.1 does.
OLDER_TEXT = {
    "100BillsRemix": {"_songSubName": "Camellia Remix", "_songAuthorName": "Jaroslav Beck"},
    "DragonSmashGoblin": {"_levelAuthorName": ""},
}


def _level(source, folder, level, kinds):
    level = {**level, **OLDER_TEXT.get(level["_levelID"], {})}
    credit = level["_levelAuthorName"]
    stages = level["_environmentNames"]
    files, asset = _open(source)
    song = _song_asset(asset)
    if not song["_audioDataAsset"]["m_PathID"]:
        return False  # The game's own test levels have no timing data.
    os.makedirs(folder, exist_ok=True)
    _write(os.path.join(folder, "AudioData.dat"), asset.text(song["_audioDataAsset"]["m_PathID"]))
    shown = {
        (kind, chart["_difficulty"]): chart
        for kind, charts in zip(kinds, level["_previewDifficultyBeatmapSets"])
        for chart in charts["_previewDifficultyBeatmaps"]
    }
    charts = []
    for group in song["_difficultyBeatmapSets"]:
        kind = group["_beatmapCharacteristicSerializedName"]
        for chart in group["_difficultyBeatmaps"]:
            about = shown.get((kind, chart["_difficulty"]))
            if about is None:
                continue
            name = DIFFICULTIES[chart["_difficulty"]]
            files_named = {}
            for field, suffix in (("_beatmapAsset", "beatmap"), ("_lightshowAsset", "lightshow")):
                key = chart.get(field, {}).get("m_PathID")
                if key:
                    files_named[suffix] = f"{name}{kind}.{suffix}.dat"
                    _write(os.path.join(folder, files_named[suffix]), asset.text(key))
            charts.append(
                {
                    "characteristic": kind,
                    "difficulty": name,
                    "beatmapAuthors": {
                        "mappers": [n.strip() for n in re.split("[,&]", credit)] if credit else [],
                        "lighters": [],
                    },
                    "environmentNameIdx": (
                        max(about["_environmentNameIdx"], 0) if stages else int(kind in ("360Degree", "90Degree"))
                    ),
                    "noteJumpMovementSpeed": about["_noteJumpMovementSpeed"],
                    "noteJumpStartBeatOffset": about["_noteJumpStartBeatOffset"],
                    "beatmapDataFilename": files_named["beatmap"],
                    "lightshowDataFilename": files_named.get("lightshow", ""),
                }
            )
    stream = _song_audio(files, asset, song)
    start, length = level["_previewStartTime"], level["_previewDuration"]
    first = last = 0
    for i, position in enumerate(stream.starts):
        if position <= start * RATE:
            first = max(i - 1, 0)
        if position <= (start + length) * RATE:
            last = i + 3
    preview, begin = stream.ogg(first, last)
    _write(os.path.join(folder, "preview.ogg"), preview)
    stub = {"source": source, "previewStart": begin / RATE}
    _write(os.path.join(folder, "song.ost"), json.dumps(stub).encode())
    info = {
        "version": "4.0.1",
        "song": {
            "title": level["_songName"],
            "subTitle": level["_songSubName"],
            "author": level["_songAuthorName"],
        },
        "audio": {
            "songFilename": "song.ost",
            "songDuration": stream.samples / RATE,
            "audioDataFilename": "AudioData.dat",
            "bpm": level["_beatsPerMinute"],
            "previewStartTime": start,
            "previewDuration": length,
        },
        "coverImageFilename": "cover.bc7",
        "environmentNames": [
            e["_environmentName"]
            for e in stages or (level["_environmentName"], level["_allDirectionsEnvironmentName"])
        ],
        "difficultyBeatmaps": charts,
        "builtIn": True,
    }
    _write(os.path.join(folder, "Info.dat"), json.dumps(info, ensure_ascii=False).encode())
    return True


def bring_in(assets, target, stamp):
    """Fill the cache folder in one step, so a stopped import leaves no part behind."""
    songs = os.path.join(assets, "BeatmapLevelsData")
    installed = {n.lower() for n in os.listdir(songs)}
    game = _Game(assets)
    fresh = target + ".new"
    shutil.rmtree(fresh, ignore_errors=True)
    os.makedirs(fresh)
    packs = []
    covers = []
    pending = []
    for name in game.names:
        if "_pack_assets_all_" not in name:
            continue
        asset = game.open(name)[1]
        for key in asset.objects:
            if asset.kind(key) != 114:
                continue
            pack = asset.value(key)
            if pack.get("_packID", "Debug") == "Debug":
                continue
            at, listed = game.follow(name, pack["_beatmapLevelCollection"])
            entries = []
            for ref in listed["_beatmapLevels"]:
                found, level = game.follow(at, ref)
                level_id = level["_levelID"]
                if level_id.lower() not in installed:
                    continue
                entries.append(level_id)
                kinds = [
                    game.follow(found, s["_beatmapCharacteristic"])[1]["_serializedName"]
                    for s in level["_previewDifficultyBeatmapSets"]
                ]
                folder = os.path.join(fresh, level_id)
                pending.append((os.path.join(songs, level_id.lower()), folder, level, kinds))
                picture = game.sprite(found, level["_coverImage"])
                covers.append((*picture, os.path.join(folder, "cover.bc7")))
            if entries:
                image = pack["_packID"] + ".bc7"
                picture = game.sprite(name, pack["_coverImage"])
                covers.append((*picture, os.path.join(fresh, image)))
                packs.append({"title": pack["_packName"], "image": image, "songs": entries})
    with ThreadPoolExecutor(8) as pool:
        ready = list(pool.map(lambda job: _level(*job), pending))
    kept = {os.path.basename(job[1]) for job, ok in zip(pending, ready) if ok}
    for pack in packs:
        pack["songs"] = [s for s in pack["songs"] if s in kept]
    packs = [pack for pack in packs if pack["songs"]]
    for name, picture, rect, path in covers:
        if os.path.isdir(os.path.dirname(path)):
            _cover(path, picture, game.open(name)[0], rect)
    index = {"stamp": stamp, "packs": packs}
    _write(os.path.join(fresh, "index.json"), json.dumps(index, ensure_ascii=False).encode())
    shutil.rmtree(target, ignore_errors=True)
    os.replace(fresh, target)


if __name__ == "__main__":
    if sys.argv[1] == "audio":
        raise SystemExit(audio(sys.argv[2]))
    bring_in(*sys.argv[2:5])
