#!/usr/bin/env python3
"""Idempotent Cargo workspace + standalone crate publisher backed by crates.io sparse index."""

from __future__ import annotations

import argparse
import json
import os
import subprocess
import sys
import time
import urllib.error
import urllib.request

USER_AGENT = "jellyflow-release-ci (+https://github.com/Latias94/jellyflow)"
SPARSE_INDEX_BASE = "https://index.crates.io"

# Publishable crates with standalone lockfiles (published after root workspace dependencies).
STANDALONE_MANIFESTS: tuple[str, ...] = ("crates/jellyflow-gpui-kit/Cargo.toml",)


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


def wait_for_sparse_index(
    crate_name: str,
    version: str,
    timeout_secs: float = 180.0,
    poll_secs: float = 5.0,
) -> bool:
    deadline = time.monotonic() + timeout_secs
    attempt = 0
    while True:
        attempt += 1
        try:
            if is_version_published(crate_name, version):
                print(
                    f"Confirmed {crate_name} v{version} visible in crates.io sparse index "
                    f"(attempt {attempt})."
                )
                return True
        except RuntimeError as err:
            print(f"WARN: sparse index probe failed (attempt {attempt}): {err}", file=sys.stderr)
        remaining = deadline - time.monotonic()
        if remaining <= 0.0:
            return False
        time.sleep(min(poll_secs, remaining))


def publishable_crates_for_manifest(manifest_path: str | None) -> list[tuple[str, str]]:
    cmd = ["cargo", "metadata", "--no-deps", "--format-version", "1", "--locked"]
    if manifest_path:
        cmd.extend(["--manifest-path", manifest_path])
    out = subprocess.check_output(cmd, text=True)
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
        description="Publish unpublished root workspace and standalone crates idempotently."
    )
    parser.add_argument(
        "--check",
        action="store_true",
        help="Only check crates.io publish status without invoking cargo publish.",
    )
    parser.add_argument(
        "--dry-run",
        action="store_true",
        help="Run dry-run publish / packaging checks without uploading.",
    )
    parser.add_argument(
        "--github-output",
        help="Optional path to $GITHUB_OUTPUT to write `has_pending=true|false`.",
    )
    args = parser.parse_args(argv)

    root_crates = publishable_crates_for_manifest(None)
    if not root_crates:
        print("ERROR: No publishable root workspace crates found.", file=sys.stderr)
        return 1

    standalone_entries: list[tuple[str, str, str]] = []
    for manifest in STANDALONE_MANIFESTS:
        pkgs = publishable_crates_for_manifest(manifest)
        if len(pkgs) != 1:
            print(
                f"ERROR: Expected 1 publishable package in {manifest}, found {len(pkgs)}.",
                file=sys.stderr,
            )
            return 1
        standalone_entries.append((manifest, pkgs[0][0], pkgs[0][1]))

    root_published: list[str] = []
    root_pending: list[str] = []
    jellyflow_version: str | None = None
    jellyflow_published = False
    for name, version in root_crates:
        if name == "jellyflow":
            jellyflow_version = version
        if is_version_published(name, version):
            print(f"SKIP {name} v{version} (already published on crates.io)")
            root_published.append(name)
            if name == "jellyflow":
                jellyflow_published = True
        else:
            print(f"PENDING {name} v{version}")
            root_pending.append(name)

    standalone_pending: list[tuple[str, str, str]] = []
    for manifest, name, version in standalone_entries:
        if is_version_published(name, version):
            print(f"SKIP {name} v{version} (already published on crates.io)")
        else:
            print(f"PENDING {name} v{version} ({manifest})")
            standalone_pending.append((manifest, name, version))

    total_pending = len(root_pending) + len(standalone_pending)

    if args.github_output:
        with open(args.github_output, "a", encoding="utf-8", newline="\n") as fh:
            fh.write(f"has_pending={'true' if total_pending else 'false'}\n")
            fh.write(f"pending_count={total_pending}\n")

    if args.check:
        return 0

    if not args.dry_run and total_pending == 0:
        print("All workspace and standalone crates are already published; nothing to upload.")
        return 0

    if not args.dry_run and not os.environ.get("CARGO_REGISTRY_TOKEN"):
        print(
            "ERROR: CARGO_REGISTRY_TOKEN is empty; refusing live publish.",
            file=sys.stderr,
        )
        return 1

    # 1. Root workspace crates (published first in topological order, e.g. `jellyflow` before dependents).
    if args.dry_run or root_pending:
        cmd = ["cargo", "publish", "--workspace", "--locked"]
        if not args.dry_run:
            for name in root_published:
                cmd.extend(["--exclude", name])
        else:
            cmd.append("--dry-run")
        print(f"Running: {' '.join(cmd)}")
        rc = subprocess.call(cmd)
        if rc != 0:
            return rc

    # 2. Standalone crates (e.g. `crates/jellyflow-gpui-kit/Cargo.toml`).
    targets = standalone_entries if args.dry_run else standalone_pending
    if not args.dry_run and targets and not jellyflow_published and jellyflow_version is not None:
        print(f"Waiting for jellyflow v{jellyflow_version} in crates.io sparse index...")
        if not wait_for_sparse_index("jellyflow", jellyflow_version):
            print(
                f"ERROR: Timed out waiting for jellyflow v{jellyflow_version} on crates.io sparse index.",
                file=sys.stderr,
            )
            return 1

    for manifest, name, version in targets:
        if args.dry_run:
            if jellyflow_published:
                cmd = [
                    "cargo",
                    "publish",
                    "--manifest-path",
                    manifest,
                    "--dry-run",
                    "--locked",
                ]
            else:
                # Before `jellyflow` at the new version is live on crates.io, a standalone
                # workspace cannot resolve `jellyflow = "X.Y.Z"` from the registry during
                # `cargo package` / `cargo publish --dry-run`. Verify the exact packaged file
                # list cleanly here; full compilation/tests against `../jellyflow` already ran
                # in preflight, and live `publish` verifies against crates.io right after
                # `jellyflow` finishes publishing.
                cmd = [
                    "cargo",
                    "package",
                    "--manifest-path",
                    manifest,
                    "--list",
                    "--locked",
                ]
        else:
            cmd = ["cargo", "publish", "--manifest-path", manifest, "--locked"]
        print(f"Running: {' '.join(cmd)}")
        rc = subprocess.call(cmd)
        if rc != 0:
            return rc

    return 0


if __name__ == "__main__":
    raise SystemExit(main())
