"""Read static saber geometry from UnityFS bundles, without executing Unity scripts."""
import io
import lzma
import struct
import sys
from pathlib import Path


class Reader(io.BytesIO):
    def unpack(self, fmt):
        return struct.unpack(fmt, self.read(struct.calcsize(fmt)))

    def number(self, fmt="<I"):
        return self.unpack(fmt)[0]

    def align(self, n=4):
        self.seek((-self.tell()) % n, 1)

    def string(self):
        start = self.tell()
        while self.read(1) not in (b"\0", b""):
            pass
        return bytes(self.getbuffer()[start:self.tell()-1]).decode(errors="replace")


def block(src, size, flags):
    assert 0 <= size <= 128 << 20
    kind = flags & 63
    if not kind:
        return src
    if kind == 1:
        prop = src[0]
        filters = [dict(id=lzma.FILTER_LZMA1, dict_size=min(1 << 26, int.from_bytes(src[1:5],"little")),
                        lc=prop % 9, lp=prop // 9 % 5, pb=prop // 45)]
        return lzma.LZMADecompressor(lzma.FORMAT_RAW, filters=filters).decompress(src[5:], size)
    assert kind in (2, 3), "unsupported UnityFS compression"
    i = 0
    out = bytearray()

    def length(n):
        nonlocal i
        if n == 15:
            while True:
                n += src[i]
                i += 1
                if src[i-1] < 255:
                    break
        return n

    while i < len(src):
        token = src[i]
        i += 1
        count = length(token >> 4)
        out.extend(src[i:i+count])
        i += count
        if i == len(src):
            break
        delta = src[i] + 256 * src[i+1]
        i += 2
        count = length(token & 15) + 4
        assert 0 < delta <= len(out) and len(out) + count <= size
        part = out[len(out)-delta:len(out)-delta+count]
        out.extend((part * ((count+delta-1)//delta))[:count])
    assert len(out) == size
    return bytes(out)


def bundle(file):
    path = Path(file)
    if path.suffix.lower() == ".whacker":
        import json
        import zipfile
        with zipfile.ZipFile(path) as archive:
            manifest = archive.getinfo("package.json")
            assert manifest.file_size <= 1 << 20
            entry = archive.getinfo(json.loads(archive.read(manifest))["pcFileName"])
            assert entry.file_size <= 256 << 20
            f = Reader(archive.read(entry))
    else:
        f = Reader(path.read_bytes())
    assert f.string() == "UnityFS"
    ver = f.number(">I")
    f.string()
    f.string()
    total, n, raw, flags = f.unpack(">QIII")
    if ver >= 7:
        f.align(16)
    meta = bytes(f.getbuffer()[total-n:total]) if flags & 128 else f.read(n)
    m = Reader(block(meta, raw, flags))
    if flags & 512:
        f.align(16)
    m.seek(16)
    data = bytearray()
    for _ in range(m.number(">I")):
        size, comp, codec = m.unpack(">IIH")
        assert len(data) + size <= 256 << 20
        data.extend(block(f.read(comp), size, codec))
    files = {}
    for _ in range(m.number(">I")):
        start, length, _ = m.unpack(">QQI")
        files[m.string()] = data[start:start+length]
    return files


def objects(data):
    f = Reader(data)
    _, _, version, base = f.unpack(">IIII")
    assert version >= 17 and f.number("B") == 0
    f.read(3)
    if version >= 22:
        _, _, base, _ = f.unpack(">IQQQ")
    unity = f.string()
    platform, trees, count = f.unpack("<i?i")
    assert trees, "type tree stripped from " + unity
    classes = []
    for _ in range(count):
        cls, stripped, script = f.unpack("<i?h")
        f.read(32 if cls == 114 else 16)
        n, length = f.unpack("<II")
        nodes = []
        for _ in range(n):
            _, level, array, ty, name, size, idx, flags = f.unpack("<HBBIIiiI")
            nodes.append((level, array, ty, name, size, flags))
            if version >= 19:
                f.read(8)
        names = f.read(length)
        if version >= 21:
            f.seek(4*f.number(), 1)
        classes.append((cls, nodes, names))
    for _ in range(f.number()):
        f.align()
        key, start, length, index = f.unpack("<qQIi" if version >= 22 else "<qIIi")
        cls, nodes, names = classes[index]
        if cls in (1, 4, 33, 43, 23, 21, 114):
            yield key, cls, nodes, names, data[base+start:base+start+length]


def fields(nodes, names, data):
    """Walk variable length fields using the serialized type tree."""
    r = Reader(data)
    edges = [[] for _ in nodes]
    stack = []
    for i, node in enumerate(nodes):
        stack = stack[:node[0]]
        if stack:
            edges[stack[-1]].append(i)
        stack.append(i)

    def name(i):
        off = nodes[i][3]
        if off >= 2**31:
            return {427:"name",374:"go",349:"enabled",795:"size"}.get(off-2**31, str(off))
        return names[off:].split(b"\0", 1)[0].decode()

    def read(i):
        level, array, ty, _, size, flags = nodes[i]
        if i and size >= 0:
            val = r.read(size)
        elif array & 1:
            n = r.number()
            child = edges[i][1]
            width = nodes[child][4]
            assert n <= len(data)
            if width >= 0:
                val = r.read(n*width)
            else:
                val = [read(child) for _ in range(n)]
        elif len(edges[i]) == 1 and nodes[edges[i][0]][1] & 1:
            val = read(edges[i][0])
        else:
            val = {name(j): read(j) for j in edges[i]}
        if flags & 0x4000:
            r.align()
        return val
    return read(0)


def uint(b):
    return int.from_bytes(b, "little")


def ref(b):
    return struct.unpack_from("<q", b, 4)[0]


def mesh(m, files):
    v = m["m_VertexData"]
    n = uint(v["m_VertexCount"])
    if not n or not m["m_IndexBuffer"]:
        return []
    raw = v["m_DataSize"]
    if not raw and "m_StreamData" in m:
        stream = m["m_StreamData"]
        start = uint(stream["offset"])
        raw = files[stream["path"].decode().split("/")[-1]][start:start+uint(stream["size"])]
    channels = list(struct.iter_unpack("4B", v["m_Channels"]))
    stream, off, fmt, dim = channels[0]
    assert fmt in (0,1) and dim & 15 >= 3 and 0 < n <= 300000
    # Unity packs channel flags into the high nibble. Each stream starts
    # at a 16-byte boundary and has its own vertex stride.
    widths = (4, 2, 1, 1, 2, 2, 1, 1, 2, 2, 4, 4)
    strides = {}
    for s, offset, kind, flags in channels:
        dims = flags & 15
        if dims:
            strides[s] = max(strides.get(s, 0), offset + widths[kind] * dims)
    stride = strides[stream]
    if len(strides) == 1 and len(raw) % n == 0:
        stride = len(raw) // n
    off += sum((width * n + 15) & ~15 for s, width in strides.items() if s < stream)
    assert stride >= 3 * widths[fmt] and off + (n-1)*stride + 3*widths[fmt] <= len(raw)
    vertices = [struct.unpack_from("<3f" if fmt == 0 else "<3e", raw, off+i*stride) for i in range(n)]
    idx = "<I" if uint(m.get("m_IndexFormat", b"")) else "<H"
    return [vertices[i] for i, in struct.iter_unpack(idx, m["m_IndexBuffer"])]


def transform(p, t):
    x,y,z,w = struct.unpack("<4f", t["m_LocalRotation"])
    a,b,c = (v*s for v,s in zip(p,struct.unpack("<3f", t["m_LocalScale"])))
    i,j,k = 2*(y*c-z*b), 2*(z*a-x*c), 2*(x*b-y*a)
    pos = struct.unpack("<3f", t["m_LocalPosition"])
    return (pos[0]+a+w*i+y*k-z*j, pos[1]+b+w*j+z*i-x*k, pos[2]+c+w*k+x*j-y*i)


def surface(obj):
    """Keep Unity's hand override flag, RGB, light vector and glow per material."""
    saved = obj["m_SavedProperties"]
    def props(name):
        return dict(tuple(pair.values()) for pair in saved.get(name, []))
    scalars, colors = props("m_Floats"), props("m_Colors")
    def scalar(key):
        return struct.unpack("<f", scalars.get(key, bytes(4)))[0]
    rgb = struct.unpack_from("<3f", colors.get(b"_Color") or colors[b"_BaseColor"])
    light = struct.unpack_from("<3f", colors.get(b"_LightDir", bytes(16)))
    return struct.pack("<I8f", int(scalar(b"_CustomColors") > 0 or scalar(b"_CustomColor") > 0), *rgb, *light,
                       scalar(b"_Glow"), scalar(b"_Bloom"))


def extract(path, verbose=False):
    files = bundle(path)
    data = next(v for k,v in files.items() if not k.lower().endswith((".ress",".resource")))
    meshes, transforms, by_go, names, filters, hidden = {}, {}, {}, {}, {}, set()
    materials, slots = {}, {}
    trail = None
    proportions = b""
    for key, cls, nodes, strings, body in objects(data):
        if cls == 114:
            if trail is None and b"PointStart" in strings and b"TrailMaterial" in strings:
                try:
                    obj = fields(nodes, strings, body)
                    if ref(obj["TrailMaterial"]):
                        trail = (uint(obj["Length"]), ref(obj["PointStart"]), ref(obj["PointEnd"]))
                except (KeyError, ValueError, TypeError, struct.error, AssertionError, IndexError):
                    pass
            continue
        if cls == 21:
            try:
                materials[key] = surface(fields(nodes, strings, body))
            except (KeyError, ValueError, TypeError, struct.error, AssertionError):
                pass  # A custom shader may not expose any standard properties.
            continue
        obj = fields(nodes,strings,body)
        if cls == 1:
            names[key] = obj["name"].decode(errors="replace")
            if not uint(obj["m_IsActive"]):
                hidden.add(key)
        if cls == 4:
            transforms[key] = obj
            by_go[ref(obj["go"])] = key
        if cls == 33:
            filters[ref(obj["go"])] = ref(obj["m_Mesh"])
        if cls == 23:
            go = ref(obj["go"])
            if not uint(obj["enabled"]):
                hidden.add(go)
            slots[go] = [mat for _, mat in struct.iter_unpack("<iq", obj.get("m_Materials", b""))]
        if cls == 43:
            meshes[key] = obj
    out, counts = [[],[]], [0,0]
    mirror = Path(path).suffix.lower() == ".whacker" and not any(
        name.lower() == "rightsaber" for name in names.values())
    for go, mk in filters.items():
        if mk not in meshes or go in hidden:
            continue
        chain, ids = [], []
        parent = by_go[go]
        while parent in transforms:
            assert len(chain) < 128
            t = transforms[parent]
            chain.append(t)
            ids.append(ref(t["go"]))
            parent = ref(t["m_Father"])
        labels = [names[k].lower() for k in ids]
        side = next((i for i,k in enumerate(labels) if "saber" in k and ("left" in k or "right" in k)),len(labels)-1)
        if hidden.intersection(ids[:side]) or any("trail" in s for s in labels):
            continue
        vertices = mesh(meshes[mk], files)
        if not vertices:
            continue
        for t in chain[:side]:
            vertices = [transform(p,t) for p in vertices]
        if verbose:
            print(labels, len(vertices),[(round(min(a),4),round(max(a),4)) for a in zip(*vertices)],file=sys.stderr)
        hand = int("right" in labels[side])
        groups = slots.get(go, [])
        sub = meshes[mk].get("m_SubMeshes", b"")
        ranges = [(0, len(vertices))]
        if len(groups) > 1 and isinstance(sub, bytes) and len(sub) == 48*len(groups):
            size = 4 if uint(meshes[mk].get("m_IndexFormat", b"")) else 2
            ranges = [(first//size, n) for first,n in struct.iter_unpack("<II40x", sub)]
        for i, (first, n) in enumerate(ranges):
            if not n:
                continue
            assert first+n <= len(vertices) and n%3 == 0
            counts[hand] += n
            assert counts[hand] <= 1500000
            material = materials.get(groups[i]) if groups else None
            if verbose:
                print("surface", struct.unpack("<I8f",material) if material else None,file=sys.stderr)
            header = struct.pack("<I", n) + (material or struct.pack("<I32x", 2))
            part = vertices[first:first+n]
            out[hand].append(header + b"".join(struct.pack("<3f", *v) for v in part))
            if mirror and hand == 0:
                # Reversing triangle winding preserves lighting under reflection.
                out[1].append(header + b"".join(struct.pack("<3f", -x,y,z)
                                                for x,y,z in reversed(part)))
    assert any(out), "no static mesh filters"
    if trail:
        length, start, end = trail
        try:
            def z(key):
                point = (0., 0., 0.)
                for _ in range(128):
                    t = transforms[key]
                    if not ref(t["m_Father"]):
                        return point[2]
                    point = transform(point, t)
                    key = ref(t["m_Father"])
                raise ValueError("invalid trail hierarchy")
            width = abs(z(end) - z(start))
            if 1 <= length <= 100 and 0 < width <= 2:
                proportions = struct.pack("<ff", length, width)
        except (KeyError, ValueError, TypeError, struct.error):
            pass
    for points in (out[0] or out[1], out[1] or out[0]):
        yield struct.pack("<I",len(points))+b"".join(points)
    yield proportions





if __name__ == "__main__":
    sys.stdout.buffer.write(b"".join(extract(sys.argv[1], "--verbose" in sys.argv)))
