/**
 * The end-to-end suite against the Tauri app (`ARCTRI_E2E_TAURI=1`). No driver reaches a WKWebView, so a debug build with
 * the `e2e` feature serves its page over loopback and Playwright's WebKit runs it: the same engine, the real backend,
 * no native window. Specs keep their Electron shape; `app` answers the few main-process calls they make.
 *
 * Build first: npm run tauri:web && cargo build -p arctri-shell --features e2e
 */
import { webkit, type ElectronApplication, type Locator, type Page } from '@playwright/test';
import { spawn, type ChildProcess } from 'node:child_process';
import { existsSync, readFileSync, writeFileSync } from 'node:fs';
import { join, resolve } from 'node:path';

/** The window of a fresh profile (1100 x 700) seen through the default interface zoom of 110%. */
const SCALE = 1.1;
const view = (width: number, height: number) => ({ width: Math.round(width / SCALE), height: Math.round(height / SCALE) });

function executable(): string {
  const target = process.env['CARGO_TARGET_DIR'] ?? resolve(process.cwd(), 'target');
  const exe = process.env['ARCTRI_E2E_EXE'] ?? join(target, 'debug', process.platform === 'win32' ? 'Arctri.exe' : 'Arctri');
  if (!existsSync(exe)) throw new Error(`no app at ${exe}; build it with: cargo build -p arctri-shell --features e2e`);
  return exe;
}

const bridgeUrl = (child: ChildProcess): Promise<string> =>
  new Promise((ready, fail) => {
    const timer = setTimeout(() => fail(new Error('the app did not open its test bridge')), 30_000);
    let buffer = '';
    child.stdout!.on('data', (chunk: Buffer) => {
      buffer += chunk.toString();
      const url = /^ARCTRI_BRIDGE (\S+)$/m.exec(buffer)?.[1];
      if (!url) return;
      clearTimeout(timer);
      ready(url);
    });
    child.once('exit', (code) => fail(new Error(`the app exited (${code}) before its test bridge opened`)));
  });

export async function launchTauri(env: Record<string, string>): Promise<{ app: ElectronApplication; page: Page }> {
  const child = spawn(executable(), [], { env: { ...env, ARCTRI_E2E_BRIDGE: '0' }, stdio: ['ignore', 'pipe', 'inherit'] });
  const url = await bridgeUrl(child);
  const exited = new Promise<void>((done) => child.once('exit', () => done()));
  const browser = await webkit.launch();
  const page = await browser.newPage({ viewport: view(1100, 700) });
  // A real window keeps the page's web storage between runs. Here each run has a new browser and a new port, so it is
  // carried over beside the profile.
  const stored = join(env['ARCTRI_USER_DATA']!, 'bridge-web-storage.json');
  if (existsSync(stored)) {
    await page.addInitScript((items: Record<string, string>) => {
      for (const [key, value] of Object.entries(items)) if (localStorage.getItem(key) === null) localStorage.setItem(key, value);
    }, JSON.parse(readFileSync(stored, 'utf8')) as Record<string, string>);
  }

  const control = async (op: 'quit' | 'clipboard'): Promise<unknown> => {
    const to = new URL(url);
    const response = await fetch(new URL('/__control', to), {
      method: 'POST',
      headers: { 'x-arctri-token': to.searchParams.get('token')! },
      body: JSON.stringify({ op })
    });
    return response.json();
  };
  const resize = (width: number, height: number) => page.setViewportSize(view(width, height));
  const window = { setSize: resize, setContentSize: resize };
  const electron = {
    app: { quit: () => control('quit') },
    clipboard: { readText: () => control('clipboard') },
    BrowserWindow: { getAllWindows: () => [window] }
  };

  const app = {
    evaluate: async (fn: (modules: typeof electron, arg?: unknown) => unknown, arg?: unknown) => fn(electron, arg),
    firstWindow: async () => page,
    process: () => child,
    close: async () => {
      if (child.exitCode === null) {
        // closing a real window unloads the page, which saves what it holds
        await page.evaluate(() => globalThis.dispatchEvent(new Event('pagehide'))).catch(() => undefined);
        const items = await page.evaluate(() => JSON.stringify(localStorage)).catch(() => undefined);
        if (items) writeFileSync(stored, items);
        await control('quit').catch(() => undefined);
        const hard = setTimeout(() => child.kill('SIGKILL'), 10_000);
        await exited;
        clearTimeout(hard);
      }
      await browser.close();
    }
  } as unknown as ElectronApplication;

  // WebKit delivers `dragover` only for moves made after the drag has begun, and the drop zones appear when it
  // begins; a person's pointer moves many times, a single synthetic move does not
  const locators = Object.getPrototypeOf(page.locator('body')) as { dragTo: Locator['dragTo']; patched?: boolean };
  if (!locators.patched) {
    const dragTo = locators.dragTo;
    locators.dragTo = function (this: Locator, target, options) {
      return dragTo.call(this, target, { steps: 8, ...options });
    };
    locators.patched = true;
  }
  await page.goto(url);
  // Electron's first window is well under way when a spec gets it; here the page has only just been asked for
  await page.waitForFunction(() => '__arctriTest' in globalThis, undefined, { timeout: 30_000 });
  return { app, page };
}
