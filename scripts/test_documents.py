"""The links between the documents, and the words of the screen the guides name."""
import re
import subprocess
from pathlib import Path
from urllib.parse import unquote, urlsplit

import pytest

ROOT = Path(__file__).resolve().parents[1]
DOCUMENTS = sorted([*ROOT.glob('*.md'), *(ROOT / 'docs').rglob('*.md')])

# Bold words that are no message of their own: the ones of another program, and
# the names the window makes of what a card plays and records.
ELSEWHERE = {
    'Equalizer APO (ParametricEQ)',
    'Sound and microphone', 'Headphones and microphone',
    'Som e microfone', 'Fone e microfone',
}


def prose(path):
    return re.sub(r'^```.*?^```', '', path.read_text(encoding='utf-8'), flags=re.DOTALL | re.MULTILINE)


def anchors(path):
    """The anchors GitHub gives the headings of `path`."""
    headings = re.findall(r'^#+ (.*)$', prose(path), flags=re.MULTILINE)
    return {re.sub(r'[^\w\- ]', '', heading.strip().lower()).replace(' ', '-') for heading in headings}


def test_document_links_resolve():
    missing = []
    for path in DOCUMENTS:
        for target in re.findall(r'!?\[[^\]]*\]\(([^)]+)\)', prose(path)):
            parsed = urlsplit(target)
            if parsed.scheme:
                continue
            linked = (path.parent / unquote(parsed.path)) if parsed.path else path
            if not linked.exists() or (
                    parsed.fragment and linked.suffix == '.md'
                    and unquote(parsed.fragment) not in anchors(linked)):
                missing.append(f'{path.relative_to(ROOT)}: {target}')
    assert not missing


def screen_words(language):
    """A pattern for each message of the window and the applet in `language`, None for the source."""
    field = r'msgid(?:_plural)?' if language is None else r'msgstr(?:\[\d\])?'
    patterns = []
    for template in ('crates/gtk-app/po/bigsound.pot', 'microphone/po/biglinux-microphone.pot'):
        catalog = ROOT / template if language is None else ROOT / Path(template).with_name(f'{language}.po')
        text = subprocess.run(['msgcat', '--no-wrap', catalog],
                              capture_output=True, encoding='utf-8', check=True).stdout
        for message in re.findall(rf'^{field} "(.+)"$', text, flags=re.MULTILINE):
            # A name fills "{name}" or "%1" on the screen, and a guide may
            # give the words before it, or before a "·", alone.
            words = re.split(r'\{\w+\}|%\d', message.replace('\\"', '"'))
            if len(words) == 1 or any(re.search(r'\w{4}', word) for word in words):
                patterns.append('.+'.join(map(re.escape, words)))
            before = words[0].split(' · ')[0].rstrip(' :·')
            if before and before != message:
                patterns.append(re.escape(before) + ':?')
    return re.compile('|'.join(patterns))


@pytest.mark.parametrize('folder, language', [('en', None), ('pt-BR', 'pt_BR')])
def test_guides_name_the_screen(folder, language):
    words = screen_words(language)
    unknown = []
    for path in sorted((ROOT / 'docs/user' / folder).glob('*.md')):
        for label in re.findall(r'\*\*(.+?)\*\*', prose(path), flags=re.DOTALL):
            label = ' '.join(label.split()).removesuffix(' …')
            if label not in ELSEWHERE and not words.fullmatch(label):
                unknown.append(f'{path.name}: {label}')
    assert not unknown
