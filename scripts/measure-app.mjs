#!/usr/bin/env node
// Measures an app from outside, so that Electron, Tauri and GPUI builds are judged the same way (macOS only).
//
//   node scripts/measure-app.mjs --pid <root pid>            an app that is already running in the wanted state
//   node scripts/measure-app.mjs --launch <executable>       start it, wait for ARCTRI_READY, measure, stop it
//
//   --app <path.app>   also report the size of the bundle          --window <s>    CPU window per round (15)
//   --rounds <n>       rounds, the median counts (3)               --settle <s>    wait after ready with --launch (70)
//   --launches <n>     with --launch: start-up is the median of n starts (1)
//   --label <text>     name in the output                          --json <file>   write the JSON there
//
// Counted: the root process and its descendants, plus the WebKit processes a webview app causes (launchd starts
// them, so they are found by the "responsible process" and their start time). Not counted: whatever runs inside the
// app's terminals (another controlling terminal) and shells. WindowServer is not counted either.
// CPU is the CPU time used in the window over its length; 100 % is one core. Memory is `footprint`.

import { execFileSync, spawn } from 'node:child_process';
import { mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { basename, join } from 'node:path';
import { parseArgs } from 'node:util';

const { values: opt } = parseArgs({
  options: {
    pid: { type: 'string' },
    launch: { type: 'string' },
    app: { type: 'string' },
    window: { type: 'string', default: '15' },
    rounds: { type: 'string', default: '3' },
    settle: { type: 'string', default: '70' },
    launches: { type: 'string', default: '1' },
    label: { type: 'string' },
    json: { type: 'string' }
  }
});

const fail = (message) => {
  console.error(message);
  process.exit(1);
};
if (process.platform !== 'darwin') fail('measure-app.mjs works on macOS only');
if (!opt.pid === !opt.launch) fail('give exactly one of --pid <pid> or --launch <executable>');

const SHELLS = new Set(['sh', 'bash', 'zsh', 'fish', 'dash', 'tcsh', 'csh', 'login', 'sleep']);
const sleep = (ms) => new Promise((resolve) => setTimeout(resolve, ms));
const run = (cmd, args) => execFileSync(cmd, args, { encoding: 'utf8', env: { ...process.env, LC_ALL: 'C' }, maxBuffer: 64 * 1024 * 1024 });
const median = (list) => {
  const s = [...list].sort((a, b) => a - b);
  return s.length % 2 ? s[(s.length - 1) / 2] : (s[s.length / 2 - 1] + s[s.length / 2]) / 2;
};

/** "[h:]m:ss.cc" to seconds. */
const seconds = (time) => time.split(':').reduce((sum, part) => sum * 60 + Number(part), 0);

function processes() {
  const out = run('ps', ['-axo', 'pid=,ppid=,tty=,time=,lstart=,comm=']);
  const all = new Map();
  for (const line of out.split('\n')) {
    const m = /^\s*(\d+)\s+(\d+)\s+(\S+)\s+([\d:.]+)\s+(\w{3}\s+\w{3}\s+\d+\s+[\d:]+\s+\d{4})\s+(.*)$/.exec(line);
    if (!m) continue;
    all.set(Number(m[1]), {
      pid: Number(m[1]),
      ppid: Number(m[2]),
      tty: m[3],
      cpu: seconds(m[4]),
      started: Date.parse(m[5]),
      path: m[6]
    });
  }
  return all;
}

/** pid -> the process macOS holds responsible for it (the app, or the terminal the app was started from). */
function responsible(pids) {
  const code = 'import ctypes,sys\nf=ctypes.CDLL(None).responsibility_get_pid_responsible_for_pid\nfor p in sys.argv[1:]: print(p, f(int(p)))';
  const out = run('/usr/bin/python3', ['-I', '-c', code, ...pids.map(String)]);
  return new Map(out.trim().split('\n').map((line) => line.split(' ').map(Number)));
}

/** The processes of the app rooted at `root`. `before` holds pids that existed before it was launched. */
function appProcesses(root, before) {
  const all = processes();
  const top = all.get(root);
  if (!top) fail(`process ${root} is not running`);
  const found = [];
  const walk = (proc) => {
    found.push(proc);
    for (const child of all.values()) {
      if (child.ppid !== proc.pid) continue;
      const inTerminal = child.tty !== '??' && child.tty !== top.tty;
      if (inTerminal || SHELLS.has(basename(child.path).replace(/^-/, ''))) continue;
      walk(child);
    }
  };
  walk(top);
  const webkit = [...all.values()].filter(
    (p) => p.path.includes('/com.apple.WebKit.') && p.started >= top.started && !before?.has(p.pid) && !found.includes(p)
  );
  if (webkit.length) {
    const owner = responsible([root, ...webkit.map((p) => p.pid)]);
    found.push(...webkit.filter((p) => owner.get(p.pid) === owner.get(root) || owner.get(p.pid) === root));
  }
  return found;
}

function footprint(pids) {
  const dir = mkdtempSync(join(tmpdir(), 'arctri-footprint-'));
  try {
    const file = join(dir, 'footprint.json');
    execFileSync('/usr/bin/footprint', ['-j', file, ...pids.flatMap((p) => ['-p', String(p)])], { stdio: 'pipe' });
    const data = JSON.parse(readFileSync(file, 'utf8'));
    return { total: data['total footprint'], of: new Map(data.processes.map((p) => [p.pid, p.footprint])) };
  } finally {
    rmSync(dir, { recursive: true, force: true });
  }
}

async function measure(root, before) {
  const rounds = [];
  for (let i = 0; i < Number(opt.rounds); i++) {
    const from = appProcesses(root, before);
    const t0 = process.hrtime.bigint();
    await sleep(Number(opt.window) * 1000);
    const to = appProcesses(root, before);
    const elapsed = Number(process.hrtime.bigint() - t0) / 1e9;
    const memory = footprint(to.map((p) => p.pid));
    const earlier = new Map(from.map((p) => [p.pid, p.cpu]));
    rounds.push({
      seconds: elapsed,
      // a process that appeared during the window used all of its CPU time in it; one that vanished is lost
      gone: from.filter((p) => !to.some((q) => q.pid === p.pid)).length,
      footprintTotal: memory.total,
      processes: to.map((p) => ({
        pid: p.pid,
        name: basename(p.path),
        cpu: (Math.max(0, p.cpu - (earlier.get(p.pid) ?? 0)) / elapsed) * 100,
        footprint: memory.of.get(p.pid) ?? 0
      }))
    });
    console.error(`round ${i + 1}/${opt.rounds} done`);
  }
  return rounds;
}

/** Starts the app and resolves once it says its first terminal has drawn. */
function start() {
  const spawned = process.hrtime.bigint();
  const child = spawn(opt.launch, [], { stdio: ['ignore', 'pipe', 'inherit'] });
  return new Promise((resolve, reject) => {
    const timer = setTimeout(() => {
      child.kill('SIGKILL');
      reject(new Error('the app did not print ARCTRI_READY within 60 s'));
    }, 60_000);
    let buffer = '';
    child.stdout.on('data', (chunk) => {
      buffer += chunk;
      const lines = buffer.split('\n');
      buffer = lines.pop();
      for (const line of lines) {
        console.error(`app: ${line}`);
        const m = /^ARCTRI_READY (\d+)/.exec(line);
        if (!m) continue;
        clearTimeout(timer);
        resolve({ child, readyMs: Number(m[1]), wallMs: Number(process.hrtime.bigint() - spawned) / 1e6 });
      }
    });
    child.on('error', reject);
    child.on('exit', (code, signal) => reject(new Error(`the app exited (${signal ?? code}) before it was ready`)));
  });
}

async function stop(child) {
  if (child.exitCode !== null || child.signalCode !== null) return;
  const exited = new Promise((resolve) => child.once('exit', resolve));
  child.kill('SIGTERM');
  const hard = setTimeout(() => child.kill('SIGKILL'), 5000);
  await exited;
  clearTimeout(hard);
}

let startup;
let rounds;
if (opt.launch) {
  const starts = [];
  for (let i = 0; i < Number(opt.launches); i++) {
    const last = i === Number(opt.launches) - 1;
    const before = new Set(processes().keys());
    const app = await start();
    starts.push({ readyMs: app.readyMs, wallMs: Math.round(app.wallMs) });
    try {
      if (last) {
        await sleep(Number(opt.settle) * 1000);
        rounds = await measure(app.child.pid, before);
      }
    } finally {
      await stop(app.child);
    }
    if (!last) await sleep(3000);
  }
  startup = { readyMs: median(starts.map((s) => s.readyMs)), wallMs: median(starts.map((s) => s.wallMs)), starts };
} else {
  rounds = await measure(Number(opt.pid));
}

const pids = [...new Set(rounds.flatMap((r) => r.processes.map((p) => p.pid)))];
const perProcess = pids.map((pid) => {
  const seen = rounds.map((r) => r.processes.find((p) => p.pid === pid)).filter(Boolean);
  return { pid, name: seen[0].name, cpu: median(seen.map((p) => p.cpu)), footprint: median(seen.map((p) => p.footprint)) };
});
const result = {
  label: opt.label ?? (opt.launch ? basename(opt.launch) : `pid ${opt.pid}`),
  date: new Date().toISOString(),
  windowSeconds: Number(opt.window),
  total: {
    cpu: median(rounds.map((r) => r.processes.reduce((sum, p) => sum + p.cpu, 0))),
    footprint: median(rounds.map((r) => r.footprintTotal))
  },
  startup,
  appBytes: opt.app ? Number(run('du', ['-sk', opt.app]).split('\t')[0]) * 1024 : undefined,
  processes: perProcess,
  rounds
};

const mb = (bytes) => `${(bytes / 1024 / 1024).toFixed(1)} MB`;
const row = (name, cpu, memory) => `${name.padEnd(40)}${cpu.padStart(9)}${memory.padStart(12)}`;
const table = [
  `== ${result.label}`,
  row('process', 'CPU %', 'footprint'),
  ...perProcess.map((p) => row(`${p.name.slice(0, 32)} ${p.pid}`, p.cpu.toFixed(1), mb(p.footprint))),
  row('total', result.total.cpu.toFixed(1), mb(result.total.footprint)),
  ...(startup ? [`ready ${startup.readyMs} ms after process start, ${startup.wallMs} ms after spawn (median of ${startup.starts.length})`] : []),
  ...(result.appBytes ? [`app size ${mb(result.appBytes)}`] : [])
].join('\n');

if (opt.json) {
  writeFileSync(opt.json, `${JSON.stringify(result, null, 2)}\n`);
  console.log(table);
} else {
  console.error(table);
  console.log(JSON.stringify(result, null, 2));
}
