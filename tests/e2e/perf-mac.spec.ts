import { expect, test } from '@playwright/test';
import { execFile } from 'node:child_process';
import { mkdirSync } from 'node:fs';
import { join } from 'node:path';
import { promisify } from 'node:util';
import { activeEditor, expectNewTabSelected, launch, runCommand, waitForEditor, type AppFixture } from './fixtures';

// Measurements for the macOS performance work. Nothing is asserted: the numbers are printed as PERF lines, the same way
// tests/integration/perf.test.ts does it, so a change can be compared with the run before it.
test.skip(process.platform !== 'darwin', 'macOS measurements');
test.skip(!!process.env['ARCTRI_E2E_TAURI'], 'reads Chromium counters; the Tauri app is measured with its bench build');

const WINDOW_MS = Number(process.env['ARCTRI_PERF_MS'] ?? 15_000);

test('idle cost: animations, frames and CPU of a window that is doing nothing', async () => {
  test.setTimeout(180_000);
  const f = await launch();
  const { page, app } = f;
  try {
    await waitForEditor(page, 60_000);
    const cdp = await page.context().newCDPSession(page);
    await cdp.send('Performance.enable');
    const metrics = async () => Object.fromEntries((await cdp.send('Performance.getMetrics')).metrics.map((m) => [m.name, m.value]));
    const cpu = () => app.evaluate(({ app: a }) => a.getAppMetrics().map((m) => ({ type: m.type, cpu: m.cpu.percentCPUUsage })));

    const anims = await page.evaluate(() =>
      document.getAnimations().map((a) => {
        const t = (a as CSSAnimation).effect?.target as Element | null;
        return { name: (a as CSSAnimation).animationName ?? a.constructor.name, state: a.playState, el: t ? `${t.tagName.toLowerCase()}.${String(t.getAttribute('class')).slice(0, 60)}` : '' };
      })
    );
    console.log(`PERF idle animations=${JSON.stringify(anims)}`);

    const m0 = await metrics();
    await cpu();
    await page.waitForTimeout(WINDOW_MS);
    const m1 = await metrics();
    const procs = await cpu();
    const sec = WINDOW_MS / 1000;
    // counted after the CPU window, never during it: asking for frames makes the page produce them
    await page.evaluate(() => {
      const w = window as unknown as { __frames: number };
      w.__frames = 0;
      const tick = () => {
        w.__frames++;
        requestAnimationFrame(tick);
      };
      requestAnimationFrame(tick);
    });
    await page.waitForTimeout(WINDOW_MS);
    const frames = await page.evaluate(() => (window as unknown as { __frames: number }).__frames);
    const d = (k: string) => ((m1[k] ?? 0) - (m0[k] ?? 0)) / sec;
    console.log(
      `PERF idle seconds=${sec} fps=${(frames / sec).toFixed(1)} taskMsPerSec=${(d('TaskDuration') * 1000).toFixed(1)} scriptMsPerSec=${(d('ScriptDuration') * 1000).toFixed(1)} ` +
        `layoutPerSec=${d('LayoutCount').toFixed(1)} recalcPerSec=${d('RecalcStyleCount').toFixed(1)} cpu=${JSON.stringify(procs)}`
    );
  } finally {
    await app.close().catch(() => undefined);
  }
});

test('tab cost: opening a tab, and switching between two', async () => {
  test.setTimeout(180_000);
  const f = await launch();
  const { page, app } = f;
  try {
    await waitForEditor(page, 60_000);
    const tabs = page.locator('[role="tab"][data-tab-kind="session"]');
    const t0 = Date.now();
    await page.keyboard.press('Meta+t');
    await tabs.nth(1).waitFor();
    await waitForEditor(page, 60_000);
    console.log(`PERF new-tab-to-prompt ms=${Date.now() - t0}`);

    const frame = () => page.evaluate(() => new Promise<void>((r) => requestAnimationFrame(() => requestAnimationFrame(() => r()))));
    const samples: number[] = [];
    for (let i = 0; i < 12; i++) {
      const t = performance.now();
      await tabs.nth(i % 2).click();
      await frame();
      samples.push(performance.now() - t);
    }
    samples.sort((a, b) => a - b);
    console.log(`PERF tab-switch median=${samples[6]!.toFixed(0)}ms p95=${samples[11]!.toFixed(0)}ms`);
  } finally {
    await app.close().catch(() => undefined);
  }
});

