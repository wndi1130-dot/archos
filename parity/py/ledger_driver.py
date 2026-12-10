# rust-exception: existing rust/parity/py의 파이썬 참조 호출 기록 도구를 확장한다.
"""적산 기준 시험 호출과 합성 정답, SQLite 상호 운용 자료."""
import decimal
import functools
import hashlib
import inspect
import json
import marshal
import os
from pathlib import Path
import random
import sqlite3
import re
import sys
import tempfile
import unittest

repo, mode, work = Path(sys.argv[1]), sys.argv[2], Path(sys.argv[3])
package = repo / "parts_estimate_20261015"
sys.path.insert(0, str(package))
import estimate_change as change
import estimate_ledger as ledger
import estimate_money as money
import estimate_store as store
import estimate_takeoff as takeoff

D = decimal.Decimal
surrogate = re.compile(r"[\ud800-\udfff]")
WHEN = "2026-11-22T00:00:00+09:00"

def dump(v):
    return json.dumps(v, ensure_ascii=False, separators=(",", ":"), allow_nan=False)

def encode(v):
    if type(v) is str:
        return {"$surrogate": [ord(c) for c in v]} if surrogate.search(v) else v
    if isinstance(v, D):
        return {"$decimal": str(v)}
    if type(v) is tuple:
        return {"$tuple": [encode(x) for x in v]}
    if type(v) is list:
        return [encode(x) for x in v]
    if type(v) is dict:
        return {(k if type(k) is str else "$invalid_key"): encode(x) for k, x in v.items()}
    if v is None or type(v) in (int, float, bool):
        return v
    return {"$type": type(v).__name__}

def expected(v):
    if isinstance(v, D):
        sign, digits, exponent = v.as_tuple()
        return {"sign": sign, "digits": "".join(map(str, digits)), "exponent": exponent}
    if type(v) is dict:
        return {k: expected(x) for k, x in v.items()}
    if type(v) is list:
        return [expected(x) for x in v]
    return v

def image(path):
    if not isinstance(path, (str, Path)) or not path:
        return {"path": encode(path)}
    raw = str(path)
    if raw.startswith(("\\\\", "//")) or any(x.casefold().startswith("onedrive") for x in re.split(r"[/\\]", raw)):
        return {"path": "OneDrive/fake.sqlite"}
    p = Path(raw)
    roots = (Path(tempfile.gettempdir()).resolve(), (work / "ledger-fixtures").resolve())
    if not any(p.resolve(strict=False).is_relative_to(root) for root in roots):
        raise ValueError("unexpected store fixture path")
    parent_exists = p.parent.is_dir()
    if parent_exists:
        # 읽을 수 없는 시험 폴더를 빈 DB 표본으로 오인하지 않는다.
        with os.scandir(p.parent) as listing:
            next(listing, None)
    state = {"path": "db.sqlite" if parent_exists else "absent/db.sqlite"}
    if p.is_file():
        data = p.read_bytes()
        name = hashlib.sha256(data).hexdigest() + ".db"
        dest = work / "ledger-images" / name
        if not dest.exists():
            dest.write_bytes(data)
        state["image"] = name
    return state

def fixture():
    policy = money.make_policy("HALF_UP", "1", "SUM_OF_COMPONENTS")
    line = ledger.make_line("L1", path=["공사"], name="합성 항목", spec="", unit="㎡",
            quantity=D("2.5"), unit_price=dict(material=D("12"),labor=D("1"),expense=D("0")),price_basis="QUOTE")
    imp = ledger.make_import_source("P", file_sha256="a"*64, file_name="합성.xlsx", source_format="XLSX",
            byte_size=7, producer="", formula_cache="NO_FORMULAS", declared_total=D("33"), recomputed_total=D("32"), findings=[])
    s = ledger.make_snapshot("P","ORIGINAL",label="원본",policy=policy,lines=[line],import_source=ledger.record_id(imp))
    return imp, s, ledger.derive(s,label="변경",set_lines=[dict(line,quantity="3")])

def interop():
    imp, s, child = fixture()
    make = mode == "interop-create"
    db = store.Ledger(work / ("python.sqlite" if make else "rust.sqlite"), create=make)
    iid, sid, cid = map(ledger.record_id, (imp, s, child))
    if make:
        db.add_import_source(imp, created_at=WHEN)
        for i, row in enumerate((s, child)):
            key = db.add_snapshot(row, created_at=WHEN)
            db.lock("P", i, key, reason="합성 검사", locked_at=WHEN)
    print(dump({"import":db.get_import_source(iid),"snapshot":db.get_snapshot(sid),"child":db.get_snapshot(cid),
                "ids":db.snapshot_ids("P"),"chain":db.locked_chain("P")}))

