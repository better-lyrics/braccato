// A new song starts at its top: it does not take the old song's time, nor scroll to where the
// page's slide-in transform puts its lines for a moment.
//
//   pnpm exec tsx tooling/browser/song-switch.ts

import { runCheck, STEP_S } from "./harness";

const CASES = [
  { clear: false, slide: false, reset: false },
  { clear: false, slide: true, reset: false },
  { clear: true, slide: false, reset: false },
  { clear: true, slide: true, reset: false },
  // As Better Lyrics does it.
  { clear: true, slide: true, reset: true },
];

runCheck(async check => {
  await check.start({ at: 40 });
  const prepared = await check.evaluate<boolean>(`(async () => {
    const view = currentView(), old = view.lines[0].lyricElement;
    let reads = 0;
    const lyrics = [{ words: "First line", get startTimeMs() { reads++; return 0 }, durationMs: 1500 }];
    const cancel = view.prepareLyrics([{ words: "Skipped song" }]);
    view.prepareLyrics(lyrics);
    cancel();
    const end = performance.now() + 3000;
    while (!reads && performance.now() < end) await new Promise(requestAnimationFrame);
    if (!reads || !old.isConnected) return false;
    const before = reads;
    view.setLyrics(lyrics, { songKey: "prepared" });
    return !old.isConnected && reads === before && view.lines[0].lyricElement.textContent.includes("First line");
  })()`);
  check.expect("preparation leaves the old view intact and the switch reuses the decoded lyrics", prepared);
  const transition = await check.evaluate<number[]>(`(() => {
    freeze();
    const view = currentView();
    view.setTheme("/* blyrics-line-scroll-active-duration = 150ms; */" +
      ".blyrics-container { --blyrics-song-switch-duration: 1000ms; --blyrics-song-switch-easing: linear;" +
      " --blyrics-lyric-inactive-color: transparent; --blyrics-animate-highlight-glow: 0; }");
    const parts = [
      { words: "II ", startTimeMs: 0, durationMs: 200 },
      { words: "IIIIIIIIIIIIIIII", startTimeMs: 2000, durationMs: 1400 },
    ];
    view.setLyrics([{ words: parts.map(p => p.words).join(""), startTimeMs: 0, durationMs: 3400, parts }],
      { songKey: "outgoing" });
    const tick = time => view.tick(time, { isPlaying: true, eventCreationTime: Date.now() });
    tick(1.3); // Between words. The second word starts while the new font loads.
    const footer = document.createElement("div");
    footer.className = "blyrics-footer";
    footer.textContent = "Old source";
    view.container.append(footer);
    snapshot();
    const top = () => footer.getBoundingClientRect().top;
    const original = top();
    view.setLyrics([{ words: "New song" }], { songKey: "incoming", slide: true });
    view.container.setAttribute("data-fonts-pending", "");
    tick(0);
    const lit = () => {
      const canvas = snapshot();
      const top = canvas.getContext("2d").getImageData(0, 0, canvas.width, canvas.height / 2);
      let pixels = 0;
      for (let i = 3; i < top.data.length; i += 4) if (top.data[i] > 175) pixels++;
      return pixels;
    };
    const before = lit();
    const held = footer.inert && footer.isConnected && Math.abs(top() - original) < 1;
    passUndrawn(780);
    const waiting = lit();
    view.container.removeAttribute("data-fonts-pending");
    snapshot();
    passUndrawn(240);
    const during = lit();
    const moved = original - top();
    const advance = frames => {
      for (let i = 0; i < frames; i++) {
        passUndrawn(32);
        snapshot();
      }
    };
    advance(29);
    const active = () => Number(view.container.hasAttribute("data-song-transition"));
    const late = active();
    advance(2);
    const done = active();
    thaw();
    return [before, waiting, during, late, done, Number(held), moved, Number(footer.isConnected)];
  })()`);
  check.expect(
    "outgoing words keep lighting until the theme's slide ends",
    transition[1] > transition[0] && transition[2] > transition[1] && transition[3] === 1 && transition[4] === 0,
    transition.join(", ")
  );
  check.expect(
    "a delayed frame moves the outgoing footer only partway before it leaves with the lyrics",
    transition[5] === 1 && transition[6] > 0 && transition[6] < 70 && transition[7] === 0,
    transition.join(", ")
  );
  // A provider can replace timed lines with plain ones before better timings arrive.
  const { positions, retained } = await check.evaluate<{ positions: number[]; retained: boolean }>(`(async () => {
    // Freeze mid-line before GPU startup can advance playback into a scroll.
    const ready = start({ at: 32.8 }, true);
    freeze();
    await ready;
    snapshot();
    const scroller = document.getElementById("scroller");
    const positions = [scroller.scrollTop];
    const row = scroller.querySelector('.blyrics--line[data-line-number="20"]');
    for (const step of [${STEP_S * 1000}, 0, 0, ${STEP_S * 1000}]) {
      swapLyrics(Array.from({ length: 40 }, (_, i) => ({
        startTimeMs: i * step, durationMs: step, words: "line number " + i + " of version " + positions.length
      })));
      positions.push(scroller.scrollTop);
      await new Promise(requestAnimationFrame);
      snapshot();
      positions.push(scroller.scrollTop);
    }
    thaw();
    return { positions, retained: row?.isConnected };
  })()`);
  check.expect("a theme update before a replacement keeps the same row after paint", retained);
  check.expect(
    "replacements stay at the playing line through unsynced lyrics",
    positions[0] > 500 && positions.every(top => Math.abs(top - positions[0]) < 5),
    positions.join(", ")
  );
  for (const { clear, slide, reset } of CASES) {
    const name = `${reset ? "clock reset, " : ""}${clear ? "cleared, then " : ""}another song${slide ? ", slid in" : ""}`;
    // Well into the old song, so its time and scroll are far from the new song's start.
    await check.start({ at: 40 });
    const before = await check.evaluate<number>("document.getElementById('scroller').scrollTop");
    const { furthest, after } = await check.evaluate<{ furthest: number; after: number }>(
      `switchSong(${JSON.stringify({ clear, slide, reset })})`
    );
    check.expect(
      `${name}: starts at its top`,
      before > 500 && furthest <= 2,
      `scrolled ${before}, then at most ${furthest}`
    );
    check.expect(`${name}: then follows the song`, after > 500, `scrolled to ${after} at 30 s`);
  }
  // The old song's focus is far below the screen. Only the new song's first line should have
  // solid strokes on the very first frame, before the focus has had any time to move.
  await check.evaluate(`window.identifyRows = {
    "--blyrics-line-opacity": "1 0.5 0.1",
    "--blyrics-font-size": "28px",
    "--blyrics-padding": "16px",
    "--blyrics-lyric-inactive-color": "white"
  }`);
  await check.start({ at: 40, playing: false });
  const [first, rest, entering, settled] = await check.evaluate<number[]>(`(() => {
    freeze();
    const tick = loadNextSong({ clear: true, reset: true });
    tick(0.25, true); // Before autoscroll starts following the second line.
    const peaks = () => {
      const canvas = snapshot();
      const context = canvas.getContext("2d");
      const { data } = context.getImageData(0, 0, canvas.width, canvas.height);
      const top = document.querySelector("canvas").getBoundingClientRect().top;
      const split = index => {
        const line = document.querySelector('.blyrics--line[data-line-number="' + index + '"]');
        return Math.round((line.getBoundingClientRect().top - top) * devicePixelRatio) * canvas.width * 4;
      };
      const second = split(1), third = split(2);
      const peak = [0, 0, 0];
      for (let i = 3; i < data.length; i += 4) {
        const part = i < second ? 0 : i < third ? 1 : 2;
        peak[part] = Math.max(peak[part], data[i]);
      }
      return peak;
    };
    const initial = peaks();
    for (let ms = 350; ms <= ${STEP_S * 1000} - 350; ms += 100) {
      passUndrawn(100);
      tick(ms / 1000, true);
      snapshot();
    }
    const entering = peaks()[2];
    passUndrawn(750);
    const settled = peaks()[2];
    thaw();
    return [initial[0], Math.max(initial[1], initial[2]), entering, settled];
  })()`);
  check.expect("the first frame focuses the new song", first > 230 && rest < 180, `peak alpha ${first}, ${rest}`);
  check.expect(
    "the first change of focus eases in",
    entering > 26 && entering < 100 && settled > 110,
    `peak alpha ${entering} to ${settled}`
  );
  await check.evaluate("delete window.identifyRows");
  // A time set by hand is not the old song's, and stays with the lyrics that follow it.
  const scrolled = await check.evaluate<number>("elementAt(40)");
  check.expect("<braccato-lyrics> keeps the time set before its lyrics", scrolled > 500, `scrolled to ${scrolled}`);
  // A line far out of view keeps the layout of its old words until it is due again.
  const edited = await check.evaluate<{ far: number; error: string }>(`(async () => {
    const core = await import("/js/renderer.js");
    document.getElementById("scroller").outerHTML = '<div id="scroller"><div id="mount"></div></div>';
    const scroller = document.getElementById("scroller"), mount = document.getElementById("mount");
    const view = core.createLyricsRenderer({ document, window, mount, host: { getScrollElement: () => scroller } });
    const lyrics = long => Array.from({ length: 40 }, (_, i) => {
      const words = long ? ["line ", "number ", i + " of ", "the song"] : ["la"];
      const startTimeMs = i * 1000, durationMs = 1000 / words.length;
      const parts = words.map((words, j) => ({ words, startTimeMs: startTimeMs + j * durationMs, durationMs }));
      return { words: words.join(""), startTimeMs, durationMs: 1000, parts };
    });
    const play = async (seconds, frames) => {
      for (let i = 0; i < frames; i++) {
        view.tick(seconds + i / 60, { isPlaying: true, eventCreationTime: Date.now() });
        await new Promise(requestAnimationFrame);
      }
    };
    let far = 0;
    try {
      const values = { "--blyrics-word-pulse-weight": "300", "--blyrics-word-pulse-scope": "letter" };
      view.setTheme("", {
        rules: [{ conditions: [], values }], sync: "richsync", playing: true, host: { mode: "scroll", root: 16 },
      });
      view.setLyrics(lyrics(true), { mount, songKey: "edited" });
      await firstFrame(() => view.renderer);
      await play(1, 60);
      await play(35, 180);
      far = scroller.scrollTop;
      view.setLyrics(lyrics(false), { mount, songKey: "edited" });
      view.renderer.setStart(0, undefined, 0.1);
      await play(1, 60);
      return { far, error: "" };
    } catch (error) {
      return { far, error: String(error) };
    }
  })()`);
  check.expect(
    "a line can be moved after its words were replaced out of view",
    edited.far > 1500 && !edited.error,
    `scrolled to ${edited.far} ${edited.error}`
  );
});
