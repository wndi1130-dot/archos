# rust-exception: existing 파이썬 참조 코드(estimate_sheet.py)를 직접 불러 결과를 뽑는 동등성 틀의 파이썬 쪽 끝이다.
"""동등성 틀의 파이썬 쪽: 내역서 한 시트 해석기(parts_estimate_sheet_20261015).

record <패키지 폴더> <나갈 jsonl>
    기존 unittest 묶음을 그대로 돌리면서 parse_sheet·ledger_lines 호출마다 인자와 결과를 받아 적는다.
    JSON으로 그대로 옮길 수 없는 인자(튜플, 짝 없는 서러게이트, 64비트 밖 정수 등)는 까닭만 적는다.
eval <패키지 폴더> <들어올 jsonl> <나갈 jsonl>
    들어온 줄마다 참조 함수를 불러 결과를 적는다.

결과 글은 json.dumps(값, ensure_ascii=False, separators=(',', ':'))이고 키 차례는 dict 차례 그대로다.
표준 출력에는 요약 JSON 한 줄만 쓴다. 참조 코드와 시험은 고치지 않는다.
"""
import functools
import json
import marshal
import os
import re
import sys
import unittest

import _deadline

# PLAN 리드 검수 4항에 지정된 참조 벽시계 시험. 실제 원본 시험이 합격 기준을 갖는다.
WALL_TEST = 'test_estimate_sheet_fix59_3e.Speed.test_three_thousand_false_candidates_and_six_thousand_items'


def dumps(value):
    return json.dumps(value, ensure_ascii=False, separators=(',', ':'))


def problem(value):
    """JSON으로 그대로 옮길 수 없는 까닭. 옮길 수 있으면 None."""
    kind = type(value)
    if value is None or kind is bool:
        return None
    if kind is int:
        return None if -2 ** 63 <= value < 2 ** 64 else 'bigint'
    if kind is float:
        return None if value == value and abs(value) != float('inf') else 'nonfinite'
    if kind is str:
        if value.isascii():
            return None
        try:
            value.encode('utf-8')
        except UnicodeEncodeError:
            return 'surrogate'
        return None
    if kind is list:
        for item in value:
            found = problem(item)
            if found:
                return found
        return None
    if kind is dict:
        for key, item in value.items():
            if type(key) is not str:
                return 'key'
            found = (None if key.isascii() else problem(key)) or problem(item)
            if found:
                return found
        return None
    return kind.__name__


def call(module, name, args):
    if name == 'parse_sheet':
        return module.parse_sheet(args['report'], args['sheet'], header_rows=args['header_rows'],
                                  mapping=args['mapping'])
    return module.ledger_lines(args['parsed'], import_source=args['import_source'])


def outcome(module, run):
    """참조 함수를 불러 (결과 글, 다시 던질 예외)를 돌려준다."""
    try:
        result = run()
    except module.SheetError as error:
        return dumps({'error': {'code': error.code, 'message': str(error)}}), error
    except Exception as error:  # 계약 밖 예외: 참조 코드의 결함 후보로 따로 센다
        return dumps({'crash': type(error).__name__}), error
    return dumps(result), None


def bound(name, args, kwargs):
    """받아 적을 수 있는 호출이면 인자 dict를, 서명에 맞지 않으면 None을 돌려준다."""
    if name == 'parse_sheet':
        if len(args) != 2 or set(kwargs) - {'header_rows', 'mapping'}:
            return None
        header_rows = kwargs.get('header_rows')
        if type(header_rows) is tuple:  # 참조가 목록과 똑같이 받는 유일한 튜플 자리
            header_rows = list(header_rows)
        return {'report': args[0], 'sheet': args[1], 'header_rows': header_rows, 'mapping': kwargs.get('mapping')}
    if len(args) != 1 or set(kwargs) != {'import_source'}:
        return None
    return {'parsed': args[0], 'import_source': kwargs['import_source']}


