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
const MAX_FIX = 2

const PLAN = { type: 'object', properties: {
  plan_path: { type: 'string' }, ready: { type: 'boolean' }, blocker: { type: 'string' },
  extra_paths: { type: 'array', items: { type: 'string' } } }, required: ['plan_path', 'ready'] }
const IMPL = { type: 'object', properties: {
  commits: { type: 'array', items: { type: 'string' } },
  checks: { type: 'array', items: { type: 'object', properties: { cmd: { type: 'string' }, ok: { type: 'boolean' }, summary: { type: 'string' } }, required: ['cmd', 'ok'] } },
  deviations: { type: 'string' }, blocker: { type: 'string' } }, required: ['commits', 'checks'] }
const REV = { type: 'object', properties: {
  verdict: { type: 'string', enum: ['pass', 'fix'] },
  findings: { type: 'array', maxItems: 12, items: { type: 'object', properties: {
    sev: { type: 'string', enum: ['blocker', 'serious', 'minor'] }, file: { type: 'string' }, issue: { type: 'string' }, fix: { type: 'string' } },
    required: ['sev', 'issue'] } } }, required: ['verdict', 'findings'] }

const RULES = `Ground rules (beta workspace ${ROOT}; repos are siblings there, each on branch plugin-beta, craft-plugins on main):
- Spec brief for your task: run \`python3 ${B}/scripts/brief.py --task <ID>\`. Spec records are the source of truth; architecture docs are in ${B}/../architecture-v3 (grep them, never read whole).
- Local builds: only \`${B}/bin/lcargo\` with check, clippy, test or run scoped to one crate (-p or --manifest-path). Never plain cargo build, --workspace or --release. Mac-only, targeted, cheap checks.
- Other agents edit other paths of the same repos at the same time. Touch only your task's paths plus the minimum registration edits (workspace Cargo.toml members, mod lines, lib exports); never revert, reformat, stash, reset or checkout files you did not change. Format only your own files (rustfmt <files>). If a build fails in a file you do not own, wait 2 minutes and retry once, then report it.
- Code: no code comments (rustdoc only in craft-extensions crates/guest). Simple, deep modules, one authority per behaviour, the right call is the only call. Tests call code as users do and assert literal results. Fail closed. Follow the engineering rules in the repo AGENTS.md.
- Git: \`git add <explicit paths>\` then \`git -c user.name='Arnav Hiwarkar' -c user.email='arnav-hiwarkar@users.noreply.github.com' commit -m "<ID>: <short summary> [skip ci]" -m "Co-Authored-By: Claude Opus 5.5 <noreply@anthropic.com>" -- <explicit paths>\`. If .git/index.lock exists, wait 5 s and retry. Never push, never amend others' commits, never use storytold remotes.`

const brief = t => `Task ${t.id} in repo ${t.repo}:\n${JSON.stringify(t)}`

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
  const plan = t.size === 'S' ? { plan_path: '(none: small task; plan it yourself from the spec brief and goal)', ready: true } : await agent(`${brief(t)}

You are the senior engineer planning this task. Read the spec brief and the existing code it touches (targeted reads). Write a concrete implementation plan to ${B}/plans/${t.id}.md, at most 150 lines: the design and why it is the simplest correct one, exact files and public types/functions with signatures, how it plugs into existing code and what old code it replaces or deletes, the tests to write (names and literal assertions), and the exact scoped check commands. Resolve open design questions yourself with senior judgment; do not defer capability. If a dependency the task needs truly does not exist yet, set ready=false and name it in blocker. List any paths beyond the task's paths you must touch in extra_paths.

${RULES}`, { label: `plan:${L}`, phase: 'Plan', effort: 'high', schema: PLAN })
  if (!plan) return { id: t.id, status: 'failed', stage: 'plan' }
  if (!plan.ready) return { id: t.id, status: 'blocked', blocker: plan.blocker || '' }

  let impl = await agent(`${brief(t)}

Implement this task by following the plan at ${plan.plan_path} (you may improve it where the code shows a better way; record deviations). Work test-first: write the failing tests, then the code. Run the plan's scoped checks plus clippy -D warnings on the crates you changed and \`cargo xtask comments\` via lcargo where the repo has it. Commit when green. Report every check you ran with its result.

${RULES}`, { label: `impl:${L}`, phase: 'Implement', effort: 'medium', schema: IMPL })
  if (!impl) return { id: t.id, status: 'failed', stage: 'implement' }
  const commits = [...impl.commits]
  if (impl.blocker && !commits.length) return { id: t.id, status: 'blocked', blocker: impl.blocker }

  let rev = null
  for (let i = 0; i <= MAX_FIX; i++) {
    rev = await agent(`${brief(t)}

Review the implementation of this task. Commits: ${commits.join(' ') || '(none reported; inspect git log in the repo for ' + t.id + ')'}. Plan: ${plan.plan_path}. Implementer's reported checks: ${JSON.stringify(impl.checks).slice(0, 1500)}. Deviations: ${impl.deviations || 'none'}.
Read the diff (git show), the plan and the spec brief. Rerun the task's scoped tests yourself. Judge: does it meet the goal, accept items and spec contracts; is it correct under edge cases, concurrency and failure; is it the simplest maintainable design; any code comments, dead code, silent clamping, untested paths or tests that would pass on empty output; does it break callers elsewhere. Only real, specific issues with a concrete fix. verdict=fix if any blocker or serious finding, else pass. Do not edit files.

${RULES}`, { label: `review${i}:${L}`, phase: 'Review', effort: 'high', schema: REV })
    if (!rev) break
    const serious = rev.findings.filter(f => f.sev !== 'minor')
    if (rev.verdict === 'pass' || !serious.length || i === MAX_FIX) break
    const fix = await agent(`${brief(t)}

A reviewer found these issues in your task's commits (${commits.join(' ')}). Fix every blocker and serious one, and the minor ones that are cheap. Rerun the scoped checks and commit.
${JSON.stringify(rev.findings)}

${RULES}`, { label: `fix${i}:${L}`, phase: 'Fix', effort: 'medium', schema: IMPL })
    if (!fix) break
    commits.push(...fix.commits)
  }
  const open = rev ? rev.findings.filter(f => f.sev !== 'minor') : [{ sev: 'serious', issue: 'review did not complete' }]
  const minor = rev ? rev.findings.filter(f => f.sev === 'minor') : []
  return { id: t.id, status: rev && (rev.verdict === 'pass' || !open.length) ? 'done' : 'attention', commits, open, minor }
}

const tasks = args.tasks
const done = new Set(tasks.filter(t => t.status === 'done').map(t => t.id))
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
