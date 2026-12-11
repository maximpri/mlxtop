#!/usr/bin/env python3
# SPDX-License-Identifier: MIT
"""Check a CHANGELOG.md section against the release-notes policy.

The policy is in CONTRIBUTING.md, "Writing release notes". This checks the
parts of it that can be measured: a summary first, short sentences, no
semicolons, small items, a length limit, and no headings for work a user
never sees. It cannot tell whether the notes are clear; a person still reads
them before a release.

  python3 scripts/check_release_notes.py            # the newest section
  python3 scripts/check_release_notes.py 3.7.1      # that version's section
"""
import re
import sys
from pathlib import Path

CHANGELOG = Path(__file__).resolve().parent.parent / "CHANGELOG.md"

SUMMARY_WORDS = 60
SENTENCE_WORDS = 30
ITEM_WORDS = 70
# A title and up to four sentences.
ITEM_SENTENCES = 5
# A patch release or a candidate fits one screen; a larger release two.
SECTION_WORDS = {"small": 450, "large": 800}
# Work a user never sees has no heading of its own.
INTERNAL_HEADINGS = {"tests", "testing", "internal", "internals", "refactoring", "ci"}

HEADING = re.compile(r"^## (\d+\.\d+\.\d+(?:-rc\.\d+)?) ")


def section(text, version=None):
    """The version's heading line and body; the newest section without one."""
    lines = text.splitlines()
    start = None
    for index, line in enumerate(lines):
        match = HEADING.match(line)
        if match and (version is None or match.group(1) == version):
            start = index
            found = match.group(1)
            break
    if start is None:
        raise ValueError(f"no section for {version or 'any version'}")
    end = next(
        (i for i in range(start + 1, len(lines)) if lines[i].startswith("## ")),
        len(lines),
    )
    return found, lines[start + 1 : end]


def words(text):
    """The words of a piece of prose: a code span is one word, marks none."""
    text = re.sub(r"`[^`]*`", " code ", text)
    text = re.sub(r"\[([^\]]*)\]\([^)]*\)", r"\1", text)
    return [word for word in re.split(r"\s+", text) if re.search(r"\w", word)]


def sentences(text):
    plain = re.sub(r"`[^`]*`", "`code`", text)
    plain = re.sub(r"\*\*", "", plain)
    return [s for s in re.split(r"(?<=[.!?])\s+(?=\S)", plain.strip()) if s]


def items(body):
    """The section's headings and its items: paragraphs and list entries."""
    headings, found, current, fenced = [], [], [], False

    def close():
        if current:
            found.append(" ".join(current))
            current.clear()

    for line in body:
        if line.strip().startswith(("```", "~~~")):
            fenced = not fenced
            close()
            continue
        if fenced:
            continue
        if line.startswith("#"):
            close()
            headings.append(line.lstrip("#").strip())
        elif not line.strip():
            close()
        elif re.match(r"\s*([-*]|\d+\.) ", line):
            close()
            current.append(re.sub(r"^\s*([-*]|\d+\.) ", "", line))
        else:
            current.append(line.strip())
    close()
    return headings, found


def problems(version, body):
    headings, found = items(body)
    out = []
    first = next((line for line in body if line.strip()), "")
    if not found or first.startswith(("#", "-", "*")):
        out.append("starts without a summary: open with two or three plain sentences")
    elif len(words(found[0])) > SUMMARY_WORDS:
        out.append(f"summary has {len(words(found[0]))} words; keep it to {SUMMARY_WORDS}")
    for heading in headings:
        if heading.lower() in INTERNAL_HEADINGS:
            out.append(f'heading "{heading}": leave out work a user never sees')
    for item in found:
        lead = " ".join(item.split()[:6])
        if ";" in re.sub(r"`[^`]*`", "", item):
            out.append(f'"{lead}…" has a semicolon: make it two sentences')
        count = len(words(item))
        if count > ITEM_WORDS:
            out.append(f'"{lead}…" has {count} words; an item has at most {ITEM_WORDS}')
        parts = sentences(item)
        if len(parts) > ITEM_SENTENCES:
            out.append(f'"{lead}…" has {len(parts)} sentences; at most {ITEM_SENTENCES}')
        for sentence in parts:
            count = len(words(sentence))
            if count > SENTENCE_WORDS:
                start = " ".join(sentence.split()[:6])
                out.append(f'sentence "{start}…" has {count} words; at most {SENTENCE_WORDS}')
    small = "-rc." in version or not version.endswith(".0")
    limit = SECTION_WORDS["small" if small else "large"]
    total = sum(len(words(item)) for item in found)
    if total > limit:
        out.append(f"{total} words; a {'patch release or candidate' if small else 'release'} has at most {limit}")
    return out


def main(argv):
    version, body = section(CHANGELOG.read_text(), argv[1] if len(argv) > 1 else None)
    found = problems(version, body)
    for problem in found:
        print(f"{version}: {problem}")
    if not found:
        print(f"{version}: release notes follow the policy")
    return 1 if found else 0


if __name__ == "__main__":
    sys.exit(main(sys.argv))
