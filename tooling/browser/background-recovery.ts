// A background recorded with a lyrics frame shows its cover even if that frame is thrown away.
import { runReport } from "./harness";

runReport(`
  if (!navigator.gpu) return {};
  const { load } = await import("/js/renderer.js");
  const { createBackground } = await import("/dist/background.js");
  const cover = document.createElement("canvas");
  cover.width = cover.height = 64;
  const paint = cover.getContext("2d");
  paint.fillStyle = "rgb(255, 160, 40)";
  paint.fillRect(0, 0, 64, 64);

  const report = {};
  for (const thrownAway of [0, 1, 3]) {
    let prepare, device, error;
    const acquire = Object.assign(canvas => load.acquireBackground(canvas), {
      joinPresentation(shared, callback) {
        device = shared;
        prepare = callback;
        return () => {};
      },
    });
    const canvas = document.createElement("canvas");
    mount.append(canvas);
    const settings = { kawarpWarpIntensity: 0, kawarpAnimationSpeed: 0, kawarpDithering: 0, autoDimBrightArtwork: false };
    const background = await createBackground(acquire, canvas, { settings, batch: true, onError: e => { error = e } });
    // Ask for each frame ahead of the background, or it draws on its own first.
    let frame = wait();
    background.setSource(cover);
    let recorded = 0;
    // The lyrics record the background with their own frame, and submit it only if that went well.
    const join = submit => {
      const batch = prepare();
      if (!batch) return false;
      recorded++;
      if (submit) device.queue.submit([batch.buffer]);
      batch.submitted = submit;
      return true;
    };
    for (let i = 0; i < 60 && recorded < thrownAway; i++) {
      await frame;
      frame = wait();
      join(false);
    }
    let pixel;
    const read = document.createElement("canvas").getContext("2d", { willReadFrequently: true });
    for (let i = 0; i < 60 && !pixel; i++) {
      await frame;
      frame = wait();
      if (!join(true)) continue;
      read.drawImage(canvas, 0, 0);
      pixel = [...read.getImageData(canvas.width / 2, canvas.height / 2, 1, 1).data];
    }
    if (error) throw error;
    report["the cover shows after " + thrownAway + " frames thrown away, not " + pixel] = pixel?.[0] > 100 && pixel[0] > pixel[2];
    background.destroy();
    canvas.remove();
  }
  return report;
`);
