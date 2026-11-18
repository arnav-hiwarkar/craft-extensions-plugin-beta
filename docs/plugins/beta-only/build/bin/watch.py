import json, os, sys, time
D, limit = sys.argv[1], int(sys.argv[2])
ignore = set(sys.argv[3].split(',')) if len(sys.argv) > 3 else set()
start = time.time()
STALL = int(os.environ.get("STALL", "1500"))
def state():
    rows = [json.loads(l) for l in open(D + '/journal.jsonl')]
    started = {j['agentId']: j.get('label') for j in rows if j['type'] == 'started'}
    done = {j['agentId'] for j in rows if j['type'] == 'result'}
    running = []
    for a, l in started.items():
        if a in done or a in ignore: continue
        f = f"{D}/agent-{a}.jsonl"
        idle = time.time() - os.path.getmtime(f) if os.path.exists(f) else 0
        running.append((l, a, idle))
    return rows, running, len(done)
_, _, base = state()
while True:
    rows, running, ndone = state()
    finished = any(j['type'] not in ('started', 'result', 'launched') for j in rows[-1:]) or not running
    stalled = [r for r in running if r[2] > STALL]
    if finished or stalled or time.time() - start > limit:
        print(time.strftime('%H:%M:%S'), 'reason:', 'finished' if finished else 'stalled' if stalled else 'interval')
        print('new results since last check:', ndone - base)
        for l, a, idle in running: print('running', l, a[:8], 'idle %ds' % idle)
        for l, a, idle in stalled: print('STALLED', l, a)
        for j in rows[-4:]: print('journal', j['type'], j.get('label') or j.get('agentId', '')[:8])
        break
    time.sleep(60)
