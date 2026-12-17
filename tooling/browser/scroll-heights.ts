// The host consumes line heights and never supplies word or letter geometry.
import { runCheck, sleep, STEP_S } from "./harness";

runCheck(async check => {
  await check.start({ at: 15 * STEP_S, playing: false, words: true });
  const initial = await check.evaluate<number>(`(() => {
    const scroller = document.getElementById("scroller");
    const line = scroller.querySelector('[data-line-number="15"]');
    let reads=0;
    for(const [obj,prop] of [[Range.prototype,"getClientRects"],[Range.prototype,"getBoundingClientRect"],
      [CanvasRenderingContext2D.prototype,"measureText"],[CanvasRenderingContext2D.prototype,"fillText"]]){
      const old=obj[prop];
      obj[prop]=function(...args){reads++;return old.apply(this,args);};
    }
    const get=Element.prototype.getBoundingClientRect;
    Element.prototype.getBoundingClientRect=function(){
      if(this.closest(".blyrics--line"))reads++;
      return get.call(this);
    };
    window.position=()=>({reads,height:line.offsetHeight,words:line.querySelectorAll(".blyrics--word").length});
    const height=line.offsetHeight;
    scroller.style.width="350px";
    return height;
  })()`);
  await sleep(1000);
  const after = await check.evaluate<{ reads: number; height: number; words: number }>("position()");
  check.expect("Rust wraps the lyrics at the new width", after.height > initial, initial + " to " + after.height);
  check.expect("no text measurements or canvas glyphs", after.reads === 0);
  check.expect("no word elements in the transcript", after.words === 0);
});
