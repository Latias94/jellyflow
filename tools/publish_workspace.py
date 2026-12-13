#!/usr/bin/env python3
"""Idempotent Cargo workspace publisher backed by the crates.io sparse index."""

from __future__ import annotations

import argparse
import json
import os
import subprocess
import sys
import urllib.error
import urllib.request

USER_AGENT = "jellyflow-release-ci (+https://github.com/Latias94/jellyflow)"
SPARSE_INDEX_BASE = "https://index.crates.io"


def sparse_index_url(crate_name: str) -> str:
    lower = crate_name.lower()
    length = len(lower)
    if length == 1:
        prefix = "1"
    elif length == 2:
        prefix = "2"
    elif length == 3:
        prefix = f"3/{lower[0]}"
    else:
        prefix = f"{lower[:2]}/{lower[2:4]}"
    return f"{SPARSE_INDEX_BASE}/{prefix}/{lower}"


def is_version_published(crate_name: str, version: str, timeout: float = 20.0) -> bool:
    url = sparse_index_url(crate_name)
    req = urllib.request.Request(url, headers={"User-Agent": USER_AGENT})
    try:
        with urllib.request.urlopen(req, timeout=timeout) as resp:
            body = resp.read().decode("utf-8")
    except urllib.error.HTTPError as err:
        if err.code == 404:
            return False
        raise RuntimeError(f"Failed to query {url}: HTTP {err.code}") from err
    except urllib.error.URLError as err:
        raise RuntimeError(f"Failed to query {url}: {err.reason}") from err

    for line in body.splitlines():
        stripped = line.strip()
        if not stripped:
            continue
        entry = json.loads(stripped)
        if entry.get("vers") == version:
            return True
    return False


def publishable_workspace_crates() -> list[tuple[str, str]]:
    out = subprocess.check_output(
        ["cargo", "metadata", "--no-deps", "--format-version", "1", "--locked"],
        text=True,
    )
    meta = json.loads(out)
    members = set(meta["workspace_members"])
    crates: list[tuple[str, str]] = []
    for pkg in meta["packages"]:
        if pkg["id"] not in members:
            continue
        publish = pkg.get("publish")
        # In cargo metadata, `publish: null` means unrestricted; `publish: []` means publish = false.
        if publish is not None and len(publish) == 0:
            continue
        crates.append((pkg["name"], pkg["version"]))
    crates.sort(key=lambda item: item[0])
    return crates


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(
        description="Publish unpublished workspace crates via `cargo publish --workspace`."
    )
    parser.add_argument(
        "--check",
        action="store_true",
        help="Only check crates.io publish status without invoking cargo publish.",
    )
    parser.add_argument(
        "--dry-run",
        action="store_true",
        help="Pass --dry-run to cargo publish without uploading.",
    )
    parser.add_argument(
        "--github-output",
        help="Optional path to $GITHUB_OUTPUT to write `has_pending=true|false`.",
    )
    args = parser.parse_args(argv)

    crates = publishable_workspace_crates()
    if not crates:
        print("ERROR: No publishable workspace crates found.", file=sys.stderr)
        return 1

    published: list[str] = []
    pending: list[str] = []
    for name, version in crates:
        if is_version_published(name, version):
            print(f"SKIP {name} v{version} (already published on crates.io)")
            published.append(name)
        else:
            print(f"PENDING {name} v{version}")
            pending.append(name)

    if args.github_output:
        with open(args.github_output, "a", encoding="utf-8", newline="\n") as fh:
            fh.write(f"has_pending={'true' if pending else 'false'}\n")
            fh.write(f"pending_count={len(pending)}\n")

    if args.check:
        return 0

    if not pending:
        if args.dry_run:
            cmd = ["cargo", "publish", "--workspace", "--dry-run", "--locked"]
            print(f"All crates already published; running dry-run verification: {' '.join(cmd)}")
            return subprocess.call(cmd)
        print("All workspace crates are already published at this version; nothing to upload.")
        return 0

    if not args.dry_run and not os.environ.get("CARGO_REGISTRY_TOKEN"):
        print(
            "ERROR: CARGO_REGISTRY_TOKEN is empty; refusing live publish.",
            file=sys.stderr,
        )
        return 1

    cmd = ["cargo", "publish", "--workspace", "--locked"]
    for name in published:
        cmd.extend(["--exclude", name])
    if args.dry_run:
        cmd.append("--dry-run")

    print(f"Running: {' '.join(cmd)}")
    return subprocess.call(cmd)


if __name__ == "__main__":
    raise SystemExit(main())
