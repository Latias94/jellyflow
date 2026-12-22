#!/usr/bin/env python3
"""Bevy-style tiered GitHub Actions cache keys and workspace artifact pruning."""

from __future__ import annotations

import argparse
import datetime
import hashlib
import json
import os
from pathlib import Path
import platform
import shutil
import subprocess
import sys

CACHE_SCHEMA = "jf-v7"

# All workspace and standalone Cargo manifests (used for cache-key hashing and target discovery).
ALL_MANIFESTS: tuple[str, ...] = (
    "Cargo.toml",
    "crates/jellyflow/Cargo.toml",
    "crates/jellyflow-layout/Cargo.toml",
    "crates/jellyflow-mindmap/Cargo.toml",
    "crates/jellyflow-gpui/Cargo.toml",
    "crates/jellyflow-egui/Cargo.toml",
    "crates/jellyflow-gpui-kit/Cargo.toml",
    "examples/study-canvas/Cargo.toml",
    "examples/shader-graph/Cargo.toml",
    "examples/egui-studio/Cargo.toml",
    "examples/gpui-minimal/Cargo.toml",
)

STANDALONE_ROOT_MANIFESTS: tuple[str | None, ...] = (
    None,
    "crates/jellyflow-gpui-kit/Cargo.toml",
    "examples/study-canvas/Cargo.toml",
    "examples/shader-graph/Cargo.toml",
    "examples/egui-studio/Cargo.toml",
    "examples/gpui-minimal/Cargo.toml",
)

# Lockfiles and manifests that govern dependency resolution per disjoint cache slot.
SLOT_INPUTS: dict[str, tuple[str, ...]] = {
    "workspace": (
        "Cargo.toml",
        "Cargo.lock",
        "crates/jellyflow/Cargo.toml",
        "crates/jellyflow-layout/Cargo.toml",
        "crates/jellyflow-mindmap/Cargo.toml",
        "crates/jellyflow-gpui/Cargo.toml",
        "crates/jellyflow-egui/Cargo.toml",
    ),
    "gpui-kit": (
        "Cargo.toml",
        "crates/jellyflow/Cargo.toml",
        "crates/jellyflow-gpui-kit/Cargo.toml",
        "crates/jellyflow-gpui-kit/Cargo.lock",
    ),
    "examples": (
        *ALL_MANIFESTS,
        "examples/study-canvas/Cargo.lock",
        "examples/shader-graph/Cargo.lock",
        "examples/egui-studio/Cargo.lock",
        "examples/gpui-minimal/Cargo.lock",
    ),
    "wasm": (
        "Cargo.lock",
        "Cargo.toml",
        "crates/jellyflow/Cargo.toml",
        "crates/jellyflow-layout/Cargo.toml",
        "crates/jellyflow-mindmap/Cargo.toml",
        "crates/jellyflow-egui/Cargo.toml",
        "examples/egui-studio/Cargo.toml",
        "examples/egui-studio/Cargo.lock",
    ),
}

# Minimal fallback prefixes if metadata discovery is ever unavailable.
FALLBACK_FIRST_PARTY_PREFIXES: tuple[str, ...] = (
    "jellyflow",
    "libjellyflow",
    "study_canvas",
    "study-canvas",
    "shader_graph",
    "shader-graph",
    "egui_studio",
    "egui-studio",
    "gpui_minimal",
    "gpui-minimal",
)