def record(package, target):
    sys.path.insert(0, package)
    os.chdir(package)
    import estimate_sheet as module
    lines, pending = [], []
    state = {'test': None, 'calls': 0, 'skipped': {}, 'wall_failure_ns': None}

    def write_test_calls():
        # marshal 자료는 이 프로세스가 바로 위 호출에서 만든 메모리 사본만 읽는다.
        # 시험이 결과를 수정해도 호출 당시 값과 JSON 키 순서는 보존한다.
        for row, args_copy, result_copy in pending:
            if args_copy is not None:
                row['args'] = marshal.loads(args_copy, allow_code=False)
                row['expect'] = marshal.loads(result_copy, allow_code=False)
            lines.append(dumps(row))
        pending.clear()

    for name in ('parse_sheet', 'ledger_lines'):
        original = getattr(module, name)

        def wrapper(*args, _name=name, _original=original, **kwargs):
            taken = bound(_name, args, kwargs)
            args_copy = None
            if taken is not None:
                reason = problem(taken)
                state['calls'] += 1
                row = {'id': state['calls'], 'test': state['test'], 'fn': _name}
                if reason:
                    state['skipped'][reason] = state['skipped'].get(reason, 0) + 1
                    row['skip'] = reason
                    pending.append((row, None, None))
                else:
                    args_copy = marshal.dumps(taken, allow_code=False)
            try:
                result = _original(*args, **kwargs)
            except module.SheetError as error:
                if args_copy is not None:
                    result = {'error': {'code': error.code, 'message': str(error)}}
                    pending.append((row, args_copy, marshal.dumps(result, allow_code=False)))
                raise
            except Exception as error:
                if args_copy is not None:
                    pending.append((row, args_copy, marshal.dumps({'crash': type(error).__name__}, allow_code=False)))
                raise
            if args_copy is not None:
                pending.append((row, args_copy, marshal.dumps(result, allow_code=False)))
            return result

        setattr(module, name, functools.wraps(original)(wrapper))

    class Result(unittest.TextTestResult):
        def addFailure(self, test, err):
            # 같은 시험의 상태·행 수·근거 단언 실패는 시간 재측정으로 통과시키지 않는다.
            if test.id() == WALL_TEST and err[0] is AssertionError:
                m = re.fullmatch(r'(\d+) not less than (\d+) : parse_sheet ns=(\d+)', str(err[1]))
                elapsed = getattr(test, 'fake_parse_ns', None)
                if m and int(m[1]) == int(m[3]) == elapsed and elapsed >= int(m[2]):
                    state['wall_failure_ns'] = elapsed
            super().addFailure(test, err)

        def startTest(self, test):
            state['test'] = test.id()
            super().startTest(test)

        def stopTest(self, test):
            super().stopTest(test)
            write_test_calls()
            state['test'] = None

    suite = unittest.defaultTestLoader.discover('tests')
    done = unittest.TextTestRunner(stream=sys.stderr, verbosity=0, resultclass=Result).run(suite)
    write_test_calls()
    with open(target, 'w', encoding='utf-8', newline='\n') as out:
        for line in lines:
            out.write(line + '\n')
    print(dumps({'tests': done.testsRun, 'failures': len(done.failures), 'errors': len(done.errors),
                 'calls': state['calls'], 'recorded': sum('"args":' in line[:200] for line in lines),
                 'skipped': state['skipped'], 'wall_failure_ns': state['wall_failure_ns']}))
    return 0 if done.wasSuccessful() else 1


def native_wall_test(package):
    """새 프로세스에서 원래 모듈·원래 단언을 사용해 측정 이후의 기능 검사까지 수행한다."""
    sys.path[:0] = [package, os.path.join(package, 'tests')]
    os.chdir(package)
    suite = unittest.defaultTestLoader.loadTestsFromName(WALL_TEST)
    case = next(iter(suite))
    done = unittest.TextTestRunner(stream=sys.stderr, verbosity=0).run(suite)
    print(dumps({'tests': done.testsRun, 'failures': len(done.failures), 'errors': len(done.errors),
                 'parse_ns': getattr(case, 'fake_parse_ns', None)}))
    return 0 if done.testsRun == 1 and done.wasSuccessful() else 1


def evaluate(package, source, target):
    sys.path.insert(0, package)
    import estimate_sheet as module
    count = 0
    with open(source, encoding='utf-8') as lines, open(target, 'w', encoding='utf-8', newline='\n') as out:
        for line in lines:
            case = json.loads(line)
            text, _ = outcome(module, lambda: call(module, case['fn'], case['args']))
            out.write('{"id":%d,"out":%s}\n' % (case['id'], text))
            count += 1
    print(dumps({'evaluated': count}))
    return 0


def main(argv):
    _deadline.arm()
    if len(argv) == 3 and argv[1] == 'native-wall':
        return native_wall_test(argv[2])
    if len(argv) == 4 and argv[1] == 'record':
        return record(argv[2], argv[3])
    if len(argv) == 5 and argv[1] == 'eval':
        return evaluate(argv[2], argv[3], argv[4])
    print('쓰는 법: estimate_sheet_driver.py record <패키지> <나갈 jsonl> | eval <패키지> <들어올 jsonl> <나갈 jsonl>',
          file=sys.stderr)
    return 2


if __name__ == '__main__':
    sys.exit(main(sys.argv))