def synthetic(rng, i, s, child, take):
    n = rng.randrange(-999999,1000000)
    k = rng.randrange(1,10000)
    op = i % 9
    if op == 0:
        money.parse(rng.choice([str(n),str(n)+"e-12","１２",str(n)+"e15"]))
    elif op == 1:
        money.round_amount(D(n).scaleb(-2), {"rounding":rng.choice(["FLOOR","DOWN","HALF_UP"]),
            "quantum":rng.choice(["1","10","1000"]),"total_basis":"SUM_OF_COMPONENTS"})
    elif op == 2:
        takeoff.evaluate(f"-({n}/x)×{k}",{"x":str(rng.choice([k,0,-k]))},i%7,"HALF_UP")
    elif op == 3:
        takeoff.formula_names(rng.choice(["a+a*b","x / ?","("*21+"1"+")"*21]))
    elif op == 4:
        ledger.validate_line(dict(s["lines"][0],quantity=rng.choice([str(n),"01",f"{n}.5"])))
    elif op == 5:
        ledger.record_id(dict(s,label="합성 "+str(k)))
    elif op == 6:
        change.change_table(s,dict(child,lines=[dict(s["lines"][0],quantity=str(n))]))
    elif op == 7:
        ledger.derive(s,label=str(n),remove_keys=[rng.choice(["missing","L1"])])
    else:
        takeoff.check(s,dict(take,constants={"w":str(k)}))

def store_cases(imp, s, child):
    directory = work / "ledger-fixtures"
    directory.mkdir()
    path = directory / "합성 장부.sqlite"
    db = store.Ledger(path, create=True)
    def refuses(code, fn, *args, **kwargs):
        try:
            fn(*args, **kwargs)
        except ledger.LedgerError as exc:
            if exc.code == code:
                return
            raise
        raise AssertionError(code)
    refuses("EXISTS", store.Ledger, path, create=True)
    refuses("NOT_FOUND", db.add_snapshot, child, created_at=WHEN)
    iid = db.add_import_source(imp, created_at=WHEN)
    db.get_import_source(iid)
    sid = db.add_snapshot(s, created_at=WHEN)
    cid = db.add_snapshot(child, created_at=WHEN)
    db.add_snapshot(s, created_at="2024-02-29T00:00:00Z")
    refuses("INVALID", db.add_snapshot, s, created_at="2023-02-29T00:00:00Z")
    db.get_snapshot(cid)
    db.snapshot_ids("P")
    refuses("NOT_FOUND", db.get_snapshot, "0"*64)
    refuses("LOCK_ORDER", db.lock, "P", 1, cid, reason="순서", locked_at=WHEN)
    for ordinal, key in enumerate((sid, cid)):
        db.lock("P", ordinal, key, reason="합성", locked_at=WHEN)
    db.lock("P", 0, sid, reason="재시도", locked_at=WHEN)
    refuses("CONFLICT", db.lock, "P", 0, cid, reason="충돌", locked_at=WHEN)
    db.locked_chain("P")
    with sqlite3.connect(path) as c:
        c.execute("DROP TRIGGER locks_no_delete")
    refuses("INTEGRITY", db.snapshot_ids, "P")

