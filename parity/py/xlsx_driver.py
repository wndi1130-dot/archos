# rust-exception: existing 파이썬 기준 시험과 견적 해석기를 호출하는 동등성 드라이버
"""기존 시험에서 실제 바이트를 받아 적고 같은 바이트로 두 부품을 연결한다."""
import io
import json
import random
import sys
import unittest
import zipfile
from pathlib import Path
from unittest.mock import patch

from _deadline import arm


def wire(value):
    return json.dumps(value, ensure_ascii=False, separators=(',', ':'), allow_nan=False)


def error(exc):
    return {'error': {'code': exc.code, 'message': str(exc)}}


def synthetic(f, seed, count):
    rng = random.Random(seed)
    name = '합성 내역'
    def inline(s):
        return '<c t="inlineStr"><is><t>' + f.esc(s) + '</t></is></c>'

    head = '<row>' + ''.join(map(inline, ('품명', '규격', '단위', '수량', '단가', '금액', '비고'))) + '</row>'

    def workbook(i, flavor, size):
        lines = [head]
        for row in range(2, 2 + size):
            qty = rng.randint(1, 500)
            price = rng.randint(1, 20000)
            formula = f'<f>D{row}*E{row}</f>' if flavor in (1, 2, 3) else ''
            cache = '' if flavor == 3 else f'<v>{qty * price}</v>'
            lines.append('<row>' + inline(f'합성 항목 {i}-{row}') + inline('표준') + inline('m')
                         + f'<c><v>{qty}</v></c><c><v>{price}</v></c><c>{formula}{cache}</c></row>')
        merge = '<mergeCells><mergeCell ref="A2:B2"/></mergeCells>' if flavor == 2 else ''
        data = f.pack(f.parts(f.S(name, ''.join(lines), after=merge)))
        if flavor == 4:
            return data[:-32], None
        if flavor == 5:
            return data, {'max_cells': 1}
        if flavor == 6:
            return data, {'max_bytes': len(data) - 1}
        return data, None

    # 고정 골든과 --seed/--count 탐색 입력은 독립이다.
    probe_rng = rng
    rng = random.Random(20261121)
    for i in range(8):
        data, limits = workbook(i, i, 1024 if i == 7 else 3)
        yield 'fixed', f'고정-{i}', data, limits
    parts = f.basic_parts()
    for compression in (zipfile.ZIP_BZIP2, zipfile.ZIP_LZMA):
        buf = io.BytesIO()
        with zipfile.ZipFile(buf, 'w') as archive:
            for path, body in parts.items():
                info = zipfile.ZipInfo(path, date_time=(2026, 10, 15, 9, 0, 0))
                archive.writestr(info, body, compress_type=compression)
        yield 'fixed', f'압축-{compression}', buf.getvalue(), None
    for declared, codec, content in [('ISO-8859-1', 'latin1', 'café'),
                                      ('windows-1252', 'cp1252', '€'),
                                      ('UTF-16', 'utf8', 'x'),
                                      ('fake-unknown', 'utf8', 'x')]:
        p = parts.copy()
        p['docProps/app.xml'] = f.app_xml(content).replace('UTF-8', declared).encode(codec)
        yield 'fixed', f'XML-{declared}', f.pack(p), None
    huge = '1844674407370955161701'
    rows = f'<row><c><f t="shared" si="{huge}">2+2</f><v>4</v></c></row>'
    p = f.parts(f.S(name, rows), styles=f.styles_xml(xfs=(huge,)))
    yield 'fixed', '큰 서식·공유 수식 번호', f.pack(p), {'max_bytes': 2 ** 80}
    duplicate = list(parts.items()) + [('XL/Workbook.xml', parts['xl/workbook.xml'])]
    yield 'fixed', '중복 이름과 멤버 한도', f.pack(duplicate), {'max_members': len(parts)}
    p = parts.copy()
    p['xl/workbook.xml'] = b'<!DOCTYPE workbook><workbook>' + bytes([255])
    yield 'fixed', '손상 문자 앞 DTD', f.pack(p), None
    for label, new in [
            ('잘못된 선언 속성', parts['xl/workbook.xml'].replace('standalone="yes"', 'unknown="yes"')),
            ('붙은 속성', parts['xl/workbook.xml'].replace(' standalone=', 'standalone=')),
            ('이름공간 문자 참조', parts['xl/workbook.xml'].replace('/2006/main', '/2006/ma&#105;n'))]:
        p = parts.copy()
        p['xl/workbook.xml'] = new
        yield 'fixed', label, f.pack(p), None
    rng = probe_rng
    for i in range(count):
        data, limits = workbook(i, rng.randrange(7), rng.randint(1, 6))
        yield 'synthetic', f'합성-{i}', data, limits


def run(repo, mode, seed, count, output):
    reader_dir = repo / 'parts_reader_xlsx_20261015'
    tests_dir = reader_dir / 'tests'
    sys.path[:0] = [str(reader_dir), str(tests_dir), str(repo / 'parts_estimate_sheet_20261015')]
    import xlsx_read
    import estimate_sheet
    import test_xlsx_read as fixtures

    original = xlsx_read.read_xlsx
    summary = dict(tests=0, failures=0, errors=0, calls=0, nonbytes=0, excluded={}, rows=0)
    test_name = ''

    class NamedResult(unittest.TextTestResult):
        def startTest(self, test):
            nonlocal test_name
            test_name = test.id()
            super().startTest(test)

    with output.open('w', encoding='utf-8', newline='\n') as out:
        def record(group, label, data, limits, result):
            names = [None]
            if mode == 'xlsx-sheet':
                names = [s['name'] for s in result.get('sheets', [])] or ['합성 내역']
            args = dict(group=group, label=label, data=data.hex(), limits=limits)
            for name in names:
                expected = result
                if name is not None and 'error' not in result:
                    try:
                        expected = estimate_sheet.parse_sheet(result, name)
                    except estimate_sheet.SheetError as exc:
                        expected = error(exc)
                out.write(wire(dict(**args, sheet=name, expect=expected)) + '\n')
                summary['rows'] += 1

        def traced(data, *, limits=None):
            summary['calls'] += 1
            if type(data) is not bytes:
                summary['nonbytes'] += 1
                try:
                    return original(data, limits=limits)
                except xlsx_read.XlsxError as exc:
                    kind = f'{type(data).__name__}/{exc.code}'
                    summary['excluded'][kind] = summary['excluded'].get(kind, 0) + 1
                    raise
            try:
                result = original(data, limits=limits)
            except xlsx_read.XlsxError as exc:
                record('recorded', test_name, data, limits, error(exc))
                raise
            record('recorded', test_name, data, limits, result)
            return result

        suite = unittest.defaultTestLoader.discover(str(tests_dir))
        with patch.object(xlsx_read, 'read_xlsx', traced):
            result = unittest.TextTestRunner(resultclass=NamedResult, stream=sys.stderr).run(suite)
        summary.update(tests=result.testsRun, failures=len(result.failures), errors=len(result.errors))
        for group, label, data, limits in synthetic(fixtures, seed, count):
            try:
                report = original(data, limits=limits)
            except xlsx_read.XlsxError as exc:
                report = error(exc)
            record(group, label, data, limits, report)
    return summary


if __name__ == '__main__':
    arm()
    repo, mode, seed, count, output = sys.argv[1:]
    print(wire(run(Path(repo), mode, int(seed), int(count), Path(output))))
