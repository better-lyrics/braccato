// pnpm exec tsx tooling/browser/dots.ts [path to a built core]
import { runReport } from "./harness";

runReport(`
    const view = new Renderer(mount);
    view.setFonts([window.fixtureFont]);
    const theme = (direction, overrides) => view.setProgram("", {
      rules: [{conditions: [], values: {
        "--blyrics-instrumental-icon": "dots",
        "--blyrics-font-size": "48px",
        "--blyrics-instrumental-animation": "formula(scale number 2)",
        "--blyrics-instrumental-icon-origin": "-0.0266667",
        "--blyrics-instrumental-dot-direction": direction,
        "--blyrics-instrumental-dot-radius": "2.16",
        "--blyrics-instrumental-dot-spacing": "8.16",
        "--blyrics-instrumental-dot-feather": "0.18",
        "--blyrics-instrumental-dot-start": "1.68",
        "--blyrics-instrumental-dot-end": "22.32",
        "--blyrics-instrumental-pulse-scale": "1.08",
        "--blyrics-instrumental-pulse-duration": "3.6s",
        "--blyrics-animate-instrumental": "1",
        "--blyrics-lyric-active-color": "red",
        "--blyrics-lyric-inactive-color": "blue",
        "--blyrics-timing-offset": "0ms",
        "--blyrics-scale": "1",
        "--blyrics-active-scale": "1",
        ...overrides
      }}], playing: false, sync: "synced", host: {mode: "scroll", root: 16}
    });
    theme("inline");
    view.setLyrics([{words:"", isInstrumental:true, startTimeMs:100, durationMs:8000}], {});
    const sample = async time => {
      view.setTime(time, false);
      await firstFrame(() => view);
      await wait(10);
      const image = view.snapshot();
      const data = image.getContext("2d").getImageData(0,0,image.width,image.height).data;
      const columns=new Float32Array(image.width);
      let left=image.width, right=-1, partial=0, area=0, red=0, blue=0, max=0;
      let rx=0, ry=0, bx=0, by=0;
      for(let i=3; i<data.length; i+=4) max=Math.max(max,data[i]);
      for(let i=0; i<data.length; i+=4) {
        const a=data[i+3]/max;
        const x=(i/4)%image.width;
        columns[x]+=a;
        if(a>0.1 && a<0.9) partial++;
        if(a>0.5) {
          left=Math.min(left,x);
          right=Math.max(right,x);
          area++;
          const y=Math.floor(i/4/image.width);
          red+=data[i]; rx+=x*data[i]; ry+=y*data[i];
          blue+=data[i+2]; bx+=x*data[i+2]; by+=y*data[i+2];
        }
      }
      // The number of partly covered pixels should track the combined
      // circumference of the three circles, even when the icon grows.
      const perimeter=2*Math.sqrt(3*Math.PI*area);
      const middle=columns[Math.floor((left+right)/2)]/Math.max(...columns);
      return {middle, width:right-left+1, edge:partial/perimeter, red, blue, dx:rx/red-bx/blue, dy:ry/red-by/blue};
    };
    const first=await sample(1.9), rest=await sample(3.7), last=await sample(5.5);
    theme("up");
    const up=await sample(4.1);
    // At this size the blur atlas samples each dot only three texels across.
    theme("inline", {"--blyrics-font-size":"24px", "--blyrics-line-blur":"5px 5px"});
    const blurred=await sample(3.7);
    view.destroy();
    view.free();
    return {
      "blur keeps the middle dot as bright as its neighbors": blurred.middle>0.9,
      "dot edges stay within a pixel during the pulse": [first,rest,last].every(s=>s.edge>0.4 && s.edge<1.15),
      "pulse increases width by eight percent": Math.abs(first.width/rest.width-1.08)<0.02,
      "fill advances across the dots": first.blue>first.red && last.red>last.blue && first.dx<0,
      "upward fill starts at the bottom": up.dy>1 && Math.abs(up.dx)<1
    };
`);