def discover_first_party_prefixes() -> tuple[str, ...]:
    """Discover every workspace/example package and target prefix via cargo metadata."""
    prefixes: set[str] = set(FALLBACK_FIRST_PARTY_PREFIXES)
    for manifest in STANDALONE_ROOT_MANIFESTS:
        cmd = ["cargo", "metadata", "--no-deps", "--format-version", "1", "--locked"]
        if manifest is not None:
            cmd.extend(["--manifest-path", manifest])
        try:
            out = subprocess.check_output(cmd, text=True)
            meta = json.loads(out)
        except (OSError, subprocess.CalledProcessError, json.JSONDecodeError) as err:
            print(
                f"WARN: cargo metadata failed for {manifest or 'root'} ({err}); keeping partial prefixes",
                file=sys.stderr,
            )
            continue

        members = set(meta.get("workspace_members", ()))
        for pkg in meta.get("packages", ()):
            if members and pkg.get("id") not in members:
                continue
            names: set[str] = {pkg["name"]}
            for target in pkg.get("targets", ()):
                names.add(target["name"])
            for raw in names:
                lower = raw.lower()
                underscored = lower.replace("-", "_")
                dashed = lower.replace("_", "-")
                prefixes.add(underscored)
                prefixes.add(dashed)
                prefixes.add(f"lib{underscored}")
    return tuple(sorted(prefixes))


def rustc_fingerprint() -> str:
    out = subprocess.check_output(["rustc", "-vV"], text=True)
    # Hash full rustc -vV (version + commit hash + host) into a short stable token.
    return hashlib.sha256(out.encode("utf-8")).hexdigest()[:12]


def hash_files(paths: tuple[str, ...]) -> str:
    h = hashlib.sha256()
    for rel in paths:
        p = Path(rel)
        if not p.is_file():
            raise FileNotFoundError(f"Expected cache-key input not found: {rel}")
        h.update(rel.encode("utf-8"))
        h.update(b"\0")
        h.update(p.read_bytes())
        h.update(b"\0")
    return h.hexdigest()[:16]


def emit_keys(slot: str, github_output: str | None) -> int:
    if slot not in SLOT_INPUTS:
        print(f"ERROR: unknown cache slot `{slot}` (expected one of {sorted(SLOT_INPUTS)})", file=sys.stderr)
        return 1

    runner_os = os.environ.get("RUNNER_OS") or platform.system()
    runner_arch = os.environ.get("RUNNER_ARCH") or platform.machine()
    image_os = os.environ.get("ImageOS") or runner_os
    rustc_id = rustc_fingerprint()
    lock_hash = hash_files(SLOT_INPUTS[slot])
    utc_date = datetime.datetime.now(datetime.timezone.utc).strftime("%Y%m%d")

    prefix_slot = f"{CACHE_SCHEMA}-{image_os}-{runner_arch}-{slot}"
    prefix_rustc = f"{prefix_slot}-{rustc_id}"
    prefix_lock = f"{prefix_rustc}-{lock_hash}"
    exact_key = f"{prefix_lock}-{utc_date}"

    restore_keys = "\n".join(
        [
            f"{prefix_lock}-",
            f"{prefix_rustc}-",
            f"{prefix_slot}-",
        ]
    )

    print(f"exact_key={exact_key}")
    print(f"tier2_lock={prefix_lock}-")
    print(f"tier3_rustc={prefix_rustc}-")
    print(f"tier4_slot={prefix_slot}-")

    if github_output:
        with open(github_output, "a", encoding="utf-8", newline="\n") as fh:
            fh.write(f"key={exact_key}\n")
            fh.write(f"lock_prefix={prefix_lock}-\n")
            fh.write(f"rustc_prefix={prefix_rustc}-\n")
            fh.write(f"slot_prefix={prefix_slot}-\n")
            fh.write("restore_keys<<__EOF_RESTORE_KEYS__\n")
            fh.write(f"{restore_keys}\n")
            fh.write("__EOF_RESTORE_KEYS__\n")
    return 0


def dir_size_bytes(root: Path) -> int:
    total = 0
    if not root.exists():
        return 0
    for dirpath, _, filenames in os.walk(root):
        for fname in filenames:
            try:
                total += (Path(dirpath) / fname).stat().st_size
            except OSError:
                pass
    return total


def is_first_party(name: str, prefixes: tuple[str, ...]) -> bool:
    lower = name.lower()
    for prefix in prefixes:
        if lower == prefix or lower.startswith(f"{prefix}-") or lower.startswith(f"{prefix}."):
            return True
    return False


