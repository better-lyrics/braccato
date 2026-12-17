import { runCheck } from "./harness";

runCheck(async check => {
  const report = await check.evaluate<Record<string, boolean>>(`(async () => {
    const { Renderer } = await import("/pkg/braccato_core_rs.js");
    const mount = document.getElementById("mount");
    const renderer = new Renderer(mount);
    const settle = async () => {
      for (let i=0; i<6; i++) await new Promise(resolve => requestAnimationFrame(resolve));
    };
    const text = "office";
    const lyrics = (words, expression) => [{ startTimeMs: 0, durationMs: 4000, words, parts: [
      { startTimeMs: 0, durationMs: 4000, words, expression },
    ] }];
    const frame = async time => {
      renderer.setTime(time, false);
      await settle();
      const copy = renderer.snapshot();
      const pixels = copy.getContext("2d").getImageData(0,0,copy.width,copy.height).data;
      let sum=0;
      for (let i=3;i<pixels.length;i+=4) sum+=pixels[i];
      return sum;
    };
    renderer.setLyrics(lyrics(text), {});
    await settle();
    const plain = await frame(1);
    renderer.setTheme(".blyrics-container { --blyrics-syllable-animation: dim; } @keyframes dim { from, to { opacity: 0.3; } }");
    const dim = await frame(1);
    await frame(2.5);
    const again = await frame(1);
    renderer.setTheme(".blyrics-container { --blyrics-syllable-animation: fade expression(intensity); } @keyframes fade { from {opacity:1} to {opacity:0} }");
    renderer.setLyrics(lyrics(text,{intensity:[[0,1],[1,1]]}),{});
    const quiet = await frame(1);
    const checks = {
      visible: plain > 0,
      keyframes: dim > 0 && dim < plain*.65,
      seek: Math.abs(dim-again) < dim*.01,
      expression: quiet < plain*.1,
    };
    renderer.destroy();
    renderer.free();
    return checks;
  })()`);
  for (const [name, ok] of Object.entries(report)) check.expect(name, ok);
});