def run():
    seed, count = map(int, sys.argv[4:])
    rng = random.Random(seed)
    group = "recorded"
    calls = 0
    active = False
    unavailable = 0
    timed = False
    pending = []
    time_tests = {"test_estimate_change.Speed.test_largest_table",
                  "test_estimate_takeoff.Speed.test_largest_takeoff",
                  "test_estimate_ledger.MakeSnapshot.test_line_count_limit_and_speed"}
    (work / "ledger-images").mkdir(exist_ok=True)
    with (work / "ledger.jsonl").open("w", encoding="utf-8", newline="\n") as stream:
        def write(case, params, result, failed):
            case["args"] = encode(params)
            case["expect"] = {"error": result} if failed else {"ok": expected(result)}
            stream.write(dump(case)+"\n")

        def freeze(value, fallback):
            # marshal 입력은 현재 호출의 합성 자료이며 코드 객체는 허용하지 않는다.
            try:
                return marshal.dumps(value, allow_code=False)
            except ValueError:
                return marshal.dumps(fallback(value), allow_code=False)

        def record(case, params, result, failed=False):
            nonlocal calls
            if timed:
                pending.append((case, freeze(params, encode), freeze(result, expected), failed))
            else:
                write(case, params, result, failed)
            calls += 1

        class CallResult(unittest.TextTestResult):
            def startTest(self, test):
                nonlocal timed
                timed = test.id() in time_tests
                super().startTest(test)

            def stopTest(self, test):
                nonlocal timed
                timed = False
                for case, params, result, failed in pending:
                    write(case, marshal.loads(params, allow_code=False),
                          marshal.loads(result, allow_code=False), failed)
                pending.clear()
                super().stopTest(test)

        def install(owner, prefix, name, fn):
            signature = inspect.signature(fn)
            @functools.wraps(fn)
            def wrap(*args, **kwargs):
                nonlocal active, calls, unavailable
                if active:
                    return fn(*args, **kwargs)
                active = True
                try:
                    bound = signature.bind(*args, **kwargs)
                    bound.apply_defaults()
                    params = dict(bound.arguments)
                    state = None
                    if prefix == "store":
                        obj = params.pop("self")
                        try:
                            state = image(params.pop("path") if name == "__init__" else obj._path)
                        except PermissionError:
                            unavailable += 1
                            return fn(*args, **kwargs)
                    case = {"group": group, "op": prefix+"."+name}
                    if state is not None:
                        case["state"] = state
                    try:
                        result = fn(*args, **kwargs)
                    except (ValueError, TypeError, decimal.DecimalException) as e:
                        record(case, params, getattr(e, "code", type(e).__name__), True)
                        raise
                    record(case, params, result)
                    return result
                finally:
                    active = False
            setattr(owner, name, wrap)
        for prefix, module in (("money",money),("ledger",ledger),("takeoff",takeoff),("change",change)):
            for name, fn in inspect.getmembers(module, inspect.isfunction):
                if not name.startswith("_") and fn.__module__ == module.__name__:
                    install(module,prefix,name,fn)
        for name, fn in inspect.getmembers(store.Ledger, inspect.isfunction):
            if not name.startswith("_") or name == "__init__":
                install(store.Ledger,"store",name,fn)
        suite = unittest.defaultTestLoader.discover(str(package / "tests"), pattern="test_estimate_*.py")
        result = unittest.TestResult() if mode == "fixed" else unittest.TextTestRunner(stream=sys.stderr, resultclass=CallResult).run(suite)
        # 경과 시간 단언만 기록 없이 독립 재측정한다. 원래 시험의 기능 단언도 끝까지 실행한다.
        wall_recovered = []
        for case, trace in result.failures:
            if case.id() in time_tests and re.search(r"AssertionError: [0-9.]+ not less than 60\b", trace):
                active = True
                try:
                    fresh = unittest.TextTestRunner(stream=sys.stderr).run(unittest.defaultTestLoader.loadTestsFromName(case.id()))
                    if fresh.testsRun == 1 and fresh.wasSuccessful():
                        wall_recovered.append(case.id())
                finally:
                    active = False
        recorded = calls
        group = "fixed"
        imp, s, child = fixture()
        take = takeoff.make_takeoff("P",label="물량",constants={"w":D("1.5")},
            items=[takeoff.make_item("i",location="방",kind="AREA",unit="m²",formula="-(w / 2) × 3",digits=1,rounding="HALF_UP")],
            links=[takeoff.make_link("L1",terms=[{"item_id":"i","factor":D("2")}])])
        change.change_table(s,child,old_takeoff=take)
        takeoff.apply(s,take,label="연결")
        ledger.canonical(imp)
        ledger.diff_keys(s, child)
        ledger.totals(s)
        ledger.snapshot_amounts(child)
        ledger.declared_mismatches(child)
        takeoff.takeoff_id(take)
        takeoff.line_basis(take)
        takeoff.item_values(take)
        takeoff.line_quantities(take)
        takeoff.check(s, take)
        for mode_name in ("DOWN", "FLOOR", "HALF_UP", "NONE"):
            policy = money.make_policy(mode_name, None if mode_name == "NONE" else "10", "QUANTITY_TIMES_TOTAL_PRICE")
            money.line_amounts(D("-25"), dict(material=D("2.5"), labor=D("3"), expense=None), policy, percent=True)
        ratio = ledger.make_line("R", path=[], name="비율", spec="", unit="％", quantity=D("100"),
                  unit_price=dict(material=None, labor=D("0"), expense=D("0")), price_basis="QUOTE",
                  ratio=dict(component="material",base_component="total",rate=D("0.025"),base_keys=["L1"]))
        linked = ledger.make_snapshot("P","ORIGINAL",label="비율",policy=s["policy"],lines=s["lines"]+[ratio])
        ledger.ratio_bases(linked)
        ledger.snapshot_amounts(linked)
        for fn, args in [(money.parse, ("1e15",)), (takeoff.evaluate, ("1/0",{},2,"DOWN")),
                         (takeoff.formula_names, ("("*21+"1"+")"*21,)), (ledger.line_amounts,(ratio,s["policy"]))]:
            try:
                fn(*args)
            except ValueError:
                pass
        ledger.record_id(dict(imp, byte_size=10**90 + 1))
        fixed = calls-recorded
        group = "sqlite"
        if mode != "fixed":
            store_cases(imp, s, child)
        sqlite_calls = calls - recorded - fixed
        group = "synthetic"
        for i in range(count):
            try:
                synthetic(rng, i, s, child, take)
            except (ValueError, TypeError, decimal.DecimalException):
                pass
        print(dump({"tests":result.testsRun,"failures":len(result.failures)-len(wall_recovered),"observed_failures":len(result.failures),
                    "wall_recovered":wall_recovered,"errors":len(result.errors),"recorded":recorded,
                    "fixed":fixed,"synthetic":calls-recorded-fixed-sqlite_calls,"sqlite":sqlite_calls,"unavailable":unavailable}))

if mode.startswith("interop-"):
    interop()
else:
    run()
