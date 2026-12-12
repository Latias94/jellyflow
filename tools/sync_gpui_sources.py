"""Synchronize the canonical GPUI canvas sources into the Kit crate."""

import argparse
from pathlib import Path


def rust_files_under(root: Path) -> set[Path]:
    return {
        path.relative_to(root)
        for path in root.rglob("*.rs")
        if path.is_file() and path.suffix == ".rs"
    }


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--check", action="store_true", help="report drift without writing files")
    args = parser.parse_args()

    crates = Path(__file__).resolve().parents[1] / "crates"
    source = crates / "jellyflow-gpui" / "src" / "shared"
    mirror = crates / "jellyflow-gpui-kit" / "src" / "shared"
    if not source.is_dir():
        parser.error(f"missing canonical source directory: {source}")

    canonical = rust_files_under(source)
    generated = rust_files_under(mirror)
    drift = False
    for relative in sorted(generated - canonical):
        if args.check:
            print(f"stale: {relative.as_posix()}")
            drift = True
        else:
            (mirror / relative).unlink()

    for relative in sorted(canonical):
        target = mirror / relative
        data = (source / relative).read_bytes()
        exists = relative in generated
        if exists and target.read_bytes() == data:
            continue
        if args.check:
            status = "changed" if exists else "missing"
            print(f"{status}: {relative.as_posix()}")
            drift = True
        else:
            target.parent.mkdir(parents=True, exist_ok=True)
            target.write_bytes(data)
    return int(drift)


if __name__ == "__main__":
    raise SystemExit(main())
