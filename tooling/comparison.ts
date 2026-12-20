import { execFileSync } from "node:child_process";
import { createHash } from "node:crypto";
import { mkdir, readFile, writeFile } from "node:fs/promises";
import { dirname, join, resolve } from "node:path";
import { setTimeout as delay } from "node:timers/promises";

interface BrowserPage {
  send(method: string, params?: object): Promise<any>;
  evaluate<T>(expression: string): Promise<T>;
}

export interface Comparison {
  revision: string;
  wasm: string;
  adapter: string;
  browser: string;
  software: boolean;
  frames: Record<string, string[]>;
}

export async function verifyAdapter(
  page: BrowserPage,
  base: string,
  wasmPath: string,
  browser: string,
  headless: boolean
): Promise<Comparison> {
  const wasm = createHash("sha256")
    .update(await readFile(wasmPath))
    .digest("hex");
  await page.send("Network.enable");
  await page.send("Network.setBlockedURLs", { urls: ["https://*"] });
  await page.send("Network.setCacheDisabled", { cacheDisabled: true });
  await page.send("Page.navigate", { url: base + "/compare.html?mode=rs&bench&verify" });
  for (let i = 0; i < 300; i++) {
    if (await page.evaluate("!!window.rendererHash && !!window.rendererGPU").catch(() => false)) break;
    await delay(100);
  }
  if ((await page.evaluate("window.rendererHash")) !== wasm)
    throw new Error("Renderer did not load the expected Wasm. Rebuild core-rs and check the demo.");
  const gpu = await page.evaluate<Pick<Comparison, "adapter" | "software">>("window.rendererGPU");
  if (!gpu) throw new Error("WebGPU adapter unavailable");
  const { adapter, software } = gpu;
  if (software && !headless)
    throw new Error("Hardware unavailable (" + adapter + "). Use --headless for software validation.");
  console.log("WebGPU", adapter, software || headless ? "(validation only)" : "(hardware)");
  const git = (...args: string[]) => execFileSync("git", args, { encoding: "utf8" }).trim();
  const revision = git("rev-parse", "HEAD") + (git("status", "--porcelain") ? "+dirty" : "");
  return { revision, adapter, software: software || headless, browser, wasm, frames: {} };
}

export async function captureFrames(
  page: BrowserPage,
  base: string,
  times: number[],
  query: (t: number) => URLSearchParams,
  comparison: Comparison,
  stages?: string
) {
  const frames: string[] = [];
  for (const t of times) {
    const search = "?" + query(t);
    await page.send("Page.navigate", { url: base + "/compare.html" + search });
    const ready = `location.search===${JSON.stringify(search)} && !!window.compare?.rsView.renderer && window.compare.player.readyState>=1`;
    for (let i = 0; i < 300; i++) {
      if (await page.evaluate(ready).catch(() => false)) break;
      await delay(100);
    }
    if (!(await page.evaluate(ready))) throw new Error("Capture did not initialize " + search);
    const clip = await page.evaluate(`(async()=>{
      if(window.rendererHash!==${JSON.stringify(comparison.wasm)}) throw new Error("Capture used a different Wasm");
      const {player,rsView,state}=window.compare;
      if(player.duration<=${t} || document.querySelector("#song").value!==state.song || document.querySelector("#theme").value!==state.theme) throw new Error("Invalid song, time or theme");
      ${stages ? 'rsView.theme+=" .blyrics-container { --blyrics-font-weight-stages: ' + stages + '; }";' : ""}
      await document.fonts.ready;
      for(let i=0;i<180;i++){
        await new Promise(requestAnimationFrame);
        if(i>=8 && !player.seeking && Math.abs(player.currentTime-${t})<0.02 && rsView.renderer.stats().drawnFrames) break;
        if(i===179) throw new Error("No frame at "+player.currentTime);
      }
      if(window.rendererGPU?.adapter!==${JSON.stringify(comparison.adapter)}) throw new Error("Capture changed adapters");
      const snapshot=rsView.renderer.snapshot();
      if(!snapshot || !snapshot.getContext("2d").getImageData(0,0,snapshot.width,snapshot.height).data.some((v,i)=>i%4===3 && v>16)) throw new Error("Empty rendering at "+player.currentTime);
      const {x,y,width,height}=document.querySelector("#view-rs").getBoundingClientRect();
      return {x,y,width,height,scale:1};
    })()`);
    const { data } = await page.send("Page.captureScreenshot", { format: "png", clip, fromSurface: true });
    frames.push(data);
  }
  return frames;
}

export interface Bundle {
  comparison: Comparison;
  args: Record<string, unknown>;
  report: object;
  results: unknown[];
  date: string;
}

export async function readBaseline(args: Record<string, unknown>, out: string, save?: string, baseline?: string) {
  const target = save ?? join(out, "capture.json");
  const html = join(out, "comparison.html");
  if (
    resolve(target) === resolve(html) ||
    (baseline && [target, html].some(path => resolve(path) === resolve(baseline)))
  )
    throw new Error("Use separate baseline, capture and report files. Pass --save for the new capture.");
  const before: Bundle | undefined = baseline ? JSON.parse(await readFile(baseline, "utf8")) : undefined;
  if (before) {
    if (!before.comparison) throw new Error("Baseline must be a pnpm compare capture");
    for (const key of [
      "scenarios",
      "times",
      "scale",
      "window",
      "timing",
      "expressive",
      "weight-stages",
      "hz",
      "start",
      "seconds",
      "warmup",
      "runs",
    ]) {
      if (before.args[key] !== args[key]) throw new Error("Baseline mismatch: --" + key);
    }
  }
  return before;
}

export async function saveComparison(current: Bundle, out: string, save?: string, before?: Bundle) {
  const target = save ?? join(out, "capture.json");
  const html = join(out, "comparison.html");
  await mkdir(out, { recursive: true });
  await mkdir(dirname(target), { recursive: true });
  const template = await readFile(new URL("./comparison.html", import.meta.url), "utf8");
  const content = JSON.stringify({ before, current }).replaceAll("<", "\\u003c");
  await writeFile(target, JSON.stringify(current));
  await writeFile(
    html,
    template.replace("/*CAPTURES*/", () => content)
  );
  console.log("Capture", target, "\nReport", html);
}
