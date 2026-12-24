// Light one row at a time. Cyan fades to yellow with constant green.
// Channel differences cancel the neutral pill, idle text and page background.
import { runReport } from "./harness";

runReport(`
  const view = new Renderer(mount);
  view.setFonts([window.fixtureFont]);
  const apply = overrides => view.setProgram("", {
    sync: "richsync", playing: false, host: {root: 10, mode: "scroll"},
    rules: [{conditions: [], values: {
      "--blyrics-font-size": "72px",
      "--blyrics-animate-word-wobble": "0",
      "--blyrics-animate-decoration-entry": "0",
      "--blyrics-animate-highlight-glow": "0",
      "--blyrics-richsync-timing-offset": "0ms",
      "--blyrics-lyric-inactive-color": "black",
      "--blyrics-word-active-color": "#ff0",
      "--blyrics-edge-color": "#0ff",
      ...overrides,
    }}]
  });
  const song = row => {
    const part = (name, words) => ({
      words, startTimeMs: row === name ? 0 : 1500, durationMs: 500,
    });
    view.setLyrics([{
      words:"HH", startTimeMs:0, durationMs:3000,
      parts:[part("lead","HH "), {...part("backing","HH"), isBackground:true}],
      romanization:"MM", timedRomanization:row === "untimed" ? [] : [part("timed","MM")],
      translation: {text:"NN",lang:"en"},
    }], {});
  };
  const sample = time => {
    view.setTime(time, false);
    const data = pixels(view);
    let edge = 0, sung = 0;
    for (let i=0; i<data.length; i+=4) {
      const a = data[i+3] / 255;
      edge += (data[i+1]-data[i]) * a;
      sung += (data[i+1]-data[i+2]) * a;
    }
    return {edge,sung};
  };
  const results = {};
  try {
    apply({});
    song("lead");
    view.setTime(0.3,false);
    for(let i=0;i<120 && !view.stats().drawnFrames;i++) await wait();
    for (const row of ["lead","backing","timed"]) {
      song(row);
      apply({"--blyrics-edge-color":"transparent"});
      const plain = sample(.3).sung;
      apply({});
      const sweep = sample(.3);
      results[row + " keeps the fill timing"] = plain > 0 && sweep.edge > 0 &&
        Math.abs((sweep.edge+sweep.sung)/plain-1) < .015;
      const early = sample(.8);
      const later = sample(1);
      results[row + " fades into the active color with a 200ms half-life"] =
        early.edge > 0 && later.sung > early.sung && Math.abs(later.edge/early.edge-.5) < .02;
      sample(2.8);
      results[row + " seeks without history"] = Math.abs(sample(.8).edge/early.edge-1) < .01;
      apply({"--blyrics-edge-trail-half-life":"400ms"});
      results[row + " honors custom half-life"] = Math.abs(sample(1.2).edge/sample(.8).edge-.5) < .02;
    }
    song("untimed");
    apply({});
    const plain = sample(1);
    results["untimed transliteration inherits active color without a sweep"] = plain.sung > 0 && Math.abs(plain.edge) < 1;
    apply({"--blyrics-romanized-active-color":"white"});
    results["explicit transliteration color wins and translations stay separate"] = Math.abs(sample(1).sung) < 1;
    song("backing");
    apply({"--blyrics-backing-active-color":"white","--blyrics-edge-color":"transparent"});
    results["explicit backing color wins"] = Math.abs(sample(1).sung) < 1;
    view.setLyrics([{words:"", isInstrumental:true, startTimeMs:100, durationMs:4000}], {});
    apply({"--blyrics-lyric-active-color":"red"});
    const note = sample(3);
    results["note fills with the same yellow as sung words"] = note.sung > 0 && Math.abs(note.edge) < 1;
    apply({"--blyrics-lyric-active-color":"red","--blyrics-word-active-color":""});
    const fallback = sample(3);
    results["note keeps the line color without a word override"] = fallback.edge < 0 && Math.abs(fallback.sung) < 1;
    return results;
  } finally {
    view.destroy();
    view.free();
  }
`);
