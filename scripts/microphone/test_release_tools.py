"""The catalog checker's parser and list of languages, and the links between the documents."""
import importlib.util
import re
from pathlib import Path
from urllib.parse import unquote, urlsplit

import pytest

TOOLS = Path(__file__).resolve().parent
REPOSITORY = TOOLS.parents[1]


def load_tool(name):
    spec = importlib.util.spec_from_file_location(name, TOOLS / (name + '.py'))
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


def test_po_parser_context_plural_and_obsolete(tmp_path):
    tool = load_tool('validate-translations')
    path = tmp_path/'test.po'
    path.write_text('msgctxt "action"\nmsgid "Open"\nmsgstr "Abrir"\n\n'
                    'msgctxt "state"\nmsgid "Open"\nmsgstr "Aberto"\n\n'
                    'msgid "one"\nmsgid_plural "many"\nmsgstr[0] "um"\nmsgstr[1] "muitos"\n\n'
                    '#~ msgid "gone"\n#~ msgstr "antigo"\n')
    entries = tool.read_po(path)
    assert len(entries) == 3
    assert entries['action','Open']['msgstr'] == 'Abrir'
    assert entries['state','Open']['msgstr'] == 'Aberto'
    assert entries['','one']['msgstr[1]'] == 'muitos'
    path.write_text('msgid "same"\nmsgstr "x"\n\nmsgid "same"\nmsgstr "y"\n')
    with pytest.raises(ValueError, match='duplicate message'):
        tool.read_po(path)


@pytest.mark.parametrize('linguas', ['', 'pt_BR pt_BR', '../pt_BR', 'pt_BR;false'])
def test_allowlist_rejects_empty_duplicate_and_paths(tmp_path, linguas):
    tool = load_tool('validate-translations')
    (tmp_path/'po').mkdir()
    (tmp_path/'po/LINGUAS').write_text(linguas)
    with pytest.raises(ValueError):
        tool.release_languages(tmp_path)


def test_allowlist_skips_comments(tmp_path):
    tool = load_tool('validate-translations')
    (tmp_path/'po').mkdir()
    (tmp_path/'po/LINGUAS').write_text('# Approved\npt_BR # reviewed\n')
    assert tool.release_languages(tmp_path) == ['pt_BR']


def test_documentation_links_resolve():
    missing = []
    paths = [*REPOSITORY.glob('*.md'), *(REPOSITORY/'docs').rglob('*.md')]
    for path in paths:
        text = re.sub(r'```.*?```', '', path.read_text(), flags=re.S)
        for target in re.findall(r'!?\[[^\]]*\]\(([^)]+)\)', text):
            parsed = urlsplit(target)
            if parsed.scheme or not parsed.path:
                continue
            resolved = path.parent/unquote(parsed.path)
            if not resolved.exists():
                missing.append((str(path.relative_to(REPOSITORY)), target))
    assert not missing

