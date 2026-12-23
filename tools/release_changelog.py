#!/usr/bin/env python3
"""Verify and extract versioned release notes from CHANGELOG.md."""

from __future__ import annotations

import argparse
import datetime
from pathlib import Path
import re
import sys

HEADING_RE = re.compile(r"^## \[([^\]]+)\](?: - (\d{4}-\d{2}-\d{2}))?\s*$")
REF_LINK_RE = re.compile(r"^\[([^\]]+)\]:\s*(\S+)\s*$")
MD_LINK_RE = re.compile(r"(?<!!)\[[^\]]+\]\(([^)\s]+)(?:\s+\"[^\"]*\")?\)")
PLACEHOLDER_RE = re.compile(r"\b(?:TODO|TBD|FIXME)\b", re.IGNORECASE)


def normalize_version(raw: str) -> str:
    version = raw.strip()
    if version.startswith("v"):
        version = version[1:]
    if not version:
        raise ValueError("Version string must not be empty.")
    return version


def strip_code_and_fences(text: str) -> str:
    out_lines: list[str] = []
    in_fence = False
    for line in text.splitlines():
        if line.strip().startswith("```"):
            in_fence = not in_fence
            continue
        if not in_fence:
            out_lines.append(re.sub(r"`[^`]*`", "", line))
    return "\n".join(out_lines)


def parse_changelog(
    changelog_path: Path, version: str, repo: str
) -> tuple[str, str | None, list[str]]:
    errors: list[str] = []
    if not changelog_path.is_file():
        return "", None, [f"Changelog file not found: {changelog_path}"]

    text = changelog_path.read_text(encoding="utf-8")
    lines = text.splitlines()

    headings: list[tuple[int, str, str | None]] = []
    ref_links: dict[str, str] = {}
    first_ref_line: int | None = None

    for idx, line in enumerate(lines):
        m = HEADING_RE.match(line)
        if m:
            headings.append((idx, m.group(1), m.group(2)))
            continue
        rm = REF_LINK_RE.match(line)
        if rm:
            if first_ref_line is None:
                first_ref_line = idx
            ref_links[rm.group(1)] = rm.group(2)

    matches = [i for i, (_, ver, _) in enumerate(headings) if ver == version]
    if not matches:
        errors.append(f"Missing heading `## [{version}] - YYYY-MM-DD` in {changelog_path}.")
        return "", None, errors
    if len(matches) > 1:
        errors.append(f"Duplicate headings found for version `{version}` in {changelog_path}.")
        return "", None, errors

    h_pos = matches[0]
    start_line, _, date_str = headings[h_pos]
    if not date_str:
        errors.append(
            f"Heading `## [{version}]` at line {start_line + 1} is missing an ISO date (`YYYY-MM-DD`)."
        )
    else:
        try:
            datetime.date.fromisoformat(date_str)
        except ValueError:
            errors.append(
                f"Heading `## [{version}] - {date_str}` has an invalid ISO date at line {start_line + 1}."
            )

    if h_pos + 1 < len(headings):
        end_line = headings[h_pos + 1][0]
        prev_version = headings[h_pos + 1][1]
    else:
        end_line = first_ref_line if first_ref_line is not None else len(lines)
        prev_version = None

    body_lines = lines[start_line + 1 : end_line]
    # Trim leading blank lines and trailing blank lines / horizontal rules.
    while body_lines and not body_lines[0].strip():
        body_lines.pop(0)
    while body_lines and (not body_lines[-1].strip() or body_lines[-1].strip() == "---"):
        body_lines.pop()

    body = "\n".join(body_lines).strip()
    if not body:
        errors.append(f"Release section `## [{version}]` has an empty body.")
    else:
        has_content = any(
            line.lstrip().startswith(("- ", "* ", "### ")) for line in body_lines
        )
        if not has_content:
            errors.append(
                f"Release section `## [{version}]` must contain at least one subsection (`### `) or bullet item."
            )

    prose = strip_code_and_fences(body)
    if PLACEHOLDER_RE.search(prose):
        errors.append(
            f"Release section `## [{version}]` contains an unresolved TODO/TBD/FIXME placeholder."
        )

    base_dir = changelog_path.resolve().parent
    for link_match in MD_LINK_RE.finditer(prose):
        target = link_match.group(1)
        if target.startswith(("http://", "https://", "mailto:", "#")):
            continue
        rel_path = target.split("#", 1)[0].split("?", 1)[0]
        if not rel_path:
            continue
        resolved = (base_dir / rel_path).resolve()
        if not resolved.exists():
            errors.append(
                f"Broken relative link `{target}` in `## [{version}]` section."
            )

    compare_url = ref_links.get(version)
    if prev_version and prev_version.lower() != "unreleased":
        expected = f"https://github.com/{repo}/compare/v{prev_version}...v{version}"
        if compare_url is None:
            errors.append(
                f"Missing compare reference link `[{version}]: {expected}` at the bottom of {changelog_path}."
            )
        elif compare_url != expected:
            errors.append(
                f"Compare link mismatch for `{version}`: expected `{expected}`, found `{compare_url}`."
            )
    elif compare_url is None:
        expected = f"https://github.com/{repo}/releases/tag/v{version}"
        errors.append(
            f"Missing release tag reference link `[{version}]: {expected}` at the bottom of {changelog_path}."
        )

    return body, compare_url, errors


def build_release_notes(body: str, compare_url: str | None) -> str:
    notes = body.strip()
    if compare_url and compare_url not in notes:
        notes = f"{notes}\n\n**Full Changelog**: {compare_url}"
    return notes + "\n"


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(
        description="Verify and extract versioned release notes from CHANGELOG.md."
    )
    mode = parser.add_mutually_exclusive_group(required=True)
    mode.add_argument(
        "--verify",
        action="store_true",
        help="Validate that the target version has a complete changelog section and compare link.",
    )
    mode.add_argument(
        "--extract",
        action="store_true",
        help="Validate and extract the target version's release notes for GitHub Releases.",
    )
    parser.add_argument(
        "--version",
        required=True,
        help="Target release version (e.g. 0.18.0 or v0.18.0).",
    )
    parser.add_argument(
        "--changelog",
        default="CHANGELOG.md",
        help="Path to CHANGELOG.md (default: CHANGELOG.md).",
    )
    parser.add_argument(
        "--repo",
        default="Latias94/jellyflow",
        help="GitHub owner/repo used to validate compare links (default: Latias94/jellyflow).",
    )
    parser.add_argument(
        "--output",
        help="Optional output path when running with --extract (defaults to stdout).",
    )
    args = parser.parse_args(argv)

    try:
        version = normalize_version(args.version)
    except ValueError as exc:
        print(f"ERROR: {exc}", file=sys.stderr)
        return 1

    changelog_path = Path(args.changelog)
    body, compare_url, errors = parse_changelog(changelog_path, version, args.repo)
    if errors:
        for err in errors:
            print(f"ERROR: {err}", file=sys.stderr)
        return 1

    if args.verify:
        print(f"OK: verified CHANGELOG.md section for v{version} ({len(body.splitlines())} lines)")
        return 0

    notes = build_release_notes(body, compare_url)
    if args.output:
        out_path = Path(args.output)
        out_path.parent.mkdir(parents=True, exist_ok=True)
        out_path.write_text(notes, encoding="utf-8", newline="\n")
        print(f"OK: wrote release notes for v{version} to {out_path}")
    else:
        sys.stdout.write(notes)
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
