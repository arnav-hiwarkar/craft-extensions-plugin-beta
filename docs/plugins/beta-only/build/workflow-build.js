export const meta = {
  name: 'build-tasks',
  description: 'Schedule ready build tasks and run plan, implement, review and fix loops for each',
  phases: [
    { title: 'Plan', detail: 'Opus high: design for one task' },
    { title: 'Implement', detail: 'Opus medium: code, tests, scoped checks, commit' },
    { title: 'Review', detail: 'Opus high: review the diff, rerun checks' },
    { title: 'Fix', detail: 'Opus medium: fix review findings' },
  ],
}

const B = '/Users/ash/Projects/plugin-beta/craft-extensions/docs/plugins/beta-only/build'
const ROOT = '/Users/ash/Projects/plugin-beta'
const PAR = args.parallel || 6
const MAX = args.max || 1000
const MAX_FIX = 1

const PLAN = { type: 'object', properties: {
  plan_path: { type: 'string' }, ready: { type: 'boolean' }, blocker: { type: 'string' },
  extra_paths: { type: 'array', items: { type: 'string' } } }, required: ['plan_path', 'ready'] }
const IMPL = { type: 'object', properties: {
  commits: { type: 'array', items: { type: 'string' } },
  checks: { type: 'array', items: { type: 'object', properties: { cmd: { type: 'string' }, ok: { type: 'boolean' }, summary: { type: 'string' } }, required: ['cmd', 'ok'] } },
  deviations: { type: 'string' }, blocker: { type: 'string' }, followups: { type: 'array', items: { type: 'string' } } }, required: ['commits', 'checks'] }
const REV = { type: 'object', properties: {
  verdict: { type: 'string', enum: ['pass', 'fix'] },
  findings: { type: 'array', maxItems: 12, items: { type: 'object', properties: {
    sev: { type: 'string', enum: ['blocker', 'serious', 'minor'] }, file: { type: 'string' }, issue: { type: 'string' }, fix: { type: 'string' } },
    required: ['sev', 'issue'] } } }, required: ['verdict', 'findings'] }

const RULES = `Ground rules (beta workspace ${ROOT}; repos are siblings there, each on branch plugin-beta, craft-plugins on main):
- Spec brief for your task: run \`python3 ${B}/scripts/brief.py --task <ID>\`. Spec records are the source of truth; architecture docs are in ${B}/../architecture-v3 (grep them, never read whole).
- Local builds: only \`${B}/bin/lcargo\` with check, clippy, test or run scoped to one crate (-p or --manifest-path). Never plain cargo build, --workspace or --release. Mac-only, targeted, cheap checks.
- Other agents edit other paths of the same repos at the same time. Touch only your task's paths plus the minimum registration edits (workspace Cargo.toml members, mod lines, lib exports); never revert, reformat, stash, reset or checkout files you did not change. Format only your own files (rustfmt <files>). If a build fails in a file you do not own, wait 2 minutes and retry once, then report it.
- Report blocker only when your own task's accept items cannot be met. Work that belongs to other code or a later task goes in followups, not blocker.
- Checks: run clippy with --no-deps. A check that fails only in code you did not touch, and fails the same way at your base commit, is pre-existing: report it ok=true with summary starting 'pre-existing:'. ok=false means your change broke something or your own tests fail.
- Code: no code comments (rustdoc only in craft-extensions crates/guest). Simple, deep modules, one authority per behaviour, the right call is the only call. Tests call code as users do and assert literal results. Fail closed. Follow the engineering rules in the repo AGENTS.md.
- Git: \`git add <explicit paths>\` then \`git -c user.name='Arnav Hiwarkar' -c user.email='arnav-hiwarkar@users.noreply.github.com' commit -m "<ID>: <short summary> [skip ci]" -m "Co-Authored-By: Claude Opus 5.5 <noreply@anthropic.com>" -- <explicit paths>\`. If .git/index.lock exists, wait 5 s and retry. Never push, never amend others' commits, never use storytold remotes.`

const brief = t => `Task ${t.id} in repo ${t.repo} (${ROOT}/${t.repo}), size ${t.size}. Its full record (goal, owned paths, accept items, deps) is the TASK line printed by \`python3 ${B}/scripts/brief.py --task ${t.id}\`; run that first.`

function overlap(a, b) {
  if (a.repo !== b.repo) return false
  const norm = p => p.replace(/\/?\*\*.*$/, '').replace(/\/\*$/, '')
  for (const p of a.paths || []) for (const q of b.paths || []) {
    const x = norm(p), y = norm(q)
    if (x === y || x.startsWith(y + '/') || y.startsWith(x + '/')) return true
  }
  return false
}

