#!/usr/bin/env python3
"""Fetch pinned tools from packaging/tools.lock.json into an AppDir.

Usage: pack_tools.py <lock.json> <arch> <appdir> [--fallback-host]
"""
import hashlib
import json
import os
import shutil
import subprocess
import sys
import tarfile
import tempfile
import zipfile
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
CACHE = ROOT / "packaging" / ".cache"


def download(url: str, dest: Path) -> None:
    dest.parent.mkdir(parents=True, exist_ok=True)
    if dest.exists() and dest.stat().st_size > 0:
        return
    subprocess.run(["curl", "-fL", "--retry", "2", "-o", str(dest), url], check=True)


def sha256(path: Path) -> str:
    h = hashlib.sha256()
    with open(path, "rb") as f:
        for chunk in iter(lambda: f.read(1 << 20), b""):
            h.update(chunk)
    return h.hexdigest()


def extract(archive: Path, kind: str, out: Path) -> None:
    if kind == "bin":
        return
    if kind == "zip":
        with zipfile.ZipFile(archive) as z:
            z.extractall(out)
    elif kind.startswith("tar"):
        mode = {"tar.gz": "r:gz", "tar.xz": "r:xz", "tar.bz2": "r:bz2", "tar.zst": "r:zst"}.get(kind)
        if mode == "r:zst":
            with tarfile.open(archive, "r:zst") as t:
                t.extractall(out)
        else:
            with tarfile.open(archive, mode or "r:*") as t:
                t.extractall(out, filter="data")
    else:
        raise SystemExit(f"unknown archive kind {kind}")


def find_file(root: Path, name: str):
    matches = [p for p in root.rglob(name) if p.is_file()]
    if not matches:
        return None
    matches.sort(key=lambda p: (len(p.parts), str(p)))
    return matches[0]


def main() -> None:
    lock_path, arch, appdir = sys.argv[1], sys.argv[2], Path(sys.argv[3])
    fallback = "--fallback-host" in sys.argv
    lock = json.loads(Path(lock_path).read_text())
    bin_dir = appdir / "usr/lib/rambo/bin"
    py_dir = appdir / "usr/lib/rambo/python"
    lic_dir = appdir / "usr/share/rambo/licenses"
    bin_dir.mkdir(parents=True, exist_ok=True)
    lic_dir.mkdir(parents=True, exist_ok=True)

    for tool in lock["tools"]:
        name = tool["name"]
        spec = tool.get(arch)
        if not spec:
            print(f"  [warn] {name}: no {arch} entry")
            continue
        (lic_dir / f"{name}.txt").write_text(
            f"{name}\nLicense: {tool.get('license','unknown')}\nSource: {spec.get('url','')}\n"
        )
        try:
            fname = spec["url"].split("/")[-1].split("?")[0]
            archive = CACHE / arch / fname
            download(spec["url"], archive)
            digest = sha256(archive)
            want = spec.get("sha256", "")
            if want and want != digest:
                raise RuntimeError(f"sha256 mismatch: got {digest}, want {want}")
            tmp = Path(tempfile.mkdtemp(prefix="rambo-tool-"))
            try:
                kind = spec.get("archive", "bin")
                if kind == "bin":
                    for p in tool.get("provides", [name]):
                        shutil.copy2(archive, bin_dir / p)
                        os.chmod(bin_dir / p, 0o755)
                else:
                    extract(archive, kind, tmp)
                    if tool.get("kind") == "python":
                        found = None
                        for cand in tmp.rglob("bin/python3"):
                            found = cand.parent.parent
                            break
                        if not found:
                            raise RuntimeError("python3 not found in archive")
                        if py_dir.exists():
                            shutil.rmtree(py_dir)
                        shutil.copytree(found, py_dir, symlinks=True)
                        link = bin_dir / "python3"
                        if link.exists() or link.is_symlink():
                            link.unlink()
                        # Relative symlink: <apdir>/usr/lib/rambo/bin -> ../python/bin/python3
                        link.symlink_to(Path("..") / "python" / "bin" / "python3")
                    else:
                        for p in tool.get("provides", [name]):
                            found = find_file(tmp, p)
                            if not found:
                                raise RuntimeError(f"binary {p} not found in archive")
                            shutil.copy2(found, bin_dir / p)
                            os.chmod(bin_dir / p, 0o755)
            finally:
                shutil.rmtree(tmp, ignore_errors=True)
            print(f"  {name}: ok")
        except Exception as e:  # noqa: BLE001
            print(f"  [warn] {name}: {e}")
            if fallback:
                for p in tool.get("provides", [name]):
                    host = shutil.which(p)
                    if host and not (bin_dir / p).exists():
                        shutil.copy2(host, bin_dir / p)
                        os.chmod(bin_dir / p, 0o755)
                        print(f"  {name}: host fallback {host}")


if __name__ == "__main__":
    main()
