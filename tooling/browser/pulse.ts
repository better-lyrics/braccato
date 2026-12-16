// BRACCATO_TEST_FONT=/path/to/variable.woff2 pnpm exec tsx tooling/browser/pulse.ts
import { readFileSync } from "node:fs";
import { runCheck } from "./harness";

const file = process.env.BRACCATO_TEST_FONT;
if (!file) throw new Error("Set BRACCATO_TEST_FONT to a Latin variable WOFF2");
const font = readFileSync(file).toString("base64");

runCheck(async check => {
  const report = await check.evaluate<Record<string, boolean>>(`(async () => {
    const small = await import("/pkg/braccato_core_rs.js");
    const native = await import("/pkg/native/braccato_core_rs.js");
    await native.default();
    const bytes = Uint8Array.from(atob("${font}"), c => c.charCodeAt(0));
    const face = new FontFace("TestFace", bytes, {weight:"100 900"});
    document.fonts.add(await face.load());
    const mount = document.getElementById("mount");
    const results = {};
    for (const [path, module] of [["browser",small],["native",native]]) {
      const view = new module.Renderer(mount);
      if (module === native) view.setFonts([native.decodeWebFont(bytes)]);
      const theme = \`.blyrics-container {
        --blyrics-font-family: TestFace;
        --blyrics-font-size: 64px;
        --blyrics-font-weight: 450;
        --blyrics-lyric-active-color: red;
        --blyrics-lyric-inactive-color: blue;
        --blyrics-instrumental-icon: ring;
        --blyrics-word-pulse-weight: 450;
        --blyrics-word-pulse-settle: 1s;
        --blyrics-animate-word-wobble: 0;
        --blyrics-animate-highlight-glow: 0;
        --blyrics-animate-line-scale: 0;
        --blyrics-richsync-timing-offset: 0s;
        --blyrics-timing-offset: 0s;
      }\`;
      view.setTheme(theme);
      const frame = async time => {
        view.setTime(time, false);
        for (let i=0; i<10; i++) await new Promise(requestAnimationFrame);
        const c = view.snapshot();
        const data = c.getContext("2d").getImageData(0,0,c.width,c.height).data;
        let red=0, blue=0, alpha=0;
        for (let i=0;i<data.length;i+=4) {
          const a = data[i+3] / 255;
          red+=a*data[i]; blue+=a*data[i+2]; alpha+=a;
        }
        return { red, blue, alpha, data };
      };
      view.setLyrics([{ words:"", isInstrumental:true, startTimeMs:100, durationMs:8000 }], {});
      const early = await frame(2);
      const late = await frame(6);
      const back = await frame(2);
      results[path+" ring progresses"] = early.red > 0 && late.red > 2*early.red && early.blue > 2*late.blue;
      results[path+" seek restores arc"] = Math.abs(early.red-back.red) < early.red*0.02;
      view.setLyrics([{ words:"moment", startTimeMs:0, durationMs:5000,
        parts:[{words:"moment", startTimeMs:0, durationMs:1000}] }], {});
      const heavy = await frame(.6);
      const rest = await frame(3);
      const replay = await frame(.6);
      results[path+" weight settles"] = rest.alpha > 0 && heavy.alpha > 1.2 * rest.alpha;
      results[path+" seek restores pulse"] = Math.abs(replay.alpha-heavy.alpha) < heavy.alpha*.02;
      results[path+" layout"] = !!view.stats().nativeText === (module === native);
      // A column projection separates the four round letters and their
      // neighbour. Compare the first and last letters at opposite cue ends.
      view.setTheme(theme + ".blyrics-container { --blyrics-word-pulse-scope: letter; --blyrics-word-pulse-width: 0.16; }");
      view.setLyrics([{words:"OOOO O", startTimeMs:0, durationMs:6000, parts:[
        {words:"OOOO ",startTimeMs:0,durationMs:1000}, {words:"O",startTimeMs:4500,durationMs:1000}
      ]}], {});
      const letters = async time => {
        await frame(time);
        const c = view.snapshot();
        const data = c.getContext("2d").getImageData(0,0,c.width,c.height).data;
        const bands = [];
        for(let x=0; x<c.width; x++) {
          let sum=0, top=c.height;
          for(let y=0; y<c.height; y++) {
            const alpha=data[(y*c.width+x)*4+3];
            if(alpha>100) {sum+=alpha;top=Math.min(top,y);}
          }
          if(!sum) continue;
          if(!bands.length || bands.at(-1).end < x-1) bands.push({x,top,sum:0});
          const band=bands.at(-1);
          band.end=x;band.sum+=sum;band.top=Math.min(band.top,top);
        }
        return bands;
      };
      const start = await letters(.18), end = await letters(.94), reset = await letters(3);
      results[path+" letter attack"] = start.length===5 && start[0].sum > 1.2*start[3].sum;
      results[path+" letter release"] = end.length===5 && end[3].sum > 1.2*end[0].sum;
      results[path+" shift neighbour"] = end.length===5 && reset.length===5 && end[4].x > reset[4].x+5 &&
        Math.abs(end[4].top-reset[4].top)<2;
      results[path+" seek restores letters"] = JSON.stringify(await letters(.18))===JSON.stringify(start);
      // Even a 20ms cluster gets a full eased rise. Compare coverage
      // across the word so tracking and antialiasing do not affect the test.
      view.setTheme(theme + ".blyrics-container { --blyrics-word-pulse-scope: letter; " +
        "--blyrics-word-pulse-attack: 180ms; --blyrics-word-pulse-attack-easing: ease-in-out; " +
        "--blyrics-word-pulse-hold: 140ms; --blyrics-word-pulse-settle: 680ms; " +
        "--blyrics-word-pulse-settle-easing: ease-in-out; }");
      view.setLyrics([{words:"OOOO",startTimeMs:0,durationMs:3000,
        parts:[{words:"OOOO",startTimeMs:0,durationMs:80}]}], {});
      const onset = await frame(.035), middle = await frame(.12), peak = await frame(.25);
      const held = await frame(.37), settled = await frame(1.2);
      const gain = peak.alpha - settled.alpha;
      const progress = f => (f.alpha - settled.alpha) / gain;
      results[path+" overlapping attacks"] = gain>0 && progress(onset)<.08 &&
        progress(middle)>.35 && progress(middle)<.65;
      results[path+" gentle release"] = progress(held)>.96 && progress(await frame(.69))<.6;
      // At a grid point a sampled mask must equal the actual outline.
      // Between grid points compare all the coverage pixels, not just ink area.
      const sample = async (stages, gain) => {
        view.setTheme(theme + ".blyrics-container { --blyrics-font-weight: 500; --blyrics-font-weight-stages: "
          + stages + "; --blyrics-word-pulse-weight: " + gain + "; }");
        view.setLyrics([{words:"Stage", startTimeMs:0, durationMs:4000,
          parts:[{words:"Stage",startTimeMs:0,durationMs:1000}]}], {});
        return frame(.55);
      };
      const difference = (a,b) => {
        let sum=0;
        for(let i=3;i<a.data.length;i+=4) sum+=Math.abs(a.data[i]-b.data[i]);
        return sum/(255*a.alpha);
      };
      for(const gain of [-200,200]) {
        const three = await sample(3,gain), five = await sample(5,gain), direct = await sample("exact",gain);
        results[path+" direct outline "+gain] = direct.alpha>0 && difference(direct,three)>.01;
        results[path+" sampled outline "+gain] = difference(direct,five)<.01;
        const rest = await frame(3);
        results[path+" direct seek "+gain] = difference(direct,rest)>.05 && difference(direct,await frame(.55))<.001;
      }
      const nine = await sample(9,100), exact = await sample("exact",100);
      results[path+" nine stages"] = difference(exact,nine)<.01;
      const low = await sample(4,-400), high = await sample(4,400);
      results[path+" even stage count"] = low.alpha>0 && high.alpha>1.3*low.alpha;
      view.destroy();
      view.free();
    }
    return results;
  })()`);
  for (const [name, ok] of Object.entries(report)) check.expect(name, ok);
});