// The scenarios every build is compared in (Electron here, Tauri and GPUI through ARCTRI_BENCH_*), measured from
// outside by scripts/measure-app.mjs. Minutes long, so only on request: ARCTRI_PERF_SCENARIOS=1. Set ARCTRI_E2E_EXE
// to a packaged app for release numbers, and keep the window visible and the machine quiet.
test.describe('standard scenarios', () => {
  test.skip(!process.env['ARCTRI_PERF_SCENARIOS'], 'set ARCTRI_PERF_SCENARIOS=1');

  // long enough for background tabs to give up their WebGL context (60 s)
  const SETTLE_S = Number(process.env['ARCTRI_PERF_SETTLE_S'] ?? 70);
  const OUT = process.env['ARCTRI_PERF_OUT'] ?? join('poc', 'rust-ui', 'output');
  const FIXTURE = join(process.cwd(), 'poc', 'rust-ui', 'bench', 'stream.sh');
  const SESSION_TAB = '[role="tab"][data-tab-kind="session"]';

  async function start(tabs: number, command?: string): Promise<AppFixture> {
    const f = await launch();
    await f.app.evaluate(({ BrowserWindow }) => BrowserWindow.getAllWindows()[0]!.setContentSize(1200, 800));
    for (let i = 0; i < tabs; i++) {
      if (i > 0) {
        await f.page.keyboard.press('Meta+t');
        await expectNewTabSelected(f.page, i + 1);
      }
      await waitForEditor(f.page, 60_000);
      if (command) {
        await runCommand(f.page, command);
        await expect(activeEditor(f.page)).toBeHidden();
      }
    }
    return f;
  }

  async function measure(f: AppFixture, name: string): Promise<void> {
    await f.page.waitForTimeout(SETTLE_S * 1000);
    mkdirSync(OUT, { recursive: true });
    const bundle = process.env['ARCTRI_PERF_APP'];
    const { stdout } = await promisify(execFile)(process.execPath, [
      join('scripts', 'measure-app.mjs'),
      ...['--pid', String(f.app.process().pid)],
      ...['--window', String(WINDOW_MS / 1000)],
      ...['--label', `electron ${name}`],
      ...['--json', join(OUT, `electron-${name}.json`)],
      ...(bundle ? ['--app', bundle] : [])
    ]);
    console.log(stdout);
  }

  const scenario = (title: string, body: () => Promise<void>) =>
    test(title, async () => {
      test.setTimeout(600_000);
      await body();
    });

  async function measured(name: string, tabs: number, command?: string, prepare?: (f: AppFixture) => Promise<void>): Promise<void> {
    const f = await start(tabs, command);
    try {
      await prepare?.(f);
      await measure(f, name);
      // a fixture that died would have brought the prompt back, and the numbers would be of an idle app
      if (command) await expect(activeEditor(f.page)).toBeHidden();
    } finally {
      await f.app.close().catch(() => undefined);
    }
  }

  scenario('idle: one tab at its prompt', () => measured('idle', 1));

  scenario('four tabs running the fixture', () => measured('stream', 4, `sh '${FIXTURE}'`));

  scenario('switching between four tabs running the fixture', () =>
    measured('switch', 4, `sh '${FIXTURE}'`, async ({ page }) => {
      // the same pace as ARCTRI_BENCH_SWITCH_MS=1000, from inside the page so that no driver work is measured
      await page.evaluate((selector) => {
        let i = 0;
        const w = window as unknown as { __shown: Set<number> };
        w.__shown = new Set();
        setInterval(() => {
          const tabs = [...document.querySelectorAll<HTMLElement>(selector)];
          // Enter on a tab is how the app itself activates one (a plain click() does not: it switches on pointer down)
          tabs[i++ % tabs.length]!.dispatchEvent(new KeyboardEvent('keydown', { key: 'Enter', bubbles: true }));
          requestIdleCallback(() => w.__shown.add(tabs.findIndex((t) => t.getAttribute('aria-selected') === 'true')));
        }, 1000);
      }, SESSION_TAB);
      await expect.poll(() => page.evaluate(() => (window as unknown as { __shown: Set<number> }).__shown.size), { timeout: 10_000 }).toBe(4);
    })
  );

  // Start-up has no ARCTRI_READY line here; the nearest moment is the first prompt, timed from the creation of the
  // main process (to within the polling interval of the check).
  scenario('start-up to the first prompt', async () => {
    const samples: number[] = [];
    for (let i = 0; i < 5; i++) {
      const f = await launch();
      try {
        await waitForEditor(f.page, 60_000);
        samples.push(await f.app.evaluate(() => Date.now() - process.getCreationTime()!));
      } finally {
        await f.app.close().catch(() => undefined);
      }
    }
    samples.sort((a, b) => a - b);
    console.log(`PERF startup-to-prompt median=${samples[2]!.toFixed(0)}ms all=${samples.map((n) => n.toFixed(0)).join()}`);
  });
});
