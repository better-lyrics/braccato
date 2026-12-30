// With the warp frozen, every feature should move away from the same center on a beat.
import { runReport } from "./harness";

runReport(`
  const { load } = await import("/js/renderer.js");
  const { createBackground } = await import("/dist/background.js");
  const { createWebGLBackground } = await import("/dist/background-gl.js");
  const art = document.createElement("canvas");
  art.width = art.height = 128;
  const paint = art.getContext("2d");
  for (let x = 0; x < 128; x += 8) {
    paint.fillStyle = x % 16 ? "blue" : "red";
    paint.fillRect(x, 0, 8, 128);
  }

  const report = {};
  const raf = window.requestAnimationFrame;
  let time = 0;
  window.requestAnimationFrame = callback => raf(() => callback(time));
  for (const backend of navigator.gpu ? ["WebGPU", "WebGL2"] : ["WebGL2"]) {
    const canvas = document.createElement("canvas");
    canvas.width = canvas.height = 241;
    mount.append(canvas);
    const read = document.createElement("canvas");
    read.width = read.height = canvas.width;
    const ctx = read.getContext("2d");
    let pulse = 0, error;
    const options = {
      settings: {
        audioResponsive: true, kawarpAudioScaleBoost: 10, kawarpAnimationSpeed: 0,
        kawarpBlurPasses: 1, kawarpDithering: 0, autoDimBrightArtwork: false
      },
      beat: () => pulse, onError: e => { error = e; }
    };
    const background = backend === "WebGPU"
      ? await createBackground(c => load.acquireBackground(c), canvas, options)
      : createWebGLBackground(canvas, options);
    const sample = async step => {
      await wait();
      if (error) throw error;
      ctx.drawImage(canvas, 0, 0);
      const pixels = ctx.getImageData(0, 0, 241, 241).data;
      const reds = [];
      for (let y = -5; y <= 5; y++)
        for (let x = -5; x <= 5; x++)
          reds.push(pixels[4 * ((120 + y * step) * 241 + 120 + x * step)]);
      return reds;
    };
    background.setSource(art);
    const before = await sample(20);
    // The first 60 Hz frame eases halfway to 10%, so 20 pixels become 21.
    pulse = 1;
    time += 1000 / 60;
    const after = await sample(21);
    const delta = before.reduce((sum, red, i) => sum + Math.abs(red - after[i]), 0) / before.length;
    report[backend + " zooms the warped image by 5% on the first beat frame"] =
      Math.max(...before) - Math.min(...before) > 100 && delta < 3;
    background.destroy();
    canvas.remove();
  }
  // A 30 Hz WebGL background should only ask the host for a beat on draws.
  // Keep each timestamp frozen long enough to include repeated callbacks.
  const canvas = document.createElement("canvas");
  mount.append(canvas);
  const beats = [];
  const slow = createWebGLBackground(canvas, {
    settings: { audioResponsive: true, backgroundFrameRate: 30 },
    beat: now => { beats.push(now); return 0; }
  });
  time = 100;
  slow.setSource(art);
  await wait(2);
  time += 1000 / 60;
  await wait(2);
  time += 1000 / 60;
  await wait(2);
  report["WebGL2 skips beat sampling between draws"] =
    beats.length === 2 && beats[0] === 100 && beats[1] === time;
  slow.destroy();
  canvas.remove();
  return report;
`);
