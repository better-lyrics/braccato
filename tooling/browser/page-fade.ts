// A page can fade the lyrics canvas while its changing rows are on a strip: every canvas on screen
// follows. Moving the strip never eases, and transitions of other properties don't keep it away.
//
//   pnpm exec tsx tooling/browser/page-fade.ts

import { runCheck, sleep } from "./harness";

runCheck(async check => {
  await check.evaluate(`(() => {
    window.pageStyle = document.head.appendChild(document.createElement("style"));
    window.canvases = () => [...document.querySelectorAll("#mount canvas")];
    window.shown = () => canvases().map(getComputedStyle).filter(s => s.contentVisibility !== "hidden").map(s => +s.opacity);
    // Answers whether the strip comes within ms.
    window.split = async (ms = 5000) => {
      for (const end = performance.now() + ms; performance.now() < end; ) {
        if (canvases().length > 1) return true;
        await new Promise(requestAnimationFrame);
      }
      return false;
    };
  })()`);
  const start = async (css: string) => {
    await check.evaluate(`pageStyle.textContent = ${JSON.stringify(css)}; document.body.classList.remove("leaving")`);
    await check.start({ words: true }, 0);
    return check.evaluate<boolean>("split()");
  };

  for (const css of [
    "* { transition: background-color .2s, color .2s }",
    "* { transition-duration: .01ms !important }",
    "canvas { transition: all 1s }",
  ]) {
    check.expect(`${css} leaves the strip`, await start(css));
  }
  const eased = await check.evaluate<{ moves: number; eased: number }>(`(async () => {
    let moves = 0, eased = 0, last = "";
    for (const end = performance.now() + 6000; performance.now() < end; ) {
      await new Promise(requestAnimationFrame);
      const strips = canvases().slice(1);
      const at = strips.map(c => c.style.paddingTop + c.height).join();
      if (at && at !== last) moves++;
      last = at;
      if (strips.some(c => c.getAnimations().length)) eased++;
    }
    return { moves, eased };
  })()`);
  check.expect("moving the strip never eases", eased.moves > 1 && !eased.eased, JSON.stringify(eased));

  for (const paused of [false, true]) {
    const split = await start(".leaving canvas { transition: opacity 2s linear; opacity: 0 }");
    if (paused) await check.evaluate("freeze()");
    await check.evaluate(`document.body.classList.add("leaving")`);
    await sleep(700);
    const shown = await check.evaluate<number[]>("shown()");
    const together = shown.length > 0 && shown.every(v => v > 0.1 && v < 0.95 && Math.abs(v - shown[0]) < 0.05);
    check.expect(`a fade ${paused ? "at rest" : "while playing"}`, split && together, JSON.stringify(shown));
    if (paused) await check.evaluate("thaw()");
  }
});
