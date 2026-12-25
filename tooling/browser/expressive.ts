import { runReport } from "./harness";

runReport(`
    const renderer = new Renderer(mount);
    renderer.setFonts([window.fixtureFont]);
    const text = "office";
    const lyrics = (words, expression) => [{ startTimeMs: 0, durationMs: 4000, words, parts: [
      { startTimeMs: 0, durationMs: 4000, words, expression },
    ] }];
    const frame = async time => {
      renderer.setTime(time, false);
      await wait(6);
      const data = pixels(renderer);
      let sum=0;
      for (let i=3;i<data.length;i+=4) sum+=data[i];
      return sum;
    };
    renderer.setLyrics(lyrics(text), {});
    for (let i = 0; i < 120 && !renderer.stats().drawnFrames; i++) await wait();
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
`);
