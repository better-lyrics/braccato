// Stage lines share a floor. An invisible line there should not consume a
// texture until it approaches its cue, even after a resize or a long seek.
import { runReport } from "./harness";

runReport(`
    mount.style.cssText = "width:640px;height:360px;position:relative";
    const view = new Renderer(mount);
    let box;
    mount.addEventListener("braccato:stage-layout", event => { box = event.detail.box; });
    view.setFonts([window.fixtureFont]);
    const current = () => Number(mount.querySelector('[data-stage-role="current"]')?.dataset.lineNumber);
    const ink = () => pixels(view).some((value,i) => i%4 === 3 && value > 100);
    try {
      const lines = Array.from({length: 200}, (_, i) => ({
        words: "Voice number " + i, startTimeMs: i*4000, durationMs: i===160 ? 5500 : 3700
      }));
      view.setLayout("stage");
      view.setProgram("", {
        sync: "linesync", playing: false, host: { root: 10, mode: "stage" },
        rules: [{ conditions: [], values: { "--blyrics-timing-offset": "0s", "--blyrics-font-size": "40px" } }]
      });
      view.setLyrics(lines, {});
      view.setTime(41, false);
      for (let i=0; i<120 && !view.stats().drawnFrames; i++) await wait(1);
      await wait(24);
      const results = {};
      results["the karaoke plate hugs the centered text"] =
        box?.width > 0 && box.width < 600 && Math.abs(box.x + box.width / 2 - 320) < 1;
      results["only nearby stage lines become resident"] =
        current() === 10 && ink() && view.stats().residentLines <= 5;
      view.setTime(644.5, false);
      await wait(2);
      const past = mount.querySelector('[data-line-number="160"]');
      results["a long seek displays both overlapping singers immediately"] =
        current() === 161 && past?.dataset.stageRole === "previous" && past.classList.contains("brs-sung") && ink();
      view.setTime(645.6, false);
      await wait(2);
      results["the overlap expires while the current singer stays"] =
        current() === 161 && past.dataset.stageRole === "gone" && !past.classList.contains("brs-sung");
      view.setTime(41, false);
      await wait(2);
      results["a rewind restores an evicted line"] = current() === 10 && ink();
      view.setStart(11, undefined, 40.5);
      await wait(2);
      results["a timing edit changes the stage at the same clock reading"] = current() === 11;
      mount.style.height = "460px";
      await wait(32);
      results["resizing keeps the active line and a bounded set of neighbours"] =
        current() === 11 && ink() && view.stats().residentLines <= 5;
      return results;
    } finally {
      view.destroy();
      view.free();
    }
`);
