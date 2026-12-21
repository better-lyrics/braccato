// Exercise the real WebGPU surface on an SDR host. Only display detection
// is emulated. Read the float texture before the browser composites it.
import { runReport } from "./harness";

runReport(`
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
    const view = new Renderer(mount);
    view.setFonts([window.fixtureFont]);
    const theme = (gain, panel = false, extra = []) => view.setProgram(".blyrics-container { --blyrics-active-hdr-gain: 1 !important; }", {
      sync:"richsync",playing:false,host:{root:10,mode:"scroll",fullscreen:true},
      rules:[{conditions:["paused","fullscreen","richsync"],values:{
        "--blyrics-line-bg-color":panel ? "#282749" : "transparent",
        "--blyrics-font-size":"48px","--blyrics-lyric-active-color":"white",
        "--blyrics-animate-highlight-glow":"0","--blyrics-active-hdr-gain":String(gain)
      }}, ...extra]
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
      const capture = async expected => {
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
          buffer.unmap();
          buffer.destroy();
          if (expected === undefined) return peak;
          return Math.abs(peak-expected) < .01 && alpha === 1;
        }
        return false;
      };
      results["2x white reaches 1.353 in extended sRGB with unchanged alpha"] = await capture(1.353);
      const flare = {conditions:["hdr","paused","fullscreen"],values:{
        "--blyrics-letter-animation":"flare formula(when number letter.duration 300 gt)",
        "--blyrics-word-animation":"formula(hdr-gain number 1 word.duration 3000 div add)",
      },keyframes:{flare:[{offset:"40%",values:{"hdr-gain":"2.5"}},{offset:"80%",values:{"hdr-gain":"1"}}]}};
      const fallback = {conditions:["sdr"],values:{"--blyrics-font-weight":"333"}};
      theme(1,false,[flare,fallback]);
      view.setTime(1.2,false);
      view.snapshot();
      results["word formula and letter flare clamp to 4x"] = view.stats().hdr && await capture(1.825);
      view.setTime(2.4,false);
      view.snapshot();
      results["seeking to the neutral stop leaves only word gain"] = await capture(1.353);
      const halo = async gain => {
        theme(1, false, [{conditions:["hdr"],values:{
          "--blyrics-animate-highlight-glow":"1",
          "--blyrics-lyric-active-color":"black",
          "--blyrics-lyric-inactive-color":"black",
          "--blyrics-glow-color":"white",
          "--blyrics-highlight-glow-radius-to":"8px",
          "--blyrics-glow-hdr-gain":"1.5",
          "--blyrics-letter-animation":"formula(hdr-gain number " + gain + ")"
        }}]);
        view.snapshot();
        return capture();
      };
      const normal = await halo(1);
      const bright = await halo(2);
      results["letter gain brightens the halo behind black text"] = normal > 0 && bright > normal * 1.25;
      theme(1,false,[flare,fallback]);
      await display(false);
      results["SDR selects fallback rules"] = sdr() && view.fontWeight === "333";
      await display(true);
      results["HDR reselects nested display rules"] = view.stats().hdr && view.fontWeight !== "333";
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
      theme(1,false,[flare,fallback]);
      ignore = true;
      await display(true);
      results["ignored tone mapping falls back to SDR"] = sdr() && view.fontWeight === "333";
    } finally {
      view.destroy();
      view.free();
      GPURenderPassEncoder.prototype.setPipeline = pipeline;
      proto.configure = configure;
      window.matchMedia = media;
    }
    return results;
`);
