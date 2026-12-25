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
      const label = new Error().stack.includes("commands.js") ? next.label : "";
      if (label === "quads into the atlas: fs_panels") panels++;
      if (label === "quads into the atlas: fs_hdr_text") text++;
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
    const white = n => "color(srgb-linear " + [n,n,n].join(" ") + ")";
    const theme = (level, panel = false, extra = []) => view.setProgram("", {
      sync:"richsync",playing:false,host:{root:10,mode:"scroll",fullscreen:true},
      rules:[{conditions:["paused","fullscreen","richsync"],values:{
        "--blyrics-line-bg-color":panel ? "#282749" : "transparent",
        "--blyrics-font-size":"48px","--blyrics-lyric-active-color":white(level),
        "--blyrics-animate-highlight-glow":"0"
      }}, ...extra]
    });
    const display = async enabled => {
      high.matches = enabled;
      high.dispatchEvent(new Event("change"));
      await wait();
      view.snapshot();
    };
    // The shader made for one kind of quad joins in once it is compiled.
    const uses = async (count, time) => {
      for (let i = 0; i < 120 && !count(); i++) {
        await wait();
        view.setTime(time + i / 1000, false);
        view.snapshot();
      }
      return count() > 0;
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
      results["HDR playback uses the text batch"] = await uses(() => text, 2.6);
      results["HDR display uses extended tone mapping"] = view.stats().hdr &&
        canvas.getConfiguration().toneMapping?.mode === "extended";
      // On some GPUs, white and full opacity round down one rgba16float step.
      const nearOne = value => Math.abs(value - 1) <= 2 ** -11;
      const capture = async (expected, sample) => {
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
            if (sample && nearOne(values[index+3])) sample(x, values[index], values[index+1]);
            peak = Math.max(peak,values[index]);
            alpha = Math.max(alpha,values[index+3]);
          }
          buffer.unmap();
          buffer.destroy();
          if (expected === undefined) return peak;
          return Math.abs(peak-expected) < .01 && nearOne(alpha);
        }
        return false;
      };
      results["2x white reaches 1.353 in extended sRGB with unchanged alpha"] = await capture(1.353);
      theme(1, false, [{conditions:[],values:{
        "--blyrics-word-active-color":white(1.2), "--blyrics-word-animation":"gray"
      },keyframes:{gray:[{offset:"from, to",values:{"--paint-color":"#888"}}]}}]);
      view.snapshot();
      results["word active color wins over general paint"] = await capture(1.083);
      // The crossbar of a single H spans the sweep at both times. The bright
      // band should travel within it while the left stem fades back to white.
      const letter = {...part, words:"H"};
      view.setLyrics([{...letter, parts:[letter]}], {});
      const edge = {conditions:["hdr"], values:{
        "--blyrics-font-size":"180px", "--blyrics-edge-color":"color(srgb-linear 1.5 0.5 0.25)"
      }};
      theme(1, false, [edge]);
      const position = async time => {
        view.setTime(time, false);
        view.snapshot();
        let bright = -1, left = Infinity, stem = 0;
        const peak = await capture(1.194, (x, value, green) => {
          if (value > 1.18 && green < 0.8) bright = Math.max(bright, x);
          if (x < left) { left = x; stem = value; }
        });
        return { bright: peak && left < bright ? bright : -1, stem };
      };
      const first = await position(1.5);
      const second = await position(2.1);
      results["edge alone enables HDR and travels inside a glyph"] = first.bright >= 0 && second.bright > first.bright;
      // 600ms is three half-lives. Allow one float16 step near white.
      results["HDR edge fades toward white on the sung stem"] = first.stem > 1.002 &&
        Math.abs(second.stem - 1 - (first.stem - 1) / 8) <= 2 ** -10;
      await display(false);
      theme(1, false, [{...edge,conditions:[]}]);
      view.setTime(1.5, false);
      const bytes = pixels(view);
      results["SDR clips the edge at white but keeps its tint"] = sdr() &&
        bytes.some((v, i) => i % 4 === 0 && v === 255 && bytes[i+1] < 200 && bytes[i+3] === 255);
      await display(true);
      theme(1, false, [edge, {conditions:[],values:{
        "--blyrics-highlight-swipe-start-to":"1", "--blyrics-highlight-swipe-end-to":"1.25",
        "--blyrics-highlight-swipe-timeline":"formula(value number 1)"
      }}]);
      view.snapshot();
      results["a sweep ending on the glyph leaves no bright strip"] = await capture(1);
      view.setLyrics([{...part, parts:[part]}], {});
      const flare = {conditions:["hdr","paused","fullscreen"],values:{
        "--blyrics-album-primary":"white",
        "--blyrics-richsync-timing-offset":"0ms",
        "--blyrics-word-animation":"flare"
      },keyframes:{flare:[
        {offset:"40%",values:{"--paint-active-color":"color(from var(--blyrics-album-primary) srgb-linear calc(r * 2) g b)"}},
        {offset:"80%",values:{"--paint-active-color":"white"}}
      ]}};
      const fallback = {conditions:["sdr"],values:{"--blyrics-font-weight":"333"}};
      theme(1,false,[flare,fallback]);
      view.setTime(1.2,false);
      view.snapshot();
      results["relative keyframe color enables HDR"] = view.stats().hdr && await capture(1.353);
      view.setTime(2.4,false);
      view.snapshot();
      results["seeking to white keeps the extended target"] = await capture(1);
      const halo = async level => {
        theme(1, false, [{conditions:["hdr"],values:{
          "--blyrics-animate-highlight-glow":"1",
          "--blyrics-lyric-active-color":"black",
          "--blyrics-lyric-inactive-color":"black",
          "--blyrics-glow-color":white(level),
          "--blyrics-highlight-glow-radius-to":"8px",
        }}]);
        view.snapshot();
        return capture();
      };
      const normal = await halo(1.1);
      const bright = await halo(3);
      results["extended glow brightens the halo behind black text"] = normal > 0 && bright > normal * 1.25;
      theme(1,false,[flare,fallback]);
      await display(false);
      results["SDR selects fallback rules"] = sdr() && view.fontWeight === "333";
      await display(true);
      results["HDR reselects nested display rules"] = view.stats().hdr && view.fontWeight !== "333";
      panels = 0;
      theme(2, true);
      results["HDR backgrounds use the panel batch"] = await uses(() => panels, 2.7) && view.stats().hdr;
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
