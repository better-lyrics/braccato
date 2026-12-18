// Exercise the real WebGPU surface on an SDR host. Only display detection
// is emulated. Read the float texture before the browser composites it.
import { runCheck } from "./harness";

runCheck(async check => {
  const report = await check.evaluate<Record<string, boolean>>(`(async () => {
    const module = await import("/pkg/braccato_core_rs.js");
    await module.default();
    const media = window.matchMedia;
    const high = Object.assign(new EventTarget(), { matches: false });
    window.matchMedia = q => q === "(dynamic-range: high)" ? high : media.call(window, q);
    const proto = GPUCanvasContext.prototype;
    const configure = proto.configure;
    const pipeline = GPURenderPassEncoder.prototype.setPipeline;
    let text = 0, panels = 0;
    GPURenderPassEncoder.prototype.setPipeline = function(next) {
      if (next.label === "batched panels") panels++;
      if (next.label === "batched text") text++;
      return pipeline.call(this, next);
    };
    let device, canvas, ignore = false;
    proto.configure = function(config) {
      if (!(this.canvas instanceof HTMLCanvasElement)) return configure.call(this,config);
      device = config.device;
      canvas = this;
      return configure.call(this, {
        ...config, usage: GPUTextureUsage.RENDER_ATTACHMENT | GPUTextureUsage.COPY_SRC,
        toneMapping: ignore ? undefined : config.toneMapping,
      });
    };
    const view = new module.Renderer(document.getElementById("mount"));
    const wait = () => new Promise(requestAnimationFrame);
    const theme = (gain, panel = false) => view.setProgram(".blyrics-container { --blyrics-active-hdr-gain: 1 !important; }", {
      sync:"richsync",playing:false,host:{root:10,mode:"scroll",fullscreen:true},
      rules:[{conditions:["paused","fullscreen","richsync"],values:{
        "--blyrics-line-bg-color":panel ? "#282749" : "transparent",
        "--blyrics-font-size":"48px","--blyrics-lyric-active-color":"white",
        "--blyrics-animate-highlight-glow":"0","--blyrics-active-hdr-gain":String(gain)
      }}]
    });
    const display = async enabled => {
      high.matches = enabled;
      high.dispatchEvent(new Event("change"));
      await wait();
      view.snapshot();
    };
    const sdr = () => !view.stats().hdr && canvas.getConfiguration().format === navigator.gpu.getPreferredCanvasFormat();
    const results = {};
    try {
      theme(2);
      const part = { words: "Highlight", startTimeMs: 0, durationMs: 3000 };
      view.setLyrics([{...part, parts:[part]}], {});
      view.setTime(2.5, false);
      for (let i=0;i<120 && !view.stats().drawnFrames;i++) await wait();
      results["SDR display keeps the preferred format"] = sdr();
      text = 0;
      await display(true);
      view.setTime(2.6, false);
      view.snapshot();
      results["HDR playback uses the text batch"] = text > 0;
      results["HDR display uses extended tone mapping"] = view.stats().hdr &&
        canvas.getConfiguration().toneMapping?.mode === "extended";
      const texture = canvas.getCurrentTexture();
      if (texture.format === "rgba16float") {
        const {width,height} = texture;
        const bytesPerRow = Math.ceil(width/32)*256;
        const buffer = device.createBuffer({size:bytesPerRow*height, usage:GPUBufferUsage.COPY_DST | GPUBufferUsage.MAP_READ});
        const encoder = device.createCommandEncoder();
        encoder.copyTextureToBuffer({texture},{buffer,bytesPerRow},[width,height]);
        device.queue.submit([encoder.finish()]);
        await buffer.mapAsync(GPUMapMode.READ);
        const values = new Float16Array(buffer.getMappedRange());
        let peak = 0, alpha = 0;
        for (let y=0;y<height;y++) for (let x=0;x<width;x++) {
          const index = y*bytesPerRow/2+x*4;
          peak = Math.max(peak,values[index]);
          alpha = Math.max(alpha,values[index+3]);
        }
        results["2x white reaches 1.353 in extended sRGB with unchanged alpha"] =
          Math.abs(peak-1.353) < .01 && alpha === 1;
        buffer.unmap();
        buffer.destroy();
      }
      panels = 0;
      theme(2, true);
      view.snapshot();
      view.setTime(2.7, false);
      view.snapshot();
      results["HDR backgrounds use the panel batch"] = panels > 0 && view.stats().hdr;
      theme(1);
      view.snapshot();
      results["neutral theme opts out"] = sdr();
      theme(2);
      view.snapshot();
      results["theme can re-enable HDR"] = view.stats().hdr;
      await display(false);
      results["moving to an SDR screen restores SDR"] = sdr();
      ignore = true;
      await display(true);
      results["ignored tone mapping falls back to SDR"] = sdr();
    } finally {
      view.destroy();
      view.free();
      GPURenderPassEncoder.prototype.setPipeline = pipeline;
      proto.configure = configure;
      window.matchMedia = media;
    }
    return results;
  })()`);
  for (const [name, ok] of Object.entries(report)) check.expect(name, ok);
});
