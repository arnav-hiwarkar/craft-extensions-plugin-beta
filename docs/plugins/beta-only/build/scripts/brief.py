import argparse, json, os, re, sys
HERE = os.path.dirname(os.path.abspath(__file__))
V3 = os.path.join(os.path.dirname(os.path.dirname(HERE)), "architecture-v3")
sys.path.insert(0, os.path.join(V3, "scripts"))
os.environ.setdefault("V3_ROOT", V3)
import lib

KEEP = ("id", "title", "name", "stmt", "detail", "measure", "budget", "choice", "rationale", "sig", "props", "risk", "contexts", "repo", "layer", "deps", "verifies", "kind", "status")
IDRE = re.compile(r"\b(?:REQ|CAP|OP|PERM|CON|CMP|DEC|TST|QAS|FLG|WS|API|INC|TERM)-[A-Za-z0-9-]+")


def refs(e):
    return set(IDRE.findall(json.dumps({k: v for k, v in e.items() if k != "id" and not k.startswith("_")})))


def slim(e):
    return {k: e[k] for k in KEEP if k in e and e[k] not in (None, "", [])}


def build(ids, ents, cap):
    seeds = [i for i in ids if i in ents]
    missing = [i for i in ids if i not in ents]
    back = {}
    for i, e in ents.items():
        for r in refs(e):
            back.setdefault(r, set()).add(i)
    order, seen = [], set()
    def add(i):
        if i in ents and i not in seen:
            seen.add(i); order.append(i)
    for s in seeds:
        add(s)
    for s in seeds:
        for r in sorted(refs(ents[s])):
            add(r)
        for r in sorted(back.get(s, ())):
            if lib.kind_of(r) in ("TST", "CON", "QAS", "DEC", "API", "OP", "PERM"):
                add(r)
    out, size = [], 0
    for i in order:
        line = json.dumps(slim(ents[i]), ensure_ascii=False)
        if size + len(line) > cap and i not in seeds:
            continue
        out.append(line); size += len(line)
    return out, missing, len(order) - len(out)


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("ids", nargs="*")
    ap.add_argument("--task")
    ap.add_argument("--cap", type=int, default=60000)
    a = ap.parse_args()
    ents, _ = lib.load()
    ids = list(a.ids)
    header = []
    if a.task:
        t = next(json.loads(l) for l in open(os.path.join(os.path.dirname(HERE), "tasks.jsonl")) if json.loads(l)["id"] == a.task)
        ids += t.get("cmp", []) + t.get("tst", []) + t.get("refs", [])
        header.append("TASK " + json.dumps(t, ensure_ascii=False))
        header.append("ARCHITECTURE: the build follows " + os.path.join(os.path.dirname(HERE), "lean-plan.md") + " (read the parts your task touches). Spec records below are background detail; where they ask for more machinery than lean-plan.md, lean-plan.md wins.")
    lines, missing, dropped = build(ids, ents, a.cap)
    print("\n".join(header + lines))
    if missing:
        print("MISSING " + " ".join(missing))
    if dropped:
        print(f"DROPPED {dropped} related records over the cap; look them up with grep in {V3}/spec")


if __name__ == "__main__":
    main()
