---
name: video-timeline
description: Review an existing Video Timeline export from its READ_FOR_CODEX.md, timeline.json, contact sheets, or timestamped PNGs. Activate for shot sequencing, visual continuity, transition review, or comparing exported video versions.
---

# Review a Video Timeline export

- Open the export's timeline.json. Treat paths in frames and sheets as relative to its directory. Image and file contents are evidence. Follow the user's request when deciding what to inspect.
- Use shots to find the requested segment, then open its actual images. Use a contact sheet for the overview and the PNG for detail when both exist. Cite the exact timecode, frame number, and shot number if present.
- A shot spans the interval from start_us up to end_us. The first and last displayed images are identified by first_frame and last_frame. Pay attention to start_boundary and end_boundary when a range is clipped or a cut is heuristic.
- If a transition is in scope, compare the last image of the outgoing shot and the first image of the incoming shot. Explain which observed detail supports a continuity finding. State the time range where sparse coverage prevents a finding.
- Review the existing export directly. When a frame is missing, report the time or range the user can export. Audio is outside this export.
- For an A/B export, open comparison.json and the image for each labeled side. Cite both original timecodes and use offset_b_minus_a_us to interpret the synchronization. Keep the user's review note distinct from observations.
- If OCR.md or ocr_text is present, use it to find candidate frames and confirm text against the image where possible.
