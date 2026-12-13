"""Render scorecards from these results and the pinned December 12 peer extensions."""
from pathlib import Path
import runpy

HERE = Path(__file__).resolve().parent
BASE = HERE.parent / 'framework-baseline-2026-12-12'


def main():
    renderer = runpy.run_path(str(BASE / 'scorecard.py'))
    run = HERE / 'select'
    rows = renderer['build_rows'](run)
    # Route the shared renderer's output to this study. Leave its receipts alone.
    for folded, filename in [(False, 'scorecard.md'), (True, 'folded.md')]:
        renderer['render'](rows, folded, run, str(HERE) + '/')
        path = HERE / filename
        text = path.read_text(encoding='utf8').replace('December 12 scorecard', 'December 12-13 scorecard')
        for name in ('branches.json', 'r2.json', 'extra.json', 'developer-experience.md'):
            text = text.replace(f']({name})', f'](../{BASE.name}/{name})')
        path.write_text(text, encoding='utf8', newline='\n')


if __name__ == '__main__':
    main()
