---
"@braccato/provider-blyrics": patch
---

Comparing provider results against reference text takes less work, especially when the lyrics match exactly. Matching still counts repeated pairs and handles Unicode text the same way.

A provider chain can now be reused across songs without mixing up their lyrics. Concurrent requests for the same song and cancellation signal share a single provider fetch.
