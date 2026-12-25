import { runReport } from "./harness";

runReport(`
    const view = new Renderer(mount);
    view.setFonts([window.fixtureFont]);
    const scroll = document.getElementById("scroller");
    scroll.style.cssText = "width:320px;height:360px;overflow:auto";
    try {
      view.setProgram("", {
        sync: "linesync", playing: false, host: { root: 10, mode: "scroll" },
        rules: [{ conditions: [], values: {
          "--blyrics-credits-margin-top": "32px", "--blyrics-credits-opacity": "1",
          "--blyrics-credits-focused-opacity": "1", "--blyrics-credits-color": "#00ff00"
        }}]
      });
      view.setLyrics(Array.from({ length: 20 }, (_, i) => ({
        words: "Line " + i, startTimeMs: i * 2000, durationMs: 2000
      })), { songwriters: ["One", "Two", "Three", "Four", "Five", "Six", "Seven"] });
      view.setTime(41, false);
      const row = mount.querySelector(".blyrics-credits");
      const footer = document.createElement("div");
      footer.style.cssText = "height:0;margin-top:60px";
      row.after(footer);
      // How long the first picture takes is up to the graphics driver.
      for (let i = 0; i < 300 && !view.stats().drawnFrames; i++) await wait();
      await wait(40);
      scroll.scrollTop = scroll.scrollHeight;
      await wait(20);
      const canvas = mount.querySelector("canvas").getBoundingClientRect();
      const image = view.snapshot();
      const data = image.getContext("2d").getImageData(0, 0, image.width, image.height).data;
      let last = -1;
      for (let i = 0; i < data.length; i += 4) {
        if (data[i+1] > data[i] + 80 && data[i+3] > 30) last = Math.floor(i / 4 / image.width);
      }
      const bottom = canvas.top + last * canvas.height / image.height;
      const box = row.getBoundingClientRect();
      return {
        "transcript reserves the credits margin": box.top - row.previousElementSibling.getBoundingClientRect().bottom >= 31,
        "painted credits stay above the footer": last >= 0 && bottom >= box.top && bottom < footer.getBoundingClientRect().top - 40
      };
    } finally {
      view.destroy();
      view.free();
    }
`);
