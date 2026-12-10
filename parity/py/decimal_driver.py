# rust-exception: existing 파이썬 decimal의 실제 동작을 뽑아 Rust pydecimal과 견주는 동등성 틀의 파이썬 쪽 끝이다.
"""동등성 틀의 파이썬 쪽: 정확한 10진수(decimal).

eval <패키지 폴더> <들어올 jsonl> <나갈 jsonl>
    들어온 줄 {"id", "op", "exact", "a", "b"?, "n"?, "mode"?}마다 결과를 적는다.
    문맥은 참조 코드 estimate_sheet._context(exact=...)를 그대로 쓴다(정밀도 60).
    수는 [부호, "숫자들", 지수], 신호는 {"signal": 이름}, 읽기 실패는 "invalid", NaN·무한대는 "special".

표준 출력에는 요약 JSON 한 줄만 쓴다.
"""
import decimal
import json
import sys

import _deadline

MODES = {'DOWN': decimal.ROUND_DOWN, 'HALF_UP': decimal.ROUND_HALF_UP, 'HALF_EVEN': decimal.ROUND_HALF_EVEN,
         'FLOOR': decimal.ROUND_FLOOR}


def dumps(value):
    return json.dumps(value, ensure_ascii=False, separators=(',', ':'))


def triple(value):
    sign, digits, exponent = value.as_tuple()
    return [sign, ''.join(str(d) for d in digits), exponent]


def read(text):
    """Decimal(text). 읽을 수 없으면 'invalid', 유한하지 않으면 'special'."""
    try:
        value = decimal.Decimal(text)
    except decimal.InvalidOperation:
        return 'invalid'
    return value if value.is_finite() else 'special'


def compute(module, case):
    a = read(case['a'])
    if case['op'] == 'parse' or isinstance(a, str):
        return a if isinstance(a, str) else triple(a)
    if case['op'] == 'format':
        if abs(a.as_tuple().exponent) > 100_000:
            raise ValueError('format exponent outside parity input limit')
        return format(a, 'f')
    b = read(case['b']) if 'b' in case else None
    if isinstance(b, str):
        return b
    if case['op'] == 'cmp':
        return (a > b) - (a < b)
    try:
        with decimal.localcontext(module._context(exact=case['exact'])):
            if case['op'] == 'add':
                result = a + b
            elif case['op'] == 'sub':
                result = a - b
            elif case['op'] == 'mul':
                result = a * b
            elif case['op'] == 'scaleb':
                result = a.scaleb(case['n'])
            elif case['op'] == 'quantize':
                result = a.quantize(decimal.Decimal((0, (1,), case['n'])), rounding=MODES[case['mode']])
            else:
                raise ValueError('unknown op ' + case['op'])
    except decimal.DecimalException as error:
        return {'signal': type(error).__name__}
    return triple(result)


def evaluate(package, source, target):
    sys.path.insert(0, package)
    import estimate_sheet as module
    count = 0
    with decimal.localcontext(decimal.Context(traps=[decimal.InvalidOperation])):
        with open(source, encoding='utf-8') as lines, open(target, 'w', encoding='utf-8', newline='\n') as out:
            for line in lines:
                case = json.loads(line)
                out.write('{"id":%d,"out":%s}\n' % (case['id'], dumps(compute(module, case))))
                count += 1
    print(dumps({'evaluated': count}))
    return 0


def main(argv):
    _deadline.arm()
    if len(argv) == 5 and argv[1] == 'eval':
        return evaluate(argv[2], argv[3], argv[4])
    print('쓰는 법: decimal_driver.py eval <패키지 폴더> <들어올 jsonl> <나갈 jsonl>', file=sys.stderr)
    return 2


if __name__ == '__main__':
    sys.exit(main(sys.argv))
