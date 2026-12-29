---
"@braccato/core": minor
---

The animated background blends whenever its picture changes: into and out of videos and animated covers, while the player is paused, after a seek, and when a player loads another file. Dimming and different artwork and video settings blend along, and motion glides to a stop on pause. A loop that starts over no longer restarts the picture.

A beat now zooms the finished picture by up to 2.5% for artwork and 4% for video, up from 2%, under a steady vignette, with the same quick attack and soft release for artwork as for video. The `beat` callback may return `{ speed, zoom }` to drive the two apart. Backgrounds have a `setOverrides` method, so a host can change settings without a new canvas.
