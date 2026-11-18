import argparse, collections, fnmatch, json, os, sys
HERE = os.path.dirname(os.path.abspath(__file__))
B = os.path.dirname(HERE)
TASKS = os.path.join(B, "tasks.jsonl")
FIELDS = {"id", "title", "area", "repo", "paths", "cmp", "tst", "refs", "deps", "size", "goal", "accept", "status", "wave", "commit", "notes"}


def load(p=TASKS):
    return [json.loads(l) for l in open(p) if l.strip()] if os.path.exists(p) else []


def save(ts, p=TASKS):
    with open(p, "w") as f:
        for t in ts:
            f.write(json.dumps(t, ensure_ascii=False) + "\n")


def local_depth(ts):
    ids = {t["id"] for t in ts}
    by = {t["id"]: t for t in ts}
    memo = {}
    def d(i, seen=()):
        if i in memo: return memo[i]
        if i in seen: return 0
        memo[i] = 1 + max([d(x, seen + (i,)) for x in by[i].get("deps", []) if x in ids and by[x]["area"] == by[i]["area"]], default=-1)
        return memo[i]
    return {t["id"]: d(t["id"]) for t in ts}


def resolve(ts):
    ld = local_depth(ts)
    by_cmp = collections.defaultdict(list)
    for t in ts:
        for c in t.get("cmp", []):
            by_cmp[c].append(t["id"])
    for c in by_cmp:
        first = min(by_cmp[c], key=lambda i: (ld[i], i))
        by_cmp[c] = [first]
    ids = {t["id"] for t in ts}
    errs = []
    for t in ts:
        out = []
        for d in t.get("deps", []):
            if d in ids:
                out.append(d)
            elif d.startswith("CMP-") and by_cmp.get(d):
                out += [x for x in by_cmp[d] if x != t["id"]]
            elif d.startswith("WS-"):
                out += [x["id"] for x in ts if x.get("ws") == d or d in x.get("refs", [])]
            else:
                errs.append(f"{t['id']}: unknown dep {d}")
        t["deps"] = sorted(set(out) - {t["id"]})
    return errs


def waves(ts):
    by = {t["id"]: t for t in ts}
    memo, path, cycles = {}, [], []
    def depth(i):
        if i in memo: return memo[i]
        if i in path:
            cycles.append(path[path.index(i):] + [i]); return 0
        path.append(i)
        d = 1 + max([depth(x) for x in by[i]["deps"]], default=-1)
        path.pop(); memo[i] = d
        return d
    for t in ts:
        t["wave"] = depth(t["id"])
    return cycles


def reaches(ts):
    by = {t["id"]: t for t in ts}
    memo = {}
    def anc(i):
        if i in memo: return memo[i]
        memo[i] = set()
        out = set()
        for d in by[i]["deps"]:
            out |= {d} | anc(d)
        memo[i] = out
        return out
    return {t["id"]: anc(t["id"]) for t in ts}


def overlap(a, b):
    if a["repo"] != b["repo"]:
        return False
    for p in a.get("paths", []):
        for q in b.get("paths", []):
            if p == q or p.startswith(q.rstrip("*/") + "/") or q.startswith(p.rstrip("*/") + "/") or fnmatch.fnmatch(p, q) or fnmatch.fnmatch(q, p):
                return True
    return False


