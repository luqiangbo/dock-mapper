"""Reproduce the pinned, UI-free FigCraft document extraction for P0."""
from concurrent.futures import ThreadPoolExecutor
import hashlib
import json
from pathlib import Path
import urllib.request

REV = "49f67aea67f2126983fb59cdf5a4783621e7ba9e"
ROOT = Path(__file__).resolve().parents[1] / "third_party" / "figcraft-core"


def read(url):
    with urllib.request.urlopen(urllib.request.Request(url, headers={"User-Agent": "DockMapper-P0"}), timeout=45) as response:
        return response.read()


def main():
    tree = json.loads(read(f"https://api.github.com/repos/storytold/figcraft/git/trees/{REV}?recursive=1"))
    if tree.get("truncated"):
        raise RuntimeError("Incomplete source tree")
    prefixes = tuple(f"crates/{name}/" for name in ("geom", "color", "doc", "text", "pathops"))
    paths = [e["path"] for e in tree["tree"] if e["type"] == "blob" and
             (e["path"].startswith(prefixes) or e["path"] in ("LICENSE-MIT", "LICENSE-APACHE"))]
    def copy(path):
        raw = read(f"https://raw.githubusercontent.com/storytold/figcraft/{REV}/{path}")
        target = ROOT / path
        target.parent.mkdir(parents=True, exist_ok=True)
        if target.exists() and target.read_bytes() != raw:
            raise RuntimeError(f"Refusing to overwrite modified source: {path}")
        target.write_bytes(raw)
        return {"path": path, "sha256": hashlib.sha256(raw).hexdigest()}
    with ThreadPoolExecutor(max_workers=6) as pool:
        records = list(pool.map(copy, paths))
    (ROOT / "provenance.json").write_text(json.dumps({"repository": "https://github.com/storytold/figcraft", "revision": REV,
        "scope": "Document/geometry/color extraction, not a runtime-reuse percentage", "files": records}, indent=2) + "\n", encoding="utf-8")
    functions = []
    function_records = []
    for path, name in [("crates/render/src/draw.rs", "ts_path"), ("crates/render/src/lib.rs", "to_rgba8")]:
        raw = read(f"https://raw.githubusercontent.com/storytold/figcraft/{REV}/{path}")
        source = raw.decode("utf-8")
        start = source.index(f"pub fn {name}(")
        brace = source.index("{", start)
        depth = 1
        end = brace + 1
        while depth:
            depth += (source[end] == "{") - (source[end] == "}")
            end += 1
        functions.append(source[start:end])
        function_records.append({"path": path, "function": name, "source_sha256": hashlib.sha256(raw).hexdigest()})
    (ROOT / "render_functions.rs").write_text(
        "// SPDX-License-Identifier: MIT OR Apache-2.0\n// FigCraft " + REV + "; original functions, local imports only.\n"
        "use figcraft_geom::BezPath;\nuse tiny_skia::Pixmap;\n\n" + "\n\n".join(functions) + "\n", encoding="utf-8")
    (ROOT / "render-functions-provenance.json").write_text(json.dumps(function_records, indent=2) + "\n", encoding="utf-8")
    print(f"Extracted {len(records)} unchanged files at {REV}")


if __name__ == "__main__":
    main()
