#!/usr/bin/env python3
"""Verify headless SPDX/dependency boundaries and GPUI backend crate isolation."""

from __future__ import annotations

import re
import subprocess
import sys
from pathlib import Path

FORBIDDEN_HEADLESS_CRATES = re.compile(
    r"\b(gpui|gpui-kit|gpui-pre|gpui-fast|open-gpui|egui|iced|winit|serde_json|merman-elk-layered)\b"
)
COPYLEFT_TOKEN = re.compile(r"\b(EPL|GPL|AGPL|LGPL)\b", re.IGNORECASE)

HEADLESS_CONFIGS: list[list[str]] = [
    ["-p", "jellyflow"],
    ["-p", "jellyflow", "--no-default-features"],
    ["-p", "jellyflow-layout"],
    ["-p", "jellyflow-layout", "--no-default-features"],
    ["-p", "jellyflow-mindmap"],
    ["-p", "jellyflow-mindmap", "--no-default-features"],
]

GPUI_ISOLATION_CONFIGS: list[tuple[list[str], list[re.Pattern[str]], re.Pattern[str]]] = [
    (
        ["-p", "jellyflow-gpui"],
        [re.compile(r"^gpui v0\.3\.")],
        re.compile(r"^(gpui-kit|gpui-pre|gpui-fast|gpui-base|gpui-component)\b"),
    ),
    (
        [
            "--manifest-path",
            "crates/jellyflow-gpui-kit/Cargo.toml",
            "--no-default-features",
            "--features",
            "gpui-pre",
        ],
        [re.compile(r"^gpui-kit v1\."), re.compile(r"^gpui v0\.3\.")],
        re.compile(r"^(gpui-pre v|gpui-fast v)"),
    ),
    (
        [
            "--manifest-path",
            "crates/jellyflow-gpui-kit/Cargo.toml",
            "--no-default-features",
            "--features",
            "gpui-fast",
        ],
        [re.compile(r"^gpui-kit v1\."), re.compile(r"^gpui-fast v")],
        re.compile(r"^gpui v"),
    ),
]


def has_permissive_choice(expr: str) -> bool:
    """Recursive-descent SPDX evaluator: every AND term needs a non-copyleft OR choice."""
    tokens = re.findall(r"\(|\)|\bAND\b|\bOR\b|[^\s()]+", expr)
    pos = 0

    def parse_or() -> bool:
        nonlocal pos
        val = parse_and()
        while pos < len(tokens) and tokens[pos] == "OR":
            pos += 1
            rhs = parse_and()
            val = val or rhs
        return val

    def parse_and() -> bool:
        nonlocal pos
        val = parse_atom()
        while pos < len(tokens) and tokens[pos] == "AND":
            pos += 1
            rhs = parse_atom()
            val = val and rhs
        return val

    def parse_atom() -> bool:
        nonlocal pos
        if pos >= len(tokens):
            return False
        tok = tokens[pos]
        if tok == "(":
            pos += 1
            val = parse_or()
            if pos < len(tokens) and tokens[pos] == ")":
                pos += 1
            return val
        pos += 1
        while pos + 1 < len(tokens) and tokens[pos] == "WITH":
            pos += 2
        return COPYLEFT_TOKEN.search(tok) is None

    return parse_or()


def run_tree(args: list[str]) -> list[tuple[str, str]]:
    cmd = [
        "cargo",
        "tree",
        "--locked",
        "--target",
        "all",
        "--edges",
        "normal",
        "--prefix",
        "none",
        "--format",
        "{p} ||| {l}",
        *args,
    ]
    out = subprocess.check_output(cmd, text=True)
    rows: list[tuple[str, str]] = []
    for raw in out.splitlines():
        line = raw.strip()
        if not line:
            continue
        pkg, _, lic = line.partition("|||")
        rows.append((pkg.strip(), lic.removesuffix("(*)").strip()))
    return rows


def main() -> int:
    for name in sorted({cfg[1] for cfg in HEADLESS_CONFIGS}):
        root = Path("crates") / name / "src" / "lib.rs"
        if not re.search(r"^#!\[forbid\(unsafe_code\)\]$", root.read_text(encoding="utf-8"), re.M):
            print(f"FAIL {root}: missing #![forbid(unsafe_code)]", file=sys.stderr)
            return 1

    for cfg in HEADLESS_CONFIGS:
        rows = run_tree(cfg)
        for pkg, lic in rows:
            if FORBIDDEN_HEADLESS_CRATES.search(pkg):
                print(f"FAIL [{cfg}]: forbidden dependency: {pkg}", file=sys.stderr)
                return 1
            if cfg[1] == "jellyflow-mindmap" and pkg.split()[0] in {
                "merman-layout-shoal", "dugong", "manatee"
            }:
                print(f"FAIL [{cfg}]: optional backend: {pkg}", file=sys.stderr)
                return 1
            if not lic:
                print(f"FAIL [{cfg}]: missing SPDX license on {pkg}", file=sys.stderr)
                return 1
            if not has_permissive_choice(lic):
                print(f"FAIL [{cfg}]: copyleft-only license on {pkg}: {lic}", file=sys.stderr)
                return 1
        print(f"OK headless {cfg}")

    for cfg, required, forbidden in GPUI_ISOLATION_CONFIGS:
        rows = run_tree(cfg)
        pkgs = [pkg for pkg, _ in rows]
        for pkg in pkgs:
            if forbidden.search(pkg):
                print(f"FAIL [{cfg}]: forbidden GPUI dependency leaked: {pkg}", file=sys.stderr)
                return 1
        for req in required:
            if not any(req.search(pkg) for pkg in pkgs):
                print(
                    f"FAIL [{cfg}]: expected dependency matching /{req.pattern}/ not found",
                    file=sys.stderr,
                )
                return 1
        print(f"OK gpui-isolation {cfg}")

    return 0


if __name__ == "__main__":
    raise SystemExit(main())
