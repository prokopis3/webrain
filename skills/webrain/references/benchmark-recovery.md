# Benchmark recovery playbook

Use when a benchmark-style task hits a page that WebRain can see but not yet
answer. These are workflow fixes, not claims of a BU Bench score.

## 1. Isolate each task in its own browser session

Do not run `webrain_navigate` and `webrain_network` concurrently on the default
tab: the network call can navigate away and the next eval reads a different page.
Open a `session_id` per task (or one CDP endpoint per worker), then run the
navigate/observe/eval/network sequence serially inside it.

Symptom: `bodyText` collapses to a few hundred characters after a successful
navigate, or the wrong page title appears.

## 2. Tooltip-heavy pricing pages

For pages built from icon buttons:

1. `webrain_eval` → select all `button[aria-label^="More info:"]`.
2. For each button: dispatch pointer/mouse hover, click, wait briefly, then read
   the **currently visible** tooltip portal (`[role=tooltip]`,
   `[data-radix-popper-content-wrapper]`, `[data-state=open]`).
3. Deduplicate by button label + tooltip text.
4. If the same tooltip text repeats, the selector is reading a stale portal:
   choose the last visible tooltip owned by the open trigger, not the first node
   in the document.

HeyGen’s pricing page currently renders **128** `More info:` buttons; the task
expects the unique ones (48 tooltips), not 128 duplicate reads.

## 3. Chrome `ERR_HTTP2_PROTOCOL_ERROR`

If `webrain_navigate` returns a Chrome error page but the URL is server-rendered:

1. Try `webrain_scrape` with `full:true` on the same URL — it uses the HTTP
   client and may succeed over HTTP/1.1.
2. Parse embedded state (e.g. `window.__APOLLO_STATE__`) and the locator/API
   JavaScript chunk for the dynamic data.
3. If the browser must render it, relaunch that lane with HTTP/2 disabled
   (Chrome `--disable-http2`), or fetch the data endpoint directly and feed it
   through `webrain_eval`.

Do not report an empty list because navigation failed; report the blocked source
and continue with the server-HTML evidence.

## 4. Scanned PDFs

`webrain_pdf op=extract` can return near-empty text for an image-only manual.
Do not conclude “no match” from empty text. Use:

```text
webrain_pdf {op:"render", path:"manual.pdf", pages:[...], dpi:120, dir:"tmp/pages"}
```

then inspect the PNGs with `webrain_vision` (or a human) for the part/assembly.
Keep PDF page numbers distinct from printed page numbers. Cross-check a parts
inventory (BrickLink/Rebrickable) to decide whether absence is plausible.

## 5. Negative evidence

A missing route is not a missing fact. For “does the site publish X?” tasks:

1. Read the homepage, about/contact/team pages, `sitemap.xml`, robots and any
   linked PDF/vendor forms.
2. Run `webrain_crawl` (spider, allow relevant paths) or a batch over the
   sitemap’s candidate URLs.
3. Report the exact scope searched and the negative finding. Do not infer
   records from news articles or unrelated pages.

## 6. Comparable scoring

These fixes improve task completion; they do not create a BU Bench score. The
upstream protocol requires the same 200 tasks, executor model, findings judge,
browser and timeout. See `tests/integration/challenges/README.md` and
`benchmarks/browser-use/README.md`.
