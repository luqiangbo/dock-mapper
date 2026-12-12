"""Fetch pinned Craft source evidence. Does not install, build, or modify application code."""
import argparse
import concurrent.futures
import hashlib
import json
from pathlib import Path
import tomllib
import urllib.request

SOURCES = {
    "figcraft": ("49f67aea67f2126983fb59cdf5a4783621e7ba9e", [
        "Cargo.toml", "crates/engine/Cargo.toml", "crates/doc/Cargo.toml",
        "crates/text/Cargo.toml", "crates/render/Cargo.toml", "crates/engine/src/session/undo.rs"]),
    "vectorcraft": ("3f4b8713c7837bac301ddff3ea7f26b9b114778c", [
        "Cargo.toml", "crates/tools/Cargo.toml", "crates/tools/src/guides/snap.rs"]),
    "photocraft": ("a72d0250da6987b716238d6b8c31840e520e84de", [
        "Cargo.toml", "crates/algo/Cargo.toml", "crates/algo/src/selection.rs"]),
    "lightcraft": ("bb23c0d718c786d538b6de440dfb9464b9977c8e", [
        "Cargo.toml", "crates/preview/Cargo.toml", "crates/preview/src/lru.rs",
        "crates/preview/src/pool.rs"]),
}


def fetch(item):
    repo, revision, path = item
    url = f"https://raw.githubusercontent.com/storytold/{repo}/{revision}/{path}"
    request = urllib.request.Request(url, headers={"User-Agent": "DockMapper-P0-source-audit"})
    with urllib.request.urlopen(request, timeout=30) as response:
        raw = response.read()
    result = {"repository": repo, "revision": revision, "path": path, "url": url,
              "sha256": hashlib.sha256(raw).hexdigest(), "bytes": len(raw)}
    if path.endswith("Cargo.toml"):
        manifest = tomllib.loads(raw.decode("utf-8"))
        result["dependencies"] = sorted(manifest.get("dependencies", {}))
        result["features"] = manifest.get("features", {})
        result["workspace_git_dependencies"] = {
            name: value for name, value in manifest.get("workspace", {}).get("dependencies", {}).items()
            if isinstance(value, dict) and "git" in value
        }
    return result


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--output", type=Path, default=Path("target/craft-p0-source-audit.json"))
    args = parser.parse_args()
    items = [(repo, revision, path) for repo, (revision, paths) in SOURCES.items() for path in paths]
    # A failed request aborts the report; incomplete evidence must not look successful.
    with concurrent.futures.ThreadPoolExecutor(max_workers=4) as pool:
        files = list(pool.map(fetch, items))
    engine = next(f for f in files if f["repository"] == "figcraft" and f["path"] == "crates/engine/Cargo.toml")
    excess = sorted(set(engine["dependencies"]) & {
        "figcraft-collab", "figcraft-plugin", "figcraft-pdf", "figcraft-svg", "figcraft-vectordrawable"})
    report = {"schema_version": 1, "kind": "source_evidence_not_runtime_reuse",
              "files": files, "whole_engine_unconditional_dependencies": excess,
              "production_reuse_ratio": None,
              "gate": "NOT_PASSED", "reason": "File-level extraction and working editor/output proof are not completed."}
    args.output.parent.mkdir(parents=True, exist_ok=True)
    args.output.write_text(json.dumps(report, ensure_ascii=False, indent=2) + "\n", encoding="utf-8")
    print(json.dumps({"fetched": len(files), "whole_engine_unconditional_dependencies": excess,
                      "gate": report["gate"], "production_reuse_ratio": None}, ensure_ascii=False))


if __name__ == "__main__":
    main()
