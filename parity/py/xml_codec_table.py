# rust-exception: existing 파이썬 3.13 Expat이 받는 단일 바이트 문자표를 고정하는 생성기
"""Python 3.13 기본 코덱의 XML 바이트 매핑. 재생 시 Python은 필요하지 않다."""
import codecs
import encodings
import encodings.aliases
import pkgutil
import sys
from pathlib import Path
from xml.parsers import expat


def table():
    names = set(encodings.aliases.aliases) | set(encodings.aliases.aliases.values())
    names.update(m.name for m in pkgutil.iter_modules(encodings.__path__))
    groups = {}
    for name in sorted(names):
        try:
            parser = expat.ParserCreate()
            header = f'<?xml version="1.0" encoding="{name}"?><x>'.encode('ascii')
            parser.Parse(header + b'X</x>', True)
            decoded = codecs.decode(bytes(range(256)), name, 'replace')
            if not isinstance(decoded, str) or len(decoded) != 256:
                continue
            # Expat의 비내장 코덱 콜백은 U+FFFD로 변환된 바이트를 불법으로 표시한다.
            chars = ''.join(f'{ord(c):04x}' for c in decoded)
            if len(chars) != 1024:
                raise RuntimeError(name)
            groups.setdefault(chars, set()).add(name)
        except (LookupError, ValueError, TypeError, UnicodeError, expat.ExpatError, AssertionError):
            continue
    return ''.join(','.join(sorted(names)) + '\t' + chars + '\n'
                   for chars, names in sorted(groups.items(), key=lambda pair: min(pair[1])))


if __name__ == '__main__':
    Path(sys.argv[1]).write_text(table(), encoding='ascii', newline='\n')
