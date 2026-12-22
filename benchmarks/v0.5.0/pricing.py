#!/usr/bin/env python3
# SPDX-License-Identifier: LGPL-2.0-or-later
"""Prepare isolated native benchmark builds in the trees from README.md."""
from argparse import ArgumentParser
from pathlib import Path
import subprocess

ROOT = Path(__file__).resolve().parents[2]
SRC = Path("src/quantize")


def earlier(name):
    return subprocess.check_output(["git", "show", f"aa55c00:{SRC / name}"],
                                   cwd=ROOT, text=True)


def replace_once(source, old, new):
    if source.count(old) != 1:
        raise ValueError(f"Unexpected benchmark source near {old!r}")
    return source.replace(old, new)


def scoring(source):
    start = source.index("    fn measure_batch_inner")
    return source[start:source.index("    fn exponent", start)]


def prepare(folder, build):
    if folder.resolve() == ROOT:
        raise ValueError("Use a separate benchmark tree")
    target = folder / SRC
    current = ROOT / SRC
    if build == "regions":
        # Keep the region search with the original candidate pair counter.
        original = earlier("huffman.rs")
        source = (current / "huffman.rs").read_text()
        marker = "struct RegionCosts {"
        prefix = original[:original.index(marker)]
        (target / "huffman.rs").write_text(prefix + source[source.index(marker):])
        return
    band = (current / "band.rs").read_text()
    search = (current / "search.rs").read_text()
    # The pricing experiments predate reuse of the ninth upward price.
    rate = replace_once(earlier("rate.rs"), "zero.penalty", "zero.effective_bits")
    rate = replace_once(rate, "b + c.penalty", "c.effective_bits")

    if build in ("batch", "levels", "cap"):
        # Restore the separate penalty field while keeping the four scoring loops.
        batch = replace_once(scoring(band), "c.effective_bits;", "c.penalty;")
        batch = replace_once(batch, "let penalty = if PENALTY", "c.penalty = if PENALTY")
        batch = replace_once(batch, "            c.effective_bits = f32::from(c.bits) + penalty;\n", "")
        band = earlier("band.rs")
        band = replace_once(band, scoring(band), batch)
        rate = earlier("rate.rs")
        search = replace_once(search, "c.effective_bits", "c.bits as f32 + c.penalty")
        if build == "batch":
            search = earlier("search.rs")

    if build in ("cap", "pair"):
        band = replace_once(band, "if self.metric.penalty == 0.0 {",
                            "if self.metric.penalty == 0.0 || lambda <= self.cap {")
        if build == "cap":
            band = replace_once(band, "return lambda.mul_add(c.bits as f32,",
                                "return lambda.mul_add(c.bits as f32 + c.penalty,")
        band = replace_once(band, "let lp = lambda.min(self.cap);", "let lp = self.cap;")

    for name, source in [("band", band), ("search", search), ("rate", rate)]:
        (target / f"{name}.rs").write_text(source)


if __name__ == "__main__":
    parser = ArgumentParser(description=__doc__)
    parser.add_argument("folder", type=Path)
    parser.add_argument("build", choices=["batch", "regions", "levels", "rate", "cap", "pair"])
    args = parser.parse_args()
    prepare(args.folder, args.build)
