// Compare the same paused song on the browser and automatic native modules.
// BRACCATO_TEST_FONT=/path/to/Satoshi-Variable.woff2 pnpm exec tsx tooling/browser/native-theme.ts
import { readFileSync } from "node:fs";
import { runCheck } from "./harness";

const file = process.env.BRACCATO_TEST_FONT;
if (!file) throw new Error("Set BRACCATO_TEST_FONT to Satoshi-Variable.woff2");
const font = readFileSync(file).toString("base64");

runCheck(async check => {
  const report = await check.evaluate<Record<string, boolean>>(`(async () => {
    const browser = await import("/pkg/braccato_core_rs.js");
    const native = await import("/pkg/native/braccato_core_rs.js");
    await native.default();
    const bytes = Uint8Array.from(atob("${font}"), c => c.charCodeAt(0));
    const face = new FontFace("Satoshi", bytes, { weight: "300 900" });
    document.fonts.add(await face.load());
    document.documentElement.style.fontSize = "10px";
    const mount = document.getElementById("mount");
    mount.style.cssText = "--blyrics-font-family:Satoshi;--blyrics-animate-decoration-entry:0;--blyrics-animate-highlight-glow:0";
    const part = (words, isBackground = false) => ({ startTimeMs:0, durationMs:3000, words, isBackground });
    const lines = [
      { words:"Early morning", parts:[part("Early "),part("morning")] },
      { words:"The sun rises", romanization:"A new day", translation:{ text:"Good morning" }, agent:"v2" },
      { words:"Another voice", parts:[part("Another voice"),part(" (a reply)",true)] },
      { words:"", isInstrumental:true },
      { words:"Look up", parts:[part("Look up")], timedRomanization:[part("Look up")], agent:"v1000" },
    ].map((line,i) => ({ ...line, startTimeMs:i*3000, durationMs:3000 }));
    async function render(module) {
      const view = new module.Renderer(mount);
      if (module === native) view.setFonts([native.decodeWebFont(bytes)]);
      view.setTheme("/* blyrics-letter-wave = false; */");
      view.setLyrics(lines, {});
      view.setTime(2, false);
      for (let i=0; i<20; i++) await new Promise(requestAnimationFrame);
      const heights = [...mount.querySelectorAll(".blyrics--line")].map(el=>el.getBoundingClientRect().height);
      // A newly created WebGL context can still be waiting for its first frame.
      // Retry only blank snapshots, never a rendered comparison that differs.
      let canvas, pixels;
      for (let attempt=0; attempt<8; attempt++) {
        canvas = view.snapshot();
        pixels = canvas.getContext("2d").getImageData(0,0,canvas.width,canvas.height).data;
        if (pixels.some((v,i) => i%4 === 3 && v > 64)) break;
        await new Promise(requestAnimationFrame);
      }
      const isNative = !!view.stats().nativeText;
      view.destroy();
      view.free();
      return { heights, pixels, isNative, width:canvas.width, height:canvas.height };
    }
    const a = await render(browser);
    const b = await render(native);
    const checks = { layouts: !a.isNative && b.isNative && a.heights.length === lines.length && b.heights.length === lines.length };
    for (const [i,key] of ["main","translated","backing","instrumental","timed"].entries()) {
      checks[key] = Math.abs(a.heights[i]-b.heights[i]) < 1;
    }
    // Compare alpha coverage rather than exact pixels. Different rasterizers
    // antialias the outlines differently. Horizontal or vertical shifts are visible.
    checks.canvasSize = a.width === b.width && a.height === b.height;
    let coverage=0, difference=0;
    for (let i=3;i<Math.min(a.pixels.length,b.pixels.length);i+=4) {
      coverage+=a.pixels[i];
      difference+=Math.abs(a.pixels[i]-b.pixels[i]);
    }
    checks.coverage = coverage > 0 && difference / coverage < 0.25;
    return checks;
  })()`);
  for (const [key, result] of Object.entries(report)) check.expect(key, result);
});
