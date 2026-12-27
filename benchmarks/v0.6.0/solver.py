#!/usr/bin/env python3
# SPDX-License-Identifier: LGPL-2.0-or-later
"""Build isolated solver variants from this checkout and the 0.5.1 tag."""
from argparse import ArgumentParser
from pathlib import Path
import shutil
import subprocess
import sys
from tempfile import TemporaryDirectory

ROOT = Path(__file__).resolve().parents[2]
QUANTIZE = ROOT / 'src/quantize'
VARIANTS = ('current', 'cost', 'suffix', 'zero8', 'joint', 'solved')
REFINEMENT = ('current', 'linear', 'sparse', 'both')
FINAL = ('current', 'suffix', 'width', 'pair', 'both')
NEIGHBORS = ('current', 'scores', 'merged', 'both')
CONFIRM = ('current', 'polish', 'both')
COUNT1 = ('current', 'lanes', 'chunks', 'price', 'retry', 'both')


def variant(original, updated, name):
    """Combine the reservoir check and suffix loop independently."""
    if name in ('current', 'zero8'):
        return original
    if name in ('joint', 'solved'):
        return updated
    # The suffix loop needs the acceptance flag from attempt(). Keep the
    # original budget checks for the suffix-only variant.
    cost, pull = (updated, original) if name == 'cost' else (original, updated)
    body = cost[cost.index('    fn attempt('):cost.index('    fn pull(')]
    if name == 'suffix':
        body = body.replace('    ) {', '    ) -> bool {', 1)
        body = body.replace('return;', 'return false;')
        end = body.rindex('        }\n    }')
        body = body[:end] + '            return true;\n        }\n        false\n    }\n\n'
    else:
        body = body.replace('    ) -> bool {', '    ) {', 1)
        body = body.replace('return false;', 'return;')
        body = body.replace('            return true;\n', '').replace('        false\n', '')
    return (cost[:cost.index('    fn attempt(')] + body
            + pull[pull.index('    fn pull('):pull.index('    fn scales(')]
            + cost[cost.index('    fn scales('):])


def refinement(original, updated, name):
    """Keep the previous silence check while isolating the pair and trim loops."""
    split = '// Keep the already evaluated state'
    baseline = updated[:updated.index(split)] + original[original.index(split):]
    if name == 'current':
        return baseline
    if name == 'both':
        return updated
    # The trim helper and its call stay together. Swap just the pair loop.
    outer, inner = (baseline, updated) if name == 'linear' else (updated, baseline)
    start, end = '    fn pair_band<', '    // A band boundary'
    return (outer[:outer.index(start)] + inner[inner.index(start):inner.index(end)]
            + outer[outer.index(end):])


def section(base, source, start, end):
    """Replace a complete Rust section between two unique markers."""
    i, j = base.index(start), source.index(start)
    return base[:i] + source[j:source.index(end, j)] + base[base.index(end, i):]


def count1(original, updated, name):
    """Reconstruct the refinement baseline or activate individual changes."""
    files = original.copy()
    rdoq = updated['rdoq']
    if name not in ('lanes', 'both'):
        rdoq = section(rdoq, original['rdoq'], '    fn segment<', '    fn apply(')
    search = updated['search']
    if name not in ('price', 'both'):
        rdoq = section(rdoq, original['rdoq'], '    pub(super) fn refine_candidate(', '#[cfg(test)]')
        search = section(search, original['search'], 'pub(super) struct TrialFrame', 'impl TrialFrame')
        search = section(search, original['search'], '        Ok(TrialFrame {', '    pub(super) fn price_for')
    files.update(rdoq=rdoq, search=search)
    if name in ('chunks', 'both'):
        files['huffman'] = updated['huffman']
    if name in ('retry', 'both'):
        files['solve'] = updated['solve']
    return files


def final_quantization(original, updated, rdoq, name):
    """Select the incremental suffix, scalefactor table and pair shortcut independently."""
    if name not in ('suffix', 'polish', 'both'):
        # The previous pass already skipped duplicate suffixes but rebuilt
        # the edited lines in the same loop as 0.5.1.
        old = original[original.index('        for start in (last.saturating_sub'):
                       original.index('            self.attempt(i, &next')]
        begin = updated.index('        // Extend the same trial')
        end = updated.index('            // Each trial extends')
        updated = (updated[:begin] + old + updated[end:]).replace(
            '&affected[first..]', '&affected[..used]').replace('                first = affected.len();\n', '')
    if name not in ('width', 'polish', 'both'):
        updated = updated[:updated.index('// Index by the group')] + updated[updated.index('struct Polish'):]
        updated = section(updated, original, '    fn shorten(', '\n}\n')
    if name in ('pair', 'both'):
        # Reconstruct the discarded RDOQ experiment for comparison.
        pos = rdoq.index('            let threshold =', rdoq.index('    fn pair_band<'))
        rdoq = rdoq[:pos] + '''            // With normal rounding and no envelope or hole penalty,
            // neither direction can win without a shorter code.
            if NORMAL_WAVEFORM && (down >= 0) & (up >= 0) & (s.penalty == 0.) {
                continue;
            }
''' + rdoq[pos:]
    return updated, rdoq


