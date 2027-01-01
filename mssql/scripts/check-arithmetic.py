"""RCA-ENF-5. Scan rustfmt-formatted production sources on every target."""

import re
import sys
from pathlib import Path

FORBIDDEN = re.compile(r"\b(?:saturating|wrapping|overflowing)_\w+\b")
TEST = re.compile(r"^( *)#\[cfg\(\s*(?:all\(\s*)?test\s*[,)]", re.MULTILINE)
# A test item without a body, such as `mod tests;` or `pub(crate) use ...;`.
ONE_LINE = re.compile(r"(?:pub(?:\([a-z]+\))? )?(?:mod|use) .*;\s*$")


def violations(source):
    # As in check-coverage.sh, the closing brace of a rustfmt item is
    # aligned with its attributes. Resume scanning after each test item.
    tests = {m.start(): m[1] for m in TEST.finditer(source)}
    offset = 0
    indent = None
    for number, line in enumerate(source.splitlines(keepends=True), 1):
        if indent is None:
            indent = tests.get(offset)
        offset += len(line)
        if indent is not None:
            # `};` closes a `use` group that rustfmt wrapped.
            if line.rstrip() in (indent + "}", indent + "};") or (
                line.startswith(indent) and ONE_LINE.match(line, len(indent))
            ):
                indent = None
            continue
        if match := FORBIDDEN.search(line.partition("//")[0]):
            yield number, match[0]
    if indent is not None:
        raise ValueError("unclosed test item")


def main():
    root = Path(__file__).resolve().parents[1]
    paths = [Path(name) for name in sys.argv[1:]]
    if not paths:
        paths = sorted((root / "src").rglob("*.rs"))
        paths.extend(sorted((root / "runtimes-macro/src").rglob("*.rs")))
        # Packet IDs wrap deliberately in the cargo-fuzz harness only.
        paths.remove(root / "src/fuzz.rs")
    failed = False
    for path in paths:
        for number, method in violations(path.read_text()):
            print(f"{path}:{number}: RCA-ENF-5 forbids {method}", file=sys.stderr)
            failed = True
    return int(failed)


if __name__ == "__main__":
    sys.exit(main())
