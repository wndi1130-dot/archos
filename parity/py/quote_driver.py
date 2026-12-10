# rust-exception: existing 파이썬 기준 시험의 실제 호출과 반환을 기록한다.
"""원본 시험은 그대로 두고 최상위 공개 호출을 Rust 재생 자료로 저장한다."""
from decimal import Decimal
import functools
import hashlib
import importlib
import inspect
import json
import marshal
from pathlib import Path
import random
import sys
import unittest

repo, output, mode = Path(sys.argv[1]), Path(sys.argv[2]), sys.argv[3]
package = repo / "parts_estimate_20261015"
sys.path.insert(0, str(package))
names = ("rule_pack", "quote_compare", "cost_statement", "cost_fill", "cost_compare", "cost_pair")
modules = [importlib.import_module(name) for name in names]

def encode(value):
    if isinstance(value, Decimal):
        return {"$decimal": str(value)}
    if type(value) is tuple:
        return {"$tuple": [encode(v) for v in value]}
    if type(value) is list:
        return [encode(v) for v in value]
    if type(value) is dict:
        return {(k if type(k) is str else "$invalid_key"): encode(v) for k,v in value.items()}
    if isinstance(value,str) and any(0xd800 <= ord(c) <= 0xdfff for c in value):
        return {"$surrogate": True}
    if type(value) is int and value.bit_length() > 14000:
        return {"$type": "oversize-int"}
    if value is None or type(value) in (int, bool, str, float):
        return value
    return {"$type": type(value).__name__}

def synthetic(seed):
    import estimate_ledger as l
    import estimate_money as m
    r, q, s, f, c, p = modules
    rng = random.Random(seed)
    pack = r.make_pack(label="합성 규정", issued="2024-02-29")
    r.canonical(pack)
    r.pack_id(pack)
    template = s.make_template(label="원가", rows=[s.make_row("C", label="직접비",kind="INPUT")])
    section = s.make_section("A",label="본관")
    frame = s.make_sheet(label="기준", sections=[section], rates={}, work_class="BUILD")
    plan = f.make_plan(label="배분",rules=[f.make_rule("R1",section_id="A",routes={"material":"C","labor":"C","expense":"C"})])
    policy=m.make_policy("HALF_UP","1","SUM_OF_COMPONENTS")
    def snapshot(count):
        rows=[l.make_line("L"+str(i),path=["본관"],name="항목"+str(i),spec="",unit="m",
             quantity=Decimal(rng.randrange(1,100))/10,
             unit_price={"material":Decimal(rng.randrange(1,900)),"labor":Decimal(1),"expense":Decimal(0)},
             price_basis="QUOTE") for i in range(count)]
        return l.make_snapshot("P","ORIGINAL",label="원본",policy=policy,lines=rows)
    for count in ([3] if mode=="golden" else [1,37,1200]):
        before=snapshot(count)
        after=l.derive(before,label="변경",set_lines=[dict(before["lines"][0],quantity="2.55")])
        req=q.make_request(before,label="요청",line_keys=[line["line_key"] for line in before["lines"]],bidders=["A","B"])
        quotes=[q.make_quote(req,b,received_on="2024-02-29",prices={row["line_key"]:{"material":None,"labor":None,"expense":None,"total":Decimal(rng.randrange(1,500))} for row in req["lines"]}) for b in req["bidders"]]
        q.compare(req,quotes,as_of="2024-03-01")
        filled=f.fill(template,frame,before,plan)
        s.compute(template,filled["sheet"],pack=pack)
        c.compare(template,frame,filled["sheet"],label="변경",pack=pack)
        p.pair(template,plan,before_frame=frame,before_snapshot=before,after_frame=frame,after_snapshot=after,label="변경",pack=pack)
    rate=r.make_rate("F1",kind="FEE",layer="LAW",role="CAP",basis=["C"],date_kinds=["BID"],effective_from="2024-02-29",
                     effective_to="2024-03-02",source="합성 원문",status="VERIFIED",
                     bands=[r.make_band(value_num=Decimal(1),value_den=Decimal(3))])
    rules=r.make_pack(label="상한",issued="2024-02-29",rates=[rate])
    for day in ("2024-02-28","2024-02-29","2024-03-02"):
        r.classify(rules,"FEE","1","3",work_class="BUILD",dates={"BID":day})
    terms=[s.make_term("C",Decimal(-1),Decimal(2))]
    derived=s.make_template(label="끝수",rows=[template["rows"][0]]+[s.make_row(k,label=k,kind="SUM",terms=terms,rounding=(k,"1")) for k in ("HALF_UP","DOWN","FLOOR")])
    given=s.make_section("A",label="검산",amounts={"C":Decimal(3)})
    s.compute(derived,s.make_sheet(label="음수 동률",sections=[given],rates={}))
    for args in (dict(label="",issued="2024-02-29"),dict(label="기준",issued="2100-02-29")):
        try:
            r.make_pack(**args)
        except ValueError:
            pass