def neighbors(original, polish, release, rdoq, name):
    """Isolate shared reconstruction and the trial magnitude reduction."""
    if name not in ('scores', 'both'):
        start = '                if new >= 1 << width ||'
        polish = section(polish, original, start, '                let dd = next.d - old.d;')
        # Restore the old silence branch inside the grouped zero check.
        rdoq = rdoq[:rdoq.index('    fn silent(')] + rdoq[rdoq.index('    pub fn from_band('):]
        silent = release[release.index('            // The unscaled zero'):
                         release.index('        let mut noise = 0f32;')]
        i = rdoq.index('            return Self::silent(')
        rdoq = rdoq[:i] + silent + rdoq[rdoq.index('        let mut noise = 0f32;', i):]
        if '#[cfg(test)]' in rdoq:
            i = rdoq.index('    #[test]\n    fn neighbor_scores_match_')
            rdoq = rdoq[:i] + rdoq[rdoq.index('    #[test]', i + 1):]
    if name in ('merged', 'both'):
        # Reconstruct the experimental reduction while filling the scratch buffer.
        polish = polish.replace('                touched = true;\n',
                                '                touched = true;\n                let mut max = 0;\n')
        polish = polish.replace('                    *m = x.unsigned_abs();\n',
                                '                    *m = x.unsigned_abs();\n                    max = max.max(*m);\n', 1)
        polish = polish.replace('let family = class(q);', 'let family = huffman::family(max);')
    return polish, rdoq


def run(args, temp):
    tree = temp / 'source'
    tree.mkdir()
    with subprocess.Popen(['git', 'archive', 'v0.5.1'], cwd=ROOT, stdout=subprocess.PIPE) as git:
        subprocess.run(['tar', '-x', '-C', tree], stdin=git.stdout, check=True)
        if git.wait():
            raise RuntimeError('Could not export v0.5.1')
    target = tree / 'src/quantize'
    original = (target / 'polish.rs').read_text()
    updated = (QUANTIZE / 'polish.rs').read_text()
    files = ('rdoq', 'search', 'solve', 'huffman')
    release = {k: (target / f'{k}.rs').read_text() for k in files}
    latest = {k: (QUANTIZE / f'{k}.rs').read_text() for k in files}
    neighbor_polish, neighbor_rdoq = updated, latest['rdoq']
    final_polish, final_rdoq = neighbors(original, updated, release['rdoq'], neighbor_rdoq, 'current')

    updated, latest['rdoq'] = final_quantization(original, final_polish, final_rdoq, 'current')
    rdoq = release['rdoq']
    previous = count1(release, latest, 'current')
    refined = previous['rdoq']
    zero8 = refinement(rdoq, refined, 'current')

    def build(name):
        subprocess.run(['cargo', 'build', '--locked', '--offline', '--release',
                        '--target-dir', temp / 'build', '--example', 'native'],
                       cwd=tree, check=True)
        shutil.copy(temp / 'build/release/examples/native', temp / name)

    build('v051')
    shutil.copyfile(QUANTIZE / 'band.rs', target / 'band.rs')
    command = [sys.executable, ROOT / 'benchmarks/v0.5.0/measure.py',
               args.pcm.resolve(), temp / 'v051', args.flame.resolve(), args.output.resolve(),
               '--baseline-name', 'v051', '--rounds', str(args.rounds)]
    for name in args.variants:
        sources = previous.copy()
        polish = updated
        if args.variants == NEIGHBORS:
            shutil.copyfile(QUANTIZE / 'parallel.rs', target / 'parallel.rs')
            sources = latest.copy()
            polish, sources['rdoq'] = neighbors(
                original, neighbor_polish, release['rdoq'], neighbor_rdoq, name)
        elif args.variants in (FINAL, CONFIRM):
            shutil.copyfile(QUANTIZE / 'parallel.rs', target / 'parallel.rs')
            sources = latest.copy()
            polish, sources['rdoq'] = final_quantization(original, final_polish, final_rdoq, name)
        elif args.variants == COUNT1:
            sources = count1(release, latest, name)
        elif args.variants == REFINEMENT:
            sources['rdoq'] = refinement(rdoq, refined, name)
        else:
            polish = variant(original, updated, name)
            sources['rdoq'] = zero8 if name in ('zero8', 'solved') else rdoq
        (target / 'polish.rs').write_text(polish)
        for key, code in sources.items():
            (target / f'{key}.rs').write_text(code)
        build(name)
        command.extend(['--variant', name, temp / name])
    subprocess.run(command, check=True)


if __name__ == '__main__':
    parser = ArgumentParser(description=__doc__)
    parser.add_argument('pcm', type=Path)
    parser.add_argument('flame', type=Path)
    parser.add_argument('output', type=Path)
    parser.add_argument('--rounds', type=int, default=6)
    parser.set_defaults(variants=VARIANTS)
    group = parser.add_mutually_exclusive_group()
    group.add_argument('--refinement', dest='variants', action='store_const', const=REFINEMENT,
                       help='Benchmark the RDOQ changes on top of the solver pass')
    group.add_argument('--count1', dest='variants', action='store_const', const=COUNT1,
                       help='Benchmark count1 and price changes after the refinement pass')
    group.add_argument('--final', dest='variants', action='store_const', const=FINAL,
                       help='Benchmark the final quantization changes after parallel scheduling')
    group.add_argument('--confirm', dest='variants', action='store_const', const=CONFIRM,
                       help='Compare the two polishing changes with all three changes')
    group.add_argument('--neighbors', dest='variants', action='store_const', const=NEIGHBORS,
                       help='Measure adjacent scalefactor scoring and magnitude reduction separately')
    with TemporaryDirectory() as folder:
        run(parser.parse_args(), Path(folder))
