# Marketplace gallery images

`gallery-*.png` are 1200 x 780 (Zoom's gallery size); `@2x` copies are 2400 x 1560 for
other listings (Microsoft Store, website). All names and data are fictional
("Biology 101 · Section A", 24 made-up students).

| File | Shows |
|---|---|
| `gallery-1-live.png` | Live page in roster mode: present, late, left early, camera minutes |
| `gallery-2-records.png` | Records list: one record per class |
| `gallery-3-reactions.png` | Record detail, Reactions & feedback: "Yes" check-in and counts |
| `gallery-4-aliases.png` | Configuration > Name Matching: Zoom names matched to the roster |

## Regenerate

From the repo root, with a release build and the UI built (`apps/desktop-ui/dist`), in Git Bash:

```sh
W=/tmp/gallery                      # any empty work folder
python -I docs/publishing/gallery/tools/gen_gallery.py "$W/data"
LOCALAPPDATA="$(cygpath -w "$W/data")" APPDATA="$(cygpath -w "$W/data")" \
  target/release/attendflow-cli.exe serve --port 47899 --ui apps/desktop-ui/dist &
python -I docs/publishing/gallery/tools/seed.py "$W/data" 47899
mkdir -p "$W/shots" && cp packaging/assets/icon-source.png "$W/icon.png"
node docs/publishing/gallery/tools/capture.mjs "$W/shots"
node docs/publishing/gallery/tools/compose.mjs "$W"     # writes $W/out/*.png
```

- Start the server within 15 minutes of generating, or the live class is closed as offline.
- The server uses only the work folder (LOCALAPPDATA is redirected), never your real data,
  and it is not signed in to Zoom. `capture.mjs` makes the UI show "Connected to Zoom" and
  sets the browser clock to about 10 AM so the class times look like a daytime class.
- Playwright with Microsoft Edge is needed; if it is not installed in this repo, set
  `PLAYWRIGHT_MODULE` to its `index.mjs` as a `file:///` URL.
- Headlines and captions are in `tools/compose.mjs`; the frame design is `tools/frame.html`.