def generated(seed, count):
    """입력 값을 바꾸면서 실제 모듈당 정상·끝수·거부 경로를 반복한다."""
    r,q,s,f,c,p=modules
    import estimate_ledger as ledger
    import estimate_money as money
    rng=random.Random(seed)
    policy=money.make_policy("HALF_UP","1","SUM_OF_COMPONENTS")
    item=ledger.make_line("L",path=["구역"],name="항목",spec="",unit="m",quantity=Decimal("1.5"),
                          unit_price={"material":Decimal(3),"labor":Decimal(1),"expense":Decimal(0)},price_basis="QUOTE")
    snap=ledger.make_snapshot("P","ORIGINAL",label="앞판",policy=policy,lines=[item])
    req=q.make_request(snap,label="요청",line_keys=["L"],bidders=["B"])
    template=s.make_template(label="규격",rows=[s.make_row("C",label="직접비",kind="INPUT")])
    frame=s.make_sheet(label="원가",sections=[s.make_section("A",label="구역")],rates={})
    plan=f.make_plan(label="배분",rules=[f.make_rule("R",section_id="A",routes={"material":"C"})])
    for i in range(count):
        n=rng.randrange(-50000,50001)
        amount=Decimal(n).scaleb(-rng.randrange(4))
        try:
            match i%8:
                case 0:
                    r.make_band(value_num=amount,value_den=Decimal(rng.randrange(1,1001)))
                case 1:
                    q.make_quote(req,"B",received_on="2024-02-29",prices={"L":{"material":None,"labor":None,"expense":None,"total":amount}})
                case 2:
                    s.make_term("C",num=amount,den=Decimal(rng.choice([0,1,3,10])))
                case 3:
                    f.make_rule("R",section_id="A",routes={"material":"C"},multiplier=rng.randrange(11000))
                case 4:
                    other=dict(frame,sections=[dict(frame["sections"][0],amounts={"C":money.text(amount)})])
                    c.compare(template,frame,other,label="비교")
                case 5:
                    changed=dict(snap,lines=[dict(item,quantity=money.text(amount))])
                    f.fill(template,frame,changed,plan)
                case 6:
                    changed=dict(snap,lines=[dict(item,quantity=money.text(amount))])
                    p.pair(template,plan,before_frame=frame,after_frame=frame,before_snapshot=snap,after_snapshot=changed,label="비교")
                case 7:
                    q.compare(req,[],as_of="2024-02-29",spread_ratio=money.text(amount))
        except ledger.LedgerError:
            pass

def run():
    busy=False
    pending=[]
    seen=set()
    count=0
    captured=0
    rejected=0
    with output.open("w",encoding="utf-8",newline="\n") as stream:
        def freeze(v):
            try:
                return marshal.dumps(v, allow_code=False)
            except ValueError:
                return marshal.dumps(encode(v), allow_code=False)
        def flush():
            nonlocal count,captured,rejected
            for name,args,result in pending:
                captured+=1
                line=json.dumps({"op":name,"args":encode(marshal.loads(args,allow_code=False)),**marshal.loads(result,allow_code=False)},ensure_ascii=False,separators=(",",":"))
                digest=hashlib.sha256(line.encode()).digest()
                if digest not in seen:
                    seen.add(digest)
                    stream.write(line+"\n")
                    count+=1
                    rejected+=int('error' in marshal.loads(result,allow_code=False))
            pending.clear()
        def wrap(fn):
            sig=inspect.signature(fn)
            @functools.wraps(fn)
            def call(*args,**kw):
                nonlocal busy
                if busy:
                    return fn(*args,**kw)
                bound=sig.bind(*args,**kw)
                bound.apply_defaults()
                busy=True
                try:
                    result=fn(*args,**kw)
                except ValueError as exc:
                    pending.append((fn.__module__+"."+fn.__name__,freeze(bound.arguments),freeze({"error":getattr(exc,"code","ValueError")})))
                    raise
                else:
                    pending.append((fn.__module__+"."+fn.__name__,freeze(bound.arguments),freeze({"ok":result})))
                    return result
                finally:
                    busy=False
            return call
        for mod in modules:
            for name,fn in list(vars(mod).items()):
                if not name.startswith("_") and inspect.isfunction(fn) and fn.__module__==mod.__name__:
                    setattr(mod,name,wrap(fn))
        tests=0
        failures=[]
        errors=[]
        if mode=="record":
            class Result(unittest.TextTestResult):
                def stopTest(self,test):
                    flush()
                    super().stopTest(test)
            suite=unittest.TestSuite()
            for pattern in ("test_rule_pack*.py","test_quote_compare*.py","test_cost*.py"):
                suite.addTests(unittest.defaultTestLoader.discover(str(package/"tests"),pattern=pattern))
            result=unittest.TextTestRunner(resultclass=Result).run(suite)
            tests=result.testsRun
            failures=[str(case) for case,_ in result.failures]
            errors=[str(case) for case,_ in result.errors]
        recorded=count
        synthetic(int(sys.argv[4]))
        flush()
        fixed=count-recorded
        generated_count=int(sys.argv[5]) if mode=="record" and len(sys.argv)>5 else 0
        if generated_count:
            generated(int(sys.argv[4]),generated_count)
            flush()
    print(json.dumps({"tests":tests,"failures":failures,"errors":errors,"cases":count,"recorded":recorded,"scenario":fixed,"generated":generated_count,"generated_unique":count-recorded-fixed,"captured":captured,"accepted":count-rejected,"rejected":rejected}))
run()
