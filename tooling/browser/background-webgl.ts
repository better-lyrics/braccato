// Exercise the optional WebGL2 background independently of the lyrics backend.
import { runReport } from "./harness";

runReport(`
  const { createWebGLBackground } = await import("/dist/background-gl.js");
  const canvas = document.createElement("canvas");
  mount.append(canvas);
  const cover = color => {
    const art = document.createElement("canvas");
    art.width = art.height = 64;
    const ctx = art.getContext("2d");
    ctx.fillStyle = color;
    ctx.fillRect(0, 0, 64, 64);
    return art;
  };
  let error;
  const background = createWebGLBackground(canvas, {
    overrides: {
      kawarpAnimationSpeed: 0, kawarpBlurPasses: 0, kawarpTransitionDuration: 30,
      videoBlurPasses: 8, videoColorResponse: 0, videoOpacity: .6
    },
    onError: e => { error = e; }
  });
  const gl = canvas.getContext("webgl2");
  const read = document.createElement("canvas").getContext("2d", { willReadFrequently: true });
  const pixel = async () => {
    // A frame that drew nothing reads back as black.
    for (let i = 0; i < 20; i++) {
      await wait();
      if (error) throw error;
      read.drawImage(canvas, 0, 0);
      const data = read.getImageData(canvas.width / 2, canvas.height / 2, 1, 1).data;
      if (data[0] + data[1] + data[2]) return data;
    }
    return [0, 0, 0, 0];
  };
  const report = {};
  background.setSource(cover("red"));
  const red = await pixel();
  report["still artwork renders"] = red[0] > 120 && red[2] < 30 && canvas.hasAttribute("data-opaque");
  background.setSource(cover("blue"));
  await new Promise(done => setTimeout(done, 100));
  background.resize();
  const blue = await pixel();
  report["a new cover replaces the old one"] = blue[2] > 120 && blue[0] < 30;
  const video = document.createElement("video");
  video.muted = true;
  const frame = cover("lime");
  video.srcObject = frame.captureStream(24);
  const playing = video.play();
  frame.getContext("2d").fillRect(0, 0, 64, 64);
  await playing;
  background.setSource(video);
  await new Promise(done => setTimeout(done, 100));
  background.resize();
  const green = await pixel();
  report["video switches blur and opacity"] = green[1] > 120 && green[0] < 30 && canvas.style.opacity === "0.6";
  video.pause();
  for (const track of video.srcObject.getTracks()) track.stop();
  background.setSource(null);
  report["clearing the source reveals the host"] = canvas.style.opacity === "0" && !canvas.hasAttribute("data-opaque");
  report["no WebGL errors"] = gl.getError() === gl.NO_ERROR;
  background.destroy();
  return report;
`);