async function runTask(t) {
  const L = t.id
  const plan = true ? { plan_path: '(none: plan it yourself briefly from the spec brief and goal)', ready: true } : await agent(`${brief(t)}

You are the senior engineer planning this task. Read the spec brief and the existing code it touches (targeted reads). Write a concrete implementation plan to ${B}/plans/${t.id}.md, at most 150 lines: the design and why it is the simplest correct one, exact files and public types/functions with signatures, how it plugs into existing code and what old code it replaces or deletes, the tests to write (names and literal assertions), and the exact scoped check commands. Resolve open design questions yourself with senior judgment; do not defer capability. If a dependency the task needs truly does not exist yet, set ready=false and name it in blocker. List any paths beyond the task's paths you must touch in extra_paths.

${RULES}`, { label: `plan:${L}`, phase: 'Plan', effort: 'high', schema: PLAN })
  if (!plan) return { id: t.id, status: 'failed', stage: 'plan' }
  if (!plan.ready) return { id: t.id, status: 'blocked', blocker: plan.blocker || '' }

  let impl = await agent(`${brief(t)}

Implement this task by following the plan at ${plan.plan_path} (you may improve it where the code shows a better way; record deviations). If your paths already hold uncommitted changes from an interrupted earlier attempt, continue from them. Work test-first, keep it lean: the tests that prove the accept items, no more. Run the plan's scoped checks plus clippy -D warnings on the crates you changed and \`cargo xtask comments\` via lcargo where the repo has it. Commit when green. Report every check you ran with its result.

${RULES}`, { label: `impl:${L}`, phase: 'Implement', effort: 'medium', schema: IMPL })
  if (!impl) return { id: t.id, status: 'failed', stage: 'implement' }
  const commits = [...impl.commits]
  if (impl.blocker && !commits.length) return { id: t.id, status: 'blocked', blocker: impl.blocker }

  const implOk = impl.checks.length > 0 && impl.checks.every(c => c.ok) && !impl.blocker
  if (t.size === 'S') return { id: t.id, status: implOk && commits.length ? 'done' : 'attention', commits, open: impl.checks.filter(c => !c.ok).map(c => ({ sev: 'serious', issue: 'check failed: ' + c.cmd })), minor: [] }
  let rev = await agent(`${brief(t)}

Review the implementation of this task. Commits: ${commits.join(' ') || '(none reported; inspect git log in the repo for ' + t.id + ')'}. Plan: ${plan.plan_path}. Reported checks: ${JSON.stringify(impl.checks).slice(0, 1500)}. Deviations: ${impl.deviations || 'none'}.
Read the diff (git show) and the spec brief; rerun the task's scoped tests. Report a failing scoped test as a blocker. Report only real problems that matter: wrong behaviour, missed accept items or spec contracts, broken callers, unsafe failure handling, needless complexity. Skip style nits. verdict=fix only for blocker or serious findings. Do not edit files.

${RULES}`, { label: `review:${L}`, phase: 'Review', effort: 'high', schema: REV })
  let open = rev ? rev.findings.filter(f => f.sev !== 'minor') : [{ sev: 'serious', issue: 'review did not complete' }]
  if (!implOk) open.push({ sev: 'serious', issue: 'implementation reported failing checks or a blocker: ' + (impl.blocker || JSON.stringify(impl.checks.filter(c => !c.ok)).slice(0, 400)) })
  const minor = rev ? rev.findings.filter(f => f.sev === 'minor') : []
  if (rev && rev.verdict === 'fix' && open.length) {
    const fix = await agent(`${brief(t)}

A reviewer found these problems in your task's commits (${commits.join(' ')}). Fix the blocker and serious ones, rerun the scoped checks and commit.
${JSON.stringify(open)}
Also fix any failing check from your implementation.

${RULES}`, { label: `fix:${L}`, phase: 'Fix', effort: 'medium', schema: IMPL })
    if (fix) { commits.push(...fix.commits); if (fix.checks.length && fix.checks.every(c => c.ok) && !fix.blocker) open = [] }
  }
  return { id: t.id, status: open.length ? 'attention' : 'done', commits, open, minor, followups: impl.followups || [] }
}

const TASKS_SCHEMA = { type: 'object', properties: { tasks: { type: 'array', items: { type: 'object', properties: {
  id: { type: 'string' }, repo: { type: 'string' }, paths: { type: 'array', items: { type: 'string' } }, deps: { type: 'array', items: { type: 'string' } },
  size: { type: 'string' }, wave: { type: 'number' } }, required: ['id', 'repo', 'paths', 'deps', 'size', 'wave'] } },
  done: { type: 'array', items: { type: 'string' } } }, required: ['tasks', 'done'] }
let input = args
if (args.maxWave !== undefined) {
  input = await agent(`Run exactly: python3 ${B}/scripts/graph.py batch ${args.maxWave}
Return its JSON output unchanged as the structured result (fields tasks and done; drop the status field of each task). Do nothing else.`, { label: 'load-tasks', model: 'sonnet', effort: 'low', schema: TASKS_SCHEMA })
  log(`loaded ${input.tasks.length} tasks up to wave ${args.maxWave}`)
}
const tasks = input.tasks
const done = new Set([...(input.done || []), ...tasks.filter(t => t.status === 'done').map(t => t.id)])
const pending = tasks.filter(t => (t.status || 'todo') === 'todo').sort((a, b) => (a.wave - b.wave) || a.id.localeCompare(b.id))
const running = new Map()
const results = []
let started = 0

function nextReady() {
  for (const t of pending) {
    if (running.has(t.id) || results.some(r => r.id === t.id)) continue
    if (!t.deps.every(d => done.has(d))) continue
    if ([...running.values()].some(r => overlap(t, r.task))) continue
    return t
  }
  return null
}

while (true) {
  while (running.size < PAR && started < MAX) {
    const t = nextReady()
    if (!t) break
    started++
    log(`start ${t.id} (wave ${t.wave})`)
    const p = runTask(t).catch(e => ({ id: t.id, status: 'failed', error: String(e) })).then(r => ({ r, id: t.id }))
    running.set(t.id, { task: t, p })
  }
  if (!running.size) break
  const { r, id } = await Promise.race([...running.values()].map(x => x.p))
  running.delete(id)
  results.push(r)
  if (r.status === 'done') done.add(id)
  log(`${id}: ${r.status} (${results.length} finished, ${running.size} running)`)
}
const left = pending.filter(t => !results.some(r => r.id === t.id)).map(t => t.id)
log(`batch over: ${results.filter(r => r.status === 'done').length} done, ${results.filter(r => r.status !== 'done').length} need attention, ${left.length} not started`)
return { results, not_started: left.length }