def ready(ts, limit):
    done = {t["id"] for t in ts if t.get("status") == "done"}
    running = [t for t in ts if t.get("status") == "doing"]
    pick = []
    for t in sorted(ts, key=lambda t: (t.get("wave", 0), t["id"])):
        if t.get("status", "todo") != "todo" or not set(t["deps"]) <= done:
            continue
        if any(overlap(t, r) for r in running + pick):
            continue
        pick.append(t)
        if len(pick) >= limit:
            break
    return pick


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("cmd", choices=["merge", "status", "ready", "set", "apply", "batch"])
    ap.add_argument("args", nargs="*")
    ap.add_argument("--limit", type=int, default=8)
    a = ap.parse_args()
    if a.cmd == "merge":
        ts = []
        for p in a.args:
            ts += json.load(open(p))["tasks"]
        seen = set(); errs = []
        for t in ts:
            if t["id"] in seen: errs.append(f"duplicate {t['id']}")
            seen.add(t["id"]); t.setdefault("status", "todo")
            extra = set(t) - FIELDS - {"ws"}
            if extra: errs.append(f"{t['id']}: unknown fields {extra}")
        errs += resolve(ts)
        for c in waves(ts):
            errs.append("cycle " + " -> ".join(c))
        an = reaches(ts)
        for i, x in enumerate(ts):
            for y in ts[i + 1:]:
                if x["area"] != y["area"] and overlap(x, y) and x["id"] not in an[y["id"]] and y["id"] not in an[x["id"]]:
                    errs.append(f"unordered path overlap {x['id']} <> {y['id']}")
        claim = collections.defaultdict(list)
        for t in ts:
            for c in t.get("cmp", []):
                claim[c].append(t["id"])
        for c, v in claim.items():
            if len({x.split("-")[1] for x in v}) > 1:
                errs.append(f"cmp {c} claimed by several areas: {v}")
        owners = json.load(open(os.path.join(B, "briefs", "plan-owners.json")))
        want = {c for v in owners.values() for c in v}
        got = {c for t in ts for c in t.get("cmp", [])}
        miss = sorted(want - got)
        if "--report" in a.args[-1:]:
            pass
        print(json.dumps({"tasks": len(ts), "errors": errs, "uncovered_cmp": miss, "waves": collections.Counter(t["wave"] for t in ts)}, default=str, indent=1))
        if not errs:
            save(sorted(ts, key=lambda t: (t["wave"], t["id"])))
    elif a.cmd == "status":
        ts = load()
        c = collections.Counter(t.get("status") for t in ts)
        cm = {x for t in ts for x in t.get("cmp", [])}
        dc = {x for t in ts if t.get("status") == "done" for x in t.get("cmp", [])}
        print(json.dumps({"tasks": dict(c), "cmp_done": f"{len(dc)}/{len(cm)}", "by_area": {ar: dict(collections.Counter(t.get('status') for t in ts if t['area'] == ar)) for ar in sorted({t['area'] for t in ts})}}, indent=1))
    elif a.cmd == "ready":
        print(json.dumps([t["id"] for t in ready(load(), a.limit)]))
    elif a.cmd == "apply":
        res = json.load(open(a.args[0]))
        res = res.get("results", res)
        ts = load(); by = {t["id"]: t for t in ts}
        with open(os.path.join(B, "ledger.jsonl"), "a") as led:
            for r in res:
                t = by.get(r["id"])
                if not t: continue
                t["status"] = {"done": "done", "blocked": "blocked"}.get(r["status"], "attention")
                t["commit"] = r.get("commits", [])
                for f in r.get("open", []) + r.get("minor", []):
                    led.write(json.dumps({"task": r["id"], **f}, ensure_ascii=False) + "\n")
                if r.get("blocker"):
                    led.write(json.dumps({"task": r["id"], "sev": "blocker", "issue": r["blocker"]}, ensure_ascii=False) + "\n")
        save(ts)
    elif a.cmd == "batch":
        ts = load()
        keep = ("id", "repo", "paths", "deps", "size", "status", "wave")
        maxw = int(a.args[0]) if a.args else 999
        sel = [t for t in ts if t.get("status", "todo") == "todo" and t["wave"] <= maxw]
        done = [t["id"] for t in ts if t.get("status") == "done"]
        print(json.dumps({"tasks": [{k: t[k] for k in keep if k in t} for t in sel], "done": done}, ensure_ascii=False, separators=(",", ":")))
    elif a.cmd == "set":
        ts = load(); st = a.args[0]
        for t in ts:
            if t["id"] in a.args[1:]:
                t["status"] = st
        save(ts)


if __name__ == "__main__":
    main()
