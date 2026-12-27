import { $, sleep, type Subprocess } from "bun";
import { cp, mkdtemp, rm } from "node:fs/promises";
import { tmpdir } from "node:os";
import { join } from "node:path";

const repo = join(import.meta.dir, "../..");
const PATIENCE_MS = 5000;

/** Builds the server and the web app as they are now, and gives where they are. */
let built: Promise<{ server: string; web: string }> | undefined;
function build(): Promise<{ server: string; web: string }> {
  built ??= (async () => {
    const web = await mkdtemp(join(tmpdir(), "pinax-web-"));
    process.on("exit", () => Bun.spawnSync(["rm", "-rf", web]));
    await $`cargo build --quiet --package pinax`.cwd(repo);
    await $`bunx vite build --logLevel error --outDir ${web}`.cwd(join(repo, "web"));
    return { server: join(repo, "target/debug/pinax"), web };
  })();
  return built;
}

/** What the page can be asked for, as a function that runs in it. */
type InPage<T, A extends unknown[]> = (...args: A) => T | Promise<T>;

/** A server on its own copy of the fixture library, and a browser page that shows it. */
export class Pinax implements AsyncDisposable {
  private constructor(
    readonly library: string,
    private readonly origin: string,
    private readonly server: Subprocess,
    private readonly view: Bun.WebView,
  ) {}

  /** Opens a page. `prepare` may change the library before the server reads it. */
  static async open(
    hash: string,
    { width = 1280, prepare = async (_library: string): Promise<void> => {} } = {},
  ): Promise<Pinax> {
    const { server, web } = await build();
    const library = await mkdtemp(join(tmpdir(), "pinax-library-"));
    await cp(join(repo, "fixtures/library"), library, { recursive: true });
    await prepare(library);

    const probe = Bun.serve({ port: 0, fetch: () => new Response() });
    const origin = `http://127.0.0.1:${probe.port}`;
    await probe.stop(true);
    const args = ["--library", library, "serve", "--bind", new URL(origin).host, "--web-dir", web];
    const process = Bun.spawn([server, ...args], { stdout: "ignore", stderr: "inherit" });
    const start = performance.now();
    while (!(await fetch(`${origin}/api/v1/health`).catch(() => null))?.ok) {
      if (performance.now() - start > PATIENCE_MS) throw new Error("the server did not start");
      await sleep(20);
    }

    const view = new Bun.WebView({ width, height: 850 });
    const pinax = new Pinax(library, origin, process, view);
    await view.navigate(`${origin}/${hash}`);
    return pinax;
  }

  async [Symbol.asyncDispose](): Promise<void> {
    this.view.close();
    this.server.kill();
    await this.server.exited;
    await rm(this.library, { recursive: true, force: true });
  }

  /** Runs a function in the page. It sees only what it is given. */
  ask<T, A extends unknown[]>(fn: InPage<T, A>, ...args: A): Promise<T> {
    return this.view.evaluate<T>(`(${fn.toString()})(...${JSON.stringify(args)})`);
  }

  /** Leads to another page, which `see` can wait for. */
  go(hash: string): Promise<void> {
    return this.ask((to) => void (location.hash = to), hash);
  }

  back(): Promise<void> {
    return this.view.goBack();
  }

  reload(): Promise<void> {
    return this.view.reload();
  }

  resize(width: number, height: number): Promise<void> {
    return this.view.resize(width, height);
  }

  /** Clicks what a selector finds, as a reader would: where it shows, with nothing over it. */
  async click(selector: string): Promise<void> {
    await this.until(`${selector} is there`, () =>
      this.ask((wanted) => {
        const found = document.querySelector(wanted);
        found?.scrollIntoView({ block: "center", behavior: "instant" });
        return found !== null;
      }, selector),
    );
    await this.view.click(selector, { timeout: PATIENCE_MS });
  }

  /** Presses on a word of the text a selector finds, where it stands on the page. */
  async tap(selector: string, word: string): Promise<void> {
    const [x, y] = await this.ask(
      (wanted, word) => {
        const host = document.querySelector(wanted)!;
        host.scrollIntoView({ block: "center", behavior: "instant" });
        const texts = document.createTreeWalker(host, NodeFilter.SHOW_TEXT);
        let node = texts.nextNode();
        while (node && !node.textContent!.includes(word)) node = texts.nextNode();
        const at = node!.textContent!.indexOf(word);
        const range = document.createRange();
        range.setStart(node!, at);
        range.setEnd(node!, at + word.length);
        const box = range.getClientRects()[0]!;
        return [box.x + box.width / 2, box.y + box.height / 2] as const;
      },
      selector,
      word,
    );
    await this.view.click(x, y);
  }

  /** Empties the field a selector finds, and types into it. */
  async fill(selector: string, text: string): Promise<void> {
    await this.click(selector);
    await this.ask((found) => document.querySelector<HTMLInputElement>(found)!.select(), selector);
    await this.view.type(text);
  }

  press(key: Bun.WebView.VirtualKey): Promise<void> {
    return this.view.press(key);
  }

  /** The words on screen in what a selector finds, or an empty text when nothing shows. */
  text(selector: string): Promise<string> {
    return this.ask((wanted) => {
      const shown = [...document.querySelectorAll<HTMLElement>(wanted)].filter((el) =>
        el.checkVisibility(),
      );
      return shown.map((el) => el.innerText.replace(/\s+/g, " ").trim()).join(" | ");
    }, selector);
  }

  /** Waits for words to show, or with `isGone`, to be gone. */
  see(selector: string, words: string, isGone = false): Promise<void> {
    return this.until(
      `${selector} ${isGone ? "no longer has" : "has"} “${words}”`,
      async () => (await this.text(selector)).includes(words) !== isGone,
    );
  }

  /** Waits for something else to be so. */
  async until(what: string, isSo: () => Promise<boolean>): Promise<void> {
    const start = performance.now();
    while (!(await isSo())) {
      if (performance.now() - start > PATIENCE_MS) {
        throw new Error(`waited in vain until ${what}; the page says “${await this.text("#app")}”`);
      }
      await sleep(20);
    }
  }
}