def remove_path(path: Path, dry_run: bool) -> None:
    if dry_run:
        return
    try:
        if path.is_dir() and not path.is_symlink():
            shutil.rmtree(path, ignore_errors=True)
        else:
            path.unlink(missing_ok=True)
    except OSError:
        pass


def prune_target(target_dir: Path, dry_run: bool) -> int:
    if not target_dir.exists():
        print(f"Target dir does not exist, nothing to prune: {target_dir}")
        return 0

    prefixes = discover_first_party_prefixes()
    before = dir_size_bytes(target_dir)
    removed_entries = 0

    # 1. Remove heavy non-reusable top-level directories (docs, packages, tmp, nextest scratch).
    for dirname in ("doc", "package", "tmp", "nextest"):
        p = target_dir / dirname
        if p.exists():
            remove_path(p, dry_run)
            removed_entries += 1

    # 2. Walk every profile directory (e.g. target/debug, target/wasm32-unknown-unknown/debug).
    profile_dirs: list[Path] = []
    for candidate in (target_dir / "debug", target_dir / "release"):
        if candidate.is_dir():
            profile_dirs.append(candidate)
    for child in target_dir.iterdir():
        if child.is_dir() and child.name not in ("debug", "release", "doc", "package", "tmp", "nextest"):
            for sub in (child / "debug", child / "release"):
                if sub.is_dir():
                    profile_dirs.append(sub)

    for prof in profile_dirs:
        # Remove incremental caches and top-level linked binaries/PDBs.
        inc = prof / "incremental"
        if inc.exists():
            remove_path(inc, dry_run)
            removed_entries += 1
        for item in list(prof.iterdir()):
            if item.is_file():
                remove_path(item, dry_run)
                removed_entries += 1

        # Remove first-party artifacts from deps/, examples/, and .fingerprint/.
        for subdir_name in ("deps", "examples", ".fingerprint"):
            sub = prof / subdir_name
            if not sub.is_dir():
                continue
            for item in list(sub.iterdir()):
                if is_first_party(item.name, prefixes):
                    remove_path(item, dry_run)
                    removed_entries += 1

    # 3. Also prune unpacked crate source trees in ~/.cargo/registry/src (compressed .crate cache
    #    in ~/.cargo/registry/cache is ~5x smaller and faster to restore).
    cargo_home = Path(os.environ.get("CARGO_HOME") or (Path.home() / ".cargo"))
    reg_src = cargo_home / "registry" / "src"
    if reg_src.is_dir():
        remove_path(reg_src, dry_run)
        removed_entries += 1

    after = before if dry_run else dir_size_bytes(target_dir)
    print(
        f"{'[dry-run] ' if dry_run else ''}Pruned {removed_entries} entries "
        f"({len(prefixes)} first-party prefixes) in {target_dir}: "
        f"{before / 1048576:.1f} MiB -> {after / 1048576:.1f} MiB"
    )
    return 0


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(
        description="Tiered GitHub Actions cache key generator and target pruner."
    )
    sub = parser.add_subparsers(dest="cmd", required=True)

    p_keys = sub.add_parser("keys", help="Compute 4-tier cache keys for a cache slot.")
    p_keys.add_argument("--slot", choices=sorted(SLOT_INPUTS), required=True)
    p_keys.add_argument("--github-output", help="Optional path to $GITHUB_OUTPUT.")

    p_prune = sub.add_parser("prune", help="Prune first-party artifacts before cache save.")
    p_prune.add_argument("--target-dir", default="target", help="Cargo target directory.")
    p_prune.add_argument("--dry-run", action="store_true")

    args = parser.parse_args(argv)
    if args.cmd == "keys":
        return emit_keys(args.slot, args.github_output)
    return prune_target(Path(args.target_dir), args.dry_run)


if __name__ == "__main__":
    raise SystemExit(main())
