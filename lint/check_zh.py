"""Check Simplified Chinese GUI labels. Run with python -X utf8 lint/check_zh.py.

This source scan complements the Rust translation_gaps report for registered commands,
menus and properties. Dynamic values, host messages and backend diagnostics need review.
"""
import json
import re
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
FRONTENDS = ('crates/ui-egui/src', 'apps/cadcraft/src', 'apps/cadcraft-web/src')
LITERAL = r'("(?:[^"\\]|\\.)*")'
MARKED = re.compile(r'(?:\b(?:tl|tf)!|i18n::t)\(\s*' + LITERAL)
RAW = re.compile(
    r'(?:\.(?:label|button|heading|on_hover_text|on_disabled_hover_text|hint_text|accessible_name|weak|strong|set_status|selected_text|hyperlink|small_button|menu_button)\('
    r'|(?:Button|RichText|Window|Label)::new\('
    r'|\.(?:checkbox|selectable_label|radio|colored_label)\([^,\n]+,'
    r'|\.(?:radio_value|selectable_value)\([^,\n]+,[^,\n]+,)\s*' + LITERAL
)


def main():
    keys = {line.split('\t')[1] for path in (ROOT / FRONTENDS[0] / 'i18n').glob('zh*.tsv')
            for line in path.read_text(encoding='utf-8').splitlines() if line.startswith('\t')}
    files = sorted(f for root in FRONTENDS for f in (ROOT / root).rglob('*.rs')
                   if 'tests' not in f.parts and not f.stem.endswith('tests'))
    count = 0
    for path in files:
        source = path.read_text(encoding='utf-8').split('#[cfg(test)]\nmod tests')[0]
        for pattern, reason in [(MARKED, 'missing translation'), (RAW, 'literal in widget')]:
            for match in pattern.finditer(source):
                try:
                    text = json.loads(match[1])
                except json.JSONDecodeError:
                    continue  # Not a JSON-compatible Rust string literal.
                if not re.search('[a-zA-Z]{2}', text) or (pattern is MARKED and text in keys):
                    continue
                line = source.count('\n', 0, match.start()) + 1
                print(f'{path.relative_to(ROOT)}:{line} {reason}: {text!r}')
                count += 1
    print(f'{len(files)} GUI source files, {count} candidates')
    return int(count != 0)


if __name__ == '__main__':
    raise SystemExit(main())
