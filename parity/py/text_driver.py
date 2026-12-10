# rust-exception: existing 파이썬 str·unicodedata의 실제 동작을 뽑아 Rust pytext와 견주는 동등성 틀의 파이썬 쪽 끝이다.
"""동등성 틀의 파이썬 쪽: 글 다루기(str·unicodedata).

sweep <나갈 jsonl>
    서러게이트를 뺀 모든 코드 포인트에서, 하나라도 기본과 다른 글자만 한 줄씩 적는다:
    [코드, casefold, upper, isspace, 10진 값 또는 null, NFC, NFKC]
eval <들어올 jsonl> <나갈 jsonl>
    들어온 줄(JSON 글 하나)마다 [NFC, NFKC, casefold, upper, strip, ' '.join(split), ''.join(split)]를 적는다.

표준 출력에는 요약 JSON 한 줄만 쓴다.
"""
import json
import sys
import unicodedata

import _deadline


def dumps(value):
    return json.dumps(value, ensure_ascii=False, separators=(',', ':'))


def sweep(target):
    count = 0
    with open(target, 'w', encoding='utf-8', newline='\n') as out:
        for code in range(0x110000):
            if 0xD800 <= code <= 0xDFFF:
                continue
            char = chr(code)
            row = [code, char.casefold(), char.upper(), char.isspace(), unicodedata.decimal(char, None),
                   unicodedata.normalize('NFC', char), unicodedata.normalize('NFKC', char)]
            if row[1:] != [char, char, False, None, char, char]:
                out.write(dumps(row) + '\n')
                count += 1
    print(dumps({'lines': count, 'unicode': unicodedata.unidata_version, 'python': sys.version.split()[0]}))
    return 0


def evaluate(source, target):
    count = 0
    with open(source, encoding='utf-8') as lines, open(target, 'w', encoding='utf-8', newline='\n') as out:
        for line in lines:
            text = json.loads(line)
            pieces = text.split()
            out.write(dumps([unicodedata.normalize('NFC', text), unicodedata.normalize('NFKC', text), text.casefold(),
                             text.upper(), text.strip(), ' '.join(pieces), ''.join(pieces)]) + '\n')
            count += 1
    print(dumps({'evaluated': count}))
    return 0


def main(argv):
    _deadline.arm()
    if len(argv) == 3 and argv[1] == 'sweep':
        return sweep(argv[2])
    if len(argv) == 4 and argv[1] == 'eval':
        return evaluate(argv[2], argv[3])
    print('쓰는 법: text_driver.py sweep <나갈 jsonl> | eval <들어올 jsonl> <나갈 jsonl>', file=sys.stderr)
    return 2


if __name__ == '__main__':
    sys.exit(main(sys.argv))
