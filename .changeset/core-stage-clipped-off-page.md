---
"@braccato/core": patch
---

A stage that comes back after the room it has changed no longer stays drawn for the old room. A host may clip the element to the box `braccato:stage-layout` reports, as Better Lyrics does for its karaoke plate, and the stage counted that clip when deciding whether it was on the page. Taking a fullscreen window to a smaller or more scaled screen left the clip below the window, so the stage stopped drawing and measuring and never reported the box that would have moved the clip, which left the karaoke lyrics off the bottom of the screen until the page was zoomed. A stage now checks where its container is a few times a second while it counts itself off the page, and picks up again once that is on the screen.
