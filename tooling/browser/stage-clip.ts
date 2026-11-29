// A stage comes back after the room it has shrank while it was hidden, with its host still clipping
// it to the box it reported before. Better Lyrics clips its karaoke stage that way, and a window taken
// to a smaller (or more scaled) screen out of fullscreen left the clip below the window, where the
// stage counted itself off the page and never reported the box that would have moved it.
//
//   pnpm exec tsx tooling/browser/stage-clip.ts

import { runCheck } from "./harness";

runCheck(async check => {
  const stage = await check.evaluate<{
    before: number | null;
    room: number;
    canvas: number | null;
    bottom: number | null;
  }>("stageClip()");
  check.expect("the stage reports a box before it is hidden", stage.before !== null, `bottom ${stage.before}`);
  check.expect(
    "shown again, the canvas fits the room the stage has now",
    stage.canvas === stage.room,
    `canvas ${stage.canvas}px, room ${stage.room}px`
  );
  check.expect(
    "and the box it reports is inside that room",
    stage.bottom !== null && stage.bottom <= stage.room + 1,
    `bottom ${stage.bottom?.toFixed(1)}, room ${stage.room}`
  );
});
