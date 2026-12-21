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
PERMISSIVE_LICENSES = {
    "0BSD", "Apache-2.0", "BSD-2-Clause", "BSD-3-Clause", "BSL-1.0",
    "CC0-1.0", "CDLA-Permissive-2.0", "ISC", "MIT", "Unicode-3.0",
    "Unlicense", "Zlib",
}

HEADLESS_CONFIGS: list[list[str]] = [
    ["-p", "jellyflow"],
    ["-p", "jellyflow", "--no-default-features"],
    ["-p", "jellyflow-layout"],
    ["-p", "jellyflow-layout", "--no-default-features"],
    ["-p", "jellyflow-mindmap"],
    ["-p", "jellyflow-mindmap", "--features", "shoal"],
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
    """Recursive-descent SPDX evaluator: each AND term needs an allowed choice."""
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

    def identifier() -> str:
        nonlocal pos
        if pos == len(tokens) or tokens[pos] in {"AND", "OR", "WITH"}:
            raise ValueError
        token = tokens[pos]
        if not re.fullmatch(r"[A-Za-z0-9][A-Za-z0-9.-]*", token):
            raise ValueError
        pos += 1
        return token

    def parse_atom() -> bool:
        nonlocal pos
        if pos < len(tokens) and tokens[pos] == "(":
            pos += 1
            val = parse_or()
            if pos == len(tokens) or tokens[pos] != ")":
                raise ValueError
            pos += 1
            return val
        license_id = identifier()
        if pos < len(tokens) and tokens[pos] == "WITH":
            pos += 1
            identifier()
            # No license/exception pairs are on the allowlist.
            return False
        return license_id in PERMISSIVE_LICENSES

    try:
        return parse_or() and pos == len(tokens)
    except (ValueError, RecursionError):
        return False


def forbids_unsafe_code(source: str) -> bool:
    """Match crate attributes outside comments, literals and nested modules."""
    # Mask strings before scanning further so comment markers in docs are inert.
    token = re.compile(r'//[^\n]*|/\*|r(?P<hash>#+)".*?"(?P=hash)|"(?:\\.|[^"\\])*"', re.S)
    block = re.compile(r"/\*|\*/")
    parts = []
    pos = 0
    while match := token.search(source, pos):
        parts.append(source[pos:match.start()])
        pos = match.end()
        if match[0] == "/*":
            depth = 1
            while depth:
                marker = block.search(source, pos)
                if not marker:
                    return False
                depth += 1 if marker[0] == "/*" else -1
                pos = marker.end()
        parts.append(" " if match[0].startswith("/") else '""')
    parts.append(source[pos:])
    code = "".join(parts)
    pos = 0
    for attr in re.finditer(r"#\s*!\s*\[([^\]]*)\]", code):
        if code[pos:attr.start()].strip():
            break
        if re.fullmatch(r"\s*forbid\s*\(\s*unsafe_code\s*,?\s*\)\s*", attr[1]):
            return True
        pos = attr.end()
    return False


ANSI_ESCAPE_RE = re.compile(r"\x1b\[[0-9;]*[A-Za-z]")

def run_tree(args: list[str]) -> list[tuple[str, str]]:
    cmd = [
        "cargo",
        "tree",
        "--color",
        "never",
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
        line = ANSI_ESCAPE_RE.sub("", raw).strip()
        if not line:
            continue
        pkg, _, lic = line.partition("|||")
        rows.append((pkg.strip(), lic.removesuffix("(*)").strip()))
    return rows


def main() -> int:
    for name in sorted({cfg[1] for cfg in HEADLESS_CONFIGS}):
        root = Path("crates") / name / "src" / "lib.rs"
        if not forbids_unsafe_code(root.read_text(encoding="utf-8-sig")):
            print(f"FAIL {root}: missing #![forbid(unsafe_code)]", file=sys.stderr)
            return 1

    for cfg in HEADLESS_CONFIGS:
        rows = run_tree(cfg)
        for pkg, lic in rows:
            if FORBIDDEN_HEADLESS_CRATES.search(pkg):
                print(f"FAIL [{cfg}]: forbidden dependency: {pkg}", file=sys.stderr)
                return 1
            if cfg[1] == "jellyflow-mindmap" and "shoal" not in cfg and pkg.split()[0] in {
                "merman-layout-shoal", "dugong", "manatee"
            }:
                print(f"FAIL [{cfg}]: optional backend: {pkg}", file=sys.stderr)
                return 1
            if not lic:
                print(f"FAIL [{cfg}]: missing SPDX license on {pkg}", file=sys.stderr)
                return 1
            if not has_permissive_choice(lic):
                print(f"FAIL [{cfg}]: invalid or unapproved SPDX license on {pkg}: {lic}", file=sys.stderr)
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
