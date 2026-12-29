//! Browser host, hit targets and transcript. All row sizes come from Rust.
pub const STYLE_ID: &str = "braccato-rs-style";

pub const CSS: &str = r#"
.brs-host {
  display: block;
  position: relative;
}

/* A theme's panel styles .brs-host. On the stage that is the whole overlay, not a panel. */
.brs-host.brs-stage {
  margin: 0;
  border: 0;
  border-radius: 0;
  padding: 0;
  background: none;
  box-shadow: none;
}

.brs-host > canvas.brs-canvas {
  position: sticky;
  top: 0;
  display: block;
  pointer-events: none;
  z-index: 1;
}

/* The DOM renderer's stylesheet's default, for a page without it: the room above the first line
   is the page's to give, through --blyrics-padding-top (see View::layout). */
:where(.brs-layout.blyrics-container) {
  padding-top: 2rem;
}

.brs-layout.blyrics-container {
  filter: none !important;
  transform: none !important;
  line-height: var(--blyrics-line-height, 1.333);
  position: relative !important;
  isolation: isolate;
  /* Under the canvas, whatever the page's stylesheet says (the DOM renderer's lyrics.css gives the
     container z-index 1): the container stacks what it holds, so a backdrop a page draws in its
     ::before or ::after at z-index -1 would otherwise cover the lines. */
  z-index: 0 !important;
  color: var(--blyrics-lyric-inactive-color, rgb(255 255 255 / 0.3));
  text-decoration-color: var(--blyrics-lyric-active-color, rgb(255 255 255));
  caret-color: var(--blyrics-glow-color, var(--blyrics-highlight-color, rgb(255 255 255 / 0.5)));
}


.brs-layout.blyrics-container > .blyrics--line,
.brs-layout.blyrics-container > .blyrics-credits {
    display:block !important;
    box-sizing:border-box !important;
    width:100% !important;
    margin:var(--brs-row-gap, 0px) 0 0 !important;
    padding:0 !important;
    border:0 !important;
    background:transparent !important;
    filter:none !important;
    transform:none !important;
    animation:none !important;
    transition:none !important;
}
.brs-layout.blyrics-container > .blyrics--line,
.brs-layout .blyrics-credits__text {
    contain:strict !important;
    white-space:pre !important;
    overflow:clip !important;
    font:1px/1px sans-serif !important;
    color:transparent !important;
    -webkit-text-fill-color:transparent !important;
    text-shadow:none !important;
}
.brs-layout:not([data-waiting-for-fonts]) > :is(.blyrics--line,.blyrics-credits):not(:focus-visible) {
    opacity:0 !important;
}
.brs-layout > .blyrics--line::before,
.brs-layout > .blyrics--line::after,
.brs-layout .blyrics-credits__text::before {content:none !important;}
.brs-layout > .blyrics--line[role="button"] {cursor:pointer;}
.brs-layout[data-song-transition] > .blyrics--line {pointer-events:none !important;}
.brs-layout > .blyrics--line:focus-visible {
    outline:2px solid var(--blyrics-lyric-active-color,white) !important;
    outline-offset:-2px;
}
.brs-layout[data-layout="stage"] > :is(.blyrics--line,.blyrics-credits){
    position:absolute !important;
    inset:0;
}
.brs-layout[data-layout="stage"] {
    position:absolute !important;
    inset:0;
    padding:0 !important;
    pointer-events:none;
}
/* The strips show the lyrics, and Chrome would blend them over the same image. Only its bitmap
   goes: a theme can paint artwork on this canvas. */
.brs-host > canvas.brs-canvas:has(+ .brs-strip) {
    content-visibility:hidden !important;
}
.brs-host > canvas.brs-canvas:has(~ [data-fonts-pending]:not([data-song-transition])) {
    visibility:hidden !important;
}
.brs-host > canvas.brs-canvas:has(~ [data-waiting-for-fonts]) {
    display:none !important;
}
.brs-layout.blyrics-container[data-waiting-for-fonts] {
    position:relative !important;
    padding:1rem !important;
    pointer-events:auto;
}
.brs-layout.blyrics-container[data-waiting-for-fonts] > :is(.blyrics--line,.blyrics-credits),
.brs-layout[data-waiting-for-fonts] .blyrics-credits__text {
    position:static !important;
    height:auto !important;
    contain:none !important;
    white-space:pre-wrap !important;
    overflow-wrap:anywhere;
    padding:.4em 0 !important;
    font:600 1.5rem/1.4 system-ui,sans-serif !important;
    color:var(--blyrics-lyric-active-color,white) !important;
    -webkit-text-fill-color:currentColor !important;
}
@media (prefers-reduced-motion: reduce) {
  :where(:root) {
    --blyrics-animate-line-scale: 0;
    --blyrics-animate-word-wobble: 0;
    --blyrics-animate-instrumental: 0;
    --blyrics-animate-decoration-entry: 0;
    --blyrics-scale: 1;
    --blyrics-active-scale: 1;
  }
}
"#;
