// Resolving an estimated height above the current line must preserve its location and
// cached ink. A width change still needs fresh word measurements.
// pnpm exec tsx tooling/browser/scroll-heights.ts [path/to/core-rs]
import { runCheck, sleep, STEP_S } from "./harness";

runCheck(async check => {
  await check.start({ at: 15 * STEP_S, playing: false, words: true });
  const initial = await check.evaluate<number>(`(() => {
    const scroller = document.getElementById("scroller");
    const line = i => scroller.querySelector('.blyrics--line[data-line-number="' + i + '"]');
    const before = line(8), current = line(15);
    const word = current.querySelector(".blyrics--word");
    const style = window.getComputedStyle.bind(window);
    let reads = 0;
    window.getComputedStyle = (el, pseudo) => {
      if (el === word) reads++;
      return style(el, pseudo);
    };
    window.position = () => ({ top: current.getBoundingClientRect().top, reads });
    const top = position().top;
    before.style.setProperty("height", (before.getBoundingClientRect().height + 100) + "px", "important");
    return top;
  })()`);
  await sleep(750);
  const after = await check.evaluate<{ top: number; reads: number }>("position()");
  check.expect("the followed line holds still", Math.abs(initial - after.top) < 1, initial + " to " + after.top);
  check.expect("a height correction reuses the followed line's ink", after.reads === 0, String(after.reads));
  await check.evaluate('document.getElementById("scroller").style.width = "480px"');
  await sleep(750);
  const reads = await check.evaluate<number>("position().reads");
  check.expect("a narrower viewport remeasures the words", reads > after.reads, String(reads));
});
