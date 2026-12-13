// A new song starts at its top: it does not take the old song's time, nor scroll to where the
// page's slide-in transform puts its lines for a moment.
//
//   pnpm exec tsx tooling/browser/song-switch.ts

import { runCheck } from "./harness";

const CASES = [
  { clear: false, slide: false, reset: false },
  { clear: false, slide: true, reset: false },
  { clear: true, slide: false, reset: false },
  { clear: true, slide: true, reset: false },
  // As Better Lyrics does it.
  { clear: true, slide: true, reset: true },
];

runCheck(async check => {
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
  await check.evaluate(`document.getElementById("theme").textContent =
    ".blyrics-container{--blyrics-line-blur:0 12px;--blyrics-font-size:28px;--blyrics-padding:16px;--blyrics-lyric-inactive-color:white}"`);
  await check.start({ at: 40, playing: false });
  const [first, rest] = await check.evaluate<number[]>(`(() => {
    const tick = loadNextSong({ clear: true, reset: true });
    tick(0.25, false); // Before autoscroll starts following the second line.
    const canvas = snapshot();
    const context = canvas.getContext("2d");
    const { data } = context.getImageData(0, 0, canvas.width, canvas.height);
    const second = document.querySelector('.blyrics--line[data-line-number="1"]').getBoundingClientRect();
    const split = Math.round((second.top - document.querySelector("canvas").getBoundingClientRect().top) * devicePixelRatio);
    const peak = [0, 0];
    for (let i = 3; i < data.length; i += 4) {
      const part = i < split * canvas.width * 4 ? 0 : 1;
      peak[part] = Math.max(peak[part], data[i]);
    }
    return peak;
  })()`);
  check.expect("the first frame focuses the new song", first > 230 && rest < 180, `peak alpha ${first}, ${rest}`);
  await check.evaluate('document.getElementById("theme").textContent = ""');
  // A time set by hand is not the old song's, and stays with the lyrics that follow it.
  const scrolled = await check.evaluate<number>("elementAt(40)");
  check.expect("<braccato-lyrics> keeps the time set before its lyrics", scrolled > 500, `scrolled to ${scrolled}`);
});
