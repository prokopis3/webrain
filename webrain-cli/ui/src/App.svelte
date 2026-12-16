<script>
  // `tick` is the one thing runes do not give for free: arrowing through the
  // palette has to scroll the row that is now selected, and the class it looks
  // for only exists after the render flush.
  import { untrack } from "svelte";
  // The composer's menu lives in Palette.svelte, which owns the scroll-into-view
  // for the selected row — that was the only reason `tick` was imported here.
  import Palette from "./Palette.svelte";
  import Toasts from "./Toasts.svelte";
  import ToolsDialog from "./ToolsDialog.svelte";
  // webrain chat · Svelte 5 runes.
  // Wire contract: GET /events (SSE), POST /turn, POST /permission,
  // GET /sessions (+ /sessions/<id>). Unknown runtime events are shown, never
  // dropped: the SDK's catalogue grows and the page should not have to know it.
  const esc = (s) =>
    String(s).replace(/[&<>]/g, (c) => ({ "&": "&amp;", "<": "&lt;", ">": "&gt;" })[c]);

  // The sigils the composer understands, tinted where they are typed. `/` only
  // counts at the start of the draft — the same rule the palette uses, and the
  // reason a picked command was the one kind that never got a tint — while `#`
  // and `@` stay word-anchored so a handle mid-sentence is still prose.
  function markInput(s) {
    return esc(s)
      .replace(/(^)(\/)([\w.:-]+)/, '<mark class="mc">$2$3</mark>')
      .replace(
        /(^|[\s(])([#@])([\w.-]+)/g,
        (_, lead, sig, name) =>
          `${lead}<mark class="${sig === "#" ? "mt" : "ms"}">${sig}${name}</mark>`,
      );
  }

  // Markdown is a dynamic import. `marked` + DOMPurify are the largest things in
  // the bundle and nothing needs them until the first answer arrives, so they
  // live in their own chunk: warmed when the browser is idle, awaited before the
  // first render. Until then a message renders as plain text, which is correct,
  // just unformatted.
  let render = null; // the resolved `render(text)` from the markdown chunk
  let renderRaw = null; // the same chunk's sanitise-only path, for HTML replies
  let mdReady = $state(false);
  let mdLoading = null;
  // The reply's shape, chosen in Settings → Chat. Most models write markdown;
  // some write HTML, and parsing that mangles it. Both go through the same
  // sanitiser, so this is a rendering choice and never a permission.
  let rawHtml = $state(readJson("rawhtml", false));

  function loadMd() {
    mdLoading ??= import("./markdown.js")
      .then((m) => {
        render = m.render;
        renderRaw = m.renderRaw;
        mdReady = true;
      })
      .catch(() => {
        mdLoading = null; // a failed chunk load retries on the next render
      });
    return mdLoading;
  }

  // Where a half-written reply can be cut without breaking it. A blank line is a
  // block boundary only when it is outside a code fence, and a fence is closed
  // when an even number of markers stand before it — so a reply still inside one
  // gets no split at all and is parsed whole, exactly as before.
  function splitStream(text) {
    if (!text || text.indexOf("\n\n") < 0) return null;
    if ((text.match(/```/g) || []).length % 2) return null;
    const fence = text.lastIndexOf("```");
    const cut = text.lastIndexOf("\n\n") + 2;
    if (cut <= fence) return null;
    return [text.slice(0, cut), text.slice(cut)];
  }

  const whenIdle = (fn) =>
    typeof requestIdleCallback === "function" ? requestIdleCallback(fn) : setTimeout(fn, 1200);
  whenIdle(loadMd);

  let items = $state([]); // finished transcript
  let streamText = $state(""); // the reply being written, rendered as plain text
  // What the DOM actually renders. `md()` is marked + DOMPurify over the whole
  // accumulated reply, and a fast model emits deltas faster than the screen
  // refreshes — parsing per delta was O(n²) in reply length and the main reason
  // a long answer janked. One parse per frame is indistinguishable to read.
  let streamView = $state("");
  let streamRaf = 0;
  // The reply split at its last safe block boundary: everything before it is
  // parsed once and left alone, and only the live tail is re-parsed per frame.
  // That is what makes the tail's words new DOM nodes — and a node that is new is
  // the only thing CSS can animate in a stream.
  const streamSplit = $derived(splitStream(streamView));
  function paintStream() {
    if (streamRaf) return;
    streamRaf = requestAnimationFrame(() => {
      streamRaf = 0;
      // The suggestion tail is machine-readable and arrives last; stripped here
      // too, so it never flashes as text at the end of the bubble.
      streamView = parseSuggest(streamText).clean;
      follow();
    });
  }
  function clearStream() {
    if (streamRaf) cancelAnimationFrame(streamRaf);
    streamRaf = 0;
    streamText = "";
    streamView = "";
  }
  let past = $state(null); // history being read, or null for live
  let viewing = $state(""); // which conversation `past` belongs to
  let convos = $state([]);
  // The rail grows as it is scrolled: 20 rows to start, the next 20 when the end
  // comes into view, and no button to press. `more` is the server's own answer to
  // "is there another page" — one row past the page is what it costs to know.
  const PAGE = 20;
  let moreSessions = $state(false);
  let loadingMore = $state(false);
  // Where the next page starts in the server's list. The rail's own row count is
  // the wrong number: row 0 can be the "(new conversation)" placeholder, which is
  // not in the store, so counting rows asked one row past the page and a
  // conversation fell through the gap.
  let railNext = $state(0);
  async function loadMore() {
    if (loadingMore || !moreSessions) return;
    loadingMore = true;
    try {
      const r = await fetch(`/sessions?limit=${PAGE}&offset=${railNext}`);
      if (!r.ok) return;
      const j = await r.json();
      const have = new Set(convos.map((c) => c.id));
      convos = [...convos, ...(j.sessions || []).filter((c) => !have.has(c.id))];
      moreSessions = j.more === true;
      railNext = j.next ?? railNext + PAGE;
    } catch {
      /* the rail keeps what it has */
    } finally {
      loadingMore = false;
    }
  }
  // Reading a thread lifts it to the top, immediately — the row moves under the
  // click that opened it, before the transcript has arrived. A thread the rail was
  // not showing (found by search, several pages down) gets a bare row that the
  // next list read fills in.
  function toTop(id) {
    if (!id) return;
    const row = convos.find((c) => c.id === id);
    convos = row ? [row, ...convos.filter((c) => c.id !== id)] : [{ id, title: "", ts: "", n: 0 }, ...convos];
  }
  let current = $state("");
  let turns = $state([]); // per-turn ledger of the live conversation, newest first
  let pastTurns = $state([]); // the ledger of the conversation being read
  let seededFor = ""; // which conversation the live ledger was restored for
  let busy = $state(false);
  // The server has confirmed this turn (POST /turn succeeded), so a `busy:false`
  // row from the server is news about the turn rather than a race with our own
  // send — the one case in which a list read may lower `busy`.
  let busyAck = false;
  // Which conversation the running turn belongs to, when it is not this tab's.
  // One live session serves every tab, so "busy" alone cannot say *where* work
  // is happening — a new chat opened mid-turn used to inherit the other turn's
  // rows. Frames carry their conversation; this is what they say when they do
  // not belong here.
  let runningIn = $state("");
  // The conversation this tab's own turn was started in. `current` moves the
  // moment you open another thread, so deriving the owner from it painted the
  // Stop button — and the rail's dot — onto whichever conversation you looked
  // at: every chat read as running while one of them was.
  let busyConvo = $state("");
  // Every MCP server the runtime reports on, by name. A server that dies is the
  // reason a turn suddenly has no tools, and until now that arrived as one line
  // inside the collapsed `runtime` row — the page looked like a model that had
  // forgotten how to scrape.
  let mcpHealth = $state({});
  const mcpDown = $derived(
    Object.entries(mcpHealth)
      .filter(([, v]) => v.status !== "connected" && v.status !== "pending")
      .map(([name, v]) => ({ name, ...v })),
  );
  let state = $state("ready"); // ready | running | error | ended
  let asksIn = $state([]); // ask_user questions, first one shown
  let freeAnswer = $state("");
  let call = $state(null); // the model call in flight, from `assistant.usage`
  // A turn is several model calls (plan, tools, answer), and each one reports its
  // own usage. The panel says "this turn", so it reads this running total — not
  // the last call, which made the numbers jump backwards mid-turn.
  let turnUse = $state(null);
  // Restored, because an accidental reload mid-prompt should not cost the prompt.
  let draft = $state(recall("draft", ""));
  // What was typed where. The draft is part of the conversation it was written
  // in: carrying it across a thread switch put one chat's text in another's send
  // box — one Enter away from being posted to the wrong thread.
  const drafts = new Map();
  function swapDraft(next) {
    drafts.set(current, draft);
    draft = drafts.get(next) ?? "";
  }
  let copiedId = $state(-1);
  let marksEl = $state(null); // the tint layer behind the composer
  let pinned = $state(true);
  let logEl = $state(null);
  let raf = 0;
  let seq = 0;
  // Every row id at or below this one came from disk. Those are history: their
  // link previews are fetched when a row is opened, not when it is listed.
  let fromDisk = 0;
  // The conversation the rows in `items` actually belong to. `current` can change
  // under a tab that did not reload its rows — another tab claims a thread and
  // `loadSessions` follows — and the transcript save is a whole-array replace, so
  // without this a tab wrote its *previous* conversation's rows over the new one.
  let rowsFor = $state("");
  // A thread is being fetched. The bar says so while the pane still shows the
  // previous one.
  let opening = $state(false);
  const cards = new Map(); // toolCallId -> item index

  // Composer menus: `/` everything this page can reach, `@` the skills the binary
  // ships, `#` the tools it exposes. One flat list from GET /catalog, each row
  // carrying its own kind and hint, so a menu can never offer something this
  // build does not have — and can offer all of it from one place.
  let catalog = $state({ items: [] });
  let palette = $state(null); // { trigger, query, index }
  const SIGIL = { cmd: "/", skill: "@", tool: "#", builtin: "#" };
  const options = $derived.by(() => {
    if (!palette) return [];
    const q = palette.query.toLowerCase();
    const want = palette.trigger === "/" ? null : palette.trigger === "@" ? "skill" : "tool";
    const rows =
      want === null
        ? catalog.items
        : catalog.items.filter((r) => r.kind === want || (want === "tool" && r.kind === "builtin"));
    // A builtin the Runtime tab switched off is not offered in `#`: that menu is
    // what the model can reach this session, not a catalogue of what exists —
    // and one the runtime withheld is not reachable at all.
    const usable = rows.filter(
      (r) => !withheld.has(r.name) && !(r.kind === "builtin" && builtinOff.includes(r.name)),
    );
    // What the draft already names is not offered again — a pick always writes
    // `@name `, so the trailing space is the boundary that keeps `@web` from
    // hiding `@webrain`. The menu answers "what can I still add".
    const inDraft = (r) => draft.includes(`${SIGIL[r.kind]}${r.name} `);
    // The hint is searched too: "compact" is how you find `/compact` when you
    // remember what it does rather than what it is called.
    return usable.filter((r) => !inDraft(r) && `${r.name} ${r.hint || ""}`.toLowerCase().includes(q));
  });
  // The header counts what matched, the list shows the first screenful of it —
  // a menu that says "14" when 27 matched is a menu that hides the rest.
  const menuRows = $derived(options.slice(0, 14));

  // The session panel is a column on a desktop and a drawer on a phone, so it
  // starts open only where there is room for it.
  //
  // Read once, that decision went stale the moment the window changed size — and
  // an editor tab switch is enough to do that. Above 860px the rail was hidden
  // because `panelOpen` was still false from a narrow layout; below it the rail
  // was visible while `inert` said it was not, so every row, tab and button in
  // the left menu ignored clicks until a reload. The stylesheet's own breakpoint
  // is the truth, so the flag follows it.
  let panelOpen = $state(typeof window !== "undefined" && window.innerWidth > 860);
  if (typeof window !== "undefined") {
    const wide = window.matchMedia("(min-width: 861px)");
    wide.addEventListener("change", (e) => (panelOpen = e.matches));
  }
  // The instruments rail is part of the layout above 1100px and a right-hand
  // drawer below it — this is that drawer's door, and its state. Closed by
  // default: a drawer nobody asked for covers the transcript it is about.
  let instOpen = $state(false);
  // How wide the two rails are, in px, dragged by the handles between them. The
  // grid, the composer's own offset and the handles all read these two vars, so
  // there is one number per side rather than three that can disagree.
  let railW = $state(readJson("rail-w", 256));
  let instW = $state(readJson("inst-w", 240));
  const W_MIN = 160;
  const W_MAX = 480; // shortcut: clamped here, a rail dragged to the window edge eats the transcript
  $effect(() => {
    const s = document.documentElement.style;
    s.setProperty("--rail-w", `${railW}px`);
    s.setProperty("--inst-w", `${instW}px`);
  });
  let gripDrag = null;
  function gripDown(which, e) {
    if (e.button !== 0) return;
    e.preventDefault();
    gripDrag = { which, x: e.clientX, start: which === "rail" ? railW : instW };
    addEventListener("pointermove", gripMove);
    addEventListener("pointerup", gripUp, { once: true });
    addEventListener("pointercancel", gripUp, { once: true });
  }
  function gripMove(e) {
    if (!gripDrag) return;
    // The rail grows to the right, the instruments panel grows to the left.
    const dx = e.clientX - gripDrag.x;
    const raw = gripDrag.which === "rail" ? gripDrag.start + dx : gripDrag.start - dx;
    const w = Math.min(W_MAX, Math.max(W_MIN, raw));
    if (gripDrag.which === "rail") railW = w;
    else instW = w;
  }
  function gripUp() {
    removeEventListener("pointermove", gripMove);
    removeEventListener("pointercancel", gripUp);
    gripDrag = null;
  }
  // A handle that only answers to a mouse is not a handle: the arrow keys step
  // the same number the drag sets, which is what the slider role promises.
  function gripKey(which, e) {
    const d = e.key === "ArrowLeft" ? -16 : e.key === "ArrowRight" ? 16 : 0;
    if (!d) return;
    e.preventDefault();
    const cur = which === "rail" ? railW : instW;
    const w = Math.min(W_MAX, Math.max(W_MIN, cur + d));
    if (which === "rail") railW = w;
    else instW = w;
  }
  // The field drags taller from its top edge, the same way the rails drag wider
  // from theirs — one number, clamped, remembered. `0` is "the one row the CSS
  // asks for", which is what an untouched page shows.
  let composeH = $state(readJson("compose-h", 0));
  const H_MIN = 41; // shortcut: one row at the default size, refined when the drag starts
  const hMax = () => Math.min(420, Math.round(innerHeight * 0.55));
  const clampH = (h) => Math.round(Math.min(hMax(), Math.max(H_MIN, h)));
  $effect(() => {
    document.documentElement.style.setProperty(
      "--compose-h",
      composeH ? `${composeH}px` : "auto",
    );
  });
  let compDrag = null;
  function compDown(e) {
    if (e.button !== 0) return;
    e.preventDefault();
    const field = e.currentTarget.parentElement?.querySelector("textarea");
    compDrag = { y: e.clientY, start: composeH || field?.offsetHeight || H_MIN };
    addEventListener("pointermove", compMove);
    addEventListener("pointerup", compUp, { once: true });
    addEventListener("pointercancel", compUp, { once: true });
  }
  // Up is taller: the handle sits under the field, so dragging the seam towards
  // the top of the page is what grows it.
  function compMove(e) {
    if (compDrag) composeH = clampH(compDrag.start + (compDrag.y - e.clientY));
  }
  function compUp() {
    removeEventListener("pointermove", compMove);
    removeEventListener("pointercancel", compUp);
    compDrag = null;
  }
  // The arrow keys step what the drag sets, which is what the slider role says.
  function compKey(e) {
    if (e.key !== "ArrowUp" && e.key !== "ArrowDown") return;
    e.preventDefault();
    const cur = composeH || H_MIN;
    composeH = clampH(cur + (e.key === "ArrowUp" ? 24 : -24));
  }
  // The corner button, labelled with what pressing it does: a control that
  // always reads "maximize" is one you press to shrink.
  const tall = $derived(composeH > H_MIN + 8);
  function toggleCompose() {
    composeH = tall ? H_MIN : clampH(Math.round(innerHeight * 0.3));
  }
  let q = $state("");
  let hits = $state([]);
  // The row ↵ would open. Arrow keys move it; a new answer resets it, so the
  // first match is always what a hurried Enter takes.
  let sel = $state(0);
  // History search lives in a modal, not in the rail: the rail is a scrolling
  // list, and with a long history the match list sat below the fold, so typing
  // looked like it did nothing. One field, one place — in the middle.
  let findOpen = $state(false);
  let searchSeq = 0;
  let searchTimer = 0;
  let attachSeq = 0;
  let fileInput = $state(null);

  // A setting that outlives the tab: read once at start, written by the effect
  // below. Storage is allowed to be unavailable (private mode), so a failure
  // means the default, never an exception on load.
  function recall(key, fallback) {
    try {
      return localStorage.getItem(`webrain-chat-${key}`) || fallback;
    } catch {
      return fallback;
    }
  }

  function readJson(key, fallback) {
    try {
      return JSON.parse(localStorage.getItem(`webrain-chat-${key}`) || "null") ?? fallback;
    } catch {
      return fallback;
    }
  }

  // The "Agent" control and the model button share one bar above the composer.
  let mode = $state(recall("mode", "agent")); // agent | plan | ask
  // Settings that are not composer controls. Both are sent with every turn, so
  // they live here and are read by `send()` — nothing has to restart.
  let instructions = $state(recall("instructions", ""));
  let language = $state(recall("language", ""));
  let suggest = $state(readJson("suggest", true));
  // The composer's keys, settable from Settings → Chat because a keyboard is the
  // one thing this page cannot guess. Enter always sends and Shift+Enter is
  // always a newline; everything else is a preference.
  const KEY_ACTIONS = [
    ["complete", "complete a / @ # name", "Tab"],
    ["stopSend", "stop the turn and send", "Ctrl+Enter"],
    ["queue", "queue behind the running turn", "Alt+Enter"],
  ];
  let keys = $state({
    ...Object.fromEntries(KEY_ACTIONS.map(([id, , dflt]) => [id, dflt])),
    ...readJson("keys", {}),
  });
  let capturing = $state("");

  // "Ctrl+Shift+K" and "Tab", never "Enter" from a modifier that was not asked
  // for: the comparison is against this string, so it has to be canonical.
  function keyName(e) {
    const mod = [e.ctrlKey && "Ctrl", e.metaKey && "Meta", e.altKey && "Alt", e.shiftKey && "Shift"]
      .filter(Boolean)
      .join("+");
    const k = e.key === " " ? "Space" : e.key.length === 1 ? e.key.toUpperCase() : e.key;
    return mod ? `${mod}+${k}` : k;
  }
  let modelOpen = $state(false);
  let providers = $state([]);
  let provTab = $state(0);
  // The provider row is wider than the dialog once there are a few of them. The
  // scrollbar is hidden, so dragging and the two edge buttons are the ways to
  // reach the rest — and both disappear when there is nothing to reach.
  let tabsEl = $state(null);
  let tabsAt = $state({ left: false, right: false });
  let tabDrag = null; // {x, left, moved} while a pointer is down
  let tabSwallow = false; // a drag ends on a tab: that click is not a pick
  function tabsSync() {
    if (!tabsEl) return;
    const max = tabsEl.scrollWidth - tabsEl.clientWidth;
    tabsAt = { left: tabsEl.scrollLeft > 2, right: tabsEl.scrollLeft < max - 2 };
  }
  function tabsScroll(dir) {
    tabsEl?.scrollBy({ left: dir * Math.max(120, tabsEl.clientWidth * 0.7), behavior: "smooth" });
  }
  function tabsDown(e) {
    if (!tabsEl || e.button !== 0) return;
    tabDrag = { x: e.clientX, left: tabsEl.scrollLeft, moved: 0 };
    // Window listeners, never `setPointerCapture`: capture retargets the
    // `pointerup` — and the `click` derived from it — to the capturing element,
    // so the tab under the cursor stopped receiving clicks entirely.
    addEventListener("pointermove", tabsMove);
    addEventListener("pointerup", tabsUp, { once: true });
    addEventListener("pointercancel", tabsUp, { once: true });
  }
  function tabsMove(e) {
    if (!tabDrag || !tabsEl) return;
    const dx = e.clientX - tabDrag.x;
    tabDrag.moved = Math.max(tabDrag.moved, Math.abs(dx));
    // 4px is under a click's wobble and over a deliberate drag.
    if (tabDrag.moved > 4) tabsEl.scrollLeft = tabDrag.left - dx;
  }
  function tabsUp() {
    removeEventListener("pointermove", tabsMove);
    removeEventListener("pointercancel", tabsUp);
    // A press that travelled is a drag, not a pick: that click is dropped.
    tabSwallow = (tabDrag?.moved ?? 0) > 4;
    tabDrag = null;
  }
  // The row exists only while the dialog is open, and its overflow only exists
  // once its children are appended — which happens in the same flush, one tick
  // after this action runs. ResizeObserver does not help: the container's own box
  // never changes when tabs are added, only `scrollWidth` does, so the first
  // measure has to be deferred past the flush. A frame is too early; a macrotask
  // is not.
  const measureTabs = (node) => {
    tabsEl = node;
    const first = setTimeout(tabsSync, 0);
    const ro = new ResizeObserver(tabsSync);
    ro.observe(node);
    return {
      destroy() {
        clearTimeout(first);
        ro.disconnect();
        if (tabsEl === node) tabsEl = null;
      },
    };
  };
  // Publishing the field's height as a variable is what lets the transcript end
  // above it. It changes as you type a long prompt, so it is observed, not assumed.
  const measureComposer = (node) => {
    const set = () =>
      document.documentElement.style.setProperty("--composer-h", `${node.offsetHeight}px`);
    set();
    const ro = new ResizeObserver(set);
    ro.observe(node);
    return { destroy() { ro.disconnect(); } };
  };
  let models = $state({}); // provider id → live catalogue, fetched on first view
  let modelsErr = $state({});
  let modelsBusy = $state("");
  let modelFilter = $state("");
  // What the provider itself charges for this model, in USD per token. `null`
  // means it publishes no price — the page then says n/a rather than guessing.
  let price = $state(null);
  // Where the figure came from matters as much as the figure: a vendor doc is a
  // date to check, a reseller's catalogue is a list price that may not be what
  // the vendor charges your own key.
  const priceNote = $derived(
    price?.as_of
      ? ` · vendor docs, ${price.as_of}`
      : price?.source === "openrouter"
        ? " · OpenRouter list price"
        : "",
  );
  let ctx = $state(null); // {used, limit} from session.usage_info
  // Which conversation `ctx` and `ctxInfo` belong to: a window is the
  // conversation's own, so switching threads must not carry it over.
  let ctxConvo = $state("");
  // Session info: the same accounting the runtime's own `/context` prints, asked
  // for when the panel opens rather than per frame. The six categories are the
  // runtime's normalisation — `free` and the reserved buffer describe window
  // capacity, not occupancy, so they never add up to the total on their own.
  let ctxInfo = $state(null);
  let ctxOpen = $state(false);
  let ctxBusy = $state(false);
  const ctxPct = $derived(ctx?.limit ? Math.min(100, (ctx.used / ctx.limit) * 100) : 0);
  // The panel's own total: the attribution is the same measurement and is there
  // before the first turn, when the system prompt and the tool definitions are
  // already in the window and `usage_info` has not spoken yet. Reading `ctx.used`
  // alone said "0 / 128k" above a list of rows adding up to 16k.
  const ctxUsed = $derived(Math.max(ctx?.used || 0, ctxInfo?.totalTokens || 0));
  const ctxUsedPct = $derived(ctx?.limit ? Math.min(100, (ctxUsed / ctx.limit) * 100) : 0);
  // 230.5K / 1M, the way a window is spoken about.
  const toks = (n) =>
    n >= 1e6 ? `${(n / 1e6).toFixed(n % 1e6 ? 1 : 0)}M` : `${Math.round(n / 1000)}k`;

  async function seedCtx(id = current) {
    if (!id || ctxConvo === id) return;
    ctxConvo = id;
    ctx = null;
    ctxInfo = null;
    try {
      const j = await (await fetch(`/context?convo=${encodeURIComponent(id)}`)).json();
      // A switch while this was in flight owns the meter now.
      if (ctxConvo !== id) return;
      if (j.promptTokenLimit) ctx = { used: j.totalTokens || 0, limit: j.promptTokenLimit };
    } catch {
      /* no ring until the first turn reports one */
    }
  }

  async function openCtx() {
    ctxOpen = !ctxOpen;
    if (!ctxOpen) return;
    ctxInfo = null;
    try {
      // The conversation's own window and cache: each one runs its own session, so
      // asking without naming it reported whichever thread was opened last.
      ctxInfo = await (await fetch(`/context?convo=${encodeURIComponent(current)}`)).json();
    } catch {
      ctxInfo = { error: "the server is not reachable" };
    }
  }

  // The runtime's buckets, grouped the way the Copilot chat's session-info panel
  // groups them: System (instructions + tool definitions), User Context
  // (messages), and the output reservation apart from both. Percentages are of
  // the prompt allowance, which is the number the runtime actually compacts
  // against. `free` is left out — the ring is the rest of it.
  const ctxGroups = $derived.by(() => {
    const a = ctxInfo?.attribution?.contextAttribution;
    const c = a?.categories;
    if (!c) return [];
    // The session's budget, not the model's advertised window: the header above
    // these rows is `used / promptTokenLimit`, and this page's ring and the
    // runtime's compaction both speak that number. Measured on a 1M-context
    // model the two differ — rows read 1.5% against the header's 12% for the
    // same tokens, which is two bases in one panel.
    const lim = ctxInfo.promptTokenLimit || a.limit || 0;
    const row = (label, n) => {
      const p = lim ? (n / lim) * 100 : 0;
      // A share under a tenth of a percent is not zero, and "0.0%" reads as zero.
      return { label, n, pct: p, show: lim ? (n > 0 && p < 0.1 ? "<0.1%" : `${p.toFixed(1)}%`) : toks(n) };
    };
    const system = [
      row("System Instructions", (c.systemPrompt || 0) + (c.customInstructions || 0)),
      row("Tool Definitions", (c.systemTools || 0) + (c.mcpTools || 0)),
    ].filter((r) => r.n > 0);
    // Tool results are their own line, out of the runtime's per-source `entries`:
    // `kind: "tool"` is the tokens one tool's output left in the window, and the
    // categories roll it into `messages` ("user/assistant/tool message tokens").
    // Subtracting keeps the two rows adding up to the runtime's own figure instead
    // of showing the same tokens twice — VS Code does the same, reporting what the
    // entries do not cover as Messages.
    const listed = ctxInfo?.attribution?.contextAttribution?.entries;
    const toolResults = Array.isArray(listed)
      ? listed.filter((e) => e.kind === "tool").reduce((n, e) => n + (e.tokens || 0), 0)
      : 0;
    const user = [
      row("Messages", Math.max(0, (c.messages || 0) - toolResults)),
      row("Tool Results", toolResults),
    ].filter((r) => r.n > 0);
    // Everything the runtime counted into the prompt that its own categories do
    // not name. Derived, never guessed: the remainder, shown only when there is
    // one. Tool Results was taken out of `messages` above, so it is not counted
    // a second time here.
    const known = (c.systemPrompt || 0) + (c.customInstructions || 0) + (c.systemTools || 0) +
      (c.mcpTools || 0) + (c.messages || 0);
    const other = Math.max(0, (ctxInfo.totalTokens || 0) - known);
    const misc = [row("Other", other)].filter((r) => r.n > 0);
    return [
      { head: "System", tone: "sys", rows: system },
      { head: "User Context", tone: "usr", rows: user },
      { head: "Uncategorized", tone: "oth", rows: misc },
    ].filter((g) => g.rows.length);
  });
  // A reservation is not a share: the buffer overlaps the prompt allowance, so it
  // is printed as tokens rather than a percentage that would not add up. It gets
  // its own segment on the bar, which is the one place the overlap is visible.
  const ctxReserved = $derived(
    ctxInfo?.attribution?.contextAttribution?.categories?.buffer || 0,
  );
  const ctxReservedPct = $derived.by(() => {
    const lim = ctxInfo?.attribution?.contextAttribution?.limit || ctxInfo?.promptTokenLimit || 0;
    return lim ? (ctxReserved / lim) * 100 : 0;
  });

  // A panel that only closes from its own button is a panel you hunt for. Any
  // click outside puts it away, the rule the model dialog already follows; the
  // button sits inside `.ctxwrap`, so the click that opens it is not the click
  // that closes it.
  $effect(() => {
    if (!ctxOpen) return;
    const away = (e) => {
      const wrap = document.querySelector(".ctxwrap");
      if (wrap && e.target instanceof Node && !wrap.contains(e.target)) ctxOpen = false;
    };
    addEventListener("click", away);
    return () => removeEventListener("click", away);
  });

  // Compaction rewrites the conversation it runs on, so it asks first and stays
  // off while a turn is live: the runtime is reading the history it would rewrite.
  async function compactNow() {
    if (ctxBusy || busy) return;
    if (!confirm("compact this history now? the transcript becomes a summary.")) return;
    ctxBusy = true;
    try {
      const j = await (
        await fetch("/command", {
          method: "POST",
          headers: { "content-type": "application/json" },
          body: JSON.stringify({ name: "compact" }),
        })
      ).json();
      push({ kind: j.error ? "err" : "note", text: `compact: ${j.text || j.error || "done"}` });
      ctxInfo = await (await fetch(`/context?convo=${encodeURIComponent(current)}`)).json();
    } catch {
      push({ kind: "err", text: "compact: the server is not reachable" });
    } finally {
      ctxBusy = false;
    }
  }
  let adding = $state(false);
  // `key`, not the env-var *name*: a person adding a vendor has a key in hand and
  // no reason to know what an env var is. The name still exists for a headless
  // run, and an empty key is legal (a local endpoint needs none).
  let fresh = $state({ id: "", base_url: "", model: "", key: "" });
  // A key typed into the model dialog. It goes to the vault, never to a store.
  let keyIn = $state("");
  let effortOpen = $state(false);
  let switching = $state(""); // the model a switch is in flight for
  // The model dialog's staged pick: `{provider, model}`. Choosing only stages —
  // the session changes on Save, so browsing the catalogue cannot switch it.
  let pickDraft = $state(null);
  let settingsOpen = $state(false);
  // Which settings tab you last used. The drawer used to jump back to
  // Connection on every open, which reads as "the tab I pressed did not take" —
  // the pressed tab is remembered instead, and validated so a stale value from
  // an older build cannot open an empty panel.
  const SET_TABS = ["instructions", "chat", "runtime", "connection", "storage", "about"];
  const bootTab = recall("settab", "connection");
  let setTab = $state(SET_TABS.includes(bootTab) ? bootTab : "connection");
  // The runtime switches only the server can honour. Loaded from `/settings`
  // rather than localStorage: a value kept in the page would be a lie the moment
  // the server restarted. These defaults are the server's own, so a failed read
  // shows what is actually in force.
  let rt = $state({
    memory: false,
    session_store: false,
    allow_agents: true,
    parallel_tools: true,
    // Off by default and server-side like the rest: the payload is marked
    // experimental upstream, and asking for it spends output tokens.
    citations: false,
    allowed_models: '',
    max_output_tokens: 4096,
    timeout_secs: 300,
    compact_at: 80,
    // The session's own reasoning effort, which is what a delegated worker
    // inherits. The composer's chip sets it per turn and outranks this.
    effort: "",
    // Standing instructions, held by the runtime instead of pasted onto every
    // prompt: no per-turn tokens, and it survives a restart.
    instructions: "",
  });
  let rtSaved = $state("");
  // Per-row on/off for the `/mcp` and `/skills` cards, keyed `route:name`. Kept
  // beside the card rather than on the row so a redrawn card still shows the
  // last confirmed answer instead of the one the runtime has moved past.
  let toggles = $state({});
  // Arguments being edited for a re-run, keyed by row id. Absent means "show the
  // call as it was made"; present means the row is in an editable state.
  let editArgs = $state({});
  // Prompts waiting behind the running turn, straight from the runtime's queue.
  let queued = $state([]);
  // The agent's own todo rows, when it keeps them. Rendered above the field so a
  // long run shows what it is working on where you are looking, not three
  // screens up in a note the transcript has already scrolled past.
  let todos = $state([]);
  // The runtime hands the todo `status` through as the model wrote it — there is
  // no enum — so the marker reads the words instead of demanding one spelling.
  const todosDone = $derived(todos.filter((t) => /^(done|complet|finish|✓|✔)/i.test(t.status || "")).length);
  const todoMark = (s) =>
    /^(done|complet|finish|✓|✔)/i.test(s || "")
      ? "✓ "
      : /(progress|doing|active|start)/i.test(s || "")
        ? "▸ "
        : "· ";
  const todoDone = (t) => /^(done|complet|finish|✓|✔)/i.test(t?.status || "");
  // The one row the collapsed summary names: the step in progress, else the next
  // still open. That is the line VS Code's list keeps visible while folded.
  const activeTodo = $derived(
    todos.find((t) => /(progress|doing|active|start)/i.test(t.status || "")) ??
      todos.find((t) => !todoDone(t)) ??
      null,
  );
  // The prompts this page drew a bubble for, so the runtime's echo of the same
  // message does not draw a second one. Not rendered, so not reactive.
  let echoed = [];
  // The runtime's own permission policy, which is not the same thing as this
  // page's "Always allow": `allow-all` is the runtime approving path and URL
  // requests too, before the page ever hears about them.
  let pmode = $state("manual");
  let editing = $state(null); // conversation id being renamed
  let editTitle = $state("");
  let think = $state(""); // reasoning text, if the runtime streams one
  // Open by default, and held open for the whole turn: reasoning arrives before
  // the first token, and a closed panel is the one moment you cannot see what the
  // agent is doing. `thinkHold` is the user's own collapse — once they touch it,
  // no chunk re-opens it until the next turn.
  let thinkOpen = $state(true);
  let thinkHold = false;
  // What the agent says it is doing, in its own words, and the tool call whose
  // arguments are still streaming — both only ever shown while a turn runs.
  let intent = $state("");
  let composing = $state("");
  // A provider-hosted tool (today only web search) runs inside the model call,
  // so it has no tool row and no `assistant.intent` — this is its name, live.
  let serverTool = $state("");
  let listening = $state(false);
  let effort = $state(recall("effort", "medium"));
  // The tools chooser is a dialog, not a strip of chips: a dozen tools is a list,
  // and a list you cannot search or fold by server is a list you scroll.
  let toolsOpen = $state(false);
  // Agent / plan / ask was three buttons taking a third of the dock; it is one
  // choice, so it reads as one control that opens.
  let modeOpen = $state(false);
  let modeEl = $state(null);
  // A popover that only closes by picking something is a trap: any press outside
  // dismisses it, the same as every dialog on the page.
  $effect(() => {
    if (!modeOpen || !modeEl) return;
    const away = (e) => {
      if (!modeEl.contains(e.target)) modeOpen = false;
    };
    document.addEventListener("pointerdown", away);
    return () => document.removeEventListener("pointerdown", away);
  });
  // Four palettes, one token set: every theme is the same M3 role map with
  // different colours, so nothing below `:root` knows which one is on. `mint` is
  // the default because it is webrain's own scheme.
  const THEMES = [
    { id: "mint", label: "webrain", hint: "mint on near-black" },
    { id: "dark", label: "dark", hint: "VS Code Dark+ greys and blue" },
    { id: "monokai", label: "monokai", hint: "charcoal, lime and pink" },
    { id: "light", label: "light", hint: "VS Code Light+, for daylight" },
  ];
  let theme = $state(recall("theme", "mint"));
  // Applied here, not only in the effect below, so the saved palette is on the
  // document before the first paint instead of flashing the default. `untrack`
  // says the one-shot read is the point: a reactive read here would re-run the
  // statement as a derived value, which is not what a pre-paint assignment is.
  document.documentElement.dataset.theme = untrack(() => theme);
  let themeOpen = $state(false);
  let themeEl = $state(null);
  $effect(() => {
    document.documentElement.dataset.theme = theme;
    try {
      localStorage.setItem("webrain-chat-theme", theme);
    } catch {
      /* private mode — the theme simply does not stick */
    }
  });
  // Same dismiss rule as the mode menu: any press outside closes it.
  $effect(() => {
    if (!themeOpen || !themeEl) return;
    const away = (e) => {
      if (!themeEl.contains(e.target)) themeOpen = false;
    };
    document.addEventListener("pointerdown", away);
    return () => document.removeEventListener("pointerdown", away);
  });
  // The plan on file. A plan-mode turn writes it and every later prompt carries
  // it (the server does that part); showing it here is the only way to see what
  // "do it" will actually be told.
  let plan = $state("");
  let planOpen = $state(false);
  let planEl = $state(null);
  async function loadPlan() {
    try {
      const r = await fetch("/plan");
      const j = await r.json();
      plan = (j.content ?? "").trim();
    } catch {
      // No plan endpoint (an older server) reads the same as no plan.
      plan = "";
    }
  }
  // On mount, and again whenever the mode leaves `plan` — a plan-mode turn is
  // the only thing that writes it.
  $effect(() => {
    if (mode !== "plan") loadPlan();
  });
  // Same dismiss rule as the theme menu.
  $effect(() => {
    if (!planOpen || !planEl) return;
    const away = (e) => {
      if (!planEl.contains(e.target)) planOpen = false;
    };
    document.addEventListener("pointerdown", away);
    return () => document.removeEventListener("pointerdown", away);
  });
  // The agents this session has running, from the documented `subagent.started`
  // payload: display name, type, execution mode and description are all on the
  // wire. `id` is NOT, which is why this lists them and cannot address one —
  // `POST /agents` needs the task-registry id, and only the untyped `/tasks`
  // read carries that.
  let agents = $state([]);
  let agentsOpen = $state(false);
  let agentsEl = $state(null);
  $effect(() => {
    if (!agentsOpen || !agentsEl) return;
    const away = (e) => {
      if (!agentsEl.contains(e.target)) agentsOpen = false;
    };
    document.addEventListener("pointerdown", away);
    return () => document.removeEventListener("pointerdown", away);
  });
  const MODES = [
    { id: "agent", hint: "act — browse, extract, call tools" },
    { id: "plan", hint: "think first — say what you would do" },
    { id: "ask", hint: "answer from what is already here" },
  ];  let toolsSel = $state(readJson("tools", [])); // restored with the rest of the composer
  // Built-ins are on unless they are listed here. Storing the *off* names rather
  // than the on ones means a tool added to the binary later is available without
  // anyone re-ticking it, and the default state needs no seeding.
  let builtinOff = $state(readJson("tools-builtin-off", []));
  // The runtime's own account of what it disabled for this session, verbatim
  // from its `configuration` event. Shown in the tools checklist because a list
  // of what the model *has* cannot explain a tool that never appears.
  let runtimeOff = $state("");
  // Built-ins this session cannot call, from the catalogue's own flag. The list
  // is the runtime's *registry* (33 names); the allowlist the session was built
  // with serves a handful, and a checkbox for the rest was a switch wired to
  // nothing — ticking `powershell` changed nothing and the model kept answering
  // `no such tool exists in this session`.
  const withheld = $derived(
    new Set(catalog.items.filter((r) => r.kind === "builtin" && r.live === false).map((r) => r.name)),
  );
  const builtinOn = (name) => !builtinOff.includes(name);
  function toggleBuiltin(name) {
    builtinOff = builtinOn(name)
      ? [...builtinOff, name]
      : builtinOff.filter((n) => n !== name);
  }
  // Restored with the draft: the receipt lines used to live in the field, so a
  // reload kept them by accident. Now the field is only prose, and the chips are
  // what has to come back — the files are already on disk.
  let attached = $state(readJson("attached", [])); // uploads the next prompt refers to
  let recSec = $state(0); // seconds elapsed in the current recording
  let thinkMs = $state(null); // how long the reasoning block took, when known
  let thinkAt = 0; // wall clock of the first reasoning chunk, not rendered
  let ctxNoted = false; // the working directory has been announced this turn

  // The session's own provider is whichever row the server flagged, not whatever
  // happens to be first after an add.
  const activeProvider = $derived(providers.find((p) => p.active) || providers[0] || {});

  // What this model's window is, in the order the sources are trustworthy: the
  // vendor's own catalogue for that exact model, then a figure its docs publish
  // for the row, then nothing — which is printed as "not published", never as 0.
  const ctxOf = $derived(
    (models[activeProvider.id] || []).find((m) => m.id === activeProvider.model)?.context ??
      activeProvider.context ??
      null,
  );

  function ctxFor(p) {
    const m = (models[p.id] || []).find((x) => x.id === p.model);
    return m?.context ?? p.context ?? null;
  }

  function ctxText(n) {
    if (!n) return "not published by this provider";
    return n >= 1e6 ? `${(n / 1e6).toFixed(n % 1e6 ? 1 : 0)}M tokens` : `${Math.round(n / 1000)}k tokens`;
  }

  // DeepSeek bills half price outside its peak windows; this reads the rule the
  // server sends rather than restating it here.
  function offPeakNow(op) {
    const d = new Date();
    const utc = `${String(d.getUTCHours()).padStart(2, "0")}:${String(d.getUTCMinutes()).padStart(2, "0")}`;
    const h = d.getUTCHours() + d.getUTCMinutes() / 60;
    const peak =
      (op.days || []).includes(d.getUTCDay()) && (op.peak || []).some(([a, b]) => h >= a && h < b);
    return { peak, utc };
  }

  const pad2 = (n) => String(n).padStart(2, "0");

  // A long turn is a lot of DOM: every tool row keeps its result, and an
  // unbounded transcript is what makes the tab heavy. Render a tail of the live
  // items and let "earlier" grow it back — the items are still all here, so
  // nothing is lost, only not painted.
  let tail = $state(120);
  // The same window for history: a saved scrape can be hundreds of rows, and each
  // one costs a markdown parse, a `shape()` of its result and a link preview — so
  // "open history" painted all of them at once.
  const list = $derived(past ?? items);
  const hiddenCount = $derived(Math.max(0, list.length - tail));
  // The conversation the running turn belongs to. This tab's own turn wins over a
  // foreign one: two conversations can now be mid-turn at the same time, and the
  // Stop button and the "working" state belong to the thread on screen.
  const runningConvo = $derived(busy ? busyConvo || current : runningIn);
  const shown = $derived(list.length > tail ? list.slice(-tail) : list);
  // Which ledger the panel is reading: a saved conversation shows its own, so
  // the numbers stop changing to the live one's the moment you open history.
  const ledger = $derived(past ? pastTurns : turns);
  const stats = $derived.by(() => {
    // While a turn runs the panel's own label is "this turn", so it reads the
    // running total of every call in it. Reading `call` here is what made the
    // numbers flicker: each new call replaced the last one's figures, so the
    // cost and the counts appeared to jump backwards as the turn progressed.
    // Cost is computed from the provider's published per-token price when there
    // is one; the SDK's own `nano_aiu` is 0 on BYOK turns, where the key pays.
    // `!past` because a turn is not the property of a thread you are only
    // reading: the panel shows that conversation's own ledger row instead.
    if (turnUse && !past) {
      const speed =
        turnUse.duration > 0 ? (turnUse.outputTokens / (turnUse.duration / 1000)).toFixed(1) : "—";
      return {
        model: turnUse.model || "—",
        tok: `${turnUse.inputTokens} / ${turnUse.outputTokens}`,
        speed,
        // The share of this turn's input the provider served from its prompt
        // cache. `inputTokens` already includes the cached part, so this is a
        // ratio of that, not an addition to it.
        hit:
          turnUse.inputTokens > 0
            ? `${Math.round(((turnUse.cacheReadTokens ?? 0) / turnUse.inputTokens) * 100)}%`
            : "—",
        cost: money(spend(turnUse.inputTokens, turnUse.outputTokens, turnUse.cacheReadTokens ?? 0)),
        calls: turnUse.calls > 1 ? `${turnUse.calls} calls` : "",
      };
    }
    const t = ledger[0];
    // The cache share is the one header number a reopened conversation used to
    // lose: the stored row has `cached` and `input`, so the same ratio comes back
    // instead of an em-dash where a percentage was.
    const hit = t && t.input > 0 ? `${Math.round(((t.cached ?? 0) / t.input) * 100)}%` : "—";
    return t
      ? { model: t.model, tok: `${t.input} / ${t.output}`, speed: t.speed, hit, cost: t.cost }
      : { model: "—", tok: "— / —", speed: "—", hit: "—", cost: "—" };
  });
  // Nothing measured yet: the header and the panel say so once, instead of
  // printing six em-dashes and calling it data.
  const measured = $derived(!!turnUse || ledger.length > 0);

  // What the model is doing right now, in one line, read off the events already
  // on screen: the tool that is running, the reasoning stream, or the wait for
  // the first token. VS Code shows the same thing; deriving it from the spine
  // below rather than from a second event model is what keeps the two honest.
  const liveStep = $derived.by(() => {
    if (!busy) return "";
    const last = [...items].reverse().find((i) => i.kind === "tool");
    if (last?.status === "run") return stepTitle(last);
    if (composing) return `asking for ${composing}`;
    if (serverTool) return serverTool;
    // The agent's own sentence beats "thinking", which says nothing a reader
    // cannot already see from the panel below it.
    if (intent) return intent;
    if (think && !streamText) return "thinking";
    // "Searched the web for \"…\" · writing" — the same sentence the faded row
    // above it carries, so the live line never invents a second name for a step.
    if (last) return `${stepTitle(last)} · writing`;
    return state === "running" ? "working" : "waiting";
  });

  // One frame at a time: reading scrollHeight on every delta is what makes a
  // long reply stutter. A row landing is eased over a few frames; a token or two
  // is set directly, because easing that would leave the pane reading behind the
  // text it is following.
  function follow() {
    if (!pinned || raf) return;
    raf = requestAnimationFrame(() => {
      raf = 0;
      if (!logEl || !pinned) return;
      const gap = logEl.scrollHeight - logEl.scrollTop - logEl.clientHeight;
      if (gap <= 2) return;
      logEl.scrollTop += gap > 24 ? Math.ceil(gap / 3) : gap;
      if (gap > 24) follow();
    });
  }

  function push(item) {
    // `t` is not decoration: a tool row's duration is the difference between
    // when the runtime announced the call and when it answered it.
    const id = ++seq;
    items = [...items, { id, t: Date.now(), ...item }];
    follow();
    // The id is returned so a caller can patch the row it just made; mutating
    // the object it passed in would not be observable.
    return id;
  }

  // A tool row that never got its `tool.execution_complete` — the turn was
  // stopped or steered, or the stream dropped the frame — must not spin forever.
  // One rule for every way the page learns a call is dead: the turn ended, the
  // runtime reported it interrupted, or a transcript was restored for an idle
  // conversation.
  function closeRuns(list, why = "no result recorded — the turn ended before it returned") {
    return list.map((i) =>
      i.kind === "tool" && i.status === "run" ? { ...i, status: "fail", note: why } : i,
    );
  }

  // The reasoning that belonged to the step which just finished. Attaching it to
  // the row it produced is what turns one block at the end of a turn into "this
  // is why that call happened"; the live panel is then empty again, so it only
  // ever holds reasoning that has not landed next to anything yet.
  function takeThink() {
    const text = think.trim();
    const ms = thinkAt ? Date.now() - thinkAt : null;
    think = "";
    thinkMs = null;
    thinkAt = 0;
    if (!text) return;
    // Its own row, in transcript order: it arrives *before* the call it explains,
    // and a row is what makes it survive into a saved conversation.
    push({ kind: "think", text, ms });
  }

  // One card per open approval. A reload while a decision is pending used to
  // strand the turn: the runtime waited for an answer the page could no longer
  // give. `loadPending` asks the server what is still open and redraws it.
  function askCard(d) {
    const key = toolKey(d);
    if (autoTools.includes(key)) return answerPermission(d.id, true);
    if (items.some((it) => it.kind === "ask" && it.pid === d.id)) return;
    // `what` keeps the runtime's own kind — `ask` owns the row, and a memory
    // write has to keep saying it is a memory write.
    const { id: pid, kind: what, ...rest } = d;
    return push({ ...rest, what, kind: "ask", pid, key, ans: "" });
  }

  // Ask the runtime to bring a server back. The status event that follows is
  // what clears the banner, so a failure stays visible instead of flickering.
  async function reconnectMcp(name) {
    try {
      const j = await (
        await fetch("/mcp", {
          method: "POST",
          headers: { "content-type": "application/json" },
          body: JSON.stringify({ server: name, enabled: true }),
        })
      ).json();
      if (j.error) push({ kind: "note", text: `${name}: ${j.error}` });
    } catch {
      push({ kind: "note", text: "mcp: the server is not reachable" });
    }
  }

  async function loadPending() {
    try {
      const j = await (await fetch("/pending")).json();
      for (const d of j.asks || []) askCard(d);
    } catch {
      /* nothing pending is not a failure */
    }
  }

  // The runtime's queue, not one this page invents: `queue` waits behind the
  // running turn, `steer` interrupts it. Both are already reachable from the
  // composer, so the only thing missing was being able to see them.
  async function loadQueue() {
    try {
      const j = await (await fetch("/queue")).json();
      queued = j.items || [];
    } catch {
      queued = [];
    }
  }

  // `steered: false` means the runtime kept the prompt in the queue because the
  // running turn would not yield — which looks exactly like success unless it is
  // said out loud. If it refused, stopping the turn is the only thing that
  // forces it, and that is what "send now" promised in the first place.
  async function promote(q) {
    let j = await queueCall({ id: q.id });
    if (j && j.steered === false) {
      await fetch("/stop", { method: "POST" }).catch(() => {});
      j = await queueCall({ id: q.id });
      push({
        kind: j && j.steered ? "note" : "err",
        text:
          j && j.steered
            ? "queued prompt forced — the turn was stopped"
            : "queue: still queued after stopping the turn",
      });
    }
  }

  // A queued prompt you can send but not correct is one you retype in the
  // composer, which starts a second turn instead of fixing the first.
  async function editQueued(q) {
    const text = prompt("queued prompt", q.text);
    if (text == null) return;
    if (text.trim() === q.text) return loadQueue();
    await queueCall({ id: q.id, text });
  }

  async function dropQueued(q) {
    await queueCall({ id: q.id, remove: true });
  }

  async function queueCall(body) {
    try {
      const j = await (
        await fetch("/queue", {
          method: "POST",
          headers: { "content-type": "application/json" },
          body: JSON.stringify(body),
        })
      ).json();
      if (j.error) push({ kind: "note", text: `queue: ${j.error}` });
      await loadQueue();
      return j;
    } catch {
      push({ kind: "note", text: "queue: the server is not reachable" });
    }
    await loadQueue();
  }

  // The runtime keeps one rewind point per user turn. `/undo` only puts back the
  // files of the last change, and `/fork` only copies the transcript: neither
  // walks the conversation itself back.
  async function showRewind() {
    let j;
    try {
      j = await (await fetch("/rewind")).json();
    } catch {
      return push({ kind: "note", text: "rewind: the server is not reachable" });
    }
    if (j.error) return push({ kind: "note", text: `rewind: ${j.error}` });
    if (j.unavailable) return push({ kind: "note", text: `rewind: ${j.unavailable}` });
    const pts = (j.points || []).slice(-12).reverse();
    if (!pts.length) return push({ kind: "note", text: "rewind: no turns recorded yet" });
    push({
      kind: "pick",
      title: `rewind to a turn · ${j.files ? "files can be restored" : "conversation only"}`,
      rows: pts.map((p) => {
        const point = (p.text || "").trim();
        const label = point || "(no text)";
        return {
          label: label.length > 90 ? `${label.slice(0, 90)}…` : label,
          note: [p.ts ? p.ts.slice(0, 16).replace("T", " ") : "", p.files ? `${p.files} files` : ""]
            .filter(Boolean)
            .join(" · "),
          // Plain data, dispatched by `runPick`: a closure stored in reactive
          // state does not survive the trip through the proxy.
          act: "rewind",
          event: p.event,
          text: point,
          // Only when this turn actually captured something: a button that would
          // restore nothing is a promise the session never made.
          extra: p.files > 0
            ? { label: "…and files", act: "rewind-files", event: p.event, text: point }
            : null,
        };
      }),
    });
  }

  function runPick(r) {
    if (r.act === "rewind") return doRewind(r.event, r.text, false);
    if (r.act === "rewind-files") return doRewind(r.event, r.text, true);
    if (r.act === "workspace-open") {
      fetch(`/workspace?p=${encodeURIComponent(r.path)}`)
        .then((x) => x.json())
        .then((j) =>
          push({
            kind: "note",
            text: j.error
              ? `workspace: ${j.error}`
              : `workspace: ${r.path}\n${String(j.content || "").slice(0, 4000)}`,
          }),
        )
        .catch(() => push({ kind: "note", text: "workspace: the server is not reachable" }));
    }
    if (r.act === "change-show") {
      push({ kind: "note", text: `changes: ${r.path}\n${String(r.diff || "").slice(0, 4000)}` });
    }
    if (r.act === "task-cancel") {
      fetch("/tasks", {
        method: "POST",
        headers: { "content-type": "application/json" },
        body: JSON.stringify({ id: r.id }),
      })
        .then((x) => x.json())
        .then((j) =>
          push({
            kind: "note",
            text: j.cancelled
              ? `task ${r.id} cancelled`
              : `task ${r.id}: ${j.error || "not cancelled"}`,
          }),
        )
        .catch(() => push({ kind: "note", text: "tasks: the server is not reachable" }));
    }
    if (r.act === "runtime-probe") {
      fetch(`/runtime?what=${encodeURIComponent(r.what)}`)
        .then((x) => x.json())
        .then((j) => {
          const body = j.error ? j.error : j.note || JSON.stringify(j.ok ? j.data : j.error);
          push({ kind: "note", text: `runtime ${r.what}: ${String(body).slice(0, 2000)}` });
        })
        .catch(() => push({ kind: "note", text: "runtime: the server is not reachable" }));
    }
    if (r.act === "mcp-oauth") {
      fetch("/mcp/oauth", {
        method: "POST",
        headers: { "content-type": "application/json" },
        body: JSON.stringify({ server: r.server }),
      })
        .then((x) => x.json())
        .then((j) => {
          if (!j.ok) return push({ kind: "err", text: `mcp ${r.server}: ${j.error}` });
          if (j.url)
            return push({
              kind: "note",
              text: `mcp ${r.server}: finish signing in at\n${j.url}`,
            });
          push({
            kind: "note",
            text: `mcp ${r.server}: already signed in — the runtime reconnects it on its own`,
          });
        })
        .catch(() => push({ kind: "err", text: "mcp oauth: the server is not reachable" }));
    }
  }

  // When this page did a rewind itself: `session.snapshot_rewind` follows the
  // call, and its row already says it — a second note for one action is noise.
  let rewindAt = 0;

  async function doRewind(event, label, files) {
    if (files) {
      // Restoring files writes to the workspace, so the list is read first and
      // shown before anything moves.
      let p;
      try {
        p = await (
          await fetch("/rewind", {
            method: "POST",
            headers: { "content-type": "application/json" },
            body: JSON.stringify({ event, preview: true }),
          })
        ).json();
      } catch {
        return push({ kind: "note", text: "rewind: the server is not reachable" });
      }
      if (p.error) return push({ kind: "note", text: `rewind: ${p.error}` });
      if (!p.available) {
        return push({ kind: "note", text: `rewind: files cannot be restored — ${p.reason || "not tracked"}` });
      }
      const list = (p.files || [])
        .map((f) => `${f.change} ${f.path}`)
        .slice(0, 20)
        .join("\n");
      if (!confirm(`Restore ${(p.files || []).length} file(s) and drop the turns after this one?\n\n${list}`)) {
        return;
      }
    }
    let j;
    try {
      j = await (
        await fetch("/rewind", {
          method: "POST",
          headers: { "content-type": "application/json" },
          body: JSON.stringify({ event, files }),
        })
      ).json();
    } catch {
      return push({ kind: "note", text: "rewind: the server is not reachable" });
    }
    if (j.error) return push({ kind: "note", text: `rewind: ${j.error}` });
    if (j.outcome && j.outcome !== "success") {
      return push({ kind: "note", text: `rewind: ${j.outcome}${j.error ? ` — ${j.error}` : ""}` });
    }
    // The runtime dropped those turns, so the page must too — otherwise the
    // transcript keeps showing what the agent no longer remembers. `>= 0`, not
    // `> 0`: rewinding to the first turn empties the transcript, it does not
    // silently leave it alone.
    const at = items.findLastIndex?.((i) => i.kind === "user" && (i.text || "").includes(label));
    if (at >= 0) items = items.slice(0, at);
    rewindAt = Date.now();
    push({
      kind: "note",
      text: `rewound${j.removed != null ? ` · ${j.removed} events dropped` : ""}${
        (j.restored || []).length ? ` · ${j.restored.length} files restored` : ""
      }`,
    });
  }

  function text(d) {
    return d.delta ?? d.deltaContent ?? d.text ?? "";
  }

  // Any event the page does not model still lands somewhere — but a turn emits a
  // dozen lifecycle events (mcp_server_status_changed, model.call_start, …) before
  // the first token, and one row each buried the answer they were announcing.
  // They collapse into a single `runtime` row that counts them and keeps the last
  // 200 inside a disclosure, so nothing is dropped and nothing shouts.
  function activity(type, data) {
    const line = `${type}  ${JSON.stringify(data ?? {}).slice(0, 200)}`;
    const last = items[items.length - 1];
    if (last?.kind === "act") {
      items = [
        ...items.slice(0, -1),
        { ...last, n: (last.n || 1) + 1, lines: [...(last.lines || []).slice(-200), line] },
      ];
      return follow();
    }
    push({ kind: "act", type: "runtime", n: 1, lines: [line] });
  }

  function handle(f) {
    const d = f.data || {};
    switch (f.type) {
      // What the runtime switched off, in its own words. This is why the
      // checklist has no `edit` or `view` row: the session's tool set is fixed
      // when it is created, and the ones it withheld are named here rather than
      // silently missing from a list that only shows what it kept.
      case "configuration": {
        const said = d.message || d.reason || "";
        runtimeOff = String(said).trim() || JSON.stringify(d).slice(0, 600);
        return activity(f.type, d);
      }
      // The agent's own one-line description of what it is doing. Cheaper than a
      // guess and better than "working", so it replaces the spinner's label.
      case "assistant.intent":
        intent = (d.intent || "").trim();
        return;
      // A model call is being retried: without this the page shows a spinner and
      // then an answer, with no hint that the first attempt failed.
      case "assistant.turn_retry": {
        const why = d.reason ? ` (${d.reason})` : "";
        return push({ kind: "note", text: `retrying the model call${why}` });
      }
      // What was running when the turn was stopped. `abort` only prints our own
      // reason, so without this a three-minute scrape just stops.
      case "agent.interrupted": {
        const was = d.activity ? `${d.activity}` : "work";
        const took = d.elapsed_ms ? ` after ${ms(Math.round(d.elapsed_ms))}` : "";
        return push({ kind: "note", text: `interrupted: ${was}${took}` });
      }
      // The arguments of a tool call, while the model is still composing them.
      case "assistant.tool_call_delta":
        if (d.tool_name) composing = d.tool_name;
        return;
      // A message that did not come from this composer: an autopilot
      // continuation, or a steering note another client sent. It used to be
      // dropped, so the transcript showed an answer to a question nobody could
      // see. The test is "did I send this", not equality — the prompt reaches
      // the runtime with a mode sentence on the front.
      case "user.message": {
        const said = (d.content || d.transformedContent || "").trim();
        if (!said) return;
        const mine = echoed.findIndex((p) => p && said.includes(p));
        if (mine >= 0) return void echoed.splice(mine, 1);
        return push({ kind: "user", text: said });
      }
      // A tab that reconnected mid-answer is handed the text this turn has said so
      // far, straight from the server's draft. Without it a reconnect in the middle
      // of a long answer left the pane blank until the final message landed.
      case "webrain.resume":
        if (d.text) {
          streamText = d.text;
          paintStream();
        }
        return;
      // The server's fan-out lagged and dropped frames. What was lost can be a
      // tool result or the end of the turn, so ask the server rather than guess:
      // reconcile the turn and settle any row left spinning by the gap.
      case "webrain.gap": {
        syncBusy();
        if (!busy) items = closeRuns(items);
        return;
      }
      case "assistant.message_delta":
        streamText += text(d);
        return paintStream();
      case "assistant.message": {
        // The deltas were the same characters: settle the bubble, do not add one.
        // Whatever the model reasoned before writing this is this message's
        // thinking, so it is filed above it.
        takeThink();
        // The terminal message is the finalized envelope for any hosted tool.
        serverTool = "";
        // Its last line is the three follow-ups it would ask next. Kept as a
        // field on the row, removed from the text — the transcript stores what a
        // reader would copy, and the chips come back on reload.
        const said = parseSuggest(d.content || d.message || d.text || streamText);
        // Sources the provider attributed the answer to, when `citations` is on
        // in settings. The runtime sends `{sources, spans}`; only `sources` is
        // drawn — a span list would need offsets re-mapped onto the rendered
        // markdown, and a source list a reader can open is the useful half.
        // Turn-scoped by the protocol's own wording, so it is not persisted.
        const cites = Array.isArray(d.citations?.sources) && d.citations.sources.length
          ? d.citations.sources
          : undefined;
        push({
          kind: "assistant",
          text: said.clean,
          suggest: said.list.length ? said.list : undefined,
          cites,
        });
        return clearStream();
      }
      case "tool.execution_start": {
        const id = ++seq;
        composing = "";
        cards.set(d.toolCallId || d.toolName, id);
        const raw = d.toolName || d.tool_name || d.name || "tool";
        // The reasoning that chose this tool belongs directly above it.
        takeThink();
        return push({
          id,
          kind: "tool",
          // `webrain-webrain_navigate` is the wire name; `webrain_navigate` is
          // the one a reader recognises. Keep both: `/tool` only answers to the
          // wire name, so a re-run has to send that one back.
          name: raw.replace(/^webrain-/, ""),
          raw,
          args: d.arguments ? JSON.stringify(d.arguments, null, 1) : "",
          status: "run",
        });
      }
      // `tool.execution_end` is not a runtime event — it was an arm that could
      // never fire. `tool.execution_complete` is the one that settles a row.
      case "tool.execution_complete": {
        let id = cards.get(d.toolCallId || d.toolName);
        if (id == null) {
          // A completion whose start this tab never saw (a reconnected stream, a
          // reload mid-turn) still settles the newest running row of the same
          // tool instead of being dropped while that row spins forever.
          const norm = (d.toolName || d.tool_name || d.name || "").replace(/^webrain-/, "");
          const row = [...items]
            .reverse()
            .find((i) => i.kind === "tool" && i.status === "run" && (i.raw === d.toolName || i.name === norm));
          id = row?.id;
        }
        if (id == null) return activity(f.type, d);
        const failed = d.success === false || !!d.error;
        // The result is what the tool actually returned — JSON, text, or the
        // model's error. It is shown verbatim, because a source list the page
        // re-invented would be a made-up citation.
        const raw = d.result ?? d.output ?? d.content ?? d.error ?? "";
        // The runtime hands an MCP call back as `{ content, detailedContent }`,
        // and for most servers both carry the same text — printing the envelope
        // printed the payload twice. The inner text is the result.
        const body = typeof raw === "object" && raw ? (raw.detailedContent ?? raw.content ?? raw) : raw;
        const result = typeof body === "string" ? body : JSON.stringify(body, null, 1);
        // `error` arrives as a string, an object or nothing at all, and an object
        // printed straight into the row reads `[object Object]` — which is what
        // a failed scrape showed for months.
        const why = noteText(d.error) || "failed";
        items = items.map((i) =>
          i.id === id
            ? {
                ...i,
                status: failed ? "fail" : "ok",
                note: failed ? why : "",
                ms: Date.now() - (i.t ?? Date.now()),
                result: result.slice(0, 20000),
                links: linksOf(result),
              }
            : i,
        );
        return;
      }
      case "webrain.model":
        return; // the 900 ms live sample; superseded by assistant.usage when it lands
      case "assistant.usage":
        // Exact per-call numbers, straight from the runtime: tokens, cache reads,
        // reasoning tokens, TTFT, wall duration. Summed into the turn as well,
        // because the panel's label is "this turn" and a turn is many calls.
        call = d;
        turnUse = addUse(turnUse, d);
        return;
      case "webrain.usage":
        return usage(d);
      // The runtime reports the live context budget every turn. It is the one
      // number that tells you a conversation is about to be compacted.
      case "session.usage_info":
        ctx = { used: d.currentTokens ?? 0, limit: d.tokenLimit ?? 0 };
        ctxConvo = f.convo || current;
        return;
      // The runtime stopping to ask for more credits. It is a stop with a reason,
      // and the only thing that explains a turn ending early with no error row.
      case "session_limits_exhausted.requested":
        return push({
          kind: "err",
          text: `credits: ${Math.round(d.usedAiCredits ?? 0)} of ${Math.round(d.maxAiCredits ?? 0)} used — the turn is waiting on a limit decision`,
        });
      // The provider's own balance. `usage_checkpoint` counts what we spent; this
      // says how much is left, when the provider reports it. A zero quantity does
      // not mean exhausted — the runtime says so separately — so the verdict is
      // printed beside the number instead of being inferred from it.
      case "session.quota_observation": {
        const q = d.observation || {};
        const left = q.availableQuantity;
        const of = q.entitledQuantity;
        if (left == null && !q.capacityState) return;
        const bits = [];
        if (left != null) {
          // -1 is the runtime's unlimited sentinel, not a quantity.
          if (of != null && of >= 0) bits.push(`${left} of ${of} left`);
          else bits.push(left < 0 ? "unlimited" : `${left} left`);
        }
        if (q.capacityState) bits.push(`capacity ${q.capacityState}`);
        if (q.accessState && q.accessState !== "allowed") bits.push(`access ${q.accessState}`);
        const who = q.provider?.name || q.provider?.id;
        if (who) bits.push(who);
        return push({ kind: "note", text: `quota: ${bits.join(" · ")}` });
      }
      // The session's own credit ceiling moved — the number is the whole point.
      case "session.session_limits_changed": {
        const max = d.sessionLimits?.maxAiCredits;
        return push({
          kind: "note",
          text: max == null ? "session credit limit: none" : `session credit limit: ${max}`,
        });
      }
      case "webrain.permission": {
        // An approval is a row in the transcript, not a modal over it: the
        // arguments it is asking about belong beside the tool calls they follow,
        // and a dialog that steals the screen also hides what it is asking about.
        const key = toolKey(d);
        if (autoTools.includes(key)) return answerPermission(d.id, true);
        // `pid`, not `id`: `push` owns `id` (the row's sequence number) and spreads
        // its argument after it, so the runtime's request id has to travel under
        // another name or it would overwrite the row's own.
        return askCard(d);
      }
      case "webrain.ask":
        // ask_user is a question, not a gate: the turn waits up to five minutes
        // for an answer, so the page must never swallow one.
        asksIn = [...asksIn, d];
        return;
      case "webrain.job":
        // A process the agent started in an earlier turn has ended. It is a note
        // and not a row of its own: the turn that started it may be long gone, so
        // there is no step to attach it to — but silence would leave a dead dev
        // server looking like a running one.
        return push({
          kind: "note",
          text: `job #${d.id} ${d.command} — ${
            d.exit === null || d.exit === undefined ? "ended" : `exit ${d.exit}`
          }`,
        });
      case "webrain.note":
        // A line the server has to say outside a turn: a declined elicitation, an
        // MCP server asking to spend credits. Not an error — it is information.
        return push({ kind: "note", text: d.text });
      case "webrain.error":
      case "model.call_failure":
      case "session.error":
        return push({ kind: "err", text: d.message || f.type });
      case "assistant.turn_end":
        call = null;
        return;
      case "session.shutdown": {
        items = closeRuns(items, "no result recorded — the runtime shut down");
        busyAck = false;
        state = "ended";
        // The runtime hands over the whole bill as it goes down — tokens, what
        // each model cost, and what it changed on disk. Thrown away, the only
        // trace of a session that had just spent money was one sentence.
        const models = Object.entries(d.model_metrics || {});
        const cost = models.reduce((n, [, m]) => n + (m?.requests?.cost || 0), 0);
        const tokens = d.current_tokens ?? d.conversation_tokens;
        const bill = [
          d.shutdown_type ? `shutdown: ${d.shutdown_type}` : "",
          tokens != null ? `${tokens} tokens` : "",
          cost > 0 ? `$${cost.toFixed(4)}` : "",
          models.map(([k]) => k).join(" · "),
          (d.code_changes?.files_modified || []).length
            ? `${d.code_changes.files_modified.length} files +${d.code_changes.lines_added}/-${d.code_changes.lines_removed}`
            : "",
          d.error_reason || "",
        ].filter(Boolean);
        if (bill.length) push({ kind: "usage", text: bill.join(" · ") });
        return push({
          kind: "err",
          text: "the runtime shut down — restart `webrain chat --serve`",
        });
      }
      // Signal-only: the queue changed behind the rail — a prompt was queued,
      // promoted or dropped by something other than this click. Without it the
      // rail shows a list the runtime no longer has.
      case "pending_messages.modified":
        return loadQueue();
      case "assistant.idle":
      case "session.idle": {
        // A tool still marked running when the turn ends will never get its
        // completion event; settle it before the summary counts failures.
        items = closeRuns(items);
        // A hosted tool whose `completed` frame was lost would otherwise keep
        // "searching the web" on the spinner until the next turn starts.
        serverTool = "";
        // What the turn did, said once: only when something failed, because a
        // clean turn needs no summary — the answer is the summary, and the
        // instruments panel already counts the steps.
        const mine = items.filter((i) => i.kind === "tool" && !i.rerun);
        const bad = mine.filter((i) => i.status === "fail").length;
        // `busy` is the guard against the second end-of-turn event saying it
        // twice: the first one lowers it.
        if (busy && bad) {
          const rest = mine.length - bad;
          push({
            kind: "note",
            text: `${bad} tool call${bad === 1 ? "" : "s"} failed${rest ? `, ${rest} other step${rest === 1 ? "" : "s"}` : ""}`,
          });
        }
        busy = false;
        busyAck = false;
        state = "ready";
        call = null;
        // The turn is over, so the reasoning block's duration is final: from its
        // first chunk this turn to now.
        thinkMs = thinkAt ? Date.now() - thinkAt : null;
        thinkAt = 0;
        // A queued prompt starts the moment this turn ends, so the rail is stale
        // in the one frame it matters.
        loadQueue();
        loadSessions();
        // A tab that joined this turn mid-flight holds only its tail, and the
        // copy it cached at boot predates this turn's answer. Now that the turn
        // is over, read once more and put the rows it never saw in front of the
        // ones it has; `seedLive` only claims the conversation once the pane is
        // whole.
        if (rowsFor !== current) {
          cache.delete(current);
          seedLive();
        }
        return;
      }
      // The runtime renamed the conversation itself, so the rail's row — built
      // from our own store — would keep the old title until the next reload.
      case "session.title_changed":
        return loadSessions();
      // History was wiped; the ctx meter would otherwise keep showing the old
      // fill over an empty conversation.
      case "session.context_cleared":
        push({ kind: "note", text: `context cleared: ${d.messages_cleared ?? 0} messages` });
        ctx = { used: 0, limit: ctx?.limit || 0 };
        ctxConvo = f.convo || current;
        return;
      // Which directory the agent believes it is in — a footgun for a tool that
      // writes files. Once per turn: it repeats at every turn start.
      case "session.context_changed":
        if (ctxNoted) return;
        ctxNoted = true;
        return push({
          kind: "note",
          text: `working directory: ${d.cwd}${d.branch ? ` · ${d.branch}` : ""}`,
        });
      // Signal-only: the agent wrote to its todo table. The rows are a separate
      // read, so this is where a delegated step becomes visible on its own.
      case "session.todos_changed":
        return syncTodos();
      // A runtime warning is the runtime telling the user something is wrong
      // (subscription, policy, mcp) — it was being dropped, so the only copy of
      // it went into the collapsed `runtime` row nobody opens.
      case "session.warning":
      case "session.info": {
        const msg = d.message || "";
        if (!msg) return;
        const what = d.warningType || d.infoType || "info";
        // The runtime telling us a call was abandoned is the one moment the
        // stuck row can be settled right away, without waiting for the turn end.
        if (String(what).includes("interrupted")) {
          items = closeRuns(items, "interrupted — the runtime recorded no result");
        }
        return push({ kind: "note", text: `runtime · ${what}: ${msg}${d.url ? ` — ${d.url}` : ""}` });
      }
      // The runtime talking to the model, not to us — but some failures only
      // ever appear here.
      case "system.notification": {
        const body = String(d.content || "")
          .replace(/<\/?system_notification>/g, "")
          .trim();
        if (body) push({ kind: "note", text: `runtime: ${body.slice(0, 300)}` });
        return;
      }
      // What a running tool is doing, on the row it belongs to. A scrape that
      // takes two minutes looked identical to one that hung.
      case "tool.execution_progress": {
        const id = cards.get(d.toolCallId);
        if (id == null) return;
        items = items.map((i) =>
          i.id === id ? { ...i, note: d.progressMessage || i.note } : i,
        );
        return;
      }
      // The deferred tool surface loading a schema on demand — the visible proof
      // that tool search is working rather than the model guessing.
      case "tool_search.activated": {
        const n = (d.toolNames || []).length;
        if (!n) return;
        return push({
          kind: "note",
          text: `tool search · ${n} tool${n === 1 ? "" : "s"} loaded on demand`,
        });
      }
      // History was rewritten. Without this a long chat silently loses its start.
      case "session.compaction_start":
        return push({
          kind: "note",
          text: `compacting history${d.trigger ? ` (${d.trigger})` : ""}…`,
        });
      case "session.compaction_complete": {
        if (d.success === false) {
          const why = d.failureReason || d.error || "unknown reason";
          return push({ kind: "err", text: `compaction failed: ${why}` });
        }
        const bits = [];
        if (d.tokensRemoved) bits.push(`${d.tokensRemoved} tokens`);
        if (d.messagesRemoved) bits.push(`${d.messagesRemoved} messages`);
        return push({
          kind: "note",
          text: `history compacted${bits.length ? ` — ${bits.join(", ")} removed` : ""}`,
        });
      }
      case "session.truncation":
        return push({
          kind: "note",
          text: `context cut: ${d.tokensRemovedDuringTruncation} tokens and ${d.messagesRemovedDuringTruncation} messages removed to fit ${d.tokenLimit}`,
        });
      // The compaction note above says it happened; this one says how it went.
      // Only a failure is news — and it used to be invisible.
      case "session.compaction_summarized":
        if (d.success !== false) return;
        return push({
          kind: "err",
          text: `compaction failed: ${d.failureReason || d.error || d.outcome || "unknown reason"}`,
        });
      // A message the runtime addresses to the reader rather than to the model.
      case "system.message": {
        const text = typeof d.content === "string" ? d.content.trim() : "";
        if (!text) return;
        return push({ kind: "note", text: text.slice(0, 300) });
      }
      // A server-side notice we can only name — the payload is opaque to us.
      case "session.custom_notification":
        return push({
          kind: "note",
          text: `notice · ${d.source || "runtime"}${d.name ? `/${d.name}` : ""}`,
        });
      // A tool asking a human something. Without a row the turn just looks stuck.
      case "tool.user_requested":
        return push({ kind: "note", text: `waiting on ${d.toolName} for your input` });
      // An approval reused instead of asked: the policy grew, and only the card
      // for the new request would have said so.
      case "permission.carriedForward":
        return push({
          kind: "note",
          text: `approval reused · ${d.decisionSource || "session policy"}`,
        });
      // Spend as it happens, not only in the shutdown bill. AIU, not dollars:
      // the runtime reports credits and only the provider knows their price.
      case "session.usage_checkpoint": {
        const aiu = Number(d.totalNanoAiu) / 1e9;
        if (!(aiu > 0)) return;
        return push({ kind: "note", text: `spent so far · ${aiu.toFixed(4)} AIU` });
      }
      // The tool/skill/MCP set changed mid-session. The drawer re-reads when
      // asked, so say what moved and how to see it.
      case "session.tools_updated":
        return push({
          kind: "note",
          text: `tool set changed${d.model ? ` for ${d.model}` : ""} · /mcp re-reads it`,
        });
      case "session.mcp_servers_loaded":
        return push({ kind: "note", text: "tool servers reloaded · /mcp re-reads them" });
      case "session.skills_loaded":
        return push({ kind: "note", text: "skills reloaded · /skills re-reads them" });
      // The only evidence a skill was actually resolved from the directories the
      // session registers — without it the `@` menu is an unchecked promise.
      case "skill.invoked":
        return push({
          kind: "note",
          text: `skill · ${d.name}${d.trigger ? ` (${d.trigger})` : ""}`,
        });
      // The runtime changed model or mode itself; the topbar keeps whatever the
      // page last set, so say it rather than silently disagree.
      case "session.model_change":
        if (d.newModel) push({ kind: "note", text: `model · ${d.newModel}` });
        return;
      case "session.mode_changed":
        return push({ kind: "note", text: `mode · ${d.newMode}` });
      // The plan file changed without a turn: refresh the chip so the text a
      // later "do it" is given is the current one.
      case "session.plan_changed":
        if (d.operation === "delete") plan = "";
        else loadPlan();
        return;
      // A scheduled prompt (`/every`, `/after`, or the agent's own
      // `manage_schedule`). Nothing else in the UI can see one, so the timeline
      // is where it has to appear or the agent has silently armed a timer.
      case "session.schedule_created": {
        // A task the agent or a command armed while the panel is open belongs
        // in its list without a manual refresh.
        if (schedOpen) loadSchedules();
        if (schedOpen && schedTab === "history") loadSchedHistory();
        const label = d.displayPrompt || d.prompt || "";
        const every = d.intervalMs ? `every ${ms(d.intervalMs)}` : "";
        const when = d.cron ? `${d.cron}${d.tz ? ` ${d.tz}` : ""}` : d.at ? new Date(d.at).toLocaleString() : "";
        const why = every || when;
        return push({
          kind: "note",
          text: `scheduled #${d.id} · ${label}${why ? ` · ${why}` : ""}${d.recurring ? " · repeats" : ""}`,
        });
      }
      case "session.schedule_cancelled":
        if (schedOpen) loadSchedules();
        if (schedOpen && schedTab === "history") loadSchedHistory();
        return push({ kind: "note", text: `schedule #${d.id} cancelled` });
      case "session.schedule_rearmed":
        if (schedOpen) loadSchedules();
        if (schedOpen && schedTab === "history") loadSchedHistory();
        return push({
          kind: "note",
          text: `schedule #${d.id} re-armed · ${d.nextRunAt ? new Date(d.nextRunAt).toLocaleString() : ""}`,
        });
      // The runtime changed the permission mode itself (assisted → auto, a
      // policy write). The pill kept the last value the page set, so re-read it
      // and say so, the same way `session.model_change` does.
      case "session.permissions_changed":
        if (d.mode) push({ kind: "note", text: `permission mode · ${d.mode}` });
        return loadPmode();
      // A provider-hosted tool running inside the model call. It has no tool row
      // and no `assistant.intent`, so without this the spinner reads "working"
      // through a web search that takes seconds.
      case "assistant.server_tool_progress": {
        const live = d.status !== "completed";
        const what = d.kind === "web_search" ? "searching the web" : String(d.kind || "tool").replace(/_/g, " ");
        serverTool = live ? what : "";
        return;
      }
      // An MCP server asking for OAuth: a row that starts the runtime's own login
      // flow (`mcp.oauth.login`, loopback callback) instead of a note the reader
      // cannot act on.
      case "mcp.oauth_required": {
        const name = d.serverName || "";
        if (!name)
          return push({
            kind: "note",
            text: `mcp · a server needs sign-in${d.reason ? ` (${d.reason})` : ""}`,
          });
        return push({
          kind: "pick",
          title: `mcp · ${name} needs sign-in${d.reason ? ` (${d.reason})` : ""}`,
          rows: [{ label: `sign in to ${name}`, note: d.serverUrl || "", act: "mcp-oauth", server: name }],
        });
      }
      // Autopilot stopped continuing one request. Without this the turn just
      // ends with no word why — and the runtime's own wording is the answer.
      case "session.autopilot_stopped":
        return push({ kind: "note", text: `autopilot stopped · ${d.reason || "unknown reason"}` });
      // The autopilot objective file was created, updated or cleared, or its
      // status moved: the one place its progress is named.
      case "session.autopilot_objective_changed": {
        const bit = [d.operation, d.status || ""].filter(Boolean).join(" · ");
        return push({
          kind: "note",
          text: `objective${d.id != null ? ` #${d.id}` : ""} · ${bit || "changed"}`,
        });
      }
      // The work continues in another session (a handoff to a remote/GitHub
      // task). Saying so is the only trace the handoff leaves here.
      case "session.handoff": {
        const repo = d.repository ? ` · ${d.repository.owner}/${d.repository.name}` : "";
        const why = String(d.summary || d.context || "").trim().slice(0, 200);
        return push({ kind: "note", text: `handoff${repo}${why ? ` — ${why}` : ""}` });
      }
      // A rewind, from any client. This page's own rewind already printed its
      // row, so only another client's (or a rollback) lands here.
      case "session.snapshot_rewind":
        if (Date.now() - rewindAt > 4000)
          return push({
            kind: "note",
            text: `history rewound · ${d.eventsRemoved ?? 0} events removed`,
          });
        return;
      // A binary asset the runtime persisted by content id. Named, never its
      // base64: that can be megabytes and is not a transcript row.
      case "session.binary_asset":
        return push({
          kind: "note",
          text: `asset · ${d.mimeType || "binary"}${d.byteLength != null ? ` · ${d.byteLength} bytes` : ""}${
            d.description ? ` · ${d.description}` : ""
          }`,
        });
      // A slash command the runtime queued for a host to run (the server runs it
      // and answers the queue); the row says one is in flight.
      case "command.queued":
        return push({
          kind: "note",
          text: `queued command · ${d.command || "?"}${d.scheduled ? " (scheduled)" : ""}`,
        });
      // The completion is a UI dismissal signal, not a row.
      case "command.completed":
        return;
      case "abort":
        return push({ kind: "note", text: `stopped: ${d.reason}` });
      // The verdict on a tool the page asked about, on the row itself.
      case "permission.completed": {
        const id = cards.get(d.toolCallId);
        if (id == null || !d.result?.kind) return;
        items = items.map((i) => (i.id === id ? { ...i, note: i.note || d.result.kind } : i));
        return;
      }
      // The provider's prompt cache lost the prefix it had. This is the only
      // event that says *why* a turn costs what it does, so it is worth a line:
      // a reseed, an edited setting or a reordered preamble all land here.
      case "prompt_cache_break": {
        const short = d.shortfallTokens ?? 0;
        const kept = d.retentionRatio == null ? "" : ` (kept ${Math.round(d.retentionRatio * 100)}%)`;
        if (!short) return;
        return push({
          kind: "note",
          text: `cache: ${short} tokens of prefix lost${kept} — the next turn pays full price for them`,
        });
      }
      // A delegated worker is otherwise invisible: the transcript shows the
      // parent's tool row, not what the child is doing. Every field below is on
      // the documented `subagent.started` payload.
      case "subagent.started": {
        const name = d.agentDisplayName || d.agentName || "agent";
        if (!agents.some((a) => a.name === name)) {
          agents = [
            ...agents,
            {
              name,
              type: d.agentType || "",
              mode: d.executionMode || "",
              what: d.agentDescription || "",
            },
          ];
        }
        return;
      }
      case "subagent.completed":
      case "subagent.failed": {
        const name = d.agentDisplayName || d.agentName || "agent";
        agents = agents.filter((a) => a.name !== name);
        // The counters are on the payload and were being thrown away, which is
        // the whole answer to "did that worker earn its tokens".
        const bits = [];
        if (d.durationMs != null) bits.push(`${(d.durationMs / 1000).toFixed(1)}s`);
        if (d.totalTokens != null) bits.push(`${d.totalTokens} tok`);
        if (d.totalToolCalls != null) bits.push(`${d.totalToolCalls} calls`);
        const failed = f.type === "subagent.failed";
        if (failed) bits.push(noteText(d.error) || "failed");
        return push({
          kind: failed ? "err" : "note",
          text: `agent · ${name} ${failed ? "failed" : "done"}${bits.length ? ` — ${bits.join(", ")}` : ""}`,
        });
      }
      // The parent picked which agent definition to run. Its `tools` list is the
      // permission answer a reader actually asks about ("what can that worker
      // touch"), so it becomes one line rather than a dump.
      case "subagent.selected": {
        const name = d.agentDisplayName || d.agentName || "agent";
        const n = Array.isArray(d.tools) ? d.tools.length : 0;
        return push({
          kind: "note",
          text: `delegate: ${name}${n ? ` — ${n} tools` : ""}`,
        });
      }
      // Which model the child will actually run, which is the question behind
      // "did that delegate use the cheap model". The payload carries no agent
      // name, so it is attributed only while exactly one worker is running;
      // with two, guessing would caption the wrong row.
      case "subagent.configured": {
        if (agents.length !== 1) return;
        const [only] = agents;
        agents = [
          {
            ...only,
            model: d.model || only.model || "",
            turns: d.multiTurn ? "multi-turn" : "one-shot",
          },
        ];
        return;
      }
      // A selection was cleared. The payload is empty by contract, so there is
      // nothing to name and nothing to read — recognised, not rendered.
      case "subagent.deselected":
        return;
      default:
        // A reasoning/thinking stream, if this build emits one. Matched by name
        // because the exact event id is not part of anything we can verify — and
        // an unknown event must still land somewhere, never vanish.
        if (/reason|think|thought/i.test(f.type)) {
          const chunk =
            text(d) || d.reasoningText || d.reasoning || d.thought || d.summary || d.content || "";
          if (chunk) {
            if (!thinkAt) thinkAt = Date.now();
            // shortcut: the reasoning block is re-parsed per chunk, which is fine
            // while thoughts stay a few KB; if a provider streams book-length ones,
            // buffer it through paintStream's rAF like the answer.
            think += chunk;
            // The panel opens itself the moment there is something to read, so a
            // turn is never a spinner over a closed box. A user who collapsed it
            // keeps it collapsed — their choice outranks the stream.
            if (!thinkHold) thinkOpen = true;
            return follow();
          }
        }
        // Without this the default fell through into the MCP arm below: every
        // unknown event planted a phantom "mcp" server in `mcpHealth` and the
        // offline banner lit up on a page that was fine.
        return activity(f.type, d);
      // The tool server's own health. A `failed` server, or one that needs its
      // OAuth again, is the whole answer to "why has this turn no tools".
      case "session.mcp_server_status_changed": {
        const name = d.serverName || d.server_name || "mcp";
        mcpHealth = {
          ...mcpHealth,
          [name]: { status: d.status || "unknown", error: d.error || "", tools: mcpHealth[name]?.tools },
        };
        return;
      }
      case "session.mcp_server_tools_loaded": {
        const name = d.serverName || d.server_name || "mcp";
        const tools = d.toolCount ?? d.tool_count ?? 0;
        mcpHealth = { ...mcpHealth, [name]: { ...(mcpHealth[name] || { status: "connected" }), tools } };
        return;
      }
      case "session.mcp_server_needs_reconnect": {
        const name = d.serverName || d.server_name || "mcp";
        mcpHealth = {
          ...mcpHealth,
          [name]: { ...(mcpHealth[name] || {}), status: "needs reconnect" },
        };
        return;
      }
      // The runtime named an MCP server the graph no longer runs.
      case "session.mcp_server_removed": {
        const name = d.serverName || d.server_name || "mcp";
        mcpHealth = { ...mcpHealth, [name]: { status: "removed" } };
        return;
      }
      // session.usage_info, session.compaction_*, tool.execution_progress, …
      return activity(f.type, d);
    }
  }

  // The route this turn took: every tool that ran since the prompt that started
  // it, in order. Each call already has its own row — this is the one line that
  // makes the *shape* of the turn legible (the strip VS Code shows above an
  // answer) without keeping a second event model in sync with the first.
  function turnSteps() {
    let from = 0;
    items.forEach((i, k) => {
      if (i.kind === "user") from = k + 1;
    });
    return items
      .slice(from)
      .filter((i) => i.kind === "tool")
      .map((i) => ({ name: i.name, status: i.status, ms: i.ms }));
  }

  function usage(u) {
    // Real money when the provider publishes a price; the runtime's own AIU
    // counter otherwise; n/a when neither exists. Never a guess.
    const usd = spend(u.input, u.output, u.cached ?? 0);
    const cost = usd != null ? money(usd) : u.nano_aiu > 0 ? `${(u.nano_aiu / 1e9).toFixed(6)} AIU` : "n/a";
    const speed = u.tokens_per_sec ? u.tokens_per_sec.toFixed(1) : "0.0";
    const turn = {
      n: turns.length + 1,
      model: u.model,
      input: u.input,
      output: u.output,
      cached: u.cached ?? 0,
      speed,
      api: ms(u.api_ms),
      cost,
      // The number behind the string: the session total is a sum, and summing
      // "$0.00135" is how a panel ends up reporting a made-up figure. `null`
      // means the provider published no price, which the total reports as
      // partial rather than pretending it was free.
      usd: usd ?? null,
      // Running totals, so a saved conversation can still say how many tools it
      // called and how many sources it found without storing every row.
      tools: items.filter((i) => i.kind === "tool").length,
      sources: sources.length,
    };
    turns = [turn, ...turns];
    // Same numbers, on disk, under the conversation that earned them: reopening
    // this conversation from history replays them instead of showing a column of
    // blanks, and a background turn's row does not land in the thread on screen.
    fetch("/ledger", {
      method: "POST",
      body: JSON.stringify({ n: turn.n, turn, convo: current }),
    }).catch(() => {});
    const steps = turnSteps();
    // What the turn cost in time and in motion, on the same line as the bill: the
    // prompt row's timestamp is the turn's start, so a reload-safe clock is one
    // subtraction — no new state. Scaled, so a 100-second turn reads "1m 40s".
    const asked = items.findLast((i) => i.kind === "user");
    const took = asked?.t ? ms(Date.now() - asked.t) : "";
    if (steps.length) {
      // The route belongs *above* the answer it explains. Pushed here it landed
      // under the sources, where it reads as a footnote to a claim that has
      // already been made — so it is attached to the answer row instead, and
      // only pushed as its own row when there is no answer to attach it to.
      const at = items.findLastIndex((i) => i.kind === "assistant");
      items =
        at < 0
          ? [...items, { id: ++seq, t: Date.now(), kind: "steps", list: steps }]
          : items.map((it, k) => (k === at ? { ...it, steps } : it));
    }
    push({
      kind: "usage",
      text: [
        `${u.model} · ${u.input} in / ${u.output} out · ${u.requests} request(s)`,
        // The cached share is the number that explains a cheap long turn, and it
        // was in the payload and never printed.
        u.cached ? `${u.cached} cached` : "",
        `${speed} tok/s`,
        cost,
        // Always counted, even at zero: "0 steps" is the fact that the turn was
        // a conversation and not a run, which is worth one word.
        `${steps.length} step${steps.length === 1 ? "" : "s"}`,
        took,
      ]
        .filter(Boolean)
        .join(" · "),
    });
  }

  async function loadSessions() {
    try {
      // One page: the rail grows as it is scrolled, so the boot reads 20 rows
      // instead of every conversation this machine ever had. Once the reader has
      // scrolled, re-reading keeps that depth instead of collapsing the list.
      const r = await fetch(`/sessions?limit=${Math.max(PAGE, convos.length)}&offset=0`);
      if (!r.ok) return;
      const j = await r.json();
      current = j.current || "";
      convos = j.sessions || [];
      moreSessions = j.more === true;
      railNext = j.next ?? convos.length;
      // Nothing reports the window before a turn, so the ring did not exist while
      // 16k of system prompt and tool definitions were already in it. One read of
      // the runtime's own accounting is enough to draw it — once per conversation.
      seedCtx(current);
      // A turn keeps running on the server across a reload; without this a
      // refreshed page looks idle while the agent is still working. Read from the
      // row of the thread ON SCREEN: the server's scalar answered for whichever
      // chat was claimed last, which is how a new chat opened showing the previous
      // one's turn.
      const onScreen = convos.find((c) => c.id === (viewing || current));
      if (onScreen?.busy && !busy) {
        busy = true;
        busyConvo = onScreen.id;
        state = "running";
        busyAck = true;
      } else if (busy && busyAck && onScreen?.busy === false && busyConvo === onScreen.id) {
        // The end-of-turn frame was lost (a stream blip, a lagged fan-out). The
        // server's own row is the authority: a spinner that never clears is worse
        // than a page that looks one request behind.
        const was = busyConvo;
        busy = false;
        busyConvo = "";
        busyAck = false;
        state = "ready";
        if (was === current) items = closeRuns(items);
      }
      // The live ledger survives a reload the same way the transcript does;
      // without this the next turn would be numbered 1 again and overwrite a
      // row that is already on disk. A new session (`/switch`) re-seeds too.
      if (current && current !== seededFor) {
        seededFor = current;
        // Shared with `seedLive`, so booting a tab reads this conversation once
        // even though two callers want a piece of it.
        const j2 = await loadConvo(current);
        if (j2) turns = j2.turns || [];
        // First sight of this conversation: the mode, effort and tool picks it
        // was last held with come back with it.
        restoreSetup(current);
      }
    } catch {
      /* history is a convenience: a failed read leaves the menu as it was */
    }
  }

  // Leaving history is not just a view change: `viewing` is what the persist
  // effect keys the saved setup on, and the picks on screen are the ones the
  // thread you were reading had. Both have to be put back, or the live
  // conversation silently runs in the mode of the thread you just closed.
  function backToLive() {
    past = null;
    viewing = "";
    swapDraft(current);
    restoreSetup(current);
    seedCtx(current);
    route(current);
  }

  // The address bar is the conversation. `/<id>` is what a reload or a shared
  // link opens; the page never has to remember an id anywhere else.
  const pathConvo = () => location.pathname.replace(/^\/+/, "");

  function route(id) {
    const want = id ? `/${id}` : "/";
    if (location.pathname !== want) history.replaceState(null, "", want);
  }

  // A fresh conversation, with the id minted by the server so it exists before
  // the first word and can go straight into the address bar.
  async function newChat() {
    let j = {};
    try {
      const r = await fetch("/sessions", { method: "POST" });
      if (!r.ok) return;
      j = await r.json();
    } catch {
      return push({ kind: "note", text: "new chat: the server is not reachable" });
    }
    swapDraft(j.current || "");
    current = j.current || "";
    seededFor = current;
    rowsFor = current;
    past = null;
    viewing = "";
    items = [];
    turns = [];
    clearStream();
    think = "";
    route(current);
    loadSessions();
    document.querySelector("textarea")?.focus();
  }

  // A conversation as rows: what the page drew when it kept them, else the words
  // it stored. One rule, because two renderers of the same thread would drift.
  const TRANSCRIPT = new Set(["user", "assistant", "tool", "think"]);
  const rowsOf = (j) =>
    Array.isArray(j.rows) && j.rows.some((r) => TRANSCRIPT.has(r.kind))
      ? // A failed tool's note was stored as the runtime's error *object*, and a
        // row that rendered one printed `[object Object]` — this is where every
        // reopening passes, so the older transcripts are repaired on the way in.
        j.rows.map((r) => (r.note ? { ...r, note: noteText(r.note) } : r))
      : (j.messages || []).map((m, i) => ({
          // The keyed list needs one, and the words on disk carry none: the index
          // is stable for a given transcript, which is all a key has to be.
          id: i,
          kind: m.role === "user" ? "user" : "assistant",
          text: m.body,
          files: m.role === "user" ? filesOf(m.body) : undefined,
        }));

  // One conversation, fetched once. A saved scrape is hundreds of KB of rows, so
  // a tab that toggles between two threads must not re-download them: `cache`
  // holds what this tab has read, and `inflight` collapses the two callers that
  // can ask for the same conversation during boot — `loadSessions` wants the
  // ledger, `seedLive` wants the pane — into one request.
  const cache = new Map();
  const inflight = new Map();

  // `remember` is what keeps the cache honest. A conversation on disk changes
  // only when a turn runs in it or its transcript is saved, and both happen to
  // the live one, so `send` drops that entry and nothing else can go stale.
  async function loadConvo(id) {
    if (!id) return null;
    if (cache.has(id)) return cache.get(id);
    if (inflight.has(id)) return inflight.get(id);
    const p = fetch(`/sessions/${encodeURIComponent(id)}`)
      .then((r) => (r.ok ? r.json() : null))
      .catch(() => null)
      .then((j) => {
        if (j) cache.set(id, j);
        return j;
      })
      .finally(() => inflight.delete(id));
    inflight.set(id, p);
    return p;
  }

  // Claiming is what makes the next turn land in this thread instead of the
  // live one. The claim answers with the transcript, so picking a thread is one
  // round trip rather than two, and the read that used to precede it is gone.
  // `light` says the caller already holds those rows, which is what makes going
  // back to a thread this tab has read cost a header-sized request.
  async function claim(id, light = false) {
    try {
      const url = `/sessions/${encodeURIComponent(id)}${light ? "?light=1" : ""}`;
      const r = await fetch(url, { method: "POST" });
      if (!r.ok) return null;
      const j = await r.json();
      // The claim moved the live conversation; this puts the runtime's own
      // session back under it, so the next turn continues with context instead
      // of a blank one. A failure is silent by design: the transcript is still
      // there and the chat still works, it just starts from scratch.
      fetch("/resume", { method: "POST" }).catch(() => {});
      if (!light) cache.set(id, j);
      return j;
    } catch {
      return null;
    }
  }

  // The rows to put in front of the pane so it shows the whole thread. The count
  // comes from the server's message log — appended once per message and never
  // replaced — so it cannot drift: a tab that joined a turn mid-flight holds only
  // the messages that landed after it attached, and `total - held` is the front
  // it never saw.
  function missingHead(disk, items, total) {
    const msg = (r) => r.kind === "user" || r.kind === "assistant";
    let want = total - items.filter(msg).length;
    const out = [];
    if (want <= 0) return out;
    for (const r of disk) {
      out.push(r);
      if (msg(r) && --want === 0) break;
    }
    return out;
  }

  // This tab is the live conversation, so show what is already on disk. A fresh
  // tab used to open on an empty pane over a conversation that had a transcript
  // — and, worse, could then be painted by a turn still running in it.
  //
  // `busy` still holds it back, but the idle handler calls it again, and the
  // merge is what makes that safe: a tab that reloaded mid-turn holds only the
  // turn's tail, so the rows it never saw go in *front* of the ones it has
  // instead of replacing them. `rowsFor` is only set once the pane is whole —
  // the transcript save is a whole-array replace, so a partial pane that claimed
  // this conversation would overwrite a complete transcript with its tail.
  async function seedLive() {
    if (!current || busy || viewing) return;
    const j = await loadConvo(current);
    if (!j || busy || viewing) return;
    // This conversation is idle (busy returned above), so a stored row still
    // marked running can never get its completion — close it on the way in.
    const disk = closeRuns(rowsOf(j));
    if (!disk.length) return;
    // First sight of this conversation: the stored copy is the whole thread.
    if (!items.length) {
      items = disk;
    } else if (rowsFor === current) {
      return; // this tab drew it; a pane cannot fall behind its own save
    } else {
      const head = missingHead(disk, items, (j.messages || []).length);
      if (!head.length) return;
      // Re-keyed above the live ids: the stored rows were written by another
      // tab and count from 1 as well, so keeping them would hand the keyed list
      // two rows with one key.
      const base = seq;
      items = [...head.map((r, i) => ({ ...r, id: base + i + 1 })), ...items];
      seq = base + head.length;
    }
    rowsFor = current;
    // The saved rows keep the ids they were written with while `push` counts
    // from zero, so without this the next row re-used id 1 and the keyed list
    // threw `each_key_duplicate`.
    for (const r of items) if (Number.isFinite(r?.id)) seq = Math.max(seq, r.id);
    fromDisk = seq;
  }

  async function openConvo(id) {
    if (id === current) {
      backToLive();
      return follow();
    }
    // The thread you just picked belongs at the top of the rail, the way every
    // chat app orders it. The server records the same fact in `seen`, so this is
    // only the immediate half — a reload comes back in the same order.
    toTop(id);
    // Claim either way — it is what makes the next turn land in this thread —
    // but only pay for the transcript when this tab does not already hold it.
    // One request on a first open, a header-sized one on a revisit.
    const known = cache.get(id);
    const claimed = known ? claim(id, true) : claim(id);
    // A thread that has to be fetched keeps the bar moving while it arrives: the
    // pane still shows the old rows, and a click that changes nothing on screen
    // for a moment reads as a lost click.
    opening = !known;
    const j = known ?? (await claimed) ?? (await loadConvo(id));
    opening = false;
    if (!j) return;
    // A different thread starts at the same window the live one does, so a long
    // conversation expanded once does not paint expanded the next time.
    tail = 120;
    // The rows the page saved, when it kept them: reopening a scrape then shows
    // the tool calls, not just the prose that mentioned them. A conversation
    // saved before transcripts were kept still opens from its words.
    past = rowsOf(j);
    // A row the rail did not have — a Ctrl+K hit several pages down — was inserted
    // with no title, so it read as a blank line until the next list read. The first
    // thing the user said is what the server titles a thread by; take it from here.
    const mine = convos.find((c) => c.id === id);
    const first = mine && !mine.title ? past.find((r) => r.kind === "user" && r.text) : null;
    if (first) {
      const title = first.text.slice(0, 90);
      convos = convos.map((c) => (c.id === id ? { ...c, title } : c));
    }
    pastTurns = j.turns || [];
    viewing = id;
    route(id);
    // The setup this conversation was held with comes back with it, so reading
    // an old thread does not leave the composer armed for a different one.
    restoreSetup(id);
    // The claim moved the server's live conversation, so this page has to move
    // with it. Left behind, `current` names the thread you were in before, and
    // every frame the turn streams is dropped as "another conversation's" while
    // the transcript save lands on the wrong id.
    swapDraft(id);
    current = id;
    // Coming back to a thread that never stopped: the rail's row says whether the
    // server is still working on it, and a tab that showed an idle composer over a
    // live turn was how "my answer vanished" looked.
    const running = convos.find((c) => c.id === id);
    if (running) {
      busy = !!running.busy;
      busyConvo = busy ? id : "";
      busyAck = busy;
    }
    // A stored transcript can hold a tool row the runtime never completed (the
    // turn was interrupted, or this tab posted it before the result landed): an
    // idle conversation has nothing running, so those rows must not spin.
    if (!busy) past = closeRuns(past);
    // The context ring is the conversation's own, not the one you just left.
    seedCtx(id);
    seededFor = id;
    turns = pastTurns;
    // The live pane is this conversation now, so the rows it was holding belong
    // to the thread that was replaced. `seq` has to clear their ids too, or the
    // next row reuses one and the keyed list throws.
    items = past.slice();
    rowsFor = id;
    for (const r of items) if (Number.isFinite(r?.id)) seq = Math.max(seq, r.id);
    fromDisk = seq;
    if (logEl) logEl.scrollTop = 0;
  }

  // MediaRecorder, not Web Speech: the bytes are the useful artifact — a file the
  // agent can read, with no third-party transcriber in the path. A cancelled take
  // is an in-memory Blob that is dropped, so nothing is written to the temp dir to
  // clean up afterwards.
  let recorder = null;
  let chunks = [];
  let cancelled = false;
  let recTimer = 0;

  async function startRecording() {
    if (recorder) return;
    if (!navigator.mediaDevices?.getUserMedia || typeof MediaRecorder === "undefined") {
      return push({ kind: "err", text: "this browser cannot record audio" });
    }
    let stream;
    try {
      stream = await navigator.mediaDevices.getUserMedia({ audio: true });
    } catch (e) {
      return push({ kind: "err", text: `microphone: ${e.message}` });
    }
    chunks = [];
    recSec = 0;
    recTimer = setInterval(() => (recSec += 1), 1000);
    recorder = new MediaRecorder(stream);
    recorder.ondataavailable = (e) => {
      if (e.data.size) chunks.push(e.data);
    };
    recorder.onstop = async () => {
      clearInterval(recTimer);
      for (const track of stream.getTracks()) track.stop();
      const type = recorder?.mimeType || "audio/webm";
      const keep = !cancelled;
      recorder = null;
      cancelled = false;
      listening = false;
      if (!keep) return push({ kind: "note", text: "recording discarded" });
      const ext = type.includes("ogg") ? "ogg" : type.includes("mp4") ? "m4a" : "webm";
      const blob = new Blob(chunks, { type });
      chunks = [];
      if (blob.size) await dictate(blob, ext);
    };
    recorder.start();
    listening = true;
  }

  function stopRecording(discard) {
    if (!recorder) return;
    cancelled = !!discard;
    if (recorder.state !== "inactive") recorder.stop();
  }

  // Dictation. The take goes to the local recognizer and only text comes back —
  // it is not attached, not stored, and not sent anywhere. When no recognizer is
  // installed the recording is attached as a file instead, which is what this
  // control did before and is still the useful fallback.
  let dictating = $state(false);
  async function dictate(blob, ext) {
    dictating = true;
    try {
      const r = await fetch("/transcribe", {
        method: "POST",
        headers: { "x-name": `dict.${ext}`, "x-lang": navigator.language || "" },
        body: blob,
      });
      const j = await r.json().catch(() => ({}));
      if (r.ok && j.text) {
        draft = draft.trim() ? `${draft.trim()} ${j.text}` : j.text;
        document.querySelector("textarea")?.focus();
        return;
      }
      push({ kind: "err", text: j.error || `dictation unavailable (${r.status})` });
      await attach([new File([blob], `voice-${Date.now()}.${ext}`, { type: blob.type })]);
    } catch (e) {
      push({ kind: "err", text: `dictation: ${e.message}` });
    } finally {
      dictating = false;
    }
  }

  // Off → max is what providers actually name this knob, and the levels that
  // mean something are sent to the runtime as `reasoning_effort` on the model
  // switch. `off` sends nothing, which is the only honest way to ask for the
  // model's own default.
  // Off → max is what providers actually name this knob, and the levels that
  // mean something are sent to the runtime as `reasoning_effort` on the model
  // switch. `off` sends nothing, which is the only honest way to ask for the
  // model's own default.
  const EFFORTS = ["off", "low", "medium", "high", "max"];

  // Icons are SVG, never font characters: `⛁` and `◍` are not in every font, and
  // where they are they render at a different weight on every OS. Two families —
  // one stroke set for controls, and the effort scale, which is a circle with
  // more of itself filled because that is what the levels mean.
  const stroke = (body) =>
    `<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" ` +
    `stroke-linecap="round" stroke-linejoin="round" aria-hidden="true">${body}</svg>`;
  const ICON = {
    plus: stroke('<path d="M12 5v14M5 12h14"/>'),
    back: stroke('<path d="M14.5 5.5L8 12l6.5 6.5"/>'),
    forward: stroke('<path d="M9.5 5.5L16 12l-6.5 6.5"/>'),
    down: stroke('<path d="M5.5 9.5L12 16l6.5-6.5"/>'),
    up: stroke('<path d="M5.5 14.5L12 8l6.5 6.5"/>'),
    right: stroke('<path d="M9.5 5.5L16 12l-6.5 6.5"/>'),
    arrowDown: stroke('<path d="M12 4.8v14.4"/><path d="M6.4 13.6L12 19.2l5.6-5.6"/>'),
    gear: '<svg viewBox="0 0 24 24" fill="currentColor" aria-hidden="true"><path d="m9.25 22-.4-3.2q-.32-.13-.61-.3t-.56-.37L4.7 19.38l-2.75-4.75 2.58-1.95q-.03-.18-.03-.34t0-.34 0-.34.03-.34L1.95 9.38 4.7 4.63l2.98 1.25q.27-.2.57-.38t.6-.3l.4-3.2h5.5l.4 3.2q.33.13.61.3t.56.38l2.98-1.25 2.75 4.75-2.57 1.95q.02.18.02.34t0 .34 0 .34-.05.34l2.57 1.95-2.75 4.75-2.95-1.25q-.27.2-.57.38t-.6.3l-.4 3.28h-5.5ZM11 20h1.98l.35-2.65q.78-.2 1.44-.59t1.21-.94l2.47 1.03.98-1.7-2.15-1.63q.13-.35.17-.74t.05-.78-.05-.79q-.05-.39-.17-.74l2.15-1.63-.98-1.7-2.47 1.06q-.55-.57-1.21-.96t-1.44-.59L13 4h-1.97l-.35 2.65q-.78.2-1.44.59t-1.21.93L5.55 7.15l-.97 1.7 2.15 1.6q-.13.38-.18.75t-.05.8q0 .4.05.77t.17.75l-2.14 1.63.98 1.7 2.47-1.05q.55.58 1.21.96t1.44.59zm1.05-4.5q1.45 0 2.47-1.03T15.55 12t-1.02-2.48-2.48-1.02q-1.47 0-2.49 1.02T8.55 12t1.01 2.47 2.49 1.03"/></svg>',
    info: stroke('<circle cx="12" cy="12" r="8.2"/><path d="M12 11.2v5.1M12 7.9v.2"/>'),
    palette: stroke(
      '<path d="M12 3.6c-4.7 0-8.4 3.4-8.4 7.6S7.3 18.9 12 18.9c1.2 0 1.8-.8 1.8-1.7 0-1.4-1.2-1.6-1.2-2.7 0-.9.7-1.5 1.6-1.5h1.4a4.4 4.4 0 004.4-4.4c0-2.8-3.7-5-8-5z"/><circle cx="8.3" cy="9.2" r=".9"/><circle cx="12" cy="7.4" r=".9"/><circle cx="15.7" cy="9.2" r=".9"/>',
    ),
    pencil: stroke('<path d="M4 20l.9-3.7L15.6 5.6a2 2 0 012.8 2.8L7.7 19.1z"/>'),
    // Filled, not stroked: three dots at 1.8 stroke read as three rings.
    more: '<svg viewBox="0 0 24 24" fill="currentColor" aria-hidden="true"><circle cx="12" cy="5.2" r="1.85"/><circle cx="12" cy="12" r="1.85"/><circle cx="12" cy="18.8" r="1.85"/></svg>',
    x: stroke('<path d="M6.6 6.6l10.8 10.8M17.4 6.6L6.6 17.4"/>'),
    refresh: stroke('<path d="M19.4 12a7.4 7.4 0 11-2.2-5.2"/><path d="M19.7 4.7v4.4h-4.4"/>'),
    clock: stroke('<circle cx="12" cy="12" r="8.2"/><path d="M12 7.4v4.9l3 1.8"/>'),
    tools: stroke('<path d="M9 3.6v3.8M15 3.6v3.8"/><path d="M7 7.4h10v2.9a5 5 0 01-10 0z"/><path d="M12 15.3v5.1"/>'),
    seal: stroke('<path d="M4.6 7.4l7.4-3.7 7.4 3.7v9.2L12 20.3l-7.4-3.7z"/><path d="M12 11.2v4.3"/>'),
    // One glyph per kind of thing a turn does, so a row of tool calls reads as
    // "went to a page, read a table, ran a command" before you read a word.
    wrench: stroke('<path d="M15.4 4.6a4.4 4.4 0 00-4 6L4.7 17.3a1.9 1.9 0 002.7 2.7l6.7-6.7a4.4 4.4 0 005.5-6.1l-2.4 2.4-2.5-.6-.6-2.5z"/>'),
    globe: stroke('<circle cx="12" cy="12" r="8.2"/><path d="M3.9 12h16.2"/><path d="M12 3.8c2.4 2.5 2.4 13.9 0 16.4"/><path d="M12 3.8c-2.4 2.5-2.4 13.9 0 16.4"/>'),
    table: stroke('<rect x="4" y="5" width="16" height="14" rx="1.6"/><path d="M4 10h16M9.6 10v9"/>'),
    search: stroke('<circle cx="11" cy="11" r="6.2"/><path d="M15.6 15.6L20 20"/>'),
    file: stroke('<path d="M6.5 3.6h7.4l4.1 4.1v12.7H6.5z"/><path d="M13.9 3.6v4.1h4.1"/>'),
    image: stroke('<rect x="4" y="5.4" width="16" height="13.2" rx="1.8"/><circle cx="9" cy="10" r="1.4"/><path d="M5.6 17l4.6-4.6 3 3 2.4-2.4 3.2 3.2"/>'),
    layers: stroke('<path d="M12 4l8 4-8 4-8-4z"/><path d="M4.6 12.4L12 16l7.4-3.6"/><path d="M4.6 16.4L12 20l7.4-3.6"/>'),
    terminal: stroke('<rect x="3.8" y="5.4" width="16.4" height="13.2" rx="1.8"/><path d="M7.6 10l2.4 2.2-2.4 2.2M12.6 14.4h4"/>'),
    spark: stroke('<path d="M10 4.2l1.6 4.4 4.4 1.6-4.4 1.6L10 16.2l-1.6-4.4L4 10.2l4.4-1.6z"/><path d="M18 14.6l.7 1.9 1.9.7-1.9.7-.7 1.9-.7-1.9-1.9-.7 1.9-.7z"/>'),
    pulse: stroke('<path d="M3.6 12.4h3.2l2.4-5.6 3.2 11.2 2.4-5.6h5.6"/>'),
    check: stroke('<path d="M4.8 12.6l4.6 4.6L19.2 6.4"/>'),
    // Material "check-circle", filled: the provider this session is running now.
    current:
      '<svg viewBox="0 0 24 24" fill="currentColor" fill-rule="evenodd" aria-hidden="true"><path d="M10.6,16.6l7.05-7.05l-1.4-1.4L10.6,13.8L7.75,10.95l-1.4,1.4L10.6,16.6ZM12,22q-2.07,0-3.9-0.79q-1.82-0.79-3.17-2.14Q3.58,17.73 2.79,15.9T2,12Q2,9.92 2.79,8.1Q3.58,6.27 4.93,4.93Q6.28,3.57 8.1,2.79Q9.93,2 12,2t3.9,0.79t3.17,2.14q1.35,1.35 2.14,3.17Q22,9.92 22,12t-0.79,3.9t-2.14,3.17q-1.35,1.35-3.17,2.14T12,22Zm0-2q3.35,0 5.68-2.32T20,12T17.68,6.32T12,4T6.33,6.32T4,12t2.33,5.68T12,20Zm0-8Z"/></svg>',
    warn: stroke('<path d="M12 4.4l8.4 15H3.6z"/><path d="M12 10v4.4M12 16.9v.2"/>'),
  };

  // Which glyph a tool row gets. Matched on the name, not a table of every tool,
  // because the surface is the model's to choose and a new tool must still land
  // somewhere sensible instead of an empty slot.
  function toolIcon(name = "") {
    const n = String(name).toLowerCase();
    if (/shell|bash|command|terminal|exec/.test(n)) return ICON.terminal;
    if (/read_file|write_file|list_dir|file/.test(n)) return ICON.file;
    if (/search|serp|find/.test(n)) return ICON.search;
    if (/extract|table|scrape|csv|autoschema/.test(n)) return ICON.table;
    if (/vision|screenshot|image|pdf|watch|video/.test(n)) return ICON.image;
    if (/navigate|goto|interact|session|cookie|login|observe/.test(n)) return ICON.globe;
    if (/batch|crawl|spider|tile/.test(n)) return ICON.layers;
    if (/guide|stats|think/.test(n)) return ICON.spark;
    return ICON.wrench;
  }

  // A failed tool's reason. The runtime hands an object, and an MCP failure wraps
  // its own error in JSON, so printing it raw produced `[object Object]` and then
  // `MCP server 'webrain': {"status":"error","message":"http status: 404"}`. The
  // readable sentence is what the row shows; the hover title keeps the rest.
  function noteText(v) {
    const s = typeof v === "string" ? v : v?.message || (v ? JSON.stringify(v) : "");
    return s.replace(/\{[\s\S]*\}$/, (m) => {
      try {
        const o = JSON.parse(m);
        return o.message || o.error || m;
      } catch {
        return m;
      }
    });
  }

  // A tool call said the way a person would say it: "Searched the web for …",
  // not `webrain_serp`. The wire name stays visible beside it, because that is
  // what a re-run sends back, but the sentence is the label — the same trade
  // VS Code's own transcript makes. One function for the row and the live line,
  // so the two can never name the same step differently.
  function stepTitle(it) {
    const a = (() => {
      try {
        return typeof it.args === "string" ? JSON.parse(it.args || "{}") : it.args || {};
      } catch {
        return {};
      }
    })();
    const str = (v) => (v == null ? "" : String(v)).replace(/\s+/g, " ").trim();
    const cut = (v, n = 64) => (str(v).length > n ? str(v).slice(0, n - 1) + "…" : str(v));
    const base = (v) => cut(str(v).split(/[\\/]/).filter(Boolean).pop() || "", 40);
    const site = (v) => {
      try {
        return new URL(str(v)).host.replace(/^www\./, "");
      } catch {
        return cut(v, 40);
      }
    };
    // The same argument under different names depending on the tool family, so
    // the sentence survives a tool whose arg is `filePath` rather than `path`.
    const arg = (...ks) => {
      for (const k of ks) if (str(a[k])) return str(a[k]);
      return "";
    };
    const file = (...ks) => base(arg(...ks));
    // Split first, collapse second: `cut` runs `str`, which folds newlines into
    // spaces, so a multi-line command would lose the break this is looking for.
    // 52 characters keeps the command, the tool name and the duration on one
    // line; the whole thing is in the input pane one click below.
    const first = (v, n = 52) => cut(String(v ?? "").split(/\r?\n/)[0], n);
    const list = (v) => (Array.isArray(v) ? v.length : 0);
    const n = String(it.name || "tool").replace(/^webrain_/, "");
    switch (n) {
      case "read_file":
      case "view":
      case "read":
      case "pdf": {
        const f = file("path", "file", "filePath", "file_path", "url", "uri");
        const from = arg("start_line", "startLine", "offset");
        return f ? `Read ${f}${from ? ` from line ${from}` : ""}` : "Read a file";
      }
      case "write_file":
      case "edit_file":
      case "create_file":
      case "edit":
      case "create": {
        const f = file("path", "file", "filePath", "file_path");
        return f ? `Edited ${f}` : "Edited a file";
      }
      case "list_dir": {
        const f = file("path", "dir", "directory");
        return `Listed ${f || "a folder"}`;
      }
      case "search_files":
      case "grep":
      case "glob":
      case "semantic_code_search": {
        const q = arg("query", "pattern", "regex", "glob");
        return q ? `Searched for ${cut(q, 40)}` : "Searched the files";
      }
      case "run_shell":
      case "powershell":
      case "shell":
      case "run_in_terminal": {
        // Raw, not through `arg`: that collapses whitespace, which would eat the
        // newline this keeps only the first line of.
        const c = String(a.command ?? a.cmd ?? a.script ?? "");
        return c.trim() ? `Ran ${first(c)}` : "Ran a command";
      }
      case "terminal": {
        const input = String(a.input ?? a.lines ?? a.command ?? "");
        if (input.trim()) return `Ran ${first(input)}`;
        const op = arg("op");
        return op === "start" ? "Started a terminal" : op ? `Used the terminal (${op})` : "Used the terminal";
      }
      case "skill": {
        const k = arg("skill", "name");
        return k ? `Loaded the ${k} skill` : "Loaded a skill";
      }
      case "tool_search_tool":
      case "tool_search": {
        const q = arg("query");
        return q ? `Looked for a tool for “${cut(q, 44)}”` : "Looked for a tool";
      }
      case "sql":
        return `Queried the database`;
      case "fetch_http":
      case "web_fetch": {
        const u = arg("url", "uri");
        return u ? `Fetched ${site(u)}` : "Fetched a url";
      }
      case "navigate": {
        const u = arg("url", "uri");
        return u ? `Opened ${site(u)}` : "Opened a page";
      }
      case "interact":
        return `Used the page (${arg("action") || "step"})`;
      case "observe":
        return `Looked at the page (${arg("what") || "content"})`;
      case "serp":
      case "search": {
        const engine = arg("engine");
        const q = arg("q", "query");
        return `Searched ${engine && engine !== "auto" ? engine : "the web"}${q ? ` for “${cut(q, 44)}”` : ""}`;
      }
      case "scrape":
      case "extract": {
        const u = arg("url", "uri");
        const how = n === "extract" ? ` (${arg("mode") || "json"})` : "";
        return u ? `Read ${site(u)}${how}` : `Read a page${how}`;
      }
      case "batch":
      case "crawl": {
        const urls = list(a.urls);
        const u = arg("seed_url", "url", "uri") || (Array.isArray(a.urls) ? a.urls[0] : "");
        const where = urls > 1 ? `${urls} urls` : u ? site(u) : "";
        const how = n === "batch" && arg("op") ? ` (${arg("op")})` : "";
        return `${n === "crawl" ? "Crawled" : "Ran"} ${where}${how}`.trim();
      }
      case "download": {
        const urls = list(a.urls);
        return `Downloaded ${urls > 1 ? `${urls} files` : "a file"}`;
      }
      case "vision":
        return `Asked the vision model`;
      case "eval":
        return `Ran a script in the page`;
      case "session":
        return `Worked with the session (${str(a.op) || "op"})`;
      case "watch":
        return `Watched ${site(a.url)}`;
      case "guide":
        return `Read the tool guide`;
      case "stats":
        return `Read its own stats`;
      default:
        return n.replace(/[_-]/g, " ");
    }
  }
  // A mode is a promise about what the turn will do, so the glyph says the
  // promise: a bolt for act, a written plan, a question. The old three were a
  // filled diamond, an outline diamond and a circle — the same shape at three
  // fills, which named nothing.
  const MODE_ICON = {
    agent:
      '<svg viewBox="0 0 24 24" fill="currentColor" aria-hidden="true"><path d="M13.5 2.3L5.1 13.6h5l-1.2 8.1L18.9 10h-5z"/></svg>',
    plan: stroke(
      '<path d="M9.6 7.1h9.2M9.6 12h9.2M9.6 16.9h9.2"/><circle cx="5.3" cy="7.1" r="1.15" fill="currentColor" stroke="none"/><circle cx="5.3" cy="12" r="1.15" fill="currentColor" stroke="none"/><circle cx="5.3" cy="16.9" r="1.15" fill="currentColor" stroke="none"/>',
    ),
    ask: stroke(
      '<path d="M20.2 12.1c0 3.5-3.7 6.3-8.2 6.3-1 0-2-.1-2.9-.4L4.4 19.7l1.4-3.3a6 6 0 01-1.9-4.3c0-3.5 3.7-6.3 8.2-6.3s8.1 2.8 8.1 6.3z"/>',
    ),
  };
  // One circle, filled to the level: off is the ring, max is the disc.
  const pie = (d) =>
    '<svg viewBox="0 0 24 24" aria-hidden="true"><circle cx="12" cy="12" r="7" fill="none" ' +
    `stroke="currentColor" stroke-width="1.6"/>${d}</svg>`;
  const EFFORT_ICON = {
    off: pie(""),
    low: pie('<path d="M12 12V5a7 7 0 017 7z" fill="currentColor"/>'),
    medium: pie('<path d="M12 5a7 7 0 010 14z" fill="currentColor"/>'),
    high: pie('<path d="M12 12V5a7 7 0 010 14 7 7 0 010-7z" fill="currentColor"/>'),
    max: pie('<circle cx="12" cy="12" r="7" fill="currentColor"/>'),
  };
  const EFFORT_HINT = {
    off: "send no reasoning_effort — the model's own default",
    low: "the model thinks briefly",
    medium: "the runtime's usual balance",
    high: "more thinking, more tokens",
    max: "as much as the model allows",
  };

  // Real vendor marks: one SVG file per provider id, imported raw and inlined, so
  // the page still makes no request for its own chrome and adding a provider is
  // adding a file. The marks are drawn in currentColor, which is what lets a tab's
  // own colour rules apply to someone else's logo.
  const LOGOS = import.meta.glob("./logos/*.svg", { query: "?raw", eager: true, import: "default" });
  const logoOf = (id) => LOGOS[`./logos/${id}.svg`] ?? LOGOS["./logos/env.svg"] ?? "";

  const toolRows = $derived(catalog.items.filter((r) => r.kind === "tool"));

  // Every builtin this build installs, unfiltered — the footer count has to add
  // them to the MCP ones or "18 of 18" contradicts the 9 boxes below it.
  const builtinAll = $derived(
    catalog.items.filter((r) => r.kind === "builtin").map((r) => r.name),
  );
  const builtinOnCount = $derived(builtinAll.filter(builtinOn).length);

  // The checklist itself lives in `ToolsDialog`: its query, its folds and its
  // draft are nobody else's business. What stays here is the open flag and the
  // two persisted sets the dialog reports back.
  const openTools = () => (toolsOpen = true);

  const lastUser = $derived([...shown].reverse().find((i) => i.kind === "user")?.text || "");

  function retry() {
    if (!lastUser || busy || past) return;
    draft = lastUser;
    send();
  }

  // Editing the last turn is a rewind plus a prefilled field. The runtime keeps
  // one rewind point per user turn, so going back to the newest one drops exactly
  // that turn, and its own text is what comes back to the composer. ChatGPT (and
  // the VS Code chat) do the same thing; appending the correction instead would
  // leave two versions of a question the model can only see one of.
  async function editLast() {
    if (busy || past) return;
    let j;
    try {
      j = await (await fetch("/rewind")).json();
    } catch {
      return push({ kind: "note", text: "edit: the server is not reachable" });
    }
    if (j.error) return push({ kind: "note", text: `edit: ${j.error}` });
    if (j.unavailable) return push({ kind: "note", text: `edit: ${j.unavailable}` });
    const p = (j.points || []).at(-1);
    const was = p?.text || lastUser;
    if (!was) return push({ kind: "note", text: "edit: no turn recorded yet" });
    // Dropping a turn and its answer is not undoable, so it is asked first.
    if (!confirm(`Go back to your last message and drop the answer after it?\n\n${was.slice(0, 200)}`))
      return;
    await doRewind(p.event, was, false);
    draft = was;
    document.querySelector("textarea")?.focus();
  }

  // `delivery` is the runtime's own three-way choice, which is why the page
  // offers exactly three: a new turn (the only one refused while a turn runs),
  // a queued message that waits for it, and a steer that makes it yield now.
  async function send(delivery = "turn") {
    // The receipt lines are composed here, not typed: the field is prose, the
    // paths are what the agent is told. `filesOf`/`withoutLines` still read them
    // back out of the stored message, so history replays the chips.
    const prompt = [draft.trim(), ...attached.map(receiptOf)].filter(Boolean).join("\n");
    if (!prompt) return;
    if (delivery === "turn" && busy) return;
    // Snapshotted before the field is cleared: what you attached is part of the
    // message, not decoration on the composer. `src` is the server's copy, so the
    // picture still renders after a reload and can always be downloaded.
    const files = attached.map((a) => ({
      name: a.name,
      bytes: a.bytes,
      // The conversation the upload belongs to, not the one on screen now: the
      // server stores a file under the convo that was live when it arrived.
      src: `/attach/${encodeURIComponent(a.convo || current)}/${encodeURIComponent(baseOf(a.path))}`,
    }));
    for (const a of attached) if (a.url) URL.revokeObjectURL(a.url);
    attached = [];
    draft = "";
    if (delivery === "turn") {
      past = null; // a new turn belongs to the live conversation
      viewing = "";
      busy = true;
      busyConvo = current;
      busyAck = false;
      state = "running";
      // A new turn starts with no spend, and with a fresh reasoning block, open
      // again: last turn's collapse does not carry over to a turn not yet seen.
      turnUse = null;
      think = "";
      thinkMs = null;
      thinkAt = 0;
      thinkHold = false;
      thinkOpen = true;
      intent = "";
      composing = "";
      serverTool = "";
      ctxNoted = false;
    }
    push({ kind: "user", text: prompt, files, mode });
    // This conversation is about to gain rows, so the copy the rail read is no
    // longer the truth. Dropping it here is what lets every other read stay
    // memoised: only the live conversation can change between two reads.
    cache.delete(current);
    // The runtime echoes every user message back as `user.message`; keeping the
    // first 80 characters of what this page sent is how the echo is recognised.
    echoed = [...echoed.slice(-3), prompt.slice(0, 80)];
    // The mode was only ever a sentence on the front of the prompt. Told to the
    // runtime as well, `plan` stops being advice — it is the mode the agent
    // operates in. Best-effort: the sentence still carries it if this fails.
    fetch("/mode", {
      method: "POST",
      headers: { "content-type": "application/json" },
      // The conversation whose session takes the mode. Each one runs its own, so a
      // switch made here must not land on whichever thread was opened last.
      body: JSON.stringify({ mode: mode === "plan" ? "plan" : "interactive", convo: current }),
    }).catch(() => {});
    const r = await fetch("/turn", {
      method: "POST",
      headers: { "content-type": "application/json" },
      body: JSON.stringify({
        prompt,
        mode,
        effort,
        tools: toolsSel,
        tools_off: builtinOff,
        delivery,
        // The conversation this turn belongs to. The server keeps one session per
        // conversation, so without this a turn started from a thread you are not
        // looking at would land on whichever one the page opened last.
        convo: current,
        // Only what the operator typed: the render hint and the suggestion
        // contract are standing instructions now, held by the session.
        instructions,
        language,
      }),
    });
    if (!r.ok) {
      const j = await r.json().catch(() => ({}));
      push({
        kind: "err",
        text: j.error === "busy" ? "a turn is already running" : `rejected (${r.status})`,
      });
      if (delivery === "turn") {
        busy = false;
        busyAck = false;
        state = "error";
      }
      return;
    }
    // The server has the turn now, so a later "not busy" row is about this turn
    // rather than a race with the POST.
    if (delivery === "turn") busyAck = true;
    if (delivery !== "turn") {
      push({
        kind: "note",
        text:
          delivery === "queue"
            ? "queued — it runs as soon as this turn finishes"
            : "steering — the current turn yields to this message",
      });
      await loadQueue();
    }
  }

  // Stop is the runtime's abort; the page clears `busy` when the turn's own
  // wait returns, so a slow abort cannot leave the button dead. The owner check
  // is the same one the composer draws its button with: `/stop` aborts whatever
  // the one live session is running, which is not this conversation's turn when
  // you are reading another thread.
  async function stopTurn() {
    if (!busy || runningConvo !== current) return;
    try {
      await fetch("/stop", { method: "POST" });
    } catch (e) {
      push({ kind: "err", text: `stop: ${e.message}` });
    }
  }

  // The one thing that can leave this page spinning forever: the end-of-turn
  // frame never arrived (a stream reconnect, or the server's fan-out lagged).
  // The server's own row says whether that turn still runs, so ask it when the
  // stream reopens and on a slow tick while a turn is live. `busyAck` keeps it
  // from racing our own POST /turn.
  async function syncBusy() {
    if (!busy || !busyAck || !busyConvo) return;
    try {
      const r = await fetch(`/sessions?limit=${Math.max(PAGE, convos.length)}&offset=0`);
      if (!r.ok) return;
      const j = await r.json();
      const row = (j.sessions || []).find((c) => c.id === busyConvo);
      if (!row || row.busy) return;
      const was = busyConvo;
      busy = false;
      busyConvo = "";
      busyAck = false;
      state = "ready";
      if (was === current) items = closeRuns(items);
      loadQueue();
      loadSessions();
    } catch {
      /* the next tick tries again */
    }
  }

  // A reload or a stream blip loses the frames that carried state the server
  // still holds: an approval card waiting for an answer, a queued prompt, the
  // todo rail. None of that is derivable from the transcript, so read it back —
  // a pending ask the page never saw is a turn that waits until it times out.
  function reconcile() {
    syncBusy();
    loadPending();
    loadQueue();
    syncTodos(false, true);
  }

  // Stop, then send: two buttons already existed, but between them sat a turn
  // that had to die first, and `send()` refuses while `busy` — so the draft just
  // stayed in the field. `/stop` clears the busy flag now that the abort returns,
  // which is what makes this one action instead of two.
  async function stopAndSend() {
    if (!busy || runningConvo !== current) return;
    await stopTurn();
    busy = false;
    state = "ready";
    await send();
  }

  /// Answer a pending permission request by id, whether or not its card is the
  /// one on screen — the auto-allow path answers requests that never showed one.
  /// `always` sends the standing grant to the server, which is the side that
  /// knows whether it could be written.
  async function answerPermission(id, allow, always = false) {
    await fetch("/permission", {
      method: "POST",
      headers: { "content-type": "application/json" },
      body: JSON.stringify({ id, allow, always }),
    });
  }

  /// Answer an approval card in the transcript. The row keeps the verdict, so the
  /// screen says what was decided instead of leaving live buttons behind.
  async function decide(item, allow, always) {
    if (always) allowTool(item.key);
    items = items.map((it) =>
      it.id === item.id ? { ...it, ans: allow ? (always ? "always" : "once") : "deny" } : it,
    );
    await answerPermission(item.pid, allow, always);
  }

  // What an `html` reply may build with, and the shape it should reach for
  // *unasked*. The sanitiser strips `style`, so the class list *is* the
  // stylesheet — a model cannot guess it, and a reply that does not know it lays
  // out unstyled blocks. The second half is the important one: "design it" is not
  // something the user should have to say, so the mapping from content to markup
  // is spelled out and every answer gets a structure, even a one-liner.
  const HTML_HINT =
    "[render: html5] Answer as an HTML5 fragment — never markdown, never inside a code fence. " +
    "<style>, <script> and style=\"\" are stripped, so the page is the stylesheet: only the class " +
    "names below are painted, and anything else lands unstyled. " +
    "Shapes, chosen from the content without being asked — " +
    "a short answer is <p> (add <h3> once more than one block follows); " +
    "two or more comparable items are div.grid > section.card, one card each; " +
    "a main column plus a rail is div.grid.wide with two children; " +
    "a number worth reading is div.stat with <b>value</b> and <small>label</small>; " +
    "a comparison, or several attributes per item, is <table> — wrap a long one in div.table-wrap, " +
    "give numeric cells class=\"num\", and put a proportion in a cell as <progress value max>; " +
    "a status is span.pill, toned .ok / .warn / .bad; " +
    "a sequence is <ol> inside section.card; a caveat is <blockquote>; " +
    "a long aside is details > summary; an image result is figure > img + figcaption; " +
    "a link alone on its line is a.card with <b>host</b><span>path</span>; " +
    "a meta line is <p><small>…</small>. " +
    "A dashboard skeleton that copies correctly: " +
    "<h3>Subject</h3><p><span class=\"pill ok\">ok</span> <span class=\"pill warn\">warn</span></p>" +
    "<div class=\"grid\"><section class=\"card\"><div class=\"stat\"><b>162,253</b>" +
    "<small>bytes</small></div></section><section class=\"card\"><div class=\"stat\">" +
    "<b>112</b><small>links</small></div></section></div>" +
    "<div class=\"grid wide\"><section class=\"card\"><h3>Table</h3><table><thead><tr><th>Name</th>" +
    "<th class=\"num\">Rows</th><th>Share</th></tr></thead><tbody><tr><td>Recipes</td>" +
    "<td class=\"num\">20</td><td><progress value=\"31\" max=\"100\"></progress></td></tr>" +
    "</tbody></table></section><section class=\"card\"><h3>Notes</h3><ul><li>point</li></ul>" +
    "</section></div>" +
    "Prefer plain semantic tags elsewhere (p, h3, ul, ol, table, code, pre, blockquote, b, small, kbd, " +
    "mark, hr). Keep the prose inside a block short; the page supplies colour, spacing and type.";

  // Three follow-ups per turn, written by the model that just answered. It knows
  // what it left out, which sentence is the shakiest and what the next real
  // question is; a rule list on the page can only approximate that. A
  // machine-readable tail is the channel: the page lifts it out of the answer and
  // renders buttons, so the words never appear in the body.
  const SUGGEST_HINT =
    "[suggest] End the reply with exactly one line of the form " +
    "<suggest>first follow-up | second | third</suggest> — three prompts you would " +
    "ask next, specific to this answer and to what the tools returned, no numbering " +
    "and nothing else on that line. The page parses it out and shows them as buttons.";

  // Lift that tail out of an answer: the text without it, and up to three
  // prompts. Called once when the answer settles (so the transcript stores clean
  // text and the chips survive a reload) and per frame while it streams.
  function parseSuggest(text) {
    const raw = String(text || "");
    const m = /<suggest>([\s\S]*?)<\/suggest>/i.exec(raw);
    const clean = raw.replace(/<suggest>[\s\S]*?<\/suggest>/gi, "").trimEnd();
    const list = (m?.[1] || "")
      .split("|")
      .map((s) => s.trim().replace(/^[-*\d.)\s]+/, "").trim())
      .filter(Boolean)
      .slice(0, 3);
    return { clean, list };
  }

  // Both hints are standing instructions, not per-turn ones. Sent with every
  // prompt they were ~280 tokens of the prompt text on every turn (the server
  // folds per-turn `instructions` into the user message); held by the session
  // they cost nothing and the render switch becomes one write instead of a tax
  // on every answer. They are appended on the way out and stripped on the way
  // back, so the Runtime tab's textarea keeps showing only what the user wrote.
  const withHints = (s, html) =>
    [String(s || "").trim(), SUGGEST_HINT, html ? HTML_HINT : ""].filter(Boolean).join("\n\n");

  const stripHints = (s) =>
    [SUGGEST_HINT, HTML_HINT]
      .reduce((t, h) => t.split(h).join(""), String(s || ""))
      .trim();

  let hintsPushed = ""; // what the server last confirmed holding
  let settingsLoaded = false; // the hints need the user's half before they are merged

  // Idempotent by value: two callers racing is one request, and a failed write
  // leaves `hintsPushed` empty so the next one retries.
  async function pushHints() {
    if (!settingsLoaded) return;
    const body = { ...rt, instructions: withHints(rt.instructions, rawHtml) };
    if (body.instructions === hintsPushed) return;
    try {
      const r = await fetch("/settings", {
        method: "POST",
        headers: { "content-type": "application/json" },
        body: JSON.stringify(body),
      });
      const j = await r.json();
      // `instructions` is one of the fields a live session absorbs, so this must
      // never be a restart — if it ever is, say so rather than hide a cache miss.
      hintsPushed = j.restart ? "" : body.instructions;
      if (j.restart) push({ kind: "note", text: "render mode: the runtime wanted a restart for it" });
    } catch {
      hintsPushed = "";
    }
  }

  // A path in an answer only became a picture because it *looked* like one, and
  // the file may not be there. The `<code>` the parser would have produced is put
  // back in the frame's place, so a miss costs the picture and nothing else.
  // `error` does not bubble, so this is the capture phase; the mark is on the tag,
  // set by the renderer, so no other image on the page can be caught by it.
  addEventListener(
    "error",
    (e) => {
      const img = e.target;
      if (!(img instanceof HTMLImageElement) || !img.hasAttribute("data-local")) return;
      const code = document.createElement("code");
      code.textContent = img.getAttribute("alt") || "";
      (img.closest("figure.fig") ?? img).replaceWith(code);
    },
    true,
  );

  // Model output is untrusted: it can carry HTML, and this page can approve
  // shell commands. The sanitiser lives in the markdown chunk, so until that
  // lands this returns escaped text — never model HTML.
  function md(text) {
    if (!mdReady || !render) {
      loadMd();
      return `<pre class="md-pending">${esc(text ?? "")}</pre>`;
    }
    return rawHtml && renderRaw ? renderRaw(text) : render(text);
  }

  async function loadCatalog() {
    try {
      const r = await fetch("/catalog");
      if (r.ok) catalog = await r.json();
    } catch {
      /* no catalog, no menus: the composer still types */
    }
  }

  // shortcut: a trigger only fires at the END of the draft, so an `@handle` or a
  // url mid-sentence never opens the menu. Caret tracking is the upgrade.
  function scanMenu() {
    const m = /(^|\s)([/@#])([\w.:-]*)$/.exec(draft);
    // `/` is only a command at the start of the draft; elsewhere it is prose.
    if (!m || (m[2] === "/" && m[1] !== "")) return (palette = null);
    if (palette && palette.trigger === m[2] && palette.query === m[3]) return;
    palette = { trigger: m[2], query: m[3], index: 0 };
  }

  // Tab writes the name into the draft and stops there. Enter is the key that
  // runs something: a completion key that executes a command is one you cannot
  // finish typing, which is why `/clear` never needed a second keystroke.
  function fillIn(o) {
    const q = palette.query;
    palette = null;
    draft = `${draft.slice(0, draft.length - (q.length + 1))}${SIGIL[o.kind]}${o.name} `;
    document.querySelector("textarea")?.focus();
  }

  // The runtime's scheduler, shown the way an automation-tasks panel reads: the
  // armed tasks on the left, one task's prompt and cadence on the right, and a
  // new-task form that runs the runtime's own `/every` or `/after` — those
  // commands are the only creator; the SDK's `schedule.add` is crate-private.
  let schedOpen = $state(false);
  let scheds = $state([]);
  let schedPick = $state(null);
  let schedBusy = $state(false);
  let schedErr = $state("");
  let schedFilter = $state("");
  let schedNew = $state({ once: false, when: "", prompt: "" });
  let schedCreating = $state(false);
  // `armed` is the registry; `history` is the runtime's event log, the only
  // place a finished or cancelled task is visible (the registry has no
  // enabled/paused/ended state to filter on).
  let schedTab = $state("armed");
  let schedHist = $state([]);
  let schedHistBusy = $state(false);
  // The task the form will cancel once the replacement arms — the registry has
  // no in-place edit (`schedule.add` is crate-private), so edit is cancel+arm.
  let schedEditing = $state(null);

  // One sentence for a task's timing, from whichever of the three shapes it has.
  const schedWhen = (e) =>
    e.cron
      ? `${e.cron}${e.tz ? ` ${e.tz}` : ""}`
      : e.intervalMs
        ? `every ${ms(e.intervalMs)}`
        : e.at
          ? new Date(e.at).toLocaleString()
          : e.selfPaced
            ? "self-paced"
            : "once";

  async function loadSchedules() {
    schedBusy = true;
    try {
      const j = await (await fetch("/schedules")).json();
      schedErr = j.error || "";
      scheds = j.entries || [];
      if (!scheds.some((e) => e.id === schedPick)) schedPick = scheds[0]?.id ?? null;
    } catch {
      schedErr = "the server is not reachable";
      scheds = [];
    }
    schedBusy = false;
  }

  function openSchedules() {
    schedOpen = true;
    schedTab = "armed";
    schedEditing = null;
    loadSchedules();
  }

  async function loadSchedHistory() {
    schedHistBusy = true;
    try {
      const j = await (await fetch("/schedules?history=1")).json();
      schedErr = j.error || "";
      schedHist = j.events || [];
    } catch {
      schedErr = "the server is not reachable";
      schedHist = [];
    }
    schedHistBusy = false;
  }

  // Edit = the task's own values dropped into the form; saving arms the
  // replacement and then cancels the old id. A cron/at task has no interval to
  // convert back, so `when` stays blank and the person retypes it.
  function beginEdit(e) {
    const s = e.intervalMs ? Math.round(e.intervalMs / 1000) : 0;
    schedEditing = e.id;
    schedNew = {
      once: e.recurring === false,
      when: s ? (s % 60 === 0 ? `${s / 60}m` : `${s}s`) : "",
      prompt: e.prompt || "",
    };
  }

  // One line per log record: what happened, to which task, when.
  const schedHistLine = (e) =>
    e.type === "session.schedule_cancelled"
      ? `#${e.data?.id} cancelled`
      : e.type === "session.schedule_rearmed"
        ? `#${e.data?.id} re-armed → ${e.data?.nextRunAt ? new Date(e.data.nextRunAt).toLocaleString() : "?"}`
        : `#${e.data?.id} armed · ${e.data?.displayPrompt || e.data?.prompt || ""}${e.data?.intervalMs ? ` · every ${ms(e.data.intervalMs)}` : ""}${e.data?.cron ? ` · ${e.data.cron}` : ""}`;

  async function stopSchedule(id) {
    try {
      const j = await (
        await fetch("/schedules", {
          method: "POST",
          headers: { "content-type": "application/json" },
          body: JSON.stringify({ id }),
        })
      ).json();
      // Success already prints through the runtime's `session.schedule_cancelled`
      // notice; only a refusal needs saying here.
      if (!j.stopped)
        push({ kind: "note", text: `schedule #${id}: ${j.error || "not found"}` });
    } catch {
      push({ kind: "note", text: "schedules: the server is not reachable" });
    }
    await loadSchedules();
  }

  async function createSchedule() {
    const when = schedNew.when.trim();
    const prompt = schedNew.prompt.trim();
    if (!when || !prompt || schedCreating) return;
    schedCreating = true;
    try {
      const j = await (
        await fetch("/command", {
          method: "POST",
          headers: { "content-type": "application/json" },
          // `/every <interval or time> <prompt>` (repeat) / `/after` (once) — the
          // runtime's own usage line, measured against the live session.
          body: JSON.stringify({
            name: schedNew.once ? "after" : "every",
            input: `${when} ${prompt}`,
          }),
        })
      ).json();
      if (j.error) schedErr = j.error;
      else {
        schedErr = "";
        // An edit is a swap: arm the replacement first (so the task never stops
        // existing), then cancel the id the form was opened on.
        if (schedEditing != null) {
          await stopSchedule(schedEditing);
          schedEditing = null;
        }
        schedNew = { ...schedNew, when: "", prompt: "" };
        // The runtime's own "Scheduled #1 …" repeats the `session.schedule_created`
        // row the timeline already printed; anything else it says is kept.
        if (j.text && !/^Scheduled /i.test(String(j.text))) push({ kind: "note", text: j.text });
        await loadSchedules();
      }
    } catch {
      schedErr = "the server is not reachable";
    }
    schedCreating = false;
  }

  // The `/runtime` probes: one name per read-only namespace the page used to
  // never call, in the order a reader would ask about them.
  const PROBES = [
    ["peers", "other live sessions in this config dir"],
    ["eventlog", "the runtime's own event log, last 30"],
    ["visibility", "GitHub sharing status and share link"],
    ["flags", "feature flags this runtime answers"],
    ["board", "context-board metadata"],
    ["canvas", "canvases declared for this session"],
    ["workflows", "workflow runs"],
    ["plugins", "installed plugins"],
    ["sandbox", "sandbox session state"],
    ["activity", "whether the session has abortable work"],
    ["accounts", "the active account"],
    ["interests", "interactive events the runtime delegates to this host"],
    ["remote", "remote collaboration projection"],
  ];

  async function pick(o) {
    const query = palette.query;
    palette = null;
    if (o.kind === "cmd") {
      draft = "";
      if (o.name === "clear") {
        items = [];
        turns = [];
        seededFor = current; // an emptied page must not refill from the store
        clearStream();
        backToLive();
      } else if (o.name === "undo") {
        // The server holds the pre-images; this only asks it to step back once.
        try {
          const r = await fetch("/undo", { method: "POST" });
          const j = await r.json();
          push({ kind: "note", text: j.restored ? `undo: ${j.restored}` : `undo: ${j.error ?? "nothing changed"}` });
        } catch {
          push({ kind: "note", text: "undo: the server is not reachable" });
        }
      } else if (o.name === "todos") {
        // The structured half of "what is it doing". The plan file says what the
        // work is; these rows say how far it got.
        await syncTodos(true);
      } else if (o.name === "jobs") {
        // The processes a `terminal start` left behind: a dev server, a build, a
        // crawl. `run_shell` dies with the turn; these do not, so this is the only
        // place they are visible. Reading the list does not consume the model's
        // unread output, so asking here never costs the agent its next read.
        try {
          const j = await (await fetch("/jobs")).json();
          const rows = j.jobs || [];
          push({
            kind: "note",
            text: rows.length
              ? rows
                  .map((r) => {
                    const how = r.running
                      ? "running"
                      : r.exit === null || r.exit === undefined
                        ? "ended"
                        : `exit ${r.exit}`;
                    const tail = (r.output || "").trim().split("\n").slice(-3).join("\n");
                    return `#${r.id} ${how} · ${r.command} · ${r.bytes} bytes${tail ? "\n" + tail : ""}`;
                  })
                  .join("\n")
              : "jobs: nothing running — a long one is started with the terminal tool",
          });
        } catch {
          push({ kind: "note", text: "jobs: the server is not reachable" });
        }
      } else if (o.name === "agents") {
        // Experimental and untyped on the wire: print what is there rather than
        // pretending to know a shape the SDK does not document. A row cancels it.
        try {
          const j = await (await fetch("/tasks")).json();
          const rows = j.tasks || [];
          if (!rows.length) {
            return push({
              kind: "note",
              text: j.error ? `agents: ${j.error}` : "agents: none running",
            });
          }
          push({
            kind: "pick",
            title: `agents · ${rows.length} tasks — pick one to cancel it`,
            rows: rows.map((t) => ({
              label: [t.id, t.type || t.kind, t.status].filter(Boolean).join(" · "),
              act: "task-cancel",
              id: String(t.id),
            })),
          });
        } catch {
          push({ kind: "note", text: "agents: the server is not reachable" });
        }
      } else if (o.name === "fleet") {
        // No objective argument: the server takes the last thing asked, which is
        // the only text still around once the composer cleared itself.
        try {
          const j = await (
            await fetch("/fleet", {
              method: "POST",
              headers: { "content-type": "application/json" },
              body: "{}",
            })
          ).json();
          push({
            kind: "note",
            text: j.started ? "fleet: dispatched" : `fleet: ${j.error ?? "did not start"}`,
          });
        } catch {
          push({ kind: "note", text: "fleet: the server is not reachable" });
        }
      } else if (o.name === "context") {
        // What the window costs right now, in the runtime's own accounting.
        try {
          const j = await (
            await fetch(`/context?convo=${encodeURIComponent(current)}`)
          ).json();
          push({
            kind: "note",
            text: j.error
              ? `context: ${j.error}`
              : `context: ${j.totalTokens}/${j.promptTokenLimit} tokens · system ${j.systemTokens} · conversation ${j.conversationTokens}`,
          });
          // The attribution says which category is expensive; this says which
          // message. Only the fat ones, so it stays one line.
          const top = (j.heaviest || []).filter((m) => m.tokens > 0).slice(0, 3);
          if (top.length) {
            push({
              kind: "note",
              text: `heaviest: ${top.map((m) => `${m.label || m.role} ${m.tokens}`).join(" · ")}`,
            });
          }
        } catch {
          push({ kind: "note", text: "context: the server is not reachable" });
        }
      } else if (o.name === "mcp") {
        // Up is not the same as answering: the tool count is the proof. The
        // status is what the toggle acts on — a `stopped` server is exactly the
        // thing that makes a turn suddenly have no tools.
        try {
          const j = await (await fetch("/mcp")).json();
          if (j.error && !(j.servers || []).length) {
            push({ kind: "note", text: `mcp: ${j.error}` });
          } else {
            // What each server's tool definitions cost the context window.
            const tok = Object.fromEntries(
              ((j.tokens && j.tokens.servers) || []).map((t) => [t.serverName, t.totalTokens]),
            );
            push({
              kind: "list",
              title: `mcp · ${(j.tools || []).length} tools`,
              route: "/mcp",
              key: "server",
              rows: (j.servers || []).map((s) => {
                const name = typeof s === "string" ? s : s.name;
                const status = typeof s === "string" ? "" : s.status;
                return {
                  name,
                  on: s.status === "connected",
                  note: tok[name] ? `${status} · ${tok[name]} tok` : status,
                };
              }),
            });
          }
        } catch {
          push({ kind: "note", text: "mcp: the server is not reachable" });
        }
      } else if (o.name === "skills") {
        // Which skills exist is one question; which ones it reached for is the
        // other, and an unused one is a prompt problem rather than a missing file.
        try {
          const j = await (await fetch("/skills")).json();
          const names = (a) => (a || []).map((s) => (typeof s === "string" ? s : s.name)).filter(Boolean);
          const used = names(j.invoked);
          const all = (j.skills || []).filter((s) => typeof s !== "string");
          push({
            kind: "list",
            title: `skills · ${all.filter((s) => s.enabled).length}/${all.length} on${used.length ? ` · used ${used.join(" · ")}` : ""}`,
            route: "/skills",
            key: "name",
            rows: all.map((s) => ({ name: s.name, on: s.enabled, note: s.source })),
          });
        } catch {
          push({ kind: "note", text: "skills: the server is not reachable" });
        }
      } else if (o.name === "rewind") {
        await showRewind();
      } else if (o.name === "instructions") {
        // What the model is told before the user's words, in merge order. A
        // surprising answer is nearly always an instruction file nobody meant to
        // be in scope, and there was no way to see them.
        try {
          const j = await (await fetch("/instructions")).json();
          const src = j.sources || [];
          push({
            kind: "note",
            text: j.error
              ? `instructions: ${j.error}`
              : src.length
                ? src
                    .map(
                      (s, i) =>
                        `${i + 1}. ${s.label || s.path}${s.disabled ? " (off)" : ""}${
                          (s.apply || []).length ? ` · ${s.apply.join(", ")}` : ""
                        }`,
                    )
                    .join("\n")
                : "instructions: none loaded",
          });
        } catch {
          push({ kind: "note", text: "instructions: the server is not reachable" });
        }
      } else if (o.name === "quota") {
        // Credits are a Copilot-plan read: on a key of your own the answer is
        // null, and saying so beats an empty meter that looks like zero.
        try {
          const j = await (await fetch("/quota")).json();
          const q = j.quota;
          if (!q) {
            push({ kind: "note", text: "quota: no credit plan on this provider (BYOK)" });
          } else {
            const sn = Object.entries(q.snapshots || {})
              .map(([k, v]) => `${k} ${v.remaining ?? v.used ?? "?"}/${v.total ?? v.limit ?? "?"}`)
              .join(" · ");
            push({
              kind: "note",
              text: `quota: ${q.planTier || "unknown"}${q.isFreeUser ? " (free)" : ""}${sn ? ` · ${sn}` : ""}`,
            });
          }
        } catch {
          push({ kind: "note", text: "quota: the server is not reachable" });
        }
      } else if (o.name === "schedules") {
        // The tasks panel: list, details, cancel and a new-task form, all on
        // the runtime's own schedule registry.
        openSchedules();
      } else if (o.name === "workspace") {
        // The runtime's own directory of session files, from its API rather than
        // a guess at the local tree.
        let j;
        try {
          j = await (await fetch("/workspace")).json();
        } catch {
          return push({ kind: "note", text: "workspace: the server is not reachable" });
        }
        if (j.error) return push({ kind: "note", text: `workspace: ${j.error}` });
        const files = j.files || [];
        if (!files.length) {
          return push({ kind: "note", text: `workspace: no files${j.path ? ` (${j.path})` : ""}` });
        }
        push({
          kind: "pick",
          title: `workspace · ${files.length} files${j.path ? ` · ${j.path}` : ""}`,
          rows: files.slice(0, 40).map((f) => ({ label: f, act: "workspace-open", path: f })),
        });
      } else if (o.name === "changes") {
        // The diff the runtime computes for this session's own file edits.
        let j;
        try {
          j = await (await fetch("/changes")).json();
        } catch {
          return push({ kind: "note", text: "changes: the server is not reachable" });
        }
        if (j.error) return push({ kind: "note", text: `changes: ${j.error}` });
        const files = j.changes || [];
        const why = j.unavailableReason ? ` · ${JSON.stringify(j.unavailableReason)}` : "";
        if (!files.length) {
          return push({
            kind: "note",
            text: `changes: nothing ${j.isFallback ? "captured this session (not a git repo, or no edit yet)" : "changed yet"}${why}`,
          });
        }
        push({
          kind: "pick",
          title: `changes · ${files.length} files · ${j.mode || "session"}${j.baseBranch ? ` · base ${j.baseBranch}` : ""}`,
          rows: files.slice(0, 40).map((c) => ({
            label: `${c.changeType || "?"} · ${c.path}${c.isTruncated ? " (truncated)" : ""}`,
            act: "change-show",
            path: c.path,
            diff: String(c.diff || ""),
          })),
        });
      } else if (o.name === "objective") {
        // Autopilot's objective is runtime state, not a transcript row: its
        // status, the turns spent, and the text it is working toward.
        try {
          const j = await (await fetch("/objective")).json();
          const s = j.state;
          const bits = s
            ? [`${s.status}`, `${s.turnCount ?? 0} turns`, s.pauseReason ? `paused: ${s.pauseReason}` : ""]
                .filter(Boolean)
                .join(" · ")
            : "";
          const text = String(j.content || "").trim();
          push({
            kind: "note",
            text: `objective: ${bits || "none"}${text ? `\n${text.slice(0, 1200)}` : j.error ? `\n${j.error}` : ""}`,
          });
        } catch {
          push({ kind: "note", text: "objective: the server is not reachable" });
        }
      } else if (o.name === "runtime") {
        // Read-only probes that had no reader in this page: each is one call,
        // and the answer says whether the capability is there or the runtime
        // declined it.
        push({
          kind: "pick",
          title: "runtime state",
          rows: PROBES.map((p) => ({ label: p[0], note: p[1], act: "runtime-probe", what: p[0] })),
        });
      } else if (o.runtime) {
        // One of the runtime's own commands. What comes back is either what to
        // show, a prompt it wants run as a turn, or nothing it can hand a page.
        try {
          const r = await fetch("/command", {
            method: "POST",
            body: JSON.stringify({ name: o.name, input: query.trim() }),
          });
          const j = await r.json();
          if (j.error) push({ kind: "err", text: `/${o.name}: ${j.error}` });
          else if (j.set_model) {
            // It chose a model. `pickModel` is the route that knows whether that
            // keeps this transcript's context or replaces the session.
            await pickModel(activeProvider.id, j.set_model);
          } else if (j.open === "model-picker") {
            // A dialog the page already has: the picker, not a second one.
            modelOpen = true;
          } else if (j.prompt) {
            // Its own words for the prompt, in the composer: starting a turn the
            // reader never saw would be the wrong kind of helpful.
            draft = j.prompt;
            push({ kind: "note", text: `/${o.name} — ${j.notice || "press enter to run it"}` });
          } else if (j.pick) {
            // A parent command: the reader names the subcommand, not a guess.
            draft = `/${o.name} `;
            push({ kind: "note", text: j.text || `/${o.name}: pick a subcommand` });
          } else {
            // `/env` and friends answer in markdown; `/cwd` does not. The note row
            // only parses when the runtime said the text was markdown.
            push({ kind: "note", md: j.markdown, text: `/${o.name}: ${j.text || "ran"}` });
            if (j.prefill) draft = j.prefill;
          }
        } catch {
          push({ kind: "err", text: `/${o.name}: the server is not reachable` });
        }
      } else {
        const named = catalog.items.filter((r) => r.kind !== "cmd").map((r) => r.name);
        push({ kind: "note", text: named.join(" · ") });
      }
      return;
    }
    const head = draft.slice(0, draft.length - (query.length + 1));
    draft = `${head}${SIGIL[o.kind]}${o.name} `;
    document.querySelector("textarea")?.focus();
  }

  // 60 ms is enough to fold keystrokes into one request and short enough to feel
  // like the results were already there. `searchSeq` drops the answers of
  // requests that a newer keystroke overtook.
  function onSearchInput() {
    clearTimeout(searchTimer);
    searchTimer = setTimeout(async () => {
      const term = q.trim();
      const mine = ++searchSeq;
      if (!term) {
        hits = [];
        sel = 0;
        return;
      }
      try {
        const r = await fetch(`/search?q=${encodeURIComponent(term)}`);
        if (!r.ok || mine !== searchSeq) return;
        const j = await r.json();
        if (mine === searchSeq) {
          hits = j.hits || [];
          sel = 0;
        }
      } catch {
        /* history search is a convenience: a failed read just shows nothing */
      }
    }, 60);
  }

  // Ctrl-K and the rail's field both land here: the modal owns the query, so the
  // results are always on screen whatever the thread list is doing.
  function openSearch() {
    findOpen = true;
    focusFind();
  }

  // Focus, three ways. The frame callback is the fast path; the timer is the one
  // that always runs — a background tab never paints, so `requestAnimationFrame`
  // never fires there, and a streaming turn can hand focus back to the composer
  // after the field was focused. The late try only reclaims focus that fell to
  // the page or the composer; a click on a result is a decision, not a slip.
  function focusFind() {
    const grab = () => document.getElementById("findq")?.focus();
    grab();
    requestAnimationFrame(grab);
    setTimeout(() => {
      const el = document.getElementById("findq");
      if (!el) return;
      const at = document.activeElement;
      // Already inside the dialog (this field, or a row the reader tabbed to):
      // leave it alone. Anything else — the composer, the rail's own field, the
      // page — lost the focus this keystroke meant to place.
      if (at === el || (at instanceof HTMLElement && at.closest("#modal"))) return;
      el.focus();
    }, 120);
  }

  // ↑/↓ walk the results and wrap, so a long list never traps the keyboard on the
  // field. The selected row is scrolled into view as it moves.
  function moveSel(step) {
    if (!hits.length) return;
    sel = (sel + step + hits.length) % hits.length;
    requestAnimationFrame(() =>
      document.querySelector(".mlist .rhit.sel")?.scrollIntoView({ block: "nearest" }),
    );
  }

  // The words a query is made of. One-letter words are dropped from the
  // highlight (not from the search): bolding every "a" is noise, and the server
  // already ranked the rows.
  function needles(term) {
    return [...new Set((term || "").toLowerCase().split(/\s+/).filter((w) => w.length > 1))].sort(
      (a, b) => b.length - a.length,
    );
  }

  // The matched words, with each match wrapped in <b class="hl">. Escaped BEFORE
  // matching — and every needle is escaped too — so a query containing & or <
  // cannot split an entity or inject anything into {@html}.
  function hi(text, term) {
    const t = esc(text ?? "");
    const words = needles(term);
    if (!words.length) return t;
    const rx = new RegExp(
      words.map((w) => esc(w).replace(/[.*+?^${}()|[\]\\]/g, "\\$&")).join("|"),
      "gi",
    );
    return t.replace(rx, (m) => `<b class="hl">${m}</b>`);
  }

  // Picking a match opens that conversation and clears the field, so the rail
  // returns to being a list.
  function pickHit(h) {
    if (!h) return;
    q = "";
    hits = [];
    sel = 0;
    findOpen = false;
    openConvo(h.convo);
  }

  // The matched words, not the first 80 characters of the message — and the
  // earliest of them, so a row is snipped where the reader is looking.
  function snippet(body, term) {
    const low = body.toLowerCase();
    const words = needles(term);
    const at = words.reduce((best, w) => {
      const i = low.indexOf(w);
      return i >= 0 && (best < 0 || i < best) ? i : best;
    }, -1);
    if (at < 0) return body.slice(0, 120);
    const len = words.find((w) => low.startsWith(w, at))?.length || 1;
    const from = Math.max(0, at - 50);
    const to = Math.min(body.length, at + len + 90);
    return `${from > 0 ? "…" : ""}${body.slice(from, to)}${to < body.length ? "…" : ""}`;
  }

  // ── attachments ────────────────────────────────────────────────────────────
  // The server renames and caps everything; this side only decides what to send.
  async function upload(blob, name) {
    const r = await fetch("/attach", {
      method: "POST",
      headers: {
        "content-type": blob.type || "application/octet-stream",
        "x-name": encodeURIComponent(name),
      },
      body: blob,
    });
    if (!r.ok) {
      throw new Error(
        r.status === 415 ? "type not allowed" : r.status === 413 ? "too large (8 MB max)" : `upload failed (${r.status})`,
      );
    }
    return r.json();
  }

  // A file's name as the upload route stored it (`{stamp}-{stem}.{ext}`). The page
  // keeps its own copy so a sent message can ask the server for the bytes back.
  const baseOf = (p) => String(p).split(/[\\/]/).pop() || "";

  // A receipt the agent reads, never a line you have to read past: the field
  // holds only what you typed, and every attachment (a file or a long paste) is
  // a chip above it. `send()` composes the lines from this list, so the path is
  // still a fact the model is told — it is just not in your way.
  const receiptOf = (a) =>
    `[attached: ${a.name} · ${Math.max(1, Math.round(a.bytes / 1024))} KB → ${a.path}]`;

  async function attach(files) {
    for (const f of files) {
      try {
        const j = await upload(f, f.name);
        // The blob URL is the thumbnail you see *before* sending. Once the
        // message is sent it points at the server's own copy instead, so nothing
        // has to stay alive in this tab for the picture to survive a reload.
        const url = kindOf(j.name) === "k-img" ? URL.createObjectURL(f) : "";
        // The convo it was uploaded under, not whichever thread is on screen when
        // it is finally sent: `/attach/<convo>/<name>` is the server's own path,
        // so building it from `current` at send time pointed at a directory the
        // file was never in — a broken image and a wrong-conversation prompt.
        attached = [...attached, { name: j.name, path: j.path, bytes: j.bytes, url, convo: current }];
      } catch (e) {
        push({ kind: "err", text: `${f.name}: ${e.message}` });
      }
    }
    document.querySelector("textarea")?.focus();
  }

  // A long paste becomes a file the agent can read; a short one stays inline.
  async function onPaste(e) {
    const blob = [...(e.clipboardData?.items || [])]
      .find((i) => i.kind === "file")
      ?.getAsFile();
    if (blob) {
      e.preventDefault();
      return attach([blob]);
    }
    const text = e.clipboardData?.getData("text/plain") || "";
    const lines = text.split("\n").length;
    if (text.length <= 600 && lines <= 8) return;
    e.preventDefault();
    const n = ++attachSeq;
    try {
      const j = await upload(new Blob([text], { type: "text/markdown" }), `pasted-${n}.md`);
      attached = [...attached, { name: j.name, path: j.path, bytes: j.bytes, url: "", convo: current }];
    } catch (err) {
      push({ kind: "err", text: `paste: ${err.message}` });
    }
  }

  function onLogClick(e) {
    const btn = e.target.closest?.(".code-copy");
    if (!btn) return;
    const code = btn.closest(".code")?.querySelector("pre")?.textContent || "";
    navigator.clipboard?.writeText(code);
    btn.textContent = "copied";
    setTimeout(() => (btn.textContent = "copy"), 1200);
  }

  // One delegated listener paints the Material lift on every pressable thing —
  // buttons, the summary rows of a disclosure, and the source chips, which are
  // links and would otherwise be the only dead targets on the page.
  //
  // Everything is inline and the motion is `Element.animate`, the same way
  // deepscrape's ripple works — and for a reason found the hard way: a rule in
  // this component's `<style>` is scoped to `.svelte-hash`, so a span created at
  // run time never matched `.rip` and the animation never ran at all.
  //
  // Geometry is theirs too: the circle is sized to reach the furthest corner
  // from the press, so it covers the whole control, and it runs 500 ms linear
  // from scale(0) to scale(1.5) while the fill fades out. A dark fill on a
  // filled control, a light one on a ghost, decided from what is actually
  // painted rather than a class list.
  function ripple(e) {
    if (matchMedia("(prefers-reduced-motion: reduce)").matches) return;
    const b = e.target.closest?.("button, summary, a.chip");
    if (!b) return;
    const r = b.getBoundingClientRect();
    const x = e.clientX - r.left;
    const y = e.clientY - r.top;
    const far = (p, size) => (p > size / 2 ? 0 : size);
    const radius = Math.hypot(far(x, b.offsetWidth) - x, far(y, b.offsetHeight) - y);
    const filled = getComputedStyle(b).backgroundColor !== "rgba(0, 0, 0, 0)";
    const s = document.createElement("span");
    s.style.cssText =
      `position:absolute;border-radius:50%;pointer-events:none;` +
      `left:${x - radius}px;top:${y - radius}px;width:${radius * 2}px;height:${radius * 2}px;` +
      `background:${filled ? "rgba(0,0,0,0.2)" : "rgba(255,255,255,0.18)"}`;
    b.appendChild(s);
    s.animate(
      [
        { transform: "scale(0)", opacity: 1 },
        { transform: "scale(1.5)", opacity: 0 },
      ],
      { duration: 500, easing: "linear" },
    );
    setTimeout(() => s.remove(), 500);
  }

  // The live catalogue for one provider, fetched the first time its tab is
  // opened and cached by the server for five minutes: switching tabs after that
  // costs nothing and never blocks the modal.
  async function loadModels(id, force = false) {
    if (!id || modelsBusy === id) return;
    if (!force && models[id]?.length) return;
    modelsBusy = id;
    try {
      const r = await fetch(`/models?provider=${encodeURIComponent(id)}`);
      const j = await r.json();
      models = { ...models, [id]: j.models || [] };
      modelsErr = { ...modelsErr, [id]: j.error ? String(j.error) : "" };
    } catch (e) {
      modelsErr = { ...modelsErr, [id]: e.message };
    } finally {
      modelsBusy = "";
    }
  }

  // A key pasted into the page. The server writes it to the encrypted vault under
  // the provider's name and answers with nothing but `saved`, so the value never
  // comes back to the browser or to the chat database.
  async function saveKey(id) {
    const key = keyIn.trim();
    if (!id || !key) return;
    try {
      const r = await fetch("/keys", {
        method: "POST",
        headers: { "content-type": "application/json" },
        body: JSON.stringify({ provider: id, key }),
      });
      const j = await r.json();
      if (!j.saved) return push({ kind: "err", text: `key: ${j.error || "not saved"}` });
      keyIn = "";
      await loadProviders();
      // The catalogue may have failed for want of this key, so ask again.
      models = { ...models, [id]: [] };
      loadModels(id, true);
      push({
        kind: "note",
        text: `${id} key saved to the vault — an exported variable still wins over it`,
      });
    } catch (e) {
      push({ kind: "err", text: `key: ${e.message}` });
    }
  }

  // A model on the endpoint this session already talks to is a live switch that
  // keeps the context; a model on another endpoint replaces the session, and the
  // transcript's context is the thing that does not survive it. The server
  // decides which of the two applies — the page only says what happened.
  async function pickModel(provider, model) {
    if (switching) return false;
    switching = model || "…";
    try {
      const r = await fetch(`/switch?convo=${encodeURIComponent(current)}`, {
        method: "POST",
        headers: { "content-type": "application/json" },
        body: JSON.stringify({ provider, model, effort }),
      });
      const j = await r.json();
      if (!j.switched) {
        push({ kind: "err", text: `switch: ${j.error || "refused"}` });
        return false;
      }
      await loadProviders();
      await loadModels(j.provider || provider, true);
      push({
        kind: "note",
        text: j.restarted
          ? `${j.provider} · ${j.model} — a new session, so the model starts without this transcript's context`
          : j.pending
            ? `${j.model} · saved for this chat — it applies to the first turn`
            : `${j.model} · effort ${j.effort || "the model's default"}`,
      });
      return true;
    } catch (e) {
      push({ kind: "err", text: `switch: ${e.message}` });
      return false;
    } finally {
      switching = "";
    }
  }

  async function applyEffort() {
    if (await pickModel(activeProvider.id || "env", activeProvider.model)) effortOpen = false;
  }

  // What the model dialog's Save would do, resolved from the staged pick: its
  // catalogue row, the price the page already knows for it, and whether it lands
  // on the endpoint this session is on (a live switch) or another one (a new
  // session). The row itself cannot know that, because it is a fact about the
  // session, not about the model.
  function stages() {
    const provider = pickDraft?.provider;
    const row = providers.find((p) => p.id === provider) || {};
    const model = pickDraft?.model
      ? (models[provider] || []).find((m) => m.id === pickDraft.model)
      : null;
    return {
      provider,
      model,
      row,
      same: !!row.base_url && row.base_url === activeProvider.base_url,
      rate: model ? rate(model.pricing) : "",
    };
  }

  async function saveModel() {
    const d = stages();
    if (!d.model) return;
    if (await pickModel(d.provider, d.model.id)) modelOpen = false;
  }

  async function loadProviders() {
    try {
      const r = await fetch("/providers");
      if (r.ok) providers = (await r.json()).providers || [];
    } catch {
      /* the model modal simply lists nothing */
    }
    loadPrice();
  }

  // The provider's own published price for the model this session runs, asked
  // once. It is per-token in USD, so the page can show actual money for a turn;
  // a provider that publishes nothing leaves `price` null and cost stays n/a.
  async function loadPrice() {
    const p = activeProvider.id || "env";
    const m = activeProvider.model || "";
    if (!m) return;
    try {
      const r = await fetch(
        `/price?provider=${encodeURIComponent(p)}&model=${encodeURIComponent(m)}`,
      );
      if (!r.ok) return;
      const j = await r.json();
      const v = j.pricing;
      price = v && (v.prompt != null || v.completion != null) ? v : null;
    } catch {
      price = null;
    }
  }

  // Money for one call. Three rates, not one: a cached input token bills at a
  // fraction of a fresh one, which is the whole point of a long conversation
  // staying cheap — pricing every input token at the miss rate overstates it by
  // an order of magnitude on a warm cache. A vendor whose list price is its peak
  // rate halves it off-peak, and the page already knows which window it is in.
  // shortcut: the window is "now", so an older row is priced at today's rate.
  function spend(tokensIn, tokensOut, cachedIn = 0) {
    if (!price) return null;
    const pin = Number(price.prompt);
    const pout = Number(price.completion);
    if (!Number.isFinite(pin) || !Number.isFinite(pout)) return null;
    const hit = Number(price.input_cache_read);
    const cached = Number.isFinite(hit) && hit > 0 ? Math.min(cachedIn, tokensIn) : 0;
    const op = activeProvider.off_peak;
    const factor = op && !offPeakNow(op).peak ? Number(op.discount ?? 1) : 1;
    const raw = (tokensIn - cached) * pin + cached * (Number.isFinite(hit) ? hit : pin) + tokensOut * pout;
    return raw * factor;
  }

  function money(n) {
    if (n == null || !Number.isFinite(n)) return "n/a";
    if (n === 0) return "$0";
    return n < 0.01 ? `$${n.toFixed(5)}` : `$${n.toFixed(3)}`;
  }

  // One model call added to a turn's running total. `assistant.usage` arrives
  // once per call, and a turn that uses tools makes several — so a "this turn"
  // figure has to be a sum, and the sum only grows. `model` is taken from the
  // latest call: a turn that switched models is described by where it ended.
  function addUse(acc, u) {
    if (!acc) {
      return {
        model: u.model || "",
        inputTokens: u.inputTokens || 0,
        outputTokens: u.outputTokens || 0,
        cacheReadTokens: u.cacheReadTokens || 0,
        duration: u.duration || 0,
        calls: 1,
      };
    }
    return {
      model: u.model || acc.model,
      inputTokens: acc.inputTokens + (u.inputTokens || 0),
      outputTokens: acc.outputTokens + (u.outputTokens || 0),
      cacheReadTokens: acc.cacheReadTokens + (u.cacheReadTokens || 0),
      duration: acc.duration + (u.duration || 0),
      calls: acc.calls + 1,
    };
  }

  // Providers publish per-token prices; a per-million figure is the one a person
  // can read, and per-token rounds to $0.00000 at any length worth showing.
  function perM(n) {
    return Number.isFinite(n) ? `$${n < 0.01 ? n.toFixed(4) : n.toFixed(2)}` : "n/a";
  }

  // In/out per million, the way a price list reads. Empty when the catalogue has
  // no figure for this model, so a row never shows a price we do not have.
  function rate(p) {
    if (!p || p.prompt == null) return "";
    return `${perM(Number(p.prompt) * 1e6)}/${perM(Number(p.completion) * 1e6)} per 1M`;
  }

  async function addProvider() {
    const r = await fetch("/providers", {
      method: "POST",
      headers: { "content-type": "application/json" },
      body: JSON.stringify({ ...fresh, key_env: "" }),
    });
    const j = await r.json().catch(() => ({}));
    if (!r.ok) {
      // The server names what it refused; a fixed sentence sent people looking at
      // a url that was fine.
      return push({ kind: "err", text: `provider: ${j.error || "not saved"}` });
    }
    const savedKey = j.key_saved === true;
    const wantedKey = fresh.key.length > 0;
    adding = false;
    fresh = { id: "", base_url: "", model: "", key: "" };
    await loadProviders();
    // Land on the row that was just saved: a save that leaves you on the old tab
    // reads as "it did not save", and the id may have been normalised.
    const at = providers.findIndex((p) => p.id === j.id);
    if (at >= 0) {
      provTab = at;
      loadModels(j.id);
    }
    push(
      wantedKey && !savedKey
        ? { kind: "err", text: "provider saved, but the key did not reach the vault — paste it on that provider's tab" }
        : {
            kind: "note",
            text: savedKey
              ? "provider saved with its key — pick one of its models"
              : "provider saved — paste its key, then pick one of its models",
          },
    );
  }

  // A saved provider is ours to drop; a built-in tab is the catalogue. The key
  // goes with the row on the server, so no secret outlives the vendor.
  async function removeProvider(id) {
    if (!confirm(`remove ${id}? its saved key is deleted too`)) return;
    const r = await fetch(`/providers/${encodeURIComponent(id)}`, { method: "DELETE" });
    if (!r.ok) return push({ kind: "err", text: `remove ${id}: not found` });
    provTab = 0;
    keyIn = "";
    await loadProviders();
    push({ kind: "note", text: `${id} removed` });
  }

  // One row of the session list is a title and one button; rename and delete
  // moved into the popup that button opens, so a list of threads reads as a list
  // of threads instead of two hover targets per line.
  let menuFor = $state(null); // the conversation id whose menu is open
  // The rail scrolls, so a menu opened downward from a row near its bottom edge
  // is clipped by the scroll container. Flip it above the trigger instead.
  // shortcut: 96px is two rows plus padding; measuring the menu would need a
  // post-mount read. Raise it if the menu ever grows an item.
  let menuUp = $state(false);
  function openRowMenu(c, e) {
    if (menuFor === c.id) return (menuFor = null);
    const trigger = e.currentTarget.getBoundingClientRect();
    const rail = e.currentTarget.closest(".rail").getBoundingClientRect();
    menuUp = trigger.bottom + 96 > rail.bottom;
    menuFor = c.id;
  }
  $effect(() => {
    if (!menuFor) return;
    // `closest` rather than an element ref: the trigger lives inside an {#each},
    // so there is one per row and only one of them can be the open one.
    const away = (e) => {
      if (!e.target.closest?.(".morepick")) menuFor = null;
    };
    const esc = (e) => {
      if (e.key === "Escape") menuFor = null;
    };
    document.addEventListener("pointerdown", away);
    document.addEventListener("keydown", esc);
    return () => {
      document.removeEventListener("pointerdown", away);
      document.removeEventListener("keydown", esc);
    };
  });

  function startRename(c) {
    menuFor = null;
    editing = c.id;
    editTitle = c.title || "";
    requestAnimationFrame(() => document.querySelector(".convo.editing input")?.focus());
  }

  async function renameConvo(id) {
    const title = editTitle.trim();
    editing = null;
    if (!title) return;
    await fetch(`/sessions/${encodeURIComponent(id)}`, {
      method: "PATCH",
      headers: { "content-type": "application/json" },
      body: JSON.stringify({ title }),
    });
    loadSessions();
  }

  async function deleteConvo(id) {
    await fetch(`/sessions/${encodeURIComponent(id)}`, { method: "DELETE" });
    cache.delete(id);
    // Its per-conversation setup goes with it — the one place a key is dropped,
    // because it is the one place the page *knows* the conversation is gone. (The
    // menu used to sweep every key not on the list it had read; once the list
    // became a page, that sweep deleted the setups of every conversation further
    // down. A stale key is a few dozen bytes, which is cheaper than losing one.)
    try {
      localStorage.removeItem(setupId(id));
    } catch {
      /* private mode */
    }
    if (past) past = null;
    loadSessions();
  }

  // Everything the page remembers lives under one prefix, so "reset" is a
  // prefix sweep and a reload rather than twelve assignments that can drift.
  // The transcript is the server's: a reload loses the draft and nothing else.
  function resetSettings() {
    try {
      for (const k of Object.keys(localStorage)) {
        if (k.startsWith("webrain-chat-")) localStorage.removeItem(k);
      }
    } catch {
      /* private mode: there is nothing stored to clear */
    }
    location.reload();
  }

  // Every url a tool returned, for the sources strip. Matched with `https?://`
  // only, so a `javascript:` string in tool output can never become a link.
  // Tool output is scanned, not read: one regex over the escaped text gives keys,
  // strings, numbers and literals a colour, and a 200-line payload then has a
  // shape you can find your way around.
  const JTOK = /("(?:\\.|[^"\\])*")(\s*:)?|\b(?:true|false|null)\b|-?\d+(?:\.\d+)?(?:[eE][+-]?\d+)?/g;
  function jsonOut(s) {
    const t = (s ?? "").trim();
    if (!t.startsWith("{") && !t.startsWith("[")) return esc(t);
    return esc(s).replace(JTOK, (m, str, colon) =>
      str
        ? `<span class="${colon ? "jk" : "js"}">${str}</span>${colon || ""}`
        : `<span class="${/^[-\d]/.test(m) ? "jn" : "jb"}">${m}</span>`,
    );
  }

  function linksOf(raw) {
    const seen = new Set();
    for (const m of JSON.stringify(raw ?? "").matchAll(/https?:\/\/[^\s"'\\<>)\]]+/g)) {
      seen.add(m[0].replace(/[.,;]+$/, ""));
      if (seen.size >= 12) break;
    }
    return [...seen];
  }

  // A modal that opens without moving focus leaves a keyboard user typing into
  // the page behind it. Focus the first control, keep Tab inside, and give focus
  // back to whatever opened it.
  function trap(node) {
    const opener = document.activeElement;
    node.querySelector("input, textarea, button")?.focus();
    const onKey = (e) => {
      if (e.key !== "Tab") return;
      const f = [...node.querySelectorAll("input, textarea, button")].filter((el) => !el.disabled);
      if (!f.length) return;
      const i = f.indexOf(document.activeElement);
      if (e.shiftKey && i <= 0) {
        e.preventDefault();
        f[f.length - 1].focus();
      } else if (!e.shiftKey && i === f.length - 1) {
        e.preventDefault();
        f[0].focus();
      }
    };
    node.addEventListener("keydown", onKey);
    return {
      destroy() {
        node.removeEventListener("keydown", onKey);
        if (opener instanceof HTMLElement) opener.focus();
      },
    };
  }

  async function answerAsk(text, freeform) {
    if (!asksIn.length) return;
    const id = asksIn[0].id;
    asksIn = asksIn.slice(1);
    freeAnswer = "";
    await fetch("/answer", {
      method: "POST",
      headers: { "content-type": "application/json" },
      body: JSON.stringify({ id, answer: text || "", freeform }),
    });
  }

  function copy(text, id) {
    navigator.clipboard?.writeText(text);
    copiedId = id;
    setTimeout(() => (copiedId = -1), 1200);
  }

  // Read during init, before the persist effect below can overwrite the key with
  // whatever this process booted with — otherwise a reload always "restores" to
  // the boot model and the memory does nothing.
  const bootModel = readJson("model", null);

  // ── per-conversation setup ────────────────────────────────────────────────
  // Mode, effort and the tool picks belong to the conversation you are in, not to
  // the page: opening a past session and coming back must not silently re-arm
  // what you set somewhere else. The model is remembered here too, but it is the
  // runtime's to change and changing it replaces the live session — so history
  // offers the switch instead of taking it (see the bar under the banner).
  const SETUP_PREFIX = "webrain-chat-setup-";
  const setupId = (id) => `${SETUP_PREFIX}${id}`;

  function rememberSetup(id) {
    if (!id) return;
    try {
      localStorage.setItem(
        setupId(id),
        JSON.stringify({
          mode,
          effort,
          tools: toolsSel,
          off: builtinOff,
          provider: activeProvider.id || "",
          model: activeProvider.model || "",
        }),
      );
    } catch {
      /* private mode, or a full quota — the setup simply does not stick */
    }
  }

  function setupOf(id) {
    if (!id) return null;
    try {
      return JSON.parse(localStorage.getItem(setupId(id)) || "null");
    } catch {
      return null;
    }
  }

  function restoreSetup(id) {
    const s = setupOf(id);
    if (!s) return;
    if (s.mode) mode = s.mode;
    if (s.effort) effort = s.effort;
    if (Array.isArray(s.tools)) toolsSel = s.tools;
    if (Array.isArray(s.off)) builtinOff = s.off;
  }

  // What the conversation on screen was held with, and whether that is still what
  // this runtime is running. Both halves matter: a different model is a restart
  // of the live session, so the page asks rather than doing it.
  const viewSetup = $derived(setupOf(viewing));
  const viewModel = $derived(
    viewSetup?.provider && viewSetup?.model ? `${viewSetup.provider} · ${viewSetup.model}` : "",
  );
  const modelDiffers = $derived(
    !!viewModel &&
      (viewSetup.provider !== activeProvider.id || viewSetup.model !== activeProvider.model),
  );

  // Everything the composer lets you set — mode, effort, the preferred tools and
  // the model — is remembered and comes back on the next load. The transcript is
  // already the server's to keep; the runtime's own context is not restorable by
  // anything here, so nothing pretends it is.
  $effect(() => {
    try {
      localStorage.setItem("webrain-chat-mode", mode);
      localStorage.setItem("webrain-chat-effort", effort);
      localStorage.setItem("webrain-chat-tools", JSON.stringify(toolsSel));
      localStorage.setItem("webrain-chat-tools-builtin-off", JSON.stringify(builtinOff));
      localStorage.setItem("webrain-chat-rail-w", JSON.stringify(railW));
      localStorage.setItem("webrain-chat-inst-w", JSON.stringify(instW));
      localStorage.setItem("webrain-chat-compose-h", JSON.stringify(composeH));
      localStorage.setItem("webrain-chat-instructions", instructions);
      localStorage.setItem("webrain-chat-language", language);
      localStorage.setItem("webrain-chat-suggest", JSON.stringify(suggest));
      localStorage.setItem("webrain-chat-rawhtml", JSON.stringify(rawHtml));
      localStorage.setItem("webrain-chat-allow", JSON.stringify(autoTools));
      localStorage.setItem("webrain-chat-settab", setTab);
      localStorage.setItem("webrain-chat-keys", JSON.stringify(keys));
      // The half-written message is the one thing a reload would otherwise eat,
      // and it costs a few hundred bytes: losing a pasted prompt is worse than
      // the store. Attachments are not part of it — the file is on disk already,
      // so the chip would point at a path the next conversation may not have.
      localStorage.setItem("webrain-chat-draft", draft);
      // `url` is a blob handle and dies with the tab; name, size and path are
      // what the chip and the receipt need.
      localStorage.setItem(
        "webrain-chat-attached",
        JSON.stringify(attached.map(({ name, path, bytes }) => ({ name, path, bytes }))),
      );
      if (activeProvider?.id && activeProvider?.model) {
        localStorage.setItem(
          "webrain-chat-model",
          JSON.stringify({ provider: activeProvider.id, model: activeProvider.model }),
        );
      }
    } catch {
      /* private mode or a full quota — the setting simply does not stick */
    }
    // The same values again, keyed by the conversation on screen: that is what
    // makes them per-session instead of per-page.
    rememberSetup(viewing || current);
  });

  // The model is the one setting the runtime does not keep, so restoring it is a
  // real switch — done once, after `/providers` says the row still exists, and
  // only when it differs from what this session booted with.
  let restoredModel = false;
  $effect(() => {
    if (restoredModel || !providers.length) return;
    restoredModel = true;
    const want = bootModel;
    if (!want?.provider || !want?.model) return;
    if (want.provider === activeProvider.id && want.model === activeProvider.model) return;
    if (!providers.some((p) => p.id === want.provider)) return;
    pickModel(want.provider, want.model);
  });

  // Read once on load; a failure leaves the defaults above, which are what the
  // server uses when it cannot read the file.
  // `chat --serve` defaults the fingerprint-noise shim off — it is what stops an
  // SPA mounting — and the server reports the effective switch, so the page can
  // say so instead of letting a site's odd behaviour look like ours.
  let stealthOff = $state(false);

  // True when this chat carries its own saved switches rather than inheriting
  // the defaults. A chat that never saved one answers the defaults, which is
  // what makes a brand-new chat behave like the last one you configured.
  let rtOwn = $state(false);
  // Opt-in on save: the same switches become what every NEW chat starts from.
  let rtDefault = $state(false);

  async function loadSettings() {
    try {
      // Scoped to the open conversation: two chats can hold different switches,
      // and a closed one still answers what it was held with.
      const r = await fetch(`/settings?convo=${encodeURIComponent(current)}`);
      if (!r.ok) return;
      const j = await r.json();
      stealthOff = j.stealth?.noise === false;
      rtOwn = j.own === true;
      rtDefault = false;
      // The page appended the standing hints to what is stored; the field shows
      // the operator's own words only, so they come back out here.
      if (j.settings) rt = { ...rt, ...j.settings, instructions: stripHints(j.settings.instructions) };
    } catch {
      /* defaults stay */
    }
    settingsLoaded = true;
    // Mount is where the stored mode meets the stored hint: a page opened with
    // `html` on has to carry the vocabulary without anyone touching the switch.
    pushHints();
  }

  // The server decides whether a change needs a rebuilt session, and says so —
  // that sentence is the only honest answer to "did this apply?".
  async function saveSettings() {
    try {
      // The standing hints ride along, or saving the Runtime tab would wipe the
      // one thing keeping `html` mode and the suggestion tail in force.
      const body = {
        ...rt,
        instructions: withHints(rt.instructions, rawHtml),
        default: rtDefault,
      };
      // The conversation rides the query, the way every other route names it: one
      // resolution point on the server, so a save can never land on another chat.
      const r = await fetch(`/settings?convo=${encodeURIComponent(current)}`, {
        method: "POST",
        headers: { "content-type": "application/json" },
        body: JSON.stringify(body),
      });
      const j = await r.json();
      if (!j.restart && !j.patched?.error) hintsPushed = body.instructions;
      rtOwn = true;
      rtSaved = j.restart
        ? "saved for this chat — the next turn restarts the session, and its prompt cache starts over"
        : j.patched?.error
          ? `saved, but the live session refused it: ${j.patched.error}`
          : j.default
            ? "saved for this chat, and as the default every new chat starts from"
            : "saved for this chat — patched into the live session, nothing restarted";
    } catch {
      rtSaved = "could not save: the server is not reachable";
    }
  }
  // The policy the runtime itself enforces. Read on open, and never assumed: a
  // page that drew `manual` while the runtime was on `allow-all` would report
  // every unasked approval as a bug.
  async function loadPmode() {
    try {
      const j = await (await fetch("/permission-mode")).json();
      if (j.mode) pmode = j.mode;
    } catch {
      /* the shown value stays whatever the last read said */
    }
  }

  async function setPmode(want) {
    const was = pmode;
    pmode = want;
    try {
      const j = await (
        await fetch("/permission-mode", {
          method: "POST",
          headers: { "content-type": "application/json" },
          body: JSON.stringify({ mode: want }),
        })
      ).json();
      if (j.mode) pmode = j.mode;
      if (j.error) {
        pmode = was;
        push({ kind: "note", text: `permissions: ${j.error}` });
      }
    } catch {
      pmode = was;
      push({ kind: "note", text: "permissions: the server is not reachable" });
    }
  }

  // Re-run one tool call with arguments the page can edit. No model turn and no
  // tokens — the same invocation pipeline with the selector fixed — and the
  // reply lands in a NEW row, because overwriting the model's call would erase
  // the evidence of what it actually asked for.
  async function runTool(item) {
    const raw = editArgs[item.id] ?? item.args ?? "{}";
    let args;
    try {
      args = JSON.parse(raw || "{}");
    } catch (e) {
      push({ kind: "note", text: `re-run ${item.name}: the arguments are not JSON — ${e.message}` });
      return;
    }
    const id = push({
      kind: "tool",
      name: item.name,
      raw: item.raw,
      args: raw,
      status: "run",
      rerun: true,
    });
    try {
      const j = await (
        await fetch("/tool", {
          method: "POST",
          headers: { "content-type": "application/json" },
          body: JSON.stringify({ name: item.raw || item.name, args }),
        })
      ).json();
      const failed = !!j.error;
      items = items.map((it) =>
        it.id === id
          ? {
              ...it,
              status: failed ? "fail" : "ok",
              result: failed ? j.error : JSON.stringify(j.result ?? null, null, 1),
              ms: Date.now() - it.t,
            }
          : it,
      );
    } catch {
      items = items.map((it) =>
        it.id === id ? { ...it, status: "fail", result: "the server is not reachable" } : it,
      );
    }
  }

  // A question answered against the conversation with no tools and no history
  // (`session.ui.ephemeralQuery`). What it does not do is the point: the model
  // cannot act on the result, and the exchange never joins the transcript, so
  // asking about a 200 KB extraction costs one call instead of one more turn.
  async function summarise(item) {
    const body = String(item.result || "").slice(0, 4000);
    push({ kind: "note", text: `summarising ${item.name}…` });
    try {
      const j = await (
        await fetch("/ephemeral", {
          method: "POST",
          headers: { "content-type": "application/json" },
          body: JSON.stringify({
            question: `Summarise this tool result in at most three short bullets:\n\n${body}`,
          }),
        })
      ).json();
      push({ kind: "note", text: j.error ? `summarise: ${j.error}` : j.answer || "(no answer)" });
    } catch {
      push({ kind: "note", text: "summarise: the server is not reachable" });
    }
  }

  // Flip one row of a `/mcp` or `/skills` card. Optimistic, then corrected by
  // whatever the runtime answers — a server that refuses to stop stays visibly
  // on, which is the only honest thing a switch can do.
  async function flip(item, row) {
    const key = `${item.route}:${row.name}`;
    const was = toggles[key] ?? row.on;
    toggles[key] = !was;
    try {
      const j = await (
        await fetch(item.route, {
          method: "POST",
          headers: { "content-type": "application/json" },
          body: JSON.stringify({ [item.key]: row.name, enabled: !was }),
        })
      ).json();
      toggles[key] = j.error ? was : !!j.enabled;
      if (j.error) push({ kind: "note", text: `${row.name}: ${j.error}` });
    } catch {
      toggles[key] = was;
      push({ kind: "note", text: `${row.name}: the server is not reachable` });
    }
  }

  // Settings > Skills / MCP read the same two routes the `/skills` and `/mcp`
  // cards read, into rows `flip` already knows how to act on — one toggle
  // implementation whether the switch is in the transcript or in the panel.
  let manage = $state({ skills: [], mcp: [], prompts: [], resources: [], agents: [], agentCurrent: null });
  // Which of the three registry tabs is still reading. The lists used to appear
  // empty until four routes answered, which reads as "nothing installed".
  let mngBusy = $state(false);
  // The settings lists are the model picker's list, so they get its filter too —
  // the cross-tool skill tree alone can be hundreds of rows.
  let skillFilter = $state("");
  async function loadManage() {
    mngBusy = true;
    try {
      const [s, m, items, ag] = await Promise.all([
        fetch("/skills").then((r) => r.json()),
        fetch("/mcp").then((r) => r.json()),
        fetch("/mcp/items")
          .then((r) => r.json())
          .catch(() => ({})),
        fetch("/agents")
          .then((r) => r.json())
          .catch(() => ({})),
      ]);
      manage = {
        skills: (s.skills || [])
          .filter((x) => typeof x !== "string")
          // `live: false` is the cross-tool tree (`~/.agents/skills`): on disk, in
          // the list, and not loadable by this session — so it gets no switch.
          .map((x) => ({ name: x.name, on: x.enabled, note: x.source, live: x.live !== false })),
        mcp: (m.servers || []).map((x) => ({
          name: typeof x === "string" ? x : x.name,
          on: typeof x !== "string" && x.status === "connected",
          note: typeof x === "string" ? "" : x.status,
        })),
        // A server's own prompts and resources, which only ever reached the model.
        // The server and the uri travel with the row: without them the list could
        // name a prompt and nothing could ask for it.
        prompts: (items.prompts || []).map((p) => ({
          name: p.name,
          note: p.description || "",
          server: p.server || "",
          args: (p.arguments || []).map((a) => a.name).filter(Boolean).join(", "),
        })),
        resources: (items.resources || []).map((r) => ({
          name: r.name || r.uri,
          note: r.uri || "",
          server: r.server || "",
          uri: r.uri || "",
        })),
        // Agent definitions, which `read_agent`/`list_agents` give the model and
        // nothing gave a person — `/env` only ever said "no custom agents loaded".
        agents: ag.agents || [],
        // Which one the session runs now. `session.agent.select` moves this on a
        // live session, so the list is a picker and not just an inventory.
        agentCurrent: ag.current && ag.current.id ? ag.current : null,
      };
      if (ag.current && ag.current.error) toast(`agents: ${ag.current.error}`, "err");
    } catch {
      /* a panel with no rows beats one that lies about what is installed */
    } finally {
      mngBusy = false;
    }
  }

  // A prompt is text and a resource is a document, so both land where a person
  // can act on them — the composer. One handler, because the two differ only in
  // which route answers; an error (a prompt that needs arguments names them) is
  // shown rather than swallowed.
  async function useMcpItem(route, row) {
    const body = route === "/mcp/prompt" ? { server: row.server, name: row.name } : { server: row.server, uri: row.uri };
    try {
      const r = await fetch(route, {
        method: "POST",
        headers: { "content-type": "application/json" },
        body: JSON.stringify(body),
      });
      const j = await r.json();
      if (j.error) return toast(`${route}: ${j.error}`, "err");
      if (!j.text) return toast(`${route}: nothing to insert`, "err");
      draft = draft.trim() ? `${j.text}\n\n${draft}` : j.text;
      toast(`${row.name} → composer`);
    } catch {
      toast(`${route}: the server is not reachable`, "err");
    }
  }

  // Choose the agent the next turns run as, or go back to the built-in one.
  async function useAgent(name) {
    try {
      const r = await fetch("/agents/select", {
        method: "POST",
        headers: { "content-type": "application/json" },
        body: JSON.stringify({ name }),
      });
      const j = await r.json();
      if (j.error) return toast(`/agents/select: ${j.error}`, "err");
      await loadManage();
      toast(name ? `agent: ${name}` : "agent: default");
    } catch {
      toast("/agents/select: the server is not reachable", "err");
    }
  }

  // Removing a server from the runtime's user config. `attached` says whether the
  // live session still holds it, which is the difference between "gone" and
  // "gone at the next start" — and the note never claims the stronger one.
  async function removeMcp(name) {
    try {
      const r = await fetch("/mcp/remove", {
        method: "POST",
        headers: { "content-type": "application/json" },
        body: JSON.stringify({ name }),
      });
      const j = await r.json();
      if (j.error) return toast(`/mcp/remove: ${j.error}`, "err");
      await loadManage();
      toast(
        j.attached
          ? `${name} removed from the user config — this session still has it until it restarts`
          : `${name} removed`,
      );
    } catch {
      toast("/mcp/remove: the server is not reachable", "err");
    }
  }

  // A definition this page can write. The runtime gives the model `write_agent`
  // and gave a person nothing, so the tab could only ever say "none". Same for a
  // skill: the directory was readable and never writable from the page.
  let agentNew = $state({ name: "", description: "", instructions: "" });
  let skillNew = $state({ name: "", description: "", instructions: "" });
  let mcpNew = $state({
    name: "",
    config: '{\n  "command": "npx",\n  "args": ["-y", "@modelcontextprotocol/server-filesystem", "."]\n}',
  });
  async function createAgent() {
    await createIn("/agents/new", agentNew, (t) => (agentNew = t));
  }
  async function createSkill() {
    await createIn("/skills/new", skillNew, (t) => (skillNew = t));
  }
  // Different promise from the other two: saving the config and having the tools
  // in *this* session are two things, so the note repeats whichever came back.
  // The server starts it in the live session (`startServer`), which is why the
  // first sentence is usually true — and it is still read from `attached`.
  async function createMcp() {
    try {
      const r = await fetch("/mcp/new", {
        method: "POST",
        headers: { "content-type": "application/json" },
        body: JSON.stringify(mcpNew),
      });
      const j = await r.json();
      if (j.error) return toast(`/mcp/new: ${j.error}`, "err");
      mcpNew = { ...mcpNew, name: "" };
      await loadManage();
      if (j.attached) {
        toast(`${j.added} saved and running — its tools are available now`);
      } else {
        toast(
          `${j.added} saved${j.attach_error ? `, but it did not start: ${j.attach_error}` : ""} — it arrives on the next start`,
          "err",
        );
      }
    } catch {
      toast("/mcp/new: the server is not reachable", "err");
    }
  }
  async function createIn(route, form, clear) {
    try {
      const r = await fetch(route, {
        method: "POST",
        headers: { "content-type": "application/json" },
        body: JSON.stringify(form),
      });
      const j = await r.json();
      if (j.error) return toast(`${route}: ${j.error}`, "err");
      clear({ name: "", description: "", instructions: "" });
      await loadManage();
      // A skill is on disk and in the menus immediately; the runtime loads it when
      // it lists the directory again, which is a session start.
      toast(`${j.name} written — /catalog has it now, the runtime loads it at session start`);
    } catch {
      toast(`${route}: the server is not reachable`, "err");
    }
  }

  // A line from a conversation that is not on screen. The transcript cannot show
  // it — the rows belong to another thread — so it lands here and goes away.
  let toasts = $state([]);
  let toastSeq = 0;
  function toast(text, kind = "note") {
    const id = ++toastSeq;
    toasts = [...toasts.slice(-3), { id, text, kind }];
    setTimeout(() => (toasts = toasts.filter((t) => t.id !== id)), 6000);
  }

  /// Which frames from another conversation are worth a snackbar. Deltas, tool
  /// rows and thinking chunks are not: they would turn the corner into a ticker.
  function notify(f) {
    const d = f.data || {};
    const bad = /error|fail/.test(f.type);
    const text =
      f.type === "webrain.job"
        ? `job #${d.id} ${d.command} — ${d.exit == null ? "ended" : `exit ${d.exit}`}`
        : f.type === "permission.requested" || f.type === "webrain.permission"
          ? `${d.tool || d.name || "a tool"} is waiting for approval in that chat`
          : bad
            ? `error in that chat: ${d.message || f.type}`
            : f.type === "assistant.idle" || f.type === "session.idle"
              ? "that chat finished its turn"
              : "";
    if (text) toast(text, bad ? "err" : "note");
  }

  // The runtime signals that its todo table was written and leaves the rows to a
  // separate read. Announcing only a *changed* list is what keeps a chatty agent
  // from printing the same three lines after every step; the `/todos` command
  // forces a print even when nothing moved.
  let todosSeen = "";
  async function syncTodos(force = false, quiet = false) {
    try {
      const j = await (await fetch("/todos")).json();
      const rows = j.rows || [];
      // The rail above the field reads this, so it is set before the
      // unchanged-list early return: a run whose rows did not change still has to
      // keep showing the ones it has.
      todos = rows;
      const line = rows.map((t) => `${t.status || "?"} · ${t.title || t.id || "?"}`).join("\n");
      // Restoring the rail after a reload must not print the list as a transcript
      // row: the rail already says it, and the turn that wrote it is long gone.
      if (quiet) return void (todosSeen = line);
      if (!force && line === todosSeen) return;
      todosSeen = line;
      push({
        kind: "note",
        text: rows.length
          ? line
          : j.error
            ? `todos: ${j.error}`
            : "todos: none — the agent has not written any",
      });
    } catch {
      if (force) push({ kind: "note", text: "todos: the server is not reachable" });
    }
  }

  // One stream per conversation. `/events?convo=` is narrowed on the server, so a
  // turn running in another chat cannot paint its rows, its cost or its "working"
  // into the one on screen. This page used to filter a single server-wide stream
  // itself, and every frame it did not recognise — a usage block, an error,
  // another chat's idle — landed in whichever chat happened to be open.
  let stream = null;
  let streamFor = "";
  function attachEvents() {
    const id = current;
    if (!id || streamFor === id) return;
    stream?.close();
    streamFor = id;
    const es = (stream = new EventSource(`/events?convo=${encodeURIComponent(id)}`));
    es.onmessage = (e) => {
      try {
        const f = JSON.parse(e.data);
        // A frame from another conversation can now only be a race with a switch.
        // It still has to release the composer when it is the turn this page was
        // showing as running, or the chat you switched away from leaves "working"
        // on screen with nothing behind it.
        const ends =
          f.type === "assistant.idle" || f.type === "session.idle" || f.type === "session.shutdown";
        if (f.convo && current && f.convo !== current) {
          if (ends && f.convo === busyConvo) {
            busy = false;
            busyConvo = "";
            state = "ready";
          }
          return;
        }
        if (ends) runningIn = "";
        handle(f);
      } catch {
        /* a frame we cannot parse is dropped, not fatal */
      }
    };
    // EventSource reconnects on its own, so a dropped stream is news, not a
    // death sentence — the badge has to clear when it comes back or the page
    // reads "error" forever after one blip.
    es.onopen = () => {
      if (state === "error") state = busy ? "running" : "ready";
      // A reconnect may have skipped the end of the turn: re-ask the server
      // instead of trusting a flag the lost frame would have lowered.
      reconcile();
    };
    es.onerror = () => {
      if (!busy) state = "error";
    };
  }
  // The address bar, a rail pick and "new chat" all move `current`, so the stream
  // follows it. No switch path can leave this tab listening to the chat it left.
  $effect(() => attachEvents());

  // Boot, once. The body reaches `pushHints` through `loadSettings`, which reads
  // the instructions, the html switch and the value it last pushed — and the POST
  // that follows then writes that last one, so a tracked block ran the whole boot
  // twice. Measured on an empty chat: 23 requests, two `/sessions`, two `/catalog`,
  // three `/settings`. Nothing here has to re-run, so it is untracked.
  $effect(() => untrack(() => {
    loadSettings();
    loadPmode();
    loadPending();
    // The rail and the plan chip are server state too, and a reload in the middle
    // of a run would otherwise show neither until the next event.
    loadQueue();
    syncTodos(false, true);
    // The address bar is the conversation: a reload on `/<id>` opens that thread
    // instead of the live one, and a link can be shared. Wait for the ids: before
    // `current` is known, every id looks like "not the live one" and the page
    // would open the running conversation read-only.
    loadSessions().then(() => {
      const want = pathConvo();
      if (want && want !== current) openConvo(want);
      // No id, or the id of the live conversation: this tab *is* it, so it shows
      // what that conversation already holds.
      else seedLive();
    });
    loadCatalog();
    loadProviders();
    // Saved approvals are the server's, so they are read on boot: a grant made in
    // another tab (or a previous run) must silence the prompt here too.
    loadApprovals();
    attachEvents();
    // While a turn is live, ask the server once in a while whether it still is:
    // a dropped end-of-turn frame would otherwise leave the spinner up until the
    // page is reloaded.
    const watchdog = setInterval(syncBusy, 4000);
    const keys = (e) => {
      if ((e.key === "k" || e.key === "K") && (e.metaKey || e.ctrlKey)) {
        e.preventDefault();
        return openSearch();
      }
      // The modal owns the keyboard while it is open. Handling arrows and Enter
      // here, not only on the field, is what keeps it usable mid-turn: a
      // streaming render can hand focus back to the composer, and the keys must
      // still walk the list.
      if (findOpen) {
        if (e.key === "ArrowDown" || e.key === "ArrowUp") {
          e.preventDefault();
          return moveSel(e.key === "ArrowDown" ? 1 : -1);
        }
        if (e.key === "Enter" && !e.shiftKey) {
          e.preventDefault();
          return pickHit(hits[sel] ?? hits[0]);
        }
      }
      if (e.key === "Escape") {
        if (findOpen) {
          findOpen = false;
          q = "";
          hits = [];
          sel = 0;
          return;
        }
        if (modelOpen) return (modelOpen = false);
        if (effortOpen) return (effortOpen = false);
        if (settingsOpen) return (settingsOpen = false);
        if (palette) return (palette = null);
      }
      if (e.key === "/" && document.activeElement?.tagName !== "TEXTAREA") {
        e.preventDefault();
        document.querySelector("textarea")?.focus();
      }
    };
    window.addEventListener("keydown", keys);
    document.addEventListener("click", onLogClick);
    document.addEventListener("click", ripple);
    return () => {
      clearInterval(watchdog);
      es.close();
      window.removeEventListener("keydown", keys);
      document.removeEventListener("click", onLogClick);
      document.removeEventListener("click", ripple);
      if (raf) cancelAnimationFrame(raf);
    };
  }));

  // A live chip asks for its own summary as it appears — a row that just ran is
  // open, and its sources are the evidence. A row from disk waits for its
  // `details` to be opened (`ontoggle`): a saved scrape carries up to 212
  // source links, and fetching them to paint collapsed rows is a burst of
  // server-side requests nobody asked for.
  $effect(() => {
    for (const it of shown)
      if (it.id > fromDisk && it.links?.length) primePreviews(it.links);
  });

  // What the page drew, on disk. `messages` has only the words; a tool call's
  // arguments and result are the half that makes a reopened conversation worth
  // anything, so the rows go whole. Debounced because they change per streamed
  // token, and capped because the window only ever paints 120 of them.
  $effect(() => {
    const rows = items;
    const convo = current;
    // `rowsFor` is the guard that matters: a whole-array replace is only honest
    // from a tab whose `items` are this conversation's. Without it, adopting a
    // thread another tab claimed wrote the previous thread's rows over it.
    if (past || !convo || !rows.length || rowsFor !== convo) return;
    const t = setTimeout(() => {
      fetch("/transcript", {
        method: "POST",
        headers: { "content-type": "application/json" },
        // The conversation is named, not inferred: two tabs share one server.
        body: JSON.stringify({ convo, rows: rows.slice(-400) }),
      }).catch(() => {});
      // The rows on disk just changed, so a memoised read is now a stale answer.
      cache.delete(convo);
    }, 1200);
    return () => clearTimeout(t);
  });

  const starters = [
    ["scrape a listing", "scrape every product title and price from "],
    ["compare pages", "open these two pages and tell me what changed: "],
    ["research a question", "what changed in the latest Rust release? cite the sources"],
  ];

  // ── derived evidence ───────────────────────────────────────────────────────
  // Nothing below invents content. Sources are the urls tools actually returned;
  // next steps are derived from what this turn actually did. A chip the page
  // could not point at evidence for would be a lie with a hover state.

  const sources = $derived.by(() => {
    const seen = new Map();
    for (const it of shown) {
      if (it.kind !== "tool" || !it.links) continue;
      for (const u of it.links) {
        // `https://x/a`, `https://x/a/` and a `#fragment` are one source. The key
        // is normalised; the link keeps the url the tool actually returned.
        const key = u.replace(/#.*$/, "").replace(/\/+$/, "").toLowerCase();
        if (!seen.has(key)) seen.set(key, { url: u, tool: it.name });
      }
    }
    return [...seen.values()];
  });

  const toolCount = $derived(shown.filter((i) => i.kind === "tool").length);
  // A saved conversation carries no tool rows to count, and a reloaded one has
  // lost them, so the ledger's running totals are the floor in both cases.
  const toolsShown = $derived(Math.max(toolCount, ledger[0]?.tools ?? 0));
  const sourcesShown = $derived(Math.max(sources.length, ledger[0]?.sources ?? 0));

  // Follow-ups the turn itself justifies — the chip is a prompt you could have
  // typed, and every one of them names something that is in the transcript: a
  // tool that failed, a host that answered, an answer that carries code or
  // length. Nothing here knows a tool, a site or a language by name, which is
  // what makes the same rules work for a scrape, a refactor and a plain
  // question. Evidence first, then the generic follow-ups, so a turn with no
  // tools still ends with something to press.
  function suggestNext({ shown, sources, busy, past }) {
    if (!Array.isArray(shown) || !shown.length || busy || past) return [];
    const asked = [...shown].reverse().find((i) => i.kind === "user");
    const answer = [...shown].reverse().find((i) => i.kind === "assistant");
    const tools = shown.filter((i) => i.kind === "tool");
    const text = String(answer?.text || "");
    const hostOf = (u) => {
      try {
        return new URL(u).hostname.replace(/^www\./, "");
      } catch {
        return String(u);
      }
    };
    const out = [];
    const add = (s) => {
      if (s && !out.includes(s) && s.trim() !== String(asked?.text || "").trim()) out.push(s);
    };

    const failed = tools.find((t) => t.status === "fail");
    if (failed) add(`why did ${failed.name} fail?`);
    if (sources?.length >= 2) add("compare the top 3 sources");
    else if (sources?.length) add(`extract the tables from ${hostOf(sources[0].url)}`);
    if (tools.some((t) => /screenshot|capture|pixel|pdf|render/i.test(t.name)))
      add("what does the capture actually show?");
    if (tools.some((t) => /write|edit|patch|apply|replace/i.test(t.name)))
      add("show me the diff you made");

    // The generic half: true of any finished answer, so they are the floor
    // rather than a guess.
    if (/```|<(pre|code)\b/.test(text)) add("explain that code line by line");
    if (text.length > 600) add("summarise that in three bullets");
    add("give me a concrete example");
    add("what did you leave out?");
    add("go deeper on the first point");

    return out.slice(0, 3);
  }

  // The model's own three when it produced them (it knows what it left out); the
  // derived floor otherwise — an older transcript, or a model that ignored the
  // tail. Nothing is offered while the turn is still running or while reading
  // history.
  const nextSteps = $derived.by(() => {
    if (busy || past) return [];
    const answered = [...shown].reverse().find((i) => i.kind === "assistant");
    return answered?.suggest?.length
      ? answered.suggest.slice(0, 3)
      : suggestNext({ shown, sources, busy, past });
  });

  // What the whole conversation has cost so far, from the same ledger the panel
  // lists turn by turn. Tokens are sums; steps and sources are **not** — each
  // ledger row stores the running count at that turn (that is what lets a saved
  // conversation keep a total without storing every row), so summing them counts
  // the first turn once per turn after it. Money is a sum, and is reported as
  // partial (`+`) the moment one row has no price.
  function sessionTotals(rows) {
    const t = { turns: 0, input: 0, output: 0, tools: 0, sources: 0, usd: 0, partial: false };
    for (const r of Array.isArray(rows) ? rows : []) {
      t.turns += 1;
      t.input += Number(r?.input) || 0;
      t.output += Number(r?.output) || 0;
      t.tools = Math.max(t.tools, Number(r?.tools) || 0);
      t.sources = Math.max(t.sources, Number(r?.sources) || 0);
      // `usd` is the number; rows written before it existed carry only the
      // formatted `"$0.00019"`, which is ours and parses back exactly enough.
      const usd = Number.isFinite(r?.usd)
        ? r.usd
        : /^\$[\d.]+$/.test(String(r?.cost ?? ""))
          ? Number(String(r.cost).slice(1))
          : null;
      if (usd != null) t.usd += usd;
      else t.partial = true;
    }
    return t;
  }

  const totals = $derived(sessionTotals(ledger));

  function host(u) {
    try {
      return new URL(u).hostname.replace(/^www\./, "");
    } catch {
      return u;
    }
  }

  // A duration a reader can use at any scale. A three-minute crawl should not
  // read "180.0s", and a tab left open for two days should not read "172800.0s".
  // Months and years are 30 and 365 days, said once so nobody has to guess.
  function ms(n) {
    const t = Math.max(0, Math.round(Number(n) || 0));
    if (t < 1000) return `${t}ms`;
    const s = t / 1000;
    if (s < 60) return `${s.toFixed(1)}s`;
    const m = Math.floor(s / 60);
    if (m < 60) return `${m}m ${String(Math.floor(s % 60)).padStart(2, "0")}s`;
    const h = Math.floor(m / 60);
    if (h < 24) return `${h}h ${String(m % 60).padStart(2, "0")}m`;
    const d = Math.floor(h / 24);
    if (d < 30) return `${d}d ${h % 24}h`;
    const mo = Math.floor(d / 30);
    if (mo < 12) return `${mo}mo ${d % 30}d`;
    return `${Math.floor(mo / 12)}y ${mo % 12}mo`;
  }

  function kb(n) {
    return n < 1024 ? `${n}B` : `${Math.max(1, Math.round(n / 1024))}KB`;
  }

  // What kind of thing is riding along: a `.pdf` and a `.md` reach the agent with
  // very different consequences, and one coloured edge is the cheap way to say
  // which before the prompt is sent.
  function kindOf(name) {
    const ext = (String(name).split(".").pop() || "").toLowerCase();
    if (/^(png|jpe?g|gif|webp|bmp|svg|ico|avif)$/.test(ext)) return "k-img";
    if (/^(webm|wav|mp3|ogg|m4a|mp4|flac)$/.test(ext)) return "k-aud";
    if (/^(csv|tsv|json|jsonl|xml|yml|yaml|toml|ini)$/.test(ext)) return "k-data";
    if (/^(rs|js|ts|jsx|tsx|py|css|scss|html|sh|ps1|sql|go|java|c|h|cpp)$/.test(ext)) return "k-code";
    return "k-doc";
  }

  // ── generative UI ──────────────────────────────────────────────────────────
  // A tool result is data, so the page picks a view by *shape*: rows become a
  // table, a flat object becomes a grid, links become chips, and anything else
  // stays preformatted — which is always correct. No tool is named here, so an
  // unfamiliar payload degrades instead of breaking.
  function shape(raw) {
    if (!raw) return { kind: "text" };
    let v;
    try {
      v = JSON.parse(raw);
    } catch {
      return { kind: "text" };
    }
    const rows = Array.isArray(v)
      ? v
      : Array.isArray(v?.rows)
        ? v.rows
        : Array.isArray(v?.items)
          ? v.items
          : Array.isArray(v?.results)
            ? v.results
            : null;
    if (rows?.length && rows.every((r) => r && typeof r === "object" && !Array.isArray(r))) {
      const cols = [...new Set(rows.flatMap((r) => Object.keys(r)))].slice(0, 6);
      if (cols.length && cols.length <= 6) return { kind: "table", cols, rows: rows.slice(0, 50) };
    }
    if (v && typeof v === "object" && !Array.isArray(v)) {
      const kv = Object.entries(v).filter(
        ([, x]) => x == null || ["string", "number", "boolean"].includes(typeof x),
      );
      if (kv.length >= 2 && kv.length <= 12) return { kind: "kv", kv };
    }
    return { kind: "text" };
  }

  function cell(v) {
    return v == null ? "—" : typeof v === "object" ? JSON.stringify(v) : String(v);
  }

  // ── branching ──────────────────────────────────────────────────────────────
  // A fork copies the thread up to this message into a new conversation. The
  // runtime keeps one linear context, so this is a clean place to carry on from,
  // not a rewind of what the model remembers — and the tooltip says exactly that.
  async function fork(item) {
    // Counted in the server's terms, not the page's: the stored rows include
    // tool cards, and the server forks the `messages` table, so the split has to
    // be the number of words before this row.
    const upto = shown
      .slice(0, shown.findIndex((x) => x === item) + 1)
      .filter((x) => x.kind === "user" || x.kind === "assistant").length;
    if (upto < 1) return;
    try {
      const r = await fetch("/fork", {
        method: "POST",
        headers: { "content-type": "application/json" },
        body: JSON.stringify({ convo: current, upto }),
      });
      if (!r.ok) throw new Error(`fork failed (${r.status})`);
      const j = await r.json();
      await loadSessions();
      await openConvo(j.convo);
    } catch (e) {
      push({ kind: "err", text: e.message });
    }
  }

  function clearAttachments() {
    // The blob URLs are the tab's only owner of those bytes: dropping the list
    // without revoking would keep every preview alive until the tab closed.
    for (const a of attached) if (a.url) URL.revokeObjectURL(a.url);
    attached = [];
  }

  function removeAttachment(a) {
    if (a.url) URL.revokeObjectURL(a.url);
    attached = attached.filter((x) => x.path !== a.path);
  }

  // The `[attached: …]` line is what reached the model, so it is also the record:
  // replaying a conversation can put the pictures back without storing a second
  // copy of the transcript in the browser. The last two path segments are the
  // conversation and the stored file — the same two `/attach/` asks for.
  //
  // Not anchored to a line: a receipt typed on the end of a sentence (focus, then
  // keep writing) is still a receipt, and it was invisible to the anchored form.
  // `.` stops at a newline, so a match can never swallow the prose around it.
  const ATTACHED_LINE = /\[attached: (?<name>.+?) · (?<kb>\d+) KB → (?<path>.+?)\]/g;

  function filesOf(body) {
    const out = [];
    for (const m of String(body || "").matchAll(ATTACHED_LINE)) {
      const seg = m.groups.path.split(/[\\/]/).slice(-2).map(encodeURIComponent);
      if (seg.length !== 2) continue;
      out.push({
        name: m.groups.name,
        bytes: Number(m.groups.kb) * 1024,
        src: `/attach/${seg[0]}/${seg[1]}`,
      });
    }
    return out;
  }

  // The attachment receipt is redundant once the pictures are on screen.
  const withoutLines = (t) =>
    String(t || "")
      .replace(ATTACHED_LINE, " ")
      .replace(/[ \t]{2,}/g, " ")
      .replace(/\n{3,}/g, "\n\n")
      .trim();

  // ── approval ───────────────────────────────────────────────────────────────
  // "Always allow" is answered by the page, not the runtime: the same request
  // arriving again is allowed without asking. It is keyed on the server and the
  // TOOL, not on the `kind` the runtime names — a kind like `tool` would grant
  // every tool there is, which is not what the button said.
  //
  // The list lives on the SERVER (`/approvals`), not in this browser: the grant
  // is about this session's tools, so a second tab must not be asked again and a
  // reload must not forget. This copy is only what the panel draws.
  let autoTools = $state(readJson("allow", []));
  // The runtime's own allow-all posture (`--yes`, an auto-approval policy or a
  // runtime escalation) — a different thing from the list above.
  let allowAll = $state(null);

  async function loadApprovals() {
    try {
      const j = await (await fetch("/approvals")).json();
      if (Array.isArray(j.approved)) {
        autoTools = j.approved;
      }
      allowAll = j.allowAll || null;
    } catch {
      /* the panel keeps the last list it had rather than emptying itself */
    }
  }

  async function resetApprovals() {
    try {
      const j = await (
        await fetch("/approvals", {
          method: "POST",
          headers: { "content-type": "application/json" },
          body: JSON.stringify({ reset: true }),
        })
      ).json();
      if (j.reset) toast("session approvals reset");
      else toast(`/approvals: ${j.error || "reset failed"}`, "err");
      await loadApprovals();
    } catch {
      toast("/approvals: the server is not reachable", "err");
    }
  }

  function allowTool(key) {
    if (key && !autoTools.includes(key)) {
      autoTools = [...autoTools, key];
      void saveApproval(key, true);
    }
  }

  // The same list, as a policy the reader can see and undo.
  function toggleAllow(key) {
    const on = !autoTools.includes(key);
    autoTools = on ? [...autoTools, key] : autoTools.filter((k) => k !== key);
    void saveApproval(key, on);
  }

  async function saveApproval(key, on) {
    try {
      const r = await fetch("/approvals", {
        method: "POST",
        headers: { "content-type": "application/json" },
        body: JSON.stringify({ key, on }),
      });
      const j = await r.json();
      if (j.error || j.saved === false) {
        toast(`/approvals: ${j.error || "could not save the approval"}`, "err");
      } else if (Array.isArray(j.approved)) {
        autoTools = j.approved;
      }
    } catch {
      toast("/approvals: the server is not reachable", "err");
    }
  }

  const toolKey = (a) => `${a.server || "mcp"}:${a.tool || a.kind || "tool"}`;

  // A link's own summary — title, description, preview image — fetched once per
  // url by the server, because a page cannot read another origin's HTML. A link
  // that fails keeps its url and nothing else: a made-up card would be worse
  // than a plain chip.
  let previews = $state({});
  const previewBusy = new Set();

  async function primePreviews(links) {
    for (const u of links) {
      if (previews[u] || previewBusy.has(u)) continue;
      previewBusy.add(u);
      try {
        const j = await (
          await fetch("/preview", {
            method: "POST",
            headers: { "content-type": "application/json" },
            body: JSON.stringify({ url: u }),
          })
        ).json();
        previews[u] = j.error ? { url: u } : j;
      } catch {
        previews[u] = { url: u };
      } finally {
        previewBusy.delete(u);
      }
    }
  }
</script>

<header class="topbar">
  <button
    class="icon"
    onclick={() => {
      panelOpen = !panelOpen;
      // Two overlays, one screen: opening this one puts the other away.
      if (panelOpen) instOpen = false;
    }}
    aria-expanded={panelOpen}
    aria-label="toggle sessions"
    title="sessions"
  >
    <span class="gi" aria-hidden="true">{@html panelOpen ? ICON.back : ICON.forward}</span>
  </button>
  <span class="wordmark">webrain<i>chat</i></span>
  <span class="state {state}" role="status">{state === "running" ? "running" : state}</span>
  <span class="grow"></span>
  <!-- Below 1100px the instruments rail is gone from the layout; this is its
       door there, and hidden above the breakpoint where the rail is the door. -->
  <button
    class="icon instbtn"
    onclick={() => {
      instOpen = !instOpen;
      // The mirror of the sessions door: one drawer at a time.
      if (instOpen) panelOpen = false;
    }}
    aria-expanded={instOpen}
    aria-label="toggle session instruments"
    title="session instruments"
  >
    <span class="gi" aria-hidden="true">{@html ICON.pulse}</span>
  </button>
  {#if measured}
    <span class="meter-inline" title="tokens in / out">
      <b>{stats.tok}</b><u>tok</u>
    </span>
    <span class="meter-inline" title="output tokens per second">
      <b>{stats.speed}</b><u>tok/s</u>
    </span>
    <span class="meter-inline" title="input served from the provider's prompt cache">
      <b>{stats.hit}</b><u>cached</u>
    </span>
  {/if}
  {#if agents.length}
    <div class="themepick" bind:this={agentsEl}>
      <!-- `.icon` is a fixed 2rem grid, so the count goes in the label rather
           than next to the glyph. The chip existing is the signal. -->
      <button
        class="icon"
        onclick={() => (agentsOpen = !agentsOpen)}
        aria-haspopup="dialog"
        aria-expanded={agentsOpen}
        aria-label={`${agents.length} agents running`}
        title={`${agents.length} agents running`}
      >
        <span class="gi" aria-hidden="true">{@html MODE_ICON.agent}</span>
      </button>
      {#if agentsOpen}
        <div class="thememenu planmenu" role="dialog" aria-label="agents running">
          {#each agents as a (a.name)}
            <div>
              <b>{a.name}</b>
              {#if a.type || a.mode || a.model || a.turns}
                <small>{[a.type, a.mode, a.model, a.turns].filter(Boolean).join(" · ")}</small>
              {/if}
              {#if a.what}<div>{a.what}</div>{/if}
            </div>
          {/each}
        </div>
      {/if}
    </div>
  {/if}
  {#if plan}
    <div class="themepick" bind:this={planEl}>
      <button
        class="icon"
        onclick={() => (planOpen = !planOpen)}
        aria-haspopup="dialog"
        aria-expanded={planOpen}
        aria-label="plan on file"
        title="plan on file"
      >
        <span class="gi" aria-hidden="true">{@html MODE_ICON.plan}</span>
      </button>
      {#if planOpen}
        <div class="thememenu planmenu" role="dialog" aria-label="plan on file">{plan}</div>
      {/if}
    </div>
  {/if}
  <div class="themepick" bind:this={themeEl}>
    <button
      class="icon"
      onclick={() => (themeOpen = !themeOpen)}
      aria-haspopup="menu"
      aria-expanded={themeOpen}
      aria-label="colour theme"
      title="colour theme"
    >
      <span class="gi" aria-hidden="true">{@html ICON.palette}</span>
    </button>
    {#if themeOpen}
      <div class="thememenu" role="menu" aria-label="colour theme">
        {#each THEMES as t (t.id)}
          <button
            role="menuitemradio"
            aria-checked={theme === t.id}
            class:on={theme === t.id}
            onclick={() => {
              theme = t.id;
              themeOpen = false;
            }}
          >
            <span class="swatch sw-{t.id}" aria-hidden="true"><i></i><i></i><i></i></span>
            <b>{t.label}</b>
            <small>{t.hint}</small>
          </button>
        {/each}
      </div>
    {/if}
  </div>
  <!-- One bar for "work is happening": it sits on the topbar's own border, so
       nothing below it moves when a turn starts or ends. It also covers the wait
       for a thread that has to be fetched, which has no other sign of its own. -->
  {#if state === "running" || opening}
    <div class="loadbar" aria-hidden="true"><i></i></div>
  {/if}
</header>

<div class="deck" class:open={panelOpen} class:instopen={instOpen}>
  <!-- `click` is delegated from a document listener (see the effect): the
       markdown renderer's code-copy buttons are real buttons. -->
  <main
    bind:this={logEl}
    onscroll={() => {
      if (!logEl) return;
      pinned = logEl.scrollHeight - logEl.scrollTop - logEl.clientHeight < 48;
    }}
  >
    {#if mcpDown.length}
      <!-- A tool server that is not connected makes every later claim suspect:
           the model has no scraper, not a plan. Say which one, and offer the
           restart that `POST /mcp` already knows how to do. -->
      <div class="banner bad">
        {#each mcpDown as s (s.name)}
          <span>
            tool server <b>{s.name}</b> · {s.status}{#if s.error} — {s.error}{:else if s.tools === 0} · no tools{/if}
          </span>
          <button onclick={() => reconnectMcp(s.name)}>reconnect</button>
        {/each}
      </div>
    {/if}

    {#if stealthOff}
      <!-- The other banner that has to be visible before the first turn: the
           browser presents its own fingerprint, so a site that blocks here but
           works in a hand-opened tab is this switch, not a webrain bug. The way
           back is one variable and a restart, so it is said in the same line. -->
      <div class="banner">
        <span>
          stealth fingerprint noise <b>off</b> — pages mount reliably here, but a site
          that fingerprints the browser sees its real values. Set
          <code>WEBRAIN_STEALTH_NOISE=1</code> and restart this server to restore the shim.
        </span>
      </div>
    {/if}

    {#if past}
      <div class="banner">
        reading history
        <button onclick={backToLive}>back to live</button>
        <!-- A conversation remembers the model it ran on. Switching to it is a
             restart of the live session, so it is offered here and never taken
             on your behalf while you are only reading. -->
        {#if viewModel}
          <span class="dim">· ran on {viewModel}</span>
          {#if modelDiffers}
            <button
              onclick={() => pickModel(viewSetup.provider, viewSetup.model)}
              title="make this the live model — a different endpoint starts a new session"
            >
              use it
            </button>
          {/if}
        {/if}
      </div>
    {/if}

    {#if shown.length === 0 && !streamText}
      <div class="empty">
        <p class="eyebrow">a scraper you talk to</p>
        <h1>Ask for evidence,<br />not a summary.</h1>
        <p class="lede">
          This agent has the binary's own tools — browse, extract, screenshot, PDF, batch.
          Every claim it makes arrives with the tool result that backs it.
        </p>
        <div class="starters">
          {#each starters as [title, prompt] (title)}
            <button class="starter" onclick={() => (draft = prompt)}>
              <b>{title}</b><span>{prompt}</span>
            </button>
          {/each}
        </div>
      </div>
    {/if}

    {#if hiddenCount}
      <button class="loadearlier" onclick={() => (tail += 200)}>
        show {Math.min(hiddenCount, 200)} earlier row{hiddenCount === 1 ? "" : "s"}
      </button>
    {/if}

    {#each shown as item (item.id)}
      {#if item.kind === "tool"}
        {@const shape_ = shape(item.result)}
        <details
          class="tool {item.status}"
          open={item.status === "run"}
          ontoggle={(e) => e.currentTarget.open && item.links?.length && primePreviews(item.links)}
        >
          <summary>
            <span class="gi ev" aria-hidden="true">{@html toolIcon(item.name)}</span>
            <b>{stepTitle(item)}</b>
            <span class="tname">{item.name}</span>
            {#if item.ms != null}<span class="dur">{ms(item.ms)}</span>{/if}
            {#if item.status === "fail"}<span class="pill bad">failed</span>
            {:else if item.status === "ok" && item.ms != null && item.ms < 400}
              <span class="pill ok">fast</span>
            {/if}
            {#if item.note}<span class="bad" title={item.note}>{item.note}</span>{/if}
          </summary>
          <!-- Input and result are the two halves of a report, so they are
               labelled and each carries its own copy: what the model asked for
               is evidence too, and it is the half people forget to quote. -->
          {#if item.args}
            <div class="io inp">
              <span class="lbl">input</span>
              <button class="linky" onclick={() => copy(item.args, -item.id)}>
                {copiedId === -item.id ? "copied" : "copy"}
              </button>
            </div>
            {#if editArgs[item.id] != null}
              <!-- A wrong selector is the most common reason a scrape fails, and
                   it is also the one thing the reader can fix. The arguments are
                   sent to the same invocation pipeline, without a model turn. -->
              <textarea
                class="argedit"
                rows="5"
                spellcheck="false"
                bind:value={editArgs[item.id]}
              ></textarea>
              <div class="row">
                <button onclick={() => runTool(item)}>run {item.name}</button>
                <button class="ghost" onclick={() => (editArgs[item.id] = undefined)}>cancel</button>
              </div>
            {:else}
              <pre class="args">{@html jsonOut(item.args)}</pre>
              {#if item.name?.startsWith("webrain_")}
                <button
                  class="linky"
                  onclick={() => (editArgs[item.id] = item.args || "{}")}
                  title="send these arguments again, edited, without a model turn"
                >
                  edit &amp; re-run
                </button>
              {/if}
              {#if item.result}
                <button
                  class="linky"
                  onclick={() => summarise(item)}
                  title="a no-tools question about this result — the model cannot act on it and the exchange never joins the conversation"
                >
                  summarise
                </button>
              {/if}
            {/if}
          {/if}
          {#if item.links?.length}
            <div class="src">
              {#each item.links as u (u)}
                {@const p = previews[u]}
                <a
                  class="chip"
                  class:wait={!p}
                  href={u}
                  target="_blank"
                  rel="noopener noreferrer"
                  title={p?.description || p?.site || u}
                >
                  {#if p?.image}<img class="fav" src={p.image} alt="" loading="lazy" />{/if}
                  {p?.title || u.replace(/^https?:\/\//, "").slice(0, 64)}
                </a>
              {/each}
            </div>
          {/if}
          {#if item.result}
            <div class="io outp">
              <span class="lbl">output</span>
              <span class="dim">{item.result.length.toLocaleString()} chars</span>
              <button class="linky" onclick={() => copy(item.result, -(item.id + 1e6))}>
                {copiedId === -(item.id + 1e6) ? "copied" : "copy"}
              </button>
            </div>
          {/if}
          {#if item.result}
            {#if shape_.kind === "table"}
              <div class="table-wrap">
                <table>
                  <thead><tr>{#each shape_.cols as c (c)}<th>{c}</th>{/each}</tr></thead>
                  <tbody>
                    {#each shape_.rows as r, ri (ri)}
                      <tr>{#each shape_.cols as c (c)}<td>{cell(r[c])}</td>{/each}</tr>
                    {/each}
                  </tbody>
                </table>
              </div>
            {:else if shape_.kind === "kv"}
              <dl class="kv">
                {#each shape_.kv as [k, v] (k)}<dt>{k}</dt><dd>{cell(v)}</dd>{/each}
              </dl>
            {:else}
              <pre class="out">{@html jsonOut(item.result)}</pre>
            {/if}
          {/if}
        </details>
      {:else if item.kind === "ask"}
        <!-- An approval, in place. The tool, its server and the exact arguments
             are the same rows the modal showed — what changes is that they sit
             under the call that asked for them, so deciding does not mean losing
             sight of the reason. -->
        <div class="askcard" class:held={!item.ans}>
          <div class="ask-head">
            <span class="seal" aria-hidden="true">{@html ICON.seal}</span>
            <div class="ask-id">
              <b>{item.title || item.tool}</b>
              <p class="sub">
                {#if item.what === "memory"}
                  <!-- A memory write outlives this conversation, which is why it
                       is asked about at all: the fact is the whole card. -->
                  <span class="mono">memory · {item.action === "vote" ? "vote" : "store"}</span>
                  <span class="pill">recalled in later sessions</span>
                {:else}
                  <span class="mono">{item.server || "mcp"} · {item.tool}</span>
                  <span class="pill" class:ro={item.read_only}>
                    {item.read_only ? "read-only" : "changes state"}
                  </span>
                {/if}
              </p>
            </div>
          </div>
          {#if item.ans}
            <p class="fine">
              {#if item.ans === "deny"}denied
              {:else if item.what === "memory"}
                {item.ans === "always" ? "remembered — later sessions too" : "remembered"}
              {:else if item.ans === "always"}approved — and every {item.tool} from {item.server || "mcp"} is allowed for this tab from now on
              {:else}approved once{/if}
            </p>
          {:else if item.what === "memory"}
            <p class="memfact">{item.fact || ""}</p>
            {#if item.args?.subject || item.args?.citations}
              <p class="fine">
                {#if item.args.subject}<span class="mono">{item.args.subject}</span>{/if}
                {#if item.args.citations} · from {item.args.citations}{/if}
              </p>
            {/if}
            <div class="row">
              <button class="deny" onclick={() => decide(item, false, false)}>Deny</button>
              <button onclick={() => decide(item, true, false)}>Remember</button>
              <button
                class="ghost"
                onclick={() => decide(item, true, true)}
                title="store any fact this session proposes without asking again"
              >
                Always remember
              </button>
            </div>
          {:else}
            {#if item.args && Object.keys(item.args).length}
              <dl class="kv args">
                {#each Object.entries(item.args) as [k, v] (k)}
                  <dt>{k}</dt>
                  <dd>{cell(v)}</dd>
                {/each}
              </dl>
            {:else}
              <p class="none">called with no arguments</p>
            {/if}
            <div class="row">
              <button class="deny" onclick={() => decide(item, false, false)}>Deny</button>
              <button onclick={() => decide(item, true, false)}>Approve once</button>
              <button
                class="ghost"
                onclick={() => decide(item, true, true)}
                title="answer every {item.tool} request from {item.server || "mcp"} in this tab without asking"
              >
                Always allow {item.tool}
              </button>
            </div>
          {/if}
        </div>
      {:else if item.kind === "act"}
        <details class="act">
          <summary>
            <span class="gi ev" aria-hidden="true">{@html ICON.pulse}</span>
            runtime<span class="dim"> · {item.n} event{item.n === 1 ? "" : "s"}</span>
          </summary>
          <pre>{(item.lines || [item.json]).join("\n")}</pre>
        </details>
      {:else if item.kind === "steps"}
        <!-- Only when the turn produced no answer row to hang the strip on (an
             aborted turn, or tools with no reply). No "→ answer" tail: at the
             top of an answer that tail was the arrow to the thing below it, and
             here there is nothing below. -->
        <div class="steps">
          <span class="eyebrow">steps</span>
          <span class="route">
            {#each item.list as s, k (k)}
              {#if k}<span class="arrow" aria-hidden="true">→</span>{/if}
              <span class="stp {s.status}" title={s.status === "fail" ? "failed" : "returned"}>
                <i aria-hidden="true"></i>{s.name}
                {#if s.ms != null}<u>{ms(s.ms)}</u>{/if}
              </span>
            {/each}
          </span>
        </div>
      {:else if item.kind === "usage"}
        <div class="usage">{item.text}</div>
      {:else if item.kind === "list"}
        <!-- A live inventory, not a report: the row is the control. It shows what
             the runtime has right now, and pressing it asks the runtime to
             change its mind — no restart, no re-created session, no lost
             prompt cache. -->
        <div class="listcard">
          <span class="eyebrow">{item.title}</span>
          {#each item.rows as r (r.name)}
            {@const on = toggles[`${item.route}:${r.name}`] ?? r.on}
            <button
              class="listrow"
              class:off={!on}
              onclick={() => flip(item, r)}
              title={on ? `turn ${r.name} off` : `turn ${r.name} on`}
            >
              <i class="sw" aria-hidden="true"></i>
              <b>{r.name}</b>
              {#if r.note}<span class="dim">{r.note}</span>{/if}
              <span class="state">{on ? "on" : "off"}</span>
            </button>
          {/each}
          {#if !item.rows.length}<p class="none">nothing configured</p>{/if}
        </div>
      {:else if item.kind === "pick"}
        <!-- Same card as `list`, but a row here IS the action rather than a
             runtime switch: rewind points and other "choose one" moments. -->
        <div class="listcard">
          <span class="eyebrow">{item.title}</span>
          {#each item.rows as r, i (i)}
            <div class="pickrow">
              <button class="listrow" onclick={() => runPick(r)}>
                <b>{r.label}</b>
                {#if r.note}<span class="dim">{r.note}</span>{/if}
              </button>
              {#if r.extra}
                <button class="listrow sub" onclick={() => runPick(r.extra)}>{r.extra.label}</button>
              {/if}
            </div>
          {/each}
        </div>
      {:else if item.kind === "note"}
        <!-- Escaped before it is parsed: command output is not trusted HTML. -->
        <div class="note">{#if item.md}{@html md(esc(item.text))}{:else}{item.text}{/if}</div>
      {:else if item.kind === "think"}
        <!-- The reasoning that produced the row below it. Folded, because it is
             evidence rather than the answer, and above its tool call because
             that is the order it happened in. -->
        <details class="think">
          <summary>
            <span class="gi ev" aria-hidden="true">{@html ICON.spark}</span>
            thinking{#if item.ms != null}<span class="dur">{ms(item.ms)}</span>{/if}
          </summary>
          <!-- Escaped first: reasoning is a scratchpad, and a model that writes
               "<p>" while explaining HTML gets an empty paragraph instead of the
               word. Markdown still parses after `esc`, only the tags stop. -->
          <div class="body md" class:html5={rawHtml}>{@html md(esc(item.text))}</div>
        </details>
      {:else}
        <div class="msg {item.kind}">
          <div class="who">
            {item.kind === "user" ? "you" : item.kind === "assistant" ? "webrain" : "error"}
            {#if item.kind === "user" && item.mode && item.mode !== "agent"}
              <span class="pill mode">{item.mode}</span>
            {/if}
            {#if item.kind === "user" && !past && !busy}
              <button class="linky" onclick={() => fork(item)} title="copy this thread up to here into a new conversation">
                fork
              </button>
            {/if}
          </div>
          {#if item.kind === "assistant"}
            {#if item.steps?.length}
              <!-- The turn's route, where the answer starts: what ran, in what
                   order, and that an answer came out of it. Each call still has
                   its own card above; this is the shape of the turn. -->
              <div class="steps">
                <span class="eyebrow">steps</span>
                <span class="route">
                  {#each item.steps as s, k (k)}
                    {#if k}<span class="arrow" aria-hidden="true">→</span>{/if}
                    <span class="stp {s.status}" title={s.status === "fail" ? "failed" : "returned"}>
                      <i aria-hidden="true"></i>{s.name}
                      {#if s.ms != null}<u>{ms(s.ms)}</u>{/if}
                    </span>
                  {/each}
                </span>
              </div>
            {/if}
            <button class="copy" onclick={() => copy(item.text, item.id ?? -1)}>
              {copiedId === item.id ? "copied" : "copy"}
            </button>
            <div class="body md" class:html5={rawHtml}>{@html md(item.text)}</div>
            {#if item.cites?.length}
              <!-- Only when the provider attributed the answer: `citations` is
                   opt-in in settings, so a page that always showed this strip
                   would promise sources a turn does not have. A file source has
                   no url, and it prints its path — a link that goes nowhere is
                   worse than a name. -->
              <div class="cites">
                <span class="eyebrow">sources</span>
                {#each item.cites as s (s.id)}
                  {#if s.url}
                    <a class="cite" href={s.url} target="_blank" rel="noreferrer noopener"
                       title={s.provider}>{s.title || s.url}</a>
                  {:else}
                    <span class="cite" title={s.provider}>{s.title || s.path || s.id}</span>
                  {/if}
                {/each}
              </div>
            {/if}
          {:else}
            <div class="body">
              <!-- What you sent stays sent: the image is the server's copy, so it
                   renders after a reload and the link is a download. -->
              {#if item.files?.length}
                <div class="shots">
                  {#each item.files as f (f.src)}
                    <a class="shot" href="{f.src}?dl=1" download={f.name} title="download {f.name}">
                      {#if kindOf(f.name) === "k-img"}
                        <img src={f.src} alt={f.name} loading="lazy" />
                      {:else}
                        <span class="doc {kindOf(f.name)}" aria-hidden="true">
                          {kindOf(f.name) === "k-aud" ? "audio" : "file"} · {kb(f.bytes)}
                        </span>
                      {/if}
                      <span class="cap">{f.name}</span>
                    </a>
                  {/each}
                </div>
              {/if}
              {#if item.files?.length}
                {withoutLines(item.text)}
              {:else}
                <!-- A mention reads as a thing you picked, not as words: the same
                     `markInput` that tints the draft paints the sent message, so a
                     thread shows at a glance what was handed to the turn. -->
                {@html markInput(item.text)}
              {/if}
            </div>
          {/if}
        </div>
      {/if}
    {/each}

    {#if think}
      <!-- The reasoning of the step that is running *now*. As soon as it produces
           a tool call or an answer it is filed above that row, so this panel only
           ever holds thinking that has not landed anywhere yet — hence no
           accumulation at the end of the turn.
           `bind:open` is the whole mechanism: the stream opens it, the user
           closes it, and `thinkHold` stops the stream from undoing that. -->
      <details class="think" bind:open={thinkOpen} ontoggle={(e) => (thinkHold = !e.currentTarget.open)}>
        <summary>
          <span class="gi ev" aria-hidden="true">{@html ICON.spark}</span>
          thinking{#if thinkMs != null}<span class="dur">{ms(thinkMs)}</span>{/if}
        </summary>
        <!-- Reasoning is prose, so it gets the answer's renderer rather than a
             wall in a <pre>: a numbered plan arrives as a numbered list. It is
             escaped first — a model reasoning *about* HTML writes `<p>` and
             would otherwise produce an empty element instead of the word. -->
        <div class="body md" class:html5={rawHtml}>{@html md(esc(think))}</div>
      </details>
    {/if}

    {#if streamText}
      <div class="msg assistant streaming" aria-live="polite">
        <div class="who">webrain</div>
        <div class="body md" class:html5={rawHtml}>
          {#if streamSplit && !rawHtml}
            <!-- The finished part is parsed once and never touched again; the
                 tail is one node per word, keyed by position, so a word that has
                 just arrived is a node that has just been created — the only
                 thing a stream can animate without flicker. -->
            {@html md(streamSplit[0])}
            {#each streamSplit[1].split(/(\s+)/) as w, i (i)}<span class="w">{w}</span>{/each}
          {:else}
            {@html md(streamView)}
          {/if}
          <i class="caret"></i>
        </div>
      </div>
    {:else if busy}
      <div class="msg assistant streaming">
        <div class="who">
          webrain
          <span class="gi spin" aria-hidden="true">{@html ICON.spark}</span>
          <!-- Keyed on the words: a new step is a new element, so it fades in
               instead of the text visibly swapping under the cursor. -->
          {#key liveStep}<span class="dim step">{liveStep}</span>{/key}
        </div>
        <div class="body"><i class="caret"></i></div>
      </div>
    {/if}

    <!-- Every url any tool returned, deduplicated across the whole turn. It is
         the same data as the chips on each tool row, collected where you can
         actually count it. Collapsed by default, and that is not only a layout
         choice: opening it is what asks the server for each source's title and
         image, so a reopened scrape does not spend 200 round trips painting a
         list nobody opened. -->
    {#if sources.length}
      <details
        class="evidence"
        ontoggle={(e) => e.currentTarget.open && primePreviews(sources.map((s) => s.url))}
      >
        <summary><h3>sources <span class="dim">{sources.length}</span></h3></summary>
        <ol>
          {#each sources as s (s.url)}
            {@const p = previews[s.url]}
            <li>
              {#if p?.image}<img class="fav" src={p.image} alt="" loading="lazy" />{/if}
              <a href={s.url} target="_blank" rel="noopener noreferrer">{p?.title || host(s.url)}</a>
              <span class="dim">{s.tool}</span>
            </li>
          {/each}
        </ol>
      </details>
    {/if}

    <!-- Next steps are derived from what this turn actually did — a failed
         tool, the hosts that came back, a screenshot that was taken. The page
         never invents a suggestion it cannot point at evidence for. -->
    {#if nextSteps.length && !busy && !past && suggest}
      <div class="next">
        <span class="eyebrow">next</span>
        {#each nextSteps as s (s)}
          <button class="chip" onclick={() => { draft = s; document.querySelector("textarea")?.focus(); }}>{s}</button>
        {/each}
      </div>
    {/if}
  </main>

  {#if !pinned}
    <button
      class="jump"
      onclick={() => {
        pinned = true;
        if (logEl) logEl.scrollTop = logEl.scrollHeight;
      }}>
      <span class="gi" aria-hidden="true">{@html ICON.arrowDown}</span> latest</button
    >
  {/if}

  <aside
    class="rail"
    inert={!panelOpen}
    onscroll={(e) => {
      // 240 px of runway: the next page is asked for before the end is visible, so
      // the list reads as continuous rather than "stopped, then jumped".
      const el = e.currentTarget;
      if (el.scrollHeight - el.scrollTop - el.clientHeight < 240) loadMore();
    }}
  >
    <!-- Search is the first thing in the rail, because the rail is where history
         lives. Typing replaces the thread list with matches; clearing restores
         it. One field, one place. -->
    <div class="rail-search">
      <svg
        class="mag"
        viewBox="0 0 24 24"
        width="13"
        height="13"
        fill="none"
        stroke="currentColor"
        stroke-width="2"
        stroke-linecap="round"
        aria-hidden="true"
      >
        <circle cx="10.5" cy="10.5" r="6.5" />
        <path d="m15.5 15.5 4 4" />
      </svg>
      <input
        id="railq"
        bind:value={q}
        oninput={() => {
          onSearchInput();
          if (!findOpen && q.trim()) openSearch();
        }}
        placeholder="search history · ⌘K"
        aria-label="search threads and messages"
        spellcheck="false"
        autocomplete="off"
      />
      {#if q}
        <button class="clearq" onclick={() => { q = ""; hits = []; sel = 0; }} aria-label="clear search">
          <span class="gi" aria-hidden="true">{@html ICON.x}</span>
        </button>
      {/if}
    </div>

    <button class="newchat" onclick={newChat} title="start a new conversation">
      <span class="gi" aria-hidden="true">{@html ICON.plus}</span> new chat
    </button>

    <div class="side-h">threads</div>
    {#if convos.length === 0}
      <p class="none">no history yet</p>
    {/if}
    {#each convos as c (c.id)}
        {#if editing === c.id}
          <div class="convo editing">
            <input
              bind:value={editTitle}
              onkeydown={(e) => {
                if (e.key === "Enter") renameConvo(c.id);
                if (e.key === "Escape") editing = null;
              }}
              onblur={() => renameConvo(c.id)}
            />
          </div>
        {:else}
          <div class="row">
            <button
              class="convo"
              class:on={c.id === (viewing || current)}
              class:reading={!!past && c.id === (viewing || current)}
              class:run={c.id === runningConvo || !!c.busy}
              onclick={() => openConvo(c.id)}
              title={c.id}
            >
              <span class="title">
                {#if c.id === runningConvo || c.busy}<i class="rundot" aria-hidden="true"></i>{/if}
                {c.id === current ? "live · " : ""}{c.title || "(no prompt)"}
              </span>
              <span class="meta">{c.n ? `${c.ts} · ${c.n} msg` : "empty"}</span>
            </button>
            <div class="morepick">
              <button
                class="mini more"
                class:on={menuFor === c.id}
                title="rename or delete"
                aria-label="more"
                aria-haspopup="menu"
                aria-expanded={menuFor === c.id}
                onclick={(e) => openRowMenu(c, e)}
              >
                <span class="gi" aria-hidden="true">{@html ICON.more}</span>
              </button>
              {#if menuFor === c.id}
                <div class="modemenu moremenu" class:up={menuUp} role="menu" aria-label="this conversation">
                  <button role="menuitem" onclick={() => startRename(c)}>
                    <span class="gi" aria-hidden="true">{@html ICON.pencil}</span>
                    <b>rename</b>
                  </button>
                  <button
                    role="menuitem"
                    class="danger"
                    onclick={() => {
                      menuFor = null;
                      deleteConvo(c.id);
                    }}
                  >
                    <span class="gi" aria-hidden="true">{@html ICON.x}</span>
                    <b>delete</b>
                  </button>
                </div>
              {/if}
            </div>
          </div>
        {/if}
      {/each}

    <!-- The next page is on its way. A circle, not a bar: the list keeps its
         rows while this turns, and a bar would read as progress nobody measured. -->
    {#if loadingMore}
      <p class="none rspin"><span class="spin" aria-hidden="true"></span> loading…</p>
    {/if}

    <div class="side-foot">
      <!-- One line each: a rail this narrow turned a second line into a letter.
           The icon says which panel; the tooltip says what is behind it. -->
      <button
        class="gear"
        class:on={settingsOpen && setTab !== "about"}
        onclick={() => {
          modelOpen = false;
          settingsOpen = true;
          // The drawer is per conversation, so opening it re-reads that chat's
          // switches — the page cannot carry them over from the last chat.
          loadSettings();
        }}
        title="settings — provider, model, tools, runtime switches"
      >
        <span class="gi" aria-hidden="true">{@html ICON.gear}</span> settings
      </button>
      <button
        class="gear"
        class:on={settingsOpen && setTab === "about"}
        onclick={() => {
          setTab = "about";
          modelOpen = false;
          settingsOpen = true;
        }}
        title="about — build, routes, storage"
      >
        <span class="gi" aria-hidden="true">{@html ICON.info}</span> about
      </button>
    </div>
  </aside>

  <!-- Instruments: the numbers a scraping harness is judged on, live, beside
       the transcript instead of crammed into a header. -->
  <aside class="inst" aria-label="session instruments">
    <div class="side-h">{past ? "last turn" : "this turn"}</div>
    {#if measured}
      <dl class="readout">
        <dt>model</dt><dd>{stats.model}</dd>
        <dt>tokens</dt><dd>{stats.tok}</dd>
        <dt>tok/s</dt><dd>{stats.speed}</dd>
        <dt>cost</dt><dd>{stats.cost}</dd>
        <dt>tools</dt><dd>{toolsShown}</dd>
        <dt>sources</dt><dd>{sourcesShown}</dd>
      </dl>
    {:else}
      <!-- Six em-dashes read as "these numbers are zero". They are not measured
           yet, which is a different thing, so say it once. -->
      <p class="none">nothing measured yet — the numbers land with the first answer</p>
    {/if}

    <!-- The conversation, not the turn. The list below is per turn; this is the
         question a session actually asks once it is three hours old. -->
    {#if totals.turns}
      <div class="side-h">session</div>
      <dl class="readout">
        <dt>turns</dt><dd>{totals.turns}</dd>
        <dt>tokens</dt><dd>{totals.input} in / {totals.output} out</dd>
        <dt>steps</dt><dd>{totals.tools}</dd>
        <dt>sources</dt><dd>{totals.sources}</dd>
        <dt>cost</dt>
        <dd
          title={totals.partial
            ? "At least this much: a turn in this session ran on a model whose provider publishes no price."
            : "Sum of every turn's cost at the provider's published rate."}
        >{totals.usd > 0 ? `${money(totals.usd)}${totals.partial ? "+" : ""}` : "n/a"}</dd>
      </dl>
    {/if}

    <div class="side-h">turns</div>
    {#each ledger as t (t.n)}
      <div class="turn">
        <div class="n"><span>{t.n}</span>{t.model}</div>
        <dl>
          <dt>in</dt><dd>{t.input}</dd>
          <dt>out</dt><dd>{t.output}</dd>
          <dt>tok/s</dt><dd>{t.speed}</dd>
          <dt>api</dt><dd>{t.api}</dd>
          <dt>cost</dt>
          <dd title="{t.cached} of {t.input} input tokens were served from the prompt cache, which bills below the fresh rate">
            {t.cost === "n/a" && t.model === activeProvider.model
              ? money(spend(t.input, t.output, t.cached))
              : t.cost}
          </dd>
        </dl>
      </div>
    {/each}
    {#if ledger.length === 0}<p class="none">no turns yet</p>{/if}
  </aside>

  <!-- The two handles. Absolutely placed because what they resize is the grid
       columns themselves, and they follow the same two vars the grid does.
       `slider`, not `separator`: what these own is a number between two bounds,
       dragged by pointer and stepped by the arrow keys — which is the slider
       contract, and it is why the tabindex and the two listeners are correct
       here rather than the a11y heuristic's usual defect. -->
  <div
    class="grip l"
    role="slider"
    aria-orientation="horizontal"
    aria-label="resize the sessions rail"
    aria-valuemin={W_MIN}
    aria-valuemax={W_MAX}
    aria-valuenow={railW}
    tabindex="0"
    onpointerdown={(e) => gripDown("rail", e)}
    onkeydown={(e) => gripKey("rail", e)}
  ></div>
  <div
    class="grip r"
    role="slider"
    aria-orientation="horizontal"
    aria-label="resize the session instruments"
    aria-valuemin={W_MIN}
    aria-valuemax={W_MAX}
    aria-valuenow={instW}
    tabindex="0"
    onpointerdown={(e) => gripDown("inst", e)}
    onkeydown={(e) => gripKey("inst", e)}
  ></div>
</div>

<div id="composer" use:measureComposer>
  <!-- The field's top edge is its handle, the way the rails' seam is theirs. A
       role of its own so a keyboard can step the same number the pointer drags. -->
  <div
    class="cgrab"
    role="separator"
    aria-orientation="horizontal"
    aria-label="resize the input field"
    aria-valuemin={H_MIN}
    aria-valuemax={hMax()}
    aria-valuenow={composeH || H_MIN}
    tabindex="0"
    onpointerdown={compDown}
    onkeydown={compKey}
  ></div>
  <Palette
    {palette}
    selected={palette?.index ?? 0}
    total={options.length}
    rows={menuRows}
    sigil={SIGIL}
    onpick={pick}
    onselect={(i) => palette && (palette.index = i)}
  />
  <!-- The agent's todo rows, above the field and above the attachments: during a
       long run this is what says what it is doing, and a row three screens up in
       the transcript has already scrolled past. Folded it is one line — the step
       in progress — and opened it is the whole list, the shape the Copilot chat
       list uses. -->
  {#if todos.length}
    <details class="qrail todorail" open={busy}>
      <summary>
        <span class="eyebrow">todo · {todosDone}/{todos.length}</span>
        {#if activeTodo}
          <span class="qtext" title={activeTodo.description || activeTodo.status || ""}>
            {todoMark(activeTodo.status)}{activeTodo.title || activeTodo.id}
          </span>
        {/if}
      </summary>
      <ol class="todolist">
        {#each todos as t, i (t.id ?? i)}
          <li class:done={todoDone(t)}>
            <span class="qtext" title={t.description || t.status || "?"}>
              {todoMark(t.status)}{t.title || t.id}
            </span>
          </li>
        {/each}
      </ol>
    </details>
  {/if}
  <!-- Attachments are files on disk the agent was told about; the chips are the
       receipt, and the prompt lines are what actually reaches the model. An image
       gets a tile instead of a chip, because the reason to attach one is to look
       at it. -->
  {#if attached.length}
    <div class="attached">
      {#each attached as a (a.path)}
        {#if a.url}
          <figure class="shot" title={a.path}>
            <img src={a.url} alt={a.name} />
            <button
              onclick={() => removeAttachment(a)}
              aria-label="remove {a.name}"
              title="remove">×</button
            >
          </figure>
        {:else}
          <span class="chip {kindOf(a.name)}" title={a.path}>
            {a.name} <span class="dim">{kb(a.bytes)}</span>
          </span>
        {/if}
      {/each}
      <button class="linky" onclick={clearAttachments}>remove all</button>
    </div>
  {/if}
  <!-- What is waiting behind the turn in flight. The composer can enqueue
       (Alt+Enter), so a queued prompt that is invisible is indistinguishable
       from a message that was dropped. -->
  {#if queued.length && !past}
    <div class="qrail">
      <span class="eyebrow">queued · {queued.length}</span>
      {#each queued as q (q.id)}
        <span class="qchip" title={q.kind}>
          <span class="qtext">{q.text}</span>
          <button onclick={() => editQueued(q)} title="change this prompt before it runs">edit</button>
          <button onclick={() => promote(q)} title="run this now instead of after the turn">
            send now
          </button>
          <button onclick={() => dropQueued(q)} title="remove it from the queue">drop</button>
        </span>
      {/each}
    </div>
  {/if}
  {#if runningIn && runningIn !== current}
    <!-- A conversation you are not reading is still working. It keeps streaming
         into its own session, so this is news, not a limit: the thread will be
         exactly where you left it. The rail row carries the same dot. -->
    <p class="runhint">
      <b>{convos.find((c) => c.id === runningIn)?.title || runningIn}</b> is still working — you can
      reply here
    </p>
  {/if}
  <footer>
    <input
      bind:this={fileInput}
      type="file"
      multiple
      hidden
      accept="image/png,image/jpeg,image/gif,image/webp,audio/webm,audio/wav,audio/mpeg,audio/ogg,audio/mp4,.txt,.md,.json,.csv,.log,.yml,.yaml,.toml,.rs,.js,.ts,.py,.css,.xml"
      onchange={(e) => {
        attach([...e.currentTarget.files]);
        e.currentTarget.value = "";
      }}
    />
    <div class="markwrap">
      <!-- The layer behind the field repeats the draft in transparent ink and
           paints only a background on the sigils the runtime understands, so a
           one-pixel disagreement costs a shifted tint rather than doubled text. -->
      <div class="marks" bind:this={marksEl} aria-hidden="true">{@html markInput(draft)}</div>
      <textarea
        bind:value={draft}
        onscroll={(e) => marksEl && (marksEl.scrollTop = e.currentTarget.scrollTop)}
      placeholder="Ask, scrape, extract…"
      oninput={() => scanMenu()}
      onpaste={onPaste}
      onkeydown={(e) => {
        if (palette && menuRows.length) {
          if (e.key === "ArrowDown" || e.key === "ArrowUp") {
            e.preventDefault();
            const n = menuRows.length;
            const d = e.key === "ArrowDown" ? 1 : -1;
            // The Palette keeps the selected row in view itself; the field only
            // has to move the index the two halves share.
            palette.index = (palette.index + d + n) % n;
            return;
          }
          if (e.key === "Enter") {
            e.preventDefault();
            return pick(menuRows[palette.index]);
          }
          if (keyName(e) === keys.complete) {
            e.preventDefault();
            return fillIn(menuRows[palette.index]);
          }
        }
        if (e.key === "Escape" && palette) {
          e.preventDefault();
          return (palette = null);
        }
        if (e.key === "Escape" && listening) {
          e.preventDefault();
          return stopRecording(true);
        }
        if (e.key === "Enter" && !e.shiftKey) {
          e.preventDefault();
          // While a turn runs, Enter steers it and the queue key sends behind it —
          // the two choices the runtime has that a plain send does not. Only for
          // the conversation the turn belongs to: a turn running elsewhere gets
          // neither, because both would be delivered to that one.
          const mine = busy && runningConvo === current;
          if ((!busy || mine) && keyName(e) === keys.queue) return send("queue");
          // Stop, then send, in one keystroke.
          if (mine && keyName(e) === keys.stopSend) return stopAndSend();
          if (mine) return send("steer");
          send();
        }
      }}
    ></textarea>
    </div>
    <!-- The field's own corner control: one row, or a panel tall enough to read a
         long prompt in. Glyph and label both follow the state. -->
    <button
      class="size"
      onclick={toggleCompose}
      title={tall ? "minimise the input" : "maximise the input"}
      aria-label={tall ? "minimise the input" : "maximise the input"}
    >
      {@html tall ? ICON.down : ICON.up}
    </button>
    <!-- Dictation sits beside Send, where the thumb is: record, transcribe
         locally, and the text lands in the field above. -->
    <button
      class="ico rec"
      class:live={listening}
      class:busy={dictating}
      onclick={() => (listening ? stopRecording(false) : startRecording())}
      title={listening
        ? "stop and transcribe · Esc discards"
        : dictating
          ? "transcribing…"
          : "dictate — recorded locally, transcribed by Nemotron 3.5 ASR"}
      aria-label="dictate"
      aria-pressed={listening}
    >
      {#if listening}
        <span class="rec-ms" aria-hidden="true">{recSec}s</span>
        <span class="rec-stop" aria-hidden="true"></span>
      {:else}
        <svg
          viewBox="0 0 24 24"
          width="16"
          height="16"
          fill="none"
          stroke="currentColor"
          stroke-width="1.7"
          stroke-linecap="round"
          stroke-linejoin="round"
          aria-hidden="true"
        >
          <rect x="9" y="3" width="6" height="11" rx="3" />
          <path d="M5.5 11a6.5 6.5 0 0013 0" />
          <path d="M12 17.5V21" />
          <path d="M8.5 21h7" />
        </svg>
      {/if}
    </button>
    {#if busy && runningConvo === current}
      <!-- One small icon each, and they are the runtime's own two ways to
           deliver a message mid-turn: queue behind it, or make it yield. -->
      <button
        class="mini"
        onclick={() => send("queue")}
        disabled={!draft.trim()}
        title="queue this message to send after the current turn — Alt+Enter"
        aria-label="add to queue"
      >
        <svg viewBox="0 0 24 24" width="16" height="16" fill="none" stroke="currentColor"
          stroke-width="1.7" stroke-linecap="round" aria-hidden="true">
          <path d="M4 7h16M4 12h16M4 17h10" />
        </svg>
      </button>
      <button
        class="mini"
        onclick={() => send("steer")}
        disabled={!draft.trim()}
        title="send now, letting the current turn yield — Enter"
        aria-label="steer with message"
      >
        <svg viewBox="0 0 24 24" width="16" height="16" fill="none" stroke="currentColor"
          stroke-width="1.7" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true">
          <path d="M4 18l6-6 4 3 6-8" />
          <path d="M20 7v5h-5" />
        </svg>
      </button>
      <!-- Steer asks the turn to yield; this one does not ask. It is the only
           control that stops the turn *and* sends, so it is the one to reach for
           when the agent is not listening. -->
      <button
        class="mini"
        onclick={stopAndSend}
        disabled={!draft.trim()}
        title="stop this turn and send what you typed now — Ctrl+Enter"
        aria-label="stop and send"
      >
        <svg viewBox="0 0 24 24" width="16" height="16" fill="none" stroke="currentColor"
          stroke-width="1.7" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true">
          <rect x="3" y="8" width="8" height="8" rx="1" fill="currentColor" stroke="none" />
          <path d="M14 12h7" />
          <path d="M18 9l3 3-3 3" />
        </svg>
      </button>
      <button aria-label="stop" class="send stop" onclick={stopTurn} title="stop this turn">
        <svg
          xmlns="http://www.w3.org/2000/svg"
          viewBox="0 0 24 24"
          width="16"
          height="16"
          fill="currentColor"
          aria-hidden="true"
        >
          <path d="M6 6h12v12H6z" />
        </svg>
        
      </button>
    {:else}
      <button
        aria-label="send"
        title={busy
          ? "a turn is running in another conversation — this one waits for it"
          : "send this prompt"}
        class="send"
        onclick={() => send()}
        disabled={!draft.trim() || busy}
      >
        <svg
          xmlns="http://www.w3.org/2000/svg"
          viewBox="0 0 24 24"
          width="16"
          height="16"
          fill="currentColor"
          aria-hidden="true"
        >
          <path d="M3,20V4l19,8L3,20Zm2-3l11.85-5L5,7v3.5L11,12L5,13.5V17Zm0,0V12V7v3.5v3V17Z" />
        </svg>
      </button>
    {/if}
  </footer>

  <!-- The dock: everything that shapes the next turn, under the field it
       shapes, in the order the turn is built — attach, mode, effort, tools. -->
  <div class="dock">
    <button
      class="ico"
      onclick={() => fileInput?.click()}
      title="attach a file, or a finished voice note"
      aria-label="attach"
    >
      <span class="gi" aria-hidden="true">{@html ICON.plus}</span>
    </button>
    <div class="modepick" bind:this={modeEl}>
      <button
        class="ghost"
        onclick={() => (modeOpen = !modeOpen)}
        aria-haspopup="menu"
        aria-expanded={modeOpen}
        title="{mode} mode — what the turn is allowed to do"
      >
        <span class="gi" aria-hidden="true">{@html MODE_ICON[mode] ?? MODE_ICON.agent}</span>
        {mode}
      </button>
      {#if modeOpen}
        <div class="modemenu" role="menu" aria-label="agent mode">
          {#each MODES as m (m.id)}
            <button
              role="menuitemradio"
              aria-checked={mode === m.id}
              class:on={mode === m.id}
              onclick={() => {
                mode = m.id;
                modeOpen = false;
              }}
            >
              <span class="gi" aria-hidden="true">{@html MODE_ICON[m.id]}</span>
              <b>{m.id}</b>
              <small>{m.hint}</small>
            </button>
          {/each}
        </div>
      {/if}
    </div>
    <button
      class="ghost"
      onclick={() => {
        modelOpen = false;
        settingsOpen = false;
        effortOpen = true;
        loadModels(activeProvider.id);
      }}
      title="thinking effort — sent to the runtime as reasoning_effort, plus what this provider and model can do"
      aria-haspopup="dialog"
    >
      <span class="gi" aria-hidden="true">{@html EFFORT_ICON[effort] ?? EFFORT_ICON.medium}</span>
      {effort}
    </button>
    <button
      class="ghost"
      class:on={toolsSel.length > 0}
      onclick={openTools}
      title="choose which MCP tools this turn should reach for"
      aria-haspopup="dialog"
    >
      <span class="gi" aria-hidden="true">{@html ICON.tools}</span>
      {toolsSel.length ? `tools ${toolsSel.length}` : "tools"}
    </button>
    <button
      class="ghost"
      onclick={openSchedules}
      title="automation tasks — scheduled prompts this session has armed"
      aria-haspopup="dialog"
    >
      <span class="gi" aria-hidden="true">{@html ICON.clock}</span>
      tasks
    </button>
    {#if lastUser && !busy && !past}
      <button class="ghost" onclick={retry} title="send the last prompt again">
        <span class="gi" aria-hidden="true">{@html ICON.refresh}</span>
        retry
      </button>
      <button
        class="ghost"
        onclick={editLast}
        title="go back to your last message, drop the answer after it, and rewrite it"
      >
        <span class="gi" aria-hidden="true">{@html ICON.pencil}</span>
        edit
      </button>
    {/if}
    <!-- Session info, in the dock rather than the instruments rail: the rail is
         gone below 1100px, and the context budget is the one number that has to
         stay reachable on a phone. The ring is the button; the breakdown behind
         it is the runtime's own accounting, because a category this page invented
         would be a lie. -->
    {#if ctx?.limit}
      <div class="ctxwrap">
        <button
          class="ghost ctxb"
          onclick={openCtx}
          aria-expanded={ctxOpen}
          aria-label="session info, {ctxPct.toFixed(0)}% of the context window used"
          title="{toks(ctx.used)} of {toks(ctx.limit)} tokens — where the context window goes"
        >
          <svg class="ring" viewBox="0 0 36 36" aria-hidden="true">
            <circle cx="18" cy="18" r="15.5" pathLength="100" />
            <circle cx="18" cy="18" r="15.5" pathLength="100" style="stroke-dasharray: {ctxPct} 100" />
          </svg>
          {ctxPct.toFixed(0)}%
        </button>
        {#if ctxOpen}
          <div class="ctxpop">
            <h3 class="ctx-title">Session Info</h3>
            {#if !ctxInfo}
              <p class="none">reading the runtime's accounting…</p>
            {:else if ctxInfo.error}
              <p class="none">{ctxInfo.error}</p>
            {:else}
              <p class="ctxpop-h">
                <b>{toks(ctxUsed)} / {toks(ctx.limit)} tokens</b>
                <span>{ctxUsedPct.toFixed(0)}%</span>
              </p>
              <!-- One line, the window split the way the rows below read: each
                   segment is a share of the allowance, and the darker one on the
                   end is the output reservation — the only place the overlap
                   between "reserved" and "used" can be seen at once. -->
              <div class="ctxbar" aria-hidden="true">
                {#each ctxGroups as g (g.head)}
                  {#each g.rows as r (r.label)}
                    <i class={g.tone} style="width: {r.pct}%" title="{r.label} {r.show}"></i>
                  {/each}
                {/each}
                {#if ctxReserved}
                  <i class="res" style="width: {ctxReservedPct}%" title="reserved for response {toks(ctxReserved)}"></i>
                {/if}
              </div>
              {#if ctxReserved}
                <p class="ctx-row"><span>Reserved for response</span><b>{toks(ctxReserved)}</b></p>
              {/if}
              {#each ctxGroups as g (g.head)}
                <p class="ctx-h">{g.head}</p>
                {#each g.rows as r (r.label)}
                  <p class="ctx-row" title="{r.n} tokens">
                    <span>{r.label}</span><b>{r.show}</b>
                  </p>
                {/each}
              {/each}
            {/if}
            <!-- The model's advertised window and the budget the runtime actually
                 sends are two numbers: it compacts at its own, and a 1M model
                 behind a 128k session budget will never see 1M here. -->
            {#if ctxOf && ctxOf !== ctx.limit}
              <p
                class="ctx-n dim"
                title="This session's budget is the runtime's, not the model's advertised window — it compacts at the smaller number."
              >
                {ctxText(ctxOf)} model · {ctxText(ctx.limit)} session
              </p>
            {/if}
            <button class="ctxcompact" onclick={compactNow} disabled={ctxBusy || busy}>
              {ctxBusy ? "compacting…" : "compact history"}
            </button>
          </div>
        {/if}
      </div>
    {/if}
    <button
      class="modelbtn"
      onclick={() => {
        effortOpen = false;
        settingsOpen = false;
        modelOpen = true;
        adding = false;
        keyIn = "";
        // Open on the row this session runs, not on whichever tab is first.
        const i = providers.findIndex((p) => p.active);
        provTab = i >= 0 ? i : 0;
        // Staged like the tools chooser: opening the dialog must not be able to
        // change the session, so the draft starts at what is already running.
        pickDraft = { provider: providers[provTab]?.id, model: activeProvider.model || "" };
        loadModels(providers[provTab]?.id);
      }}
    >
      {activeProvider.model || "model"}
      <span class="gi" aria-hidden="true">{@html ICON.down}</span>
    </button>
  </div>
</div>

<!-- The tools chooser. A preference the prompt states, not a switch the runtime
     obeys: the tool set is fixed when the session is created. Staged until Save,
     so closing the dialog is the same as changing your mind. -->
<ToolsDialog
  open={toolsOpen}
  tools={toolRows}
  builtin={builtinAll}
  off={builtinOff}
  allow={autoTools}
  sel={toolsSel}
  dead={withheld}
  {runtimeOff}
  icons={ICON}
  onclose={() => (toolsOpen = false)}
  onsave={(d) => {
    toolsSel = d;
    toolsOpen = false;
  }}
  onoff={(next) => (builtinOff = next)}
  onallow={(key) => toggleAllow(key)}
/>

{#if findOpen}
  <div
    id="modal"
    onclick={(e) => e.target === e.currentTarget && (findOpen = false)}
    role="presentation"
  >
    <div class="card">
      <div class="mhead">
        <span>search history</span>
        <span class="dim">{q.trim() ? `${hits.length} matches` : "threads and messages"}</span>
      </div>
      <input
        id="findq"
        class="mfilter"
        bind:value={q}
        oninput={onSearchInput}
        placeholder="type words — any of them may match"
        aria-label="search threads and messages"
        spellcheck="false"
        autocomplete="off"
      />
      <div class="mlist">
        {#if !q.trim()}
          <p class="none">type a word or two — titles and message bodies are searched</p>
        {:else if hits.length === 0}
          <p class="none">nothing matches “{q.trim()}”</p>
        {/if}
        {#each hits as h, i (i)}
          <button
            class="rhit"
            class:sel={i === sel}
            onmouseenter={() => (sel = i)}
            onclick={() => pickHit(h)}
          >
            <span class="rtitle">{@html hi(h.title || h.convo, q)}</span>
            <span class="rsnip">{@html hi(snippet(h.body, q), q)}</span>
          </button>
        {/each}
      </div>
      <p class="hint">↑↓ move · ↵ opens · esc closes · every word matches on its own</p>
    </div>
  </div>
{/if}

{#if modelOpen}
  <div
    id="modal"
    onclick={(e) => e.target === e.currentTarget && (modelOpen = false)}
    role="presentation"
  >
    <div class="card wide">
      <div class="tabswrap" class:left={tabsAt.left} class:right={tabsAt.right}>
        <button
          class="tabnav l"
          onclick={() => tabsScroll(-1)}
          aria-label="previous providers"
          tabindex={tabsAt.left ? 0 : -1}
          >{@html ICON.back}</button
        >
        <div
          class="tabs"
          role="group"
          aria-label="providers"
          use:measureTabs
          onscroll={tabsSync}
          onpointerdown={tabsDown}
          onclickcapture={(e) => {
            if (!tabSwallow) return;
            tabSwallow = false;
            e.stopPropagation();
            e.preventDefault();
          }}
        >
        {#each providers as p, i (p.id)}
          <button
            class="tab"
            class:on={i === provTab}
            title={p.description || p.id}
            onclick={() => {
              provTab = i;
              adding = false;
              keyIn = "";
              modelFilter = "";
              // Stage this row's own model, so Save always means "this provider,
              // the model it is configured to run" until you pick another.
              pickDraft = { provider: p.id, model: p.model || "" };
              loadModels(p.id);
            }}
          >
            <span class="mark" aria-hidden="true">{@html logoOf(p.id)}</span>
            {p.id}
            {#if p.active}
              <!-- The provider this session runs: a tick, not another key dot. -->
              <span class="cur" title="this session is running this provider" aria-label="running now"
                >{@html ICON.current}</span
              >
            {:else}
              <span
                class="kd"
                class:on={p.key_present || p.key_vault}
                title={p.key_present
                  ? "key in the environment"
                  : p.key_vault
                    ? "key in the vault"
                    : "no key yet"}
              ></span>
            {/if}
          </button>
        {/each}
        <button class="tab plus" onclick={() => (adding = true)} title="add a provider">+</button>
        </div>
        <button
          class="tabnav r"
          onclick={() => tabsScroll(1)}
          aria-label="more providers"
          tabindex={tabsAt.right ? 0 : -1}
          >{@html ICON.forward}</button
        >
      </div>
      {#if adding}
        <div class="form">
          <input bind:value={fresh.id} placeholder="id — e.g. zro" />
          <input bind:value={fresh.base_url} placeholder="base url — https://…/v1" />
          <input bind:value={fresh.model} placeholder="model id" />
          <input
            bind:value={fresh.key}
            type="password"
            autocomplete="off"
            placeholder="API key — stored encrypted on this machine (optional)"
          />
          <div class="row">
            <button class="deny" onclick={() => (adding = false)}>Cancel</button>
            <button onclick={addProvider}>Save</button>
          </div>
        </div>
      {:else if providers[provTab]}
        {@const p = providers[provTab]}
        <dl class="facts">
          <dt>base url</dt>
          <dd>{p.base_url}</dd>
          <dt>model</dt>
          <dd>{p.model}{p.active ? " · running" : ""}</dd>
          <dt>max context</dt>
          <dd>{ctxText(ctxFor(p))}</dd>
          <dt>key</dt>
          <dd>
            {#if p.key_present}{p.key_env} · in the environment{:else if p.key_vault}vault ·
              encrypted, on this machine{:else}none yet{/if}
          </dd>
        </dl>
        <p class="note">{p.description || "no description for this provider"}</p>
        {#if p.off_peak}
          {@const op = p.off_peak}
          {@const now = offPeakNow(op)}
          <div class="offpeak">
            <div class="mhead">
              <span>off-peak window</span>
              <span class="dim">{now.utc} UTC</span>
            </div>
            <p class="op" class:peak={now.peak}>
              {now.peak ? "peak now — full price" : "off-peak now — half price"}
            </p>
            <dl class="facts">
              <dt>peak hours</dt>
              <dd>{op.peak.map(([a, b]) => `${pad2(a)}:00–${pad2(b)}:00`).join(" · ")} UTC</dd>
              <dt>peak days</dt>
              <dd>Monday to Friday</dd>
              <dt>discount</dt>
              <dd>{Math.round((1 - op.discount) * 100)}% off outside those hours</dd>
            </dl>
            <p class="note">
              {op.note}. <a href={op.docs} target="_blank" rel="noopener noreferrer">pricing</a>
            </p>
          </div>
        {/if}
        {#if p.id === "env"}
          <p class="note">
            This is the endpoint this session was started against. Pick a provider tab to store a
            key for it.
          </p>
        {:else}
          <div class="keyrow">
            <input
              type="password"
              bind:value={keyIn}
              placeholder={p.key_present || p.key_vault
                ? `paste a new ${p.id} key to replace the saved one`
                : `paste the ${p.id} API key — saved to the encrypted vault`}
              autocomplete="off"
              spellcheck="false"
              aria-label="{p.id} API key"
            />
            <button onclick={() => saveKey(p.id)} disabled={!keyIn.trim()}>
              {p.key_present || p.key_vault ? "replace" : "save key"}
            </button>
          </div>
          {#if p.key_present || p.key_vault}
            <p class="keysaved">
              <span class="gi" aria-hidden="true">{@html ICON.check}</span>
              key saved {p.key_present ? `in ${p.key_env}` : "in the vault, encrypted on this machine"}
            </p>
          {:else}
            <p class="nokey">
              <span class="gi" aria-hidden="true">{@html ICON.warn}</span>
              no key for {p.id} yet — the catalogue and this provider are unusable until there is one
            </p>
          {/if}
        {/if}
        {#if p.saved}
          <div class="row">
            <button class="deny" onclick={() => removeProvider(p.id)}>remove {p.id}</button>
          </div>
        {/if}
        <div class="mhead">
          <span>live models</span>
          <span class="dim">{models[p.id]?.length ?? 0}</span>
        </div>
        {#if modelsBusy === p.id}
          <p class="none">asking {p.id}…</p>
        {:else if modelsErr[p.id]}
          <p class="none">catalogue unavailable — {modelsErr[p.id]}</p>
        {:else if models[p.id]?.length}
          <input
            class="mfilter"
            bind:value={modelFilter}
            placeholder="filter {models[p.id].length} models"
            aria-label="filter models"
          />
          <div class="mlist">
            {#each models[p.id].filter(
              (m) => !modelFilter || m.id.toLowerCase().includes(modelFilter.toLowerCase()),
            ) as m (m.id)}
              <button
                class="m"
                class:on={pickDraft?.provider === p.id && pickDraft?.model === m.id}
                onclick={() => (pickDraft = { provider: p.id, model: m.id })}
                title="stage {m.id} — Save applies it"
              >
                <span>
                  {m.id}{#if m.reasoning === true}<span class="tag">reasoning</span>{/if}{#if p.active && p.model === m.id}<span class="tag on">running</span>{/if}
                </span>
                <span class="dim">
                  {switching === m.id
                    ? "switching…"
                    : [m.context ? ctxText(m.context) : "", rate(m.pricing)]
                        .filter(Boolean)
                        .join(" · ")}
                </span>
              </button>
            {/each}
          </div>
        {:else if !models[p.id]}
          <p class="none">no catalogue loaded</p>
        {:else}
          <p class="none">this provider returned no models</p>
        {/if}
        <p class="note">
          Prices are in / out per 1M tokens. Picking a model on this endpoint switches live and keeps
          the context; picking one on another provider's tab starts a new session. Where a vendor
          publishes no price of its own, the figure is OpenRouter's list price for the same model.
        </p>
        {@const d = stages()}
        <div class="tfoot">
          <p class="note">
            {#if d.model}
              <b>{d.model.id}</b> · {ctxText(d.model.context ?? d.row.context)} ·
              {d.rate || "price not published"} · {d.same
                ? "same endpoint, keeps this session's context"
                : "another provider, so Save starts a new session"}
            {/if}
          </p>
          <div class="row">
            <button class="deny" onclick={() => (modelOpen = false)}>Close</button>
            <button
              onclick={saveModel}
              disabled={!!switching || !pickDraft?.model || (d.same && d.model?.id === activeProvider.model)}
            >
              {switching ? "switching…" : `Save · ${d.model?.id ?? "pick a model"}`}
            </button>
          </div>
        </div>
      {/if}
    </div>
  </div>
{/if}

{#if effortOpen}
  <div
    id="modal"
    onclick={(e) => e.target === e.currentTarget && (effortOpen = false)}
    role="presentation"
  >
    <div class="card wide">
      <div class="mhead">
        <span>thinking effort</span>
        <span class="dim">{activeProvider.model || "—"}</span>
      </div>
      <div class="seg wide" role="group" aria-label="thinking effort">
        {#each EFFORTS as e (e)}
          <button class:on={effort === e} onclick={() => (effort = e)} title={EFFORT_HINT[e]}>
            <span class="gi" aria-hidden="true">{@html EFFORT_ICON[e]}</span>
            {e}
          </button>
        {/each}
      </div>
      <p class="note">{EFFORT_HINT[effort]}</p>
      <dl class="facts">
        <dt>provider</dt>
        <dd>{activeProvider.id || "—"}</dd>
        <dt>model</dt>
        <dd>{activeProvider.model || "—"}</dd>
        <dt>max context</dt>
        <dd>{ctxText(ctxOf)}</dd>
        <dt>price</dt>
        <dd>
          {price
            ? `${perM(Number(price.prompt) * 1e6)} in · ${perM(Number(price.completion) * 1e6)} out per 1M tokens${priceNote}`
            : "not published by this provider"}
        </dd>
      </dl>
      <p class="note">{activeProvider.description || "no description for this provider"}</p>
      {#if activeProvider.off_peak}
        {@const op = activeProvider.off_peak}
        {@const now = offPeakNow(op)}
        <div class="offpeak">
          <div class="mhead">
            <span>off-peak window</span>
            <span class="dim">{now.utc} UTC</span>
          </div>
          <p class="op" class:peak={now.peak}>
            {now.peak ? "peak now — full price" : "off-peak now — half price"}
          </p>
          <dl class="facts">
            <dt>peak hours</dt>
            <dd>{op.peak.map(([a, b]) => `${pad2(a)}:00–${pad2(b)}:00`).join(" · ")} UTC</dd>
            <dt>peak days</dt>
            <dd>Monday to Friday</dd>
            <dt>discount</dt>
            <dd>{Math.round((1 - op.discount) * 100)}% off outside those hours</dd>
          </dl>
          <p class="note">
            {op.note}. <a href={op.docs} target="_blank" rel="noopener noreferrer">pricing</a>
          </p>
        </div>
      {/if}
      <div class="row">
        <button class="deny" onclick={() => (effortOpen = false)}>Close</button>
        <button onclick={applyEffort} disabled={!!switching}>
          {switching ? "applying…" : `apply · ${effort}`}
        </button>
      </div>
    </div>
  </div>
{/if}

<Toasts {toasts} ondismiss={(id) => (toasts = toasts.filter((x) => x.id !== id))} />

{#if schedOpen}
  {@const needle = schedFilter.trim().toLowerCase()}
  {@const shown = needle
    ? scheds.filter((e) =>
        `${e.displayPrompt || ""} ${e.prompt || ""} ${schedWhen(e)}`.toLowerCase().includes(needle),
      )
    : scheds}
  {@const cur = scheds.find((e) => e.id === schedPick)}
  <div
    id="modal"
    onclick={(e) => e.target === e.currentTarget && (schedOpen = false)}
    role="presentation"
  >
    <div class="card settings sched">
      <div class="stabs">
        <button
          class="tab"
          class:on={schedTab === "armed"}
          onclick={() => {
            schedTab = "armed";
            loadSchedules();
          }}>armed · {scheds.length}</button>
        <button
          class="tab"
          class:on={schedTab === "history"}
          onclick={() => {
            schedTab = "history";
            loadSchedHistory();
          }}
          title="armed, cancelled and re-armed tasks from the runtime's event log"
        >history</button>
        <button
          class="tab"
          onclick={() => (schedTab === "history" ? loadSchedHistory() : loadSchedules())}
          title="re-read from the runtime">refresh</button>
      </div>
      <div class="sbody schedbody" class:hist={schedTab === "history"}>
        {#if schedTab === "history"}
          <div class="schedlist">
            {#if schedHistBusy && !schedHist.length}
              <p class="mngempty">
                <span class="spin" aria-hidden="true"></span> reading the event log…
              </p>
            {:else if !schedHist.length}
              <p class="mngempty">no schedule history in this session's event log</p>
            {:else}
              <ul class="mng">
                {#each schedHist as e, i (e.id || i)}
                  <li>
                    <div class="mngname">
                      <b>{schedHistLine(e)}</b>
                      <small>{e.timestamp ? new Date(e.timestamp).toLocaleString() : ""}</small>
                    </div>
                  </li>
                {/each}
              </ul>
            {/if}
          </div>
        {:else}
        <div class="schedlist">
          <input class="mfilter" placeholder="search tasks" bind:value={schedFilter} />
          {#if schedBusy && !scheds.length}
            <p class="mngempty"><span class="spin" aria-hidden="true"></span> reading schedules…</p>
          {:else if schedErr}
            <p class="mngempty">{schedErr}</p>
          {:else if !shown.length}
            <p class="mngempty">
              {needle
                ? `nothing matches “${schedFilter.trim()}”`
                : "no tasks armed — schedule one below, or ask the agent"}
            </p>
          {:else}
            <ul class="mng">
              {#each shown as e (e.id)}
                <li class:sel={e.id === schedPick}>
                  <button class="listrow" onclick={() => (schedPick = e.id)}>
                    <b>{e.displayPrompt || e.prompt || "?"}</b>
                    <span class="state">{schedWhen(e)}</span>
                  </button>
                </li>
              {/each}
            </ul>
          {/if}
        </div>
        <div class="schedside">
          {#if cur}
            <div class="form">
              <label class="sfld">
                <span>task · #{cur.id}</span>
                <input value={cur.displayPrompt || cur.prompt || ""} readonly />
              </label>
              <label class="sfld">
                <span>prompt</span>
                <textarea rows="4" value={cur.prompt || ""} readonly></textarea>
              </label>
              <div class="schedmeta">
                <span><b>run</b> {schedWhen(cur)}</span>
                {#if cur.recurring != null}
                  <span><b>repeats</b> {cur.recurring ? "yes" : "no"}</span>
                {/if}
                {#if cur.selfPaced}<span><b>self-paced</b> the model arms each run</span>{/if}
                {#if cur.tz}<span><b>zone</b> {cur.tz}</span>{/if}
                {#if cur.nextRunAt}
                  <span><b>next</b> {new Date(cur.nextRunAt).toLocaleString()}</span>
                {/if}
              </div>
              <div class="schedacts">
                <button
                  class="linky"
                  onclick={() => beginEdit(cur)}
                  title="drop this task's values into the form; saving cancels this id"
                >edit</button>
                <button
                  class="linky danger"
                  onclick={() => stopSchedule(cur.id)}
                  title="remove this task from the runtime's registry"
                >cancel task #{cur.id}</button>
              </div>
            </div>
          {:else}
            <p class="mngempty">select a task to read its prompt</p>
          {/if}
          <div class="form">
            <label class="sfld">
              <span>new task</span>
              <div class="schedkind">
                <button
                  class:on={!schedNew.once}
                  onclick={() => (schedNew.once = false)}
                  title="repeats, through the runtime's /every"
                >repeat</button>
                <button
                  class:on={schedNew.once}
                  onclick={() => (schedNew.once = true)}
                  title="fires once, through the runtime's /after"
                >once</button>
              </div>
              <input
                bind:value={schedNew.when}
                placeholder={schedNew.once ? "when — e.g. 30m · 14:30" : "when — e.g. 5m · every day 9am"}
                maxlength="80"
              />
              <textarea
                rows="3"
                bind:value={schedNew.prompt}
                placeholder="what to ask on each run"
                maxlength="2000"
              ></textarea>
              <button
                onclick={createSchedule}
                disabled={!schedNew.when.trim() || !schedNew.prompt.trim() || schedCreating}
              >{schedCreating
                ? "scheduling…"
                : schedEditing != null
                  ? `replace #${schedEditing}`
                  : `schedule ${schedNew.once ? "once" : "repeating"}`}</button>
              {#if schedEditing != null}
                <small>
                  editing #{schedEditing} — saving arms this task, then cancels #{schedEditing}
                  (the registry has no in-place edit).
                  <button class="linky" onclick={() => (schedEditing = null)}>discard</button>
                </small>
              {/if}
              <small>
                The runtime parses the time with its own model call and runs the prompt as a
                turn when the task fires.
              </small>
            </label>
          </div>
        </div>
        {/if}
      </div>
    </div>
  </div>
{/if}

{#if settingsOpen}
  <div
    id="modal"
    onclick={(e) => e.target === e.currentTarget && (settingsOpen = false)}
    role="presentation"
  >
    <div class="card settings">
      <div class="stabs">
        {#each [["instructions", "Instructions"], ["skills", "Skills"], ["mcp", "MCP"], ["agents", "Agents"], ["approvals", "Approvals"], ["chat", "Chat"], ["runtime", "Runtime"], ["connection", "Connection"], ["storage", "Storage"], ["about", "About"]] as [k, label] (k)}
          <button
            class="tab"
            class:on={setTab === k}
            onclick={() => {
              setTab = k;
              // The live lists are read when shown, not when the panel opens: a
              // server that died since then must not still look up.
              if (k === "skills" || k === "mcp" || k === "agents") loadManage();
              if (k === "approvals") loadApprovals();
            }}>{label}</button>
        {/each}
      </div>
      <div class="sbody">
        {#if setTab === "instructions"}
          <!-- The one setting the model has to be told rather than configured:
               the same lever as the effort and tool hints, sent as a preamble. -->
          <div class="form">
            <label class="sfld">
              <span>standing instructions</span>
              <textarea
                rows="6"
                maxlength="8192"
                bind:value={instructions}
                placeholder="e.g. answer in bullets; cite the url for every claim; never summarise a table you have not read"
              ></textarea>
              <small>Sent before every message. Kept in this browser — the server stores nothing.</small>
            </label>
            <label class="sfld">
              <span>reply language</span>
              <input maxlength="40" bind:value={language} placeholder="English" />
              <small>Becomes “reply in …”. Empty lets the model choose.</small>
            </label>
          </div>
        {:else if setTab === "skills" || setTab === "mcp"}
          {@const isSkills = setTab === "skills"}
          {@const rows = isSkills ? manage.skills : manage.mcp}
          {@const needle = skillFilter.trim().toLowerCase()}
          {@const shown = needle
            ? rows.filter((r) => `${r.name} ${r.note || ""}`.toLowerCase().includes(needle))
            : rows}
          {@const item = isSkills ? { route: "/skills", key: "name" } : { route: "/mcp", key: "server" }}
          <div class="form">
            <div class="sfld">
              <span>{isSkills ? "available skills" : "mcp servers"}</span>
              <small>
                {#if isSkills}
                  Read from the skills directory. A skill's tools are offered only while it
                  is on — adding one is <code>webrain install skills</code>, which puts it there.
                  Rows from <code>~/.agents/skills</code> are the skills installed for every
                  agent on this machine; this session never loaded them, so they carry no switch.
                {:else}
                  The servers this session attached. A stopped server is why a turn suddenly
                  has no tools; adding one writes it to the runtime's user configuration.
                {/if}
              </small>
            </div>
            <input
              class="mfilter"
              placeholder="filter {rows.length} {isSkills ? "skills" : "servers"}"
              bind:value={skillFilter}
            />
            {#if mngBusy}
              <p class="mngempty"><span class="spin" aria-hidden="true"></span> reading the registry…</p>
            {:else if !shown.length}
              <p class="mngempty">
                {needle
                  ? `nothing matches “${skillFilter.trim()}”`
                  : isSkills
                    ? "no skills installed"
                    : "no servers reported"}
              </p>
            {:else}
              <ul class="mng">
                {#each shown as row (row.name)}
                  {@const on = toggles[`${item.route}:${row.name}`] ?? row.on}
                  <li>
                    <span class="mngname"><b>{row.name}</b>{#if row.note}<small>{row.note}</small>{/if}</span>
                    {#if !isSkills}
                      <button
                        class="mact"
                        onclick={() => removeMcp(row.name)}
                        title="forget this server from the runtime's user config"
                      >remove</button>
                    {/if}
                    <!-- A skill from the cross-tool tree has no switch: the session
                         never loaded it, so a switch here could only fail. -->
                    {#if row.live !== false}
                      <button
                        class="mswitch"
                        class:on
                        onclick={() => flip(item, row)}
                        role="switch"
                        aria-checked={on}
                        aria-label={`${row.name} ${on ? "on" : "off"}`}
                        title={on ? "switch off" : "switch on"}
                      ><i aria-hidden="true"></i></button>
                    {/if}
                  </li>
                {/each}
              </ul>
            {/if}
            {#if isSkills}
              <label class="sfld">
                <span>add one</span>
                <input bind:value={skillNew.name} placeholder="name — e.g. price-watch" maxlength="64" />
                <input bind:value={skillNew.description} placeholder="one line: when to reach for it" maxlength="200" />
                <textarea rows="4" bind:value={skillNew.instructions} placeholder="its instructions"></textarea>
                <button onclick={createSkill} disabled={!skillNew.name.trim()}>create skill</button>
                <small>The file lands in the skills directory; the runtime loads it at session start.</small>
              </label>
            {:else}
              <!-- The config is the runtime's own shape (stdio `command` or a
                   remote `url`), so it is pasted rather than rebuilt as two
                   half-correct forms. -->
              <label class="sfld">
                <span>add one</span>
                <input bind:value={mcpNew.name} placeholder="name — e.g. filesystem" maxlength="64" />
                <textarea rows="5" bind:value={mcpNew.config} spellcheck="false"></textarea>
                <button onclick={createMcp} disabled={!mcpNew.name.trim() || !mcpNew.config.trim()}>add server</button>
                <small>
                  Written to the runtime's user MCP configuration with <code>mcp.config.add</code>,
                  then started in <em>this</em> session with <code>session.mcp.startServer</code> —
                  so its tools are usually available at once. The note under it says which of the
                  two happened.
                </small>
              </label>
            {/if}
            {#if !isSkills}
              <!-- What else a server ships. Prompts and resources are invoked by
                   whoever asks, not only by the model, so each row can put its
                   text in the composer instead of being an inventory line. -->
              {#each [["prompts", "prompts", "/mcp/prompt"], ["resources", "resources", "/mcp/resource"]] as [key, label, route] (key)}
                {#if manage[key].length}
                  <div class="sfld">
                    <span>{label}</span>
                    <ul class="mng">
                      {#each manage[key] as row (row.name)}
                        <li>
                          <span class="mngname">
                            <b>{row.name}</b>
                            {#if row.note}<small>{row.note}</small>{/if}
                            {#if row.args}<small>args: {row.args}</small>{/if}
                          </span>
                          <button class="mact" onclick={() => useMcpItem(route, row)}>use</button>
                        </li>
                      {/each}
                    </ul>
                  </div>
                {/if}
              {/each}
            {/if}
          </div>
        {:else if setTab === "agents"}
          <div class="form">
            <div class="sfld">
              <span>agent definitions</span>
              <small>
                What the runtime can run as or delegate to. The picked one becomes
                this session's agent immediately — <code>session.agent.select</code>
                moves it live, so nothing restarts.
              </small>
            </div>
            {#if mngBusy}
              <p class="mngempty"><span class="spin" aria-hidden="true"></span> reading the registry…</p>
            {:else if !manage.agents.length}
              <p class="mngempty">
                none found — a definition added to the workspace or the user
                configuration appears here, and the model can write one with
                <code>write_agent</code>
              </p>
            {:else}
              {#if manage.agentCurrent}
                <ul class="mng">
                  <li>
                    <span class="mngname">
                      <b>{manage.agentCurrent.title || manage.agentCurrent.name}</b>
                      <small>running now</small>
                    </span>
                    <button class="mact" onclick={() => useAgent("")}>use default</button>
                  </li>
                </ul>
              {/if}
              <ul class="mng">
                {#each manage.agents as row (row.id)}
                  {@const cur = manage.agentCurrent && manage.agentCurrent.id === row.id}
                  <li>
                    <span class="mngname">
                      <b>{row.title || row.name}</b>
                      {#if row.description}<small>{row.description}</small>{/if}
                    </span>
                    {#if row.manual_only}<small class="dim">manual only</small>{/if}
                    {#if cur}
                      <small class="dim">in use</small>
                    {:else}
                      <button class="mact" onclick={() => useAgent(row.name)}>use</button>
                    {/if}
                  </li>
                {/each}
              </ul>
            {/if}
            <label class="sfld">
              <span>add one</span>
              <input bind:value={agentNew.name} placeholder="name — e.g. page-auditor" maxlength="64" />
              <input bind:value={agentNew.description} placeholder="one line: what it is for" maxlength="200" />
              <textarea rows="4" bind:value={agentNew.instructions} placeholder="its instructions: what to do, what to avoid"></textarea>
              <button onclick={createAgent} disabled={!agentNew.name.trim()}>create agent</button>
              <small>
                Written to <code>.github/agents/&lt;name&gt;.md</code>. The list above is
                the runtime's own read, so a definition it refuses shows up as nothing.
              </small>
            </label>
          </div>
        {:else if setTab === "approvals"}
          <div class="form">
            <div class="sfld">
              <span>approved without asking</span>
              <small>
                Tools you answered “always allow” for, keyed
                <code>server:tool</code>. Kept on the server, so a second tab — and
                a turn the model runs on its own — is approved without a card.
                Revoking one means the next call asks again.
              </small>
            </div>
            {#if !autoTools.length}
              <p class="mngempty">none — “always allow” on an approval card adds one</p>
            {:else}
              <ul class="mng">
                {#each autoTools as key (key)}
                  <li>
                    <span class="mngname"><b>{key}</b></span>
                    <button class="mact" onclick={() => toggleAllow(key)}>revoke</button>
                  </li>
                {/each}
              </ul>
            {/if}
            {#if allowAll}
              <small>
                runtime allow-all:
                {[
                  allowAll.active ? "active" : "off",
                  allowAll.autoApproval ? "auto" : "",
                  allowAll.runtimeOverride ? "runtime override" : "",
                ]
                  .filter(Boolean)
                  .join(" · ")}
              </small>
            {/if}
            <button class="mact" onclick={resetApprovals} title="ask the runtime to forget this session's approvals">
              reset session approvals
            </button>
          </div>
        {:else if setTab === "chat"}
          <div class="form">
            <div class="sfld">
              <span>agent mode</span>
              <div class="seg">
                {#each MODES as m (m.id)}
                  <button class:on={mode === m.id} onclick={() => (mode = m.id)} title={m.hint}>{m.id}</button>
                {/each}
              </div>
              <small>{MODES.find((m) => m.id === mode)?.hint}</small>
            </div>
            <div class="sfld">
              <span>thinking effort</span>
              <div class="seg">
                {#each EFFORTS as e (e)}
                  <button class:on={effort === e} onclick={() => (effort = e)}>{e}</button>
                {/each}
              </div>
              <small>Sent as `reasoning_effort` when the provider takes one.</small>
            </div>
            <div class="sfld">
              <span>theme</span>
              <div class="seg">
                {#each THEMES as t (t.id)}
                  <button class:on={theme === t.id} onclick={() => (theme = t.id)} title={t.hint}>{t.label}</button>
                {/each}
              </div>
            </div>
            <label class="tcheck">
              <input type="checkbox" bind:checked={suggest} />
              <span class="box" aria-hidden="true"></span>
              <span>suggest next steps after a turn</span>
            </label>
            <!-- A keyboard is the one preference this page cannot read, so the
                 three keys the composer listens for are captured rather than
                 guessed. Enter stays send and Shift+Enter stays a newline. -->
            <div class="sfld">
              <span>shortcut keys</span>
              {#each KEY_ACTIONS as [id, label, dflt] (id)}
                <div class="krow">
                  <span>{label}</span>
                  <button
                    class="ghost kbd"
                    class:capturing={capturing === id}
                    aria-label={`${label} — press to change`}
                    onclick={(e) => {
                      capturing = id;
                      e.currentTarget.focus();
                    }}
                    onkeydown={(e) => {
                      if (capturing !== id) return;
                      e.preventDefault();
                      keys = { ...keys, [id]: keyName(e) };
                      capturing = "";
                    }}
                  >{capturing === id ? "press a key…" : keys[id] || dflt}</button>
                </div>
              {/each}
              <small>
                Tab completes a <code>/</code>, <code>@</code> or <code>#</code> name into the
                field and leaves it there; Enter is what runs it. Enter and Shift+Enter are fixed.
              </small>
            </div>
            <div class="sfld">
              <span>reply rendering</span>
              <div class="seg">
                <button class:on={!rawHtml} onclick={() => { rawHtml = false; pushHints(); }}>markdown</button>
                <button class:on={rawHtml} onclick={() => { rawHtml = true; pushHints(); }}>html</button>
              </div>
              <small>
                Markdown is what most models write. A model that answers in HTML — Gemini and
                some OpenRouter endpoints do — is mangled by a parser, so pick html for those.
                Both paths are sanitised with the same list; this changes how a reply is drawn,
                never what the page will run.
              </small>
            </div>
          </div>
        {:else if setTab === "connection"}
          <dl class="facts">
            <dt>provider</dt><dd>{activeProvider.id || "—"}</dd>
            <dt>model</dt><dd>{activeProvider.model || "—"}</dd>
            <dt>base url</dt><dd>{activeProvider.base_url || "—"}</dd>
            <dt>agent mode</dt><dd>{mode}</dd>
            <dt>tools</dt><dd>{toolsSel.length + builtinOnCount} of {toolRows.length + builtinAll.length} preferred</dd>
          </dl>
        {:else if setTab === "runtime"}
          <!-- Everything here changes the *session*, which is built once per
               runtime, so the server reports when a save needs a restart
               instead of pretending a checkbox reached a live conversation. -->
          <div class="form">
            <label class="tcheck">
              <input type="checkbox" bind:checked={rt.memory} />
              <span class="box" aria-hidden="true"></span>
              <span>remember across conversations</span>
            </label>
            <label class="tcheck">
              <input type="checkbox" bind:checked={rt.session_store} />
              <span class="box" aria-hidden="true"></span>
              <span>keep a session store — the todo list lives there</span>
            </label>
            <label class="tcheck">
              <input type="checkbox" bind:checked={rt.allow_agents} />
              <span class="box" aria-hidden="true"></span>
              <span>let the agent delegate to sub-agents</span>
            </label>
            <label class="tcheck">
              <input type="checkbox" bind:checked={rt.parallel_tools} />
              <span class="box" aria-hidden="true"></span>
              <span>let one turn ask for several tools at once</span>
            </label>
            <label class="tcheck">
              <input type="checkbox" bind:checked={rt.citations} />
              <span class="box" aria-hidden="true"></span>
              <span>ask for citations — an answer lists the sources it used</span>
            </label>
            <label class="sfld">
              <span>models the runtime may use</span>
              <input type="text" placeholder="empty = whatever the provider serves" bind:value={rt.allowed_models} />
              <small>Comma-separated. A name outside the list is refused when the session is built, not mid-turn.</small>
            </label>
            <label class="sfld">
              <span>completion budget</span>
              <input type="number" min="1" max="200000" bind:value={rt.max_output_tokens} />
              <small>Tokens reserved per reply. Some providers bill the reservation.</small>
            </label>
            <label class="sfld">
              <span>turn timeout (seconds)</span>
              <input type="number" min="1" max="3600" bind:value={rt.timeout_secs} />
              <small>Applies to the next turn; nothing is rebuilt for it.</small>
            </label>
            <label class="sfld">
              <span>compact history at (% of context)</span>
              <input type="number" min="30" max="80" bind:value={rt.compact_at} />
              <small>Rewrites older turns instead of letting the window fill; blocks 15 points later.</small>
            </label>
            <div class="sfld">
              <span>session reasoning effort</span>
              <div class="seg wide" role="group" aria-label="session reasoning effort">
                <button class:on={!rt.effort} onclick={() => (rt.effort = "")} title="the runtime's own default">—</button>
                {#each EFFORTS as e (e)}
                  <button class:on={rt.effort === e} onclick={() => (rt.effort = e)}>{e}</button>
                {/each}
              </div>
              <small>Given to the session itself, so sub-agents inherit it; the composer chip still wins per turn.</small>
            </div>
            <label class="sfld">
              <span>standing instructions</span>
              <textarea rows="4" bind:value={rt.instructions} placeholder="e.g. always cite the URL a claim came from"></textarea>
              <small>Applied by the runtime to every turn — no tokens spent re-sending it.</small>
            </label>
            <div class="sfld">
              <span>permission mode</span>
              <div class="seg wide" role="group" aria-label="runtime permission mode">
                {#each [["manual", "ask me"], ["assisted", "assisted"], ["allow-all", "allow all"]] as [v, label] (v)}
                  <button class:on={pmode === v} onclick={() => setPmode(v)} title={v}>{label}</button>
                {/each}
              </div>
              <small>
                The runtime's own policy, not this page's. <b>ask me</b> sends every request here; <b>allow all</b>
                approves tools, paths and URLs without asking anyone.
              </small>
            </div>
            <label class="tcheck">
              <input type="checkbox" bind:checked={rtDefault} />
              <span class="box" aria-hidden="true"></span>
              <span>also make this the default every new chat starts from</span>
            </label>
            <div class="sfld">
              <button class="linky" onclick={saveSettings}>save runtime settings</button>
              {#if rtSaved}<small>{rtSaved}</small>{/if}
            </div>
            <small>
              {rtOwn
                ? "These belong to this conversation. A chat that never saved its own takes settings.json."
                : "This chat saved nothing yet — it is running the defaults in settings.json."}
              Stored in the chat database, not in this browser.
            </small>
          </div>
        {:else if setTab === "storage"}
          <dl class="facts">
            <dt>conversations</dt><dd>{convos.length}</dd>
            <dt>database</dt><dd>WEBRAIN_CHAT_DB, else the webrain vault dir</dd>
            <dt>uploads</dt><dd>%TEMP%\webrain-chat\&lt;conversation&gt;\</dd>
            <dt>this page</dt><dd>settings live in localStorage; nothing here is sent to a server</dd>
          </dl>
        {:else}
          <dl class="facts">
            <dt>build</dt><dd>webrain chat --serve</dd>
            <dt>routes</dt>
            <dd>/events /turn /permission /answer /sessions /fork /catalog /search /attach /providers /settings /todos /jobs /fleet /tasks /agents</dd>
            <dt>secrets</dt><dd>never stored — a provider row keeps the env var name</dd>
          </dl>
          <h3 class="sub-h">keys</h3>
          <dl class="facts">
            <dt>Enter</dt><dd>send · Shift+Enter a new line · Alt+Enter queue behind a running turn · Ctrl+Enter stop it and send</dd>
            <dt>Esc</dt><dd>close a menu or dialog · discard a recording</dd>
            <dt>/ @ #</dt><dd>commands, skills, tools — the menus above the composer; <kbd>Tab</kbd> fills the name, <kbd>Enter</kbd> runs it</dd>
            <dt>Ctrl K</dt><dd>search every stored message — each word matches on its own, ↑↓ move · ↵ opens</dd>
          </dl>
          <button class="linky danger" onclick={resetSettings}>reset every setting</button>
        {/if}
      </div>
    </div>
  </div>
{/if}

{#if asksIn.length}
  <div id="modal">
    <div class="card" use:trap>
      <h2>
        webrain asks
        {#if asksIn.length > 1}<span class="queued">{asksIn.length - 1} more queued</span>{/if}
      </h2>
      <p class="q">{asksIn[0].question}</p>
      {#if asksIn[0].choices?.length}
        <div class="row choices">
          {#each asksIn[0].choices as c (c)}
            <button class="deny" onclick={() => answerAsk(c, false)}>{c}</button>
          {/each}
        </div>
      {/if}
      {#if asksIn[0].allow_freeform !== false}
        <div class="row">
          <input
            class="answer"
            bind:value={freeAnswer}
            placeholder="type an answer, Enter sends"
            onkeydown={(e) => {
              if (e.key === "Enter") answerAsk(freeAnswer, true);
            }}
          />
          <button onclick={() => answerAsk(freeAnswer, true)}>Send</button>
        </div>
      {/if}
    </div>
  </div>
{/if}

<style>
  /* ── design system ─────────────────────────────────────────────────────
     One place defines a colour, a step, a radius. Everything below consumes
     these; no component invents a value. */
  /* ── Material 3 system ─────────────────────────────────────────────────
     A dark scheme seeded from webrain's mint, not M3's default violet: every
     neutral below is tinted with the primary hue, which is what makes an M3
     surface read as one material instead of grey boxes.
     Roles, not colours: components ask for `surface-container-high`, never
     `#1a231e`. Legacy names (--bg/--panel/--line/…) alias the roles so nothing
     below this block has to know the scheme changed. */
  :global(:root) {
    /* primary — the signal: live state, links, focus, the caret */
    --primary: #4edea3;
    --on-primary: #00382a;
    --primary-container: #00523f;
    --on-primary-container: #7bf8c6;
    /* surfaces — elevation in M3 is a tone, not a shadow */
    --surface: #0c1210;
    --surface-container-lowest: #080d0b;
    --surface-container-low: #101714;
    --surface-container: #141c18;
    --surface-container-high: #1a231e;
    --surface-container-highest: #212b25;
    --on-surface: #dfe7e2;
    --on-surface-variant: #9aa8a0;
    --outline: #6f7d75;
    --outline-variant: #232c27;
    /* secondary / tertiary */
    --secondary-container: #1f3a30;
    --on-secondary-container: #b8d9c9;
    --tertiary: #e8c268; /* warnings, queued work */
    /* One hue per composer sigil, so `/` `#` `@` are three colours everywhere
       they are drawn — the field's tint and the menu's badge read the same
       token. Kept beside the roles because a theme that changes one has to
       change the other two, or mint and cyan collide. */
    --m-cmd: #4edea3;
    --m-tool: #7fd3ff;
    /* Violet, not the amber this used to be: amber sat next to the mint tint and
       read as a warning highlight, and `--error` already owns peach. */
    --m-skill: #c3a6ff;
    --error: #ffb4a9;
    --on-error-container: #ffdad5;
    --error-container: #3d1512;
    /* state layers — M3 interaction feedback, applied as an overlay */
    --state-hover: #ffffff0f;
    --state-focus: #ffffff1a;
    --state-press: #ffffff24;

    /* legacy aliases: old rules pick up the new scheme for free */
    --bg: var(--surface);
    --panel: var(--surface-container);
    --line: var(--outline-variant);
    --rule: var(--outline-variant);
    --text: var(--on-surface);
    --dim: var(--on-surface-variant);
    --faint: #6f7d75;
    --accent: var(--primary);
    --warn: var(--tertiary);
    --bad: var(--error);

    /* shape scale */
    --shape-xs: 4px; --shape-sm: 8px; --shape-md: 12px; --shape-lg: 16px; --shape-full: 999px;
    --r1: var(--shape-sm); --r2: var(--shape-md);

    /* one chevron for every collapsed/expanded control */
    --chev: url("data:image/svg+xml,%3Csvg xmlns='http://www.w3.org/2000/svg' viewBox='0 0 24 24' fill='none' stroke='%23000' stroke-width='3' stroke-linecap='round' stroke-linejoin='round'%3E%3Cpath d='M9 5l7 7-7 7'/%3E%3C/svg%3E");

    /* motion: two durations and one emphasised curve, nothing ad hoc */
    --motion-short: 150ms;
    --motion-medium: 250ms;
    --fast: var(--motion-short);
    --ease: cubic-bezier(0.2, 0, 0, 1);

    /* Spacing rhythm: one scale, ~25% more air than a dense terminal would take.
       Luxury here is space and target size, not decoration. */
    --s1: 5px; --s2: 10px; --s3: 14px; --s4: 20px; --s5: 26px; --s6: 32px;

    /* Three type roles, and no webfonts: the page makes zero network requests,
       which is worth more than a downloaded face. `--display` is a serif and is
       used twice — the wordmark and the empty state. Everything structural is
       `--mono`, because this is a log, not an article. Body text is the OS UI
       face, which is the one thing that must stay comfortable for paragraphs. */
    --mono: ui-monospace, "Cascadia Mono", "Segoe UI Mono", "SF Mono", Menlo, Consolas, monospace;
    --display: "Iowan Old Style", "Palatino Linotype", Palatino, "Book Antiqua", Georgia, serif;
    --scroll-thumb: #2a3630;
    color-scheme: dark;
  }

  /* ── palettes ──────────────────────────────────────────────────────────
     A theme overrides the role map and nothing else — no component below this
     point knows a theme exists. `mint` is the :root block above, so it costs no
     rule at all; the three below are the ones people already read code in. */
  :global(:root[data-theme="dark"]) {
    --primary: #4daafc; --on-primary: #08213a;
    --primary-container: #0e4a73; --on-primary-container: #b8ddfb;
    --surface: #1e1e1e;
    --surface-container-lowest: #161617;
    --surface-container-low: #252526;
    --surface-container: #2a2a2b;
    --surface-container-high: #333333;
    --surface-container-highest: #3c3c3c;
    --on-surface: #d4d4d4; --on-surface-variant: #9d9d9d;
    --outline: #6e6e6e; --outline-variant: #3c3c3c;
    --secondary-container: #1f3347; --on-secondary-container: #b8d4ea;
    --tertiary: #d7ba7d; --error: #f48771;
    --m-cmd: #4daafc; --m-tool: #4ec9b0; --m-skill: #b48ee8;
    --on-error-container: #ffd7cf; --error-container: #5a1d1d;
    --faint: #6e6e6e; --scroll-thumb: #424242;
  }
  :global(:root[data-theme="monokai"]) {
    --primary: #a6e22e; --on-primary: #1f2400;
    --primary-container: #3c4a10; --on-primary-container: #d7f59a;
    --surface: #272822;
    --surface-container-lowest: #1e1f1c;
    --surface-container-low: #2e2f29;
    --surface-container: #33342d;
    --surface-container-high: #3b3c34;
    --surface-container-highest: #44453c;
    --on-surface: #f8f8f2; --on-surface-variant: #b6b8a8;
    --outline: #7c7f6d; --outline-variant: #3b3c34;
    --secondary-container: #4a2340; --on-secondary-container: #f9a8c4;
    --tertiary: #fd971f; --error: #ff6188;
    --m-cmd: #a6e22e; --m-tool: #66d9ef; --m-skill: #ae81ff;
    --on-error-container: #ffd6e2; --error-container: #4d1024;
    --faint: #7c7f6d; --scroll-thumb: #4a4b41;
  }
  :global(:root[data-theme="light"]) {
    --primary: #0060b0; --on-primary: #ffffff;
    --primary-container: #cfe6fb; --on-primary-container: #062d4d;
    --surface: #ffffff;
    --surface-container-lowest: #f4f4f5;
    --surface-container-low: #f7f7f8;
    --surface-container: #f3f3f4;
    --surface-container-high: #ebebec;
    --surface-container-highest: #e2e2e4;
    --on-surface: #2b2b2b; --on-surface-variant: #5f5f63;
    --outline: #8e8e93; --outline-variant: #dcdcdf;
    --secondary-container: #dbe9f7; --on-secondary-container: #123a5c;
    --tertiary: #8a5300; --error: #b3261e;
    --m-cmd: #0060b0; --m-tool: #0f766e; --m-skill: #6d4aa8;
    --on-error-container: #410e0b; --error-container: #fbe2e0;
    /* the M3 state layers are white alpha; on white they have to be black */
    --state-hover: #0000000f; --state-focus: #0000001a; --state-press: #00000024;
    --faint: #77777c; --scroll-thumb: #c9c9cd;
    color-scheme: light;
  }
  :global(*) { box-sizing: border-box; }
  :global(body) { margin: 0; background: var(--bg); color: var(--text); }
  /* `100vh` on a phone is the *largest* viewport, so the composer and the last
     line of the transcript sat under the URL bar and the strip below showed the
     page background instead of the theme's surface. `dvh` follows the bar. */
  :global(body, #app) { height: 100vh; height: 100dvh; background: var(--bg); }
  :global(#app) { display: grid; grid-template-rows: auto 1fr; overflow: hidden;
    position: relative; }
  :global(#app) {
    font: 15px/1.65 ui-sans-serif, "Segoe UI Variable Text", "Segoe UI", system-ui, sans-serif;
  }
  :global(:focus-visible) { outline: 2px solid var(--primary); outline-offset: 2px; }
  :global(::selection) { background: var(--primary-container); color: var(--on-surface); }

  /* Slim scrollbars: the default trough on a near-black page is the one piece of
     chrome that looked foreign. The thumb is a token so the light theme does not
     inherit a dark one. */
  :global(*) { scrollbar-width: thin; scrollbar-color: var(--scroll-thumb) transparent; }
  :global(::-webkit-scrollbar) { width: 10px; height: 10px; }
  :global(::-webkit-scrollbar-track) { background: transparent; }
  :global(::-webkit-scrollbar-thumb) { background: var(--scroll-thumb); border-radius: 8px; border: 2px solid var(--bg); }
  :global(::-webkit-scrollbar-thumb:hover) { background: var(--outline); }
  :global(::-webkit-scrollbar-corner) { background: transparent; }

  /* ── top app bar ───────────────────────────────────────────────────────
     One 44px strip: wordmark, a state pill, two live numbers. The rest of the
     instrumentation moved to the right rail, where it can be read without a
     header growing and re-flowing the transcript under it. */
  .topbar { display: flex; align-items: center; gap: var(--s2); height: 44px;
    padding: 0 var(--s4); background: var(--surface-container-low);
    border-bottom: 1px solid var(--outline-variant); position: relative; }
  .wordmark { font-family: var(--display); font-size: 15px; color: var(--on-surface);
    margin-right: var(--s2); white-space: nowrap; }
  .wordmark i { font-style: normal; color: var(--primary); margin-left: 0.4em;
    font-family: var(--mono); font-size: 10px; text-transform: uppercase; letter-spacing: 0.24em; }
  .grow { flex: 1; }
  .state { font-family: var(--mono); font-size: 10px; text-transform: uppercase;
    letter-spacing: 0.16em; color: var(--on-surface-variant); border-radius: var(--shape-full);
    padding: 2px var(--s2); background: var(--surface-container-high); white-space: nowrap; }
  .state.running { color: var(--on-secondary-container); background: var(--secondary-container); }
  .state.error, .state.ended { color: var(--error); background: var(--error-container); }
  /* The indeterminate bar under the app bar. Its track is the border the bar
     already draws, so a turn starting cannot shift anything by a pixel. */
  .loadbar { position: absolute; left: 0; right: 0; bottom: -1px; height: 2px;
    overflow: hidden; pointer-events: none; }
  .loadbar i { position: absolute; inset: 0 auto 0 0; width: 40%; border-radius: var(--shape-full);
    background: var(--primary); animation: glide 1.5s var(--ease) infinite; }
  .meter-inline { display: inline-flex; align-items: baseline; gap: 3px; font-family: var(--mono);
    font-size: 11px; color: var(--on-surface); font-variant-numeric: tabular-nums; }
  .meter-inline u { text-decoration: none; color: var(--faint); font-size: 9px;
    text-transform: uppercase; letter-spacing: 0.12em; }
  .icon { background: none; border: 0; color: var(--on-surface-variant); border-radius: var(--shape-full);
    width: 2rem; height: 2rem; min-height: 0; padding: 0; font: inherit; font-size: 14px; line-height: 1;
    display: grid; place-items: center; cursor: pointer; flex: 0 0 auto;
    transition: background var(--motion-short) var(--ease), color var(--motion-short) var(--ease); }
  .icon:hover { background: var(--state-hover); color: var(--primary); }

  /* ── the deck: rail | transcript | instruments ──────────────────────────
     Three columns, one scroller. The rails are navigation and instrumentation
     — context for the thing you are actually doing, which is reading. */
  .deck { position: relative; display: grid;
    grid-template-columns: var(--rail-w, 16rem) minmax(0, 1fr) var(--inst-w, 15rem);
    min-height: 0; overflow: hidden; }
  .deck:not(.open) { grid-template-columns: minmax(0, 1fr) var(--inst-w, 15rem); }
  .deck:not(.open) .rail { display: none; }

  /* The rails are as wide as you drag them. One number per side, held in a CSS
     var so the grid, the composer's offset and the handles cannot disagree. */
  .grip { position: absolute; top: 0; bottom: 0; width: 9px; z-index: 6;
    cursor: col-resize; touch-action: none; }
  .grip::after { content: ""; position: absolute; top: 0; bottom: 0; left: 4px; width: 1px;
    background: transparent; transition: background var(--motion-short) var(--ease); }
  .grip:hover::after, .grip:focus-visible::after, .grip:active::after { background: var(--primary); }
  .grip:focus-visible { outline: none; }
  .grip.l { left: calc(var(--rail-w, 16rem) - 4px); }
  .grip.r { right: calc(var(--inst-w, 15rem) - 4px); }
  .deck:not(.open) .grip.l { display: none; }

  main { position: relative; overflow-y: auto; min-height: 0; scrollbar-gutter: stable;
    /* The field floats over the bottom of this column, so the transcript has to
       end above it — the height is measured, not guessed. */
    padding: var(--s2) clamp(1rem, 4vw, 3rem) calc(var(--composer-h, 8rem) + var(--s3)) 3.4rem;
    background: var(--surface); }

  /* The spine. One hairline the whole transcript hangs off: every row hangs a
     tick on it, a failed tool turns its tick red, and the ticks are the only
     thing on the page that is not text. This is the anchor — cover the wordmark
     and the spine still says "a log you are watching, not a chat you are in". */
  main::before { content: ""; position: absolute; top: 0; bottom: 0; left: 2.3rem;
    width: 1px; background: var(--outline-variant); }

  .rail { order: -1; display: flex; flex-direction: column; overflow-y: auto;
    background: var(--surface-container-low); padding: var(--s3) var(--s2);
    border-right: 1px solid var(--outline-variant); font-size: 12px; }
  .inst { overflow-y: auto; background: var(--surface-container-low);
    padding: var(--s3); border-left: 1px solid var(--outline-variant);
    font-family: var(--mono); font-size: 11px; }
  .side-h { color: var(--faint); font-family: var(--mono); font-size: 9px; font-weight: 600;
    letter-spacing: 0.18em; text-transform: uppercase; margin: var(--s4) 0 var(--s2); }
  .side-h:first-child { margin-top: 0; }

  /* Compose sits above the thread list, where a mail client puts it. */
  .newchat { display: flex; align-items: center; justify-content: center; gap: var(--s2);
    margin: 0 0 var(--s2); padding: var(--s2) var(--s3); border-radius: var(--shape-full);
    background: var(--surface-container-high); color: var(--on-surface); font-size: 12.5px; }
  .newchat:hover { background: var(--surface-container-highest); }
  .newchat .gi { color: var(--primary); }
  /* Only painted when a turn has more rows than the window holds. */
  .loadearlier { display: block; margin: var(--s2) auto var(--s3); padding: var(--s1) var(--s3);
    border-radius: var(--shape-full); background: var(--surface-container-high);
    color: var(--on-surface-variant); font-size: 11px; }
  .loadearlier:hover { color: var(--on-surface); }

  /* A readout, not a card: label left, value right, tabular numerals. */
  .instbtn { display: none; }
  .readout { display: grid; grid-template-columns: auto 1fr; gap: 3px var(--s2); margin: 0; }
  .readout :global(dt) { color: var(--faint); text-transform: uppercase; font-size: 9px; letter-spacing: 0.12em; }
  .readout :global(dd) { margin: 0; text-align: right; font-variant-numeric: tabular-nums;
    overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }

  /* List items: shape-medium, hover = state layer, selected = secondary container. */
  .convo { display: grid; gap: 1px; width: 100%; text-align: left; font: inherit; cursor: pointer;
    background: none; color: var(--on-surface); border: 0; border-radius: var(--shape-md);
    padding: var(--s2) var(--s3); margin-bottom: 2px;
    transition: background var(--motion-short) var(--ease); }
  .convo:hover { background: var(--state-hover); }
  /* Selected is a tone and a tick, not a mint pill: a rail full of green pills
     reads as buttons, and this list is a list. */
  .convo.on { background: var(--surface-container-high); color: var(--on-surface);
    box-shadow: inset 2px 0 0 var(--primary); }
  .convo.reading { background: var(--surface-container); }
  .convo .title { overflow: hidden; text-overflow: ellipsis; white-space: nowrap; min-width: 0; }
  .convo .meta { color: var(--faint); font-size: 11px; font-family: var(--mono);
    white-space: nowrap; overflow: hidden; text-overflow: ellipsis; }
  /* Where the work is. Two tabs share one live session, so the row that carries
     the running turn is marked even when it is not the row this tab is showing. */
  .convo.run .title { color: var(--on-surface); }
  .rundot { display: inline-block; width: 6px; height: 6px; margin-right: 6px;
    border-radius: 50%; vertical-align: middle; background: var(--tertiary);
    animation: runpulse 1.4s ease-in-out infinite; }
  @keyframes runpulse { 50% { opacity: 0.25; } }
  @media (prefers-reduced-motion: reduce) { .rundot { animation: none; } }

  .turn { background: var(--surface-container); border-radius: var(--shape-sm);
    padding: var(--s2) var(--s3); margin-bottom: var(--s2); }
  .turn .n { color: var(--faint); display: flex; gap: var(--s2); align-items: baseline; }
  .turn .n span { color: var(--primary); font-variant-numeric: tabular-nums; }
  .turn dl { margin: var(--s1) 0 0; display: grid; grid-template-columns: auto 1fr; gap: 1px var(--s2); }
  .turn :global(dt) { color: var(--faint); }
  .turn :global(dd) { margin: 0; text-align: right; font-variant-numeric: tabular-nums; }

  .banner { display: flex; align-items: center; gap: var(--s2); border-radius: var(--shape-sm);
    background: var(--surface-container-high); color: var(--tertiary); padding: var(--s2) var(--s3);
    margin-bottom: var(--s3); font-size: 12px; font-family: var(--mono); }
  .banner button { background: none; border: 0; color: var(--tertiary); border-radius: var(--shape-full);
    font: inherit; font-size: 11px; padding: 0 var(--s2); min-height: 1.6rem; cursor: pointer; }
  /* A dead tool server is not a hint, it is the reason the turn cannot work. */
  .banner.bad { color: var(--error); background: var(--error-container); }
  .banner.bad button { color: var(--on-error-container); }
  .banner.bad b { font-weight: 600; }

  /* ── transcript rows ───────────────────────────────────────────────────
     A rule separates, the tick on the spine identifies, and the role is the
     only thing that changes colour. Nothing floats and nothing is boxed: on a
     page that streams, a card per message is a wall of boxes. */
  .msg, .tool, .act, .think, .usage, .note, .steps, .evidence, .next { position: relative; }
  /* The transcript keeps up to 120 rows of tool cards, and off-screen ones still
     cost layout. `content-visibility: auto` skips everything outside the
     viewport; `contain-intrinsic-size: auto 3rem` seeds the placeholder with a
     collapsed-card height and then remembers the real one, so the scroll height
     the pinned-to-bottom logic reads does not jump. Messages are left out: their
     height is what a reader scrolls by, and a guess there is felt. */
  .tool, .act, .think, .usage, .note, .steps { content-visibility: auto;
    contain-intrinsic-size: auto 3rem; }
  .msg { border-top: 1px solid var(--rule); padding: var(--s4) 0; margin: 0;
    white-space: pre-wrap; word-break: break-word; animation: rise var(--motion-short) var(--ease); }
  .msg::after { content: ""; position: absolute; left: -1.32rem; top: calc(var(--s4) + 3px);
    width: 7px; height: 7px; border-radius: 50%; background: var(--outline);
    box-shadow: 0 0 0 3px var(--surface); }
  /* Your turn is a block, the answer is the page (VS Code's own changelog found
     readers could not tell the two apart). The negative margin keeps the text on
     the same left edge as the answer, so the spine still lines up. */
  .msg.user { background: var(--surface-container-low); border-radius: var(--shape-sm);
    padding: var(--s4) var(--s3); margin-inline: calc(-1 * var(--s3)); }
  .msg.user::after { left: calc(-1.32rem + var(--s3)); }
  .msg.assistant::after { background: var(--primary); }
  .msg.user::after { background: var(--on-surface-variant); }
  .msg.err { color: var(--error); }
  .msg.err::after { background: var(--error); }
  .msg .md { white-space: normal; }
  .who { display: flex; align-items: center; gap: var(--s2); color: var(--faint);
    font-family: var(--mono); font-size: 9px; text-transform: uppercase;
    letter-spacing: 0.2em; margin-bottom: var(--s2); }
  .msg.assistant .who { color: var(--primary); }
  .linky:hover { color: var(--primary); background: var(--state-hover); }
  .copy { float: right; background: none; border: 0; color: var(--faint); border-radius: var(--shape-full);
    padding: 0 var(--s2); font: inherit; font-size: 10px; text-transform: uppercase;
    letter-spacing: 0.12em; cursor: pointer; min-height: 0;
    transition: color var(--motion-short) var(--ease); }
  .copy:hover { color: var(--primary); background: var(--state-hover); }
  /* What you attached, in the message rather than in the composer: a thumbnail
     that is also the download. The link is wrapped as a block so the caption
     sits under the picture at the same width. */
  .shots { display: flex; flex-wrap: wrap; gap: var(--s2); margin: 0 0 var(--s2); }
  .shot { display: grid; gap: 2px; justify-items: start; max-width: 15rem;
    text-decoration: none; color: var(--faint); }
  .shot img { display: block; max-width: 15rem; max-height: 12rem; border-radius: var(--shape-sm);
    border: 1px solid var(--outline-variant); background: var(--surface-container-high); }
  .shot:hover img { border-color: var(--primary); }
  .shot .cap { font-family: var(--mono); font-size: 9px; letter-spacing: 0.04em;
    max-width: 15rem; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
  .shot .doc { display: grid; place-items: center; min-width: 7rem; min-height: 4rem;
    padding: var(--s2); border-radius: var(--shape-sm); border: 1px solid var(--outline-variant);
    background: var(--surface-container-high); font-family: var(--mono); font-size: 10px;
    text-transform: uppercase; letter-spacing: 0.1em; color: var(--on-surface-variant); }
  .shot:hover .doc { border-color: var(--primary); color: var(--primary); }

  /* markdown */
  .md :global(p) { margin: 0 0 var(--s2); }
  .md :global(p:last-child) { margin-bottom: 0; }
  .md :global(h1), .md :global(h2), .md :global(h3) { font-family: var(--display);
    font-size: 1.02em; margin: var(--s4) 0 var(--s2); letter-spacing: -0.01em; font-weight: 600; }
  .md :global(h1) { font-size: 1.16em; }
  .md :global(ul), .md :global(ol) { margin: 0 0 var(--s2); padding-left: 1.4em; }
  /* A scraped tool name or a url is one unbreakable token; without this a long
     one pushed the whole transcript into horizontal scroll. */
  .md :global(li), .md :global(p), .md :global(td) { overflow-wrap: anywhere; }
  .md :global(code) { overflow-wrap: anywhere; }
  .md :global(li) { margin: 2px 0; }
  /* A list inside a list is the one place markdown indents itself, so it needs no
     extra left padding — only its own spacing, or the nested rows float. */
  .md :global(li) > :global(ul), .md :global(li) > :global(ol) { margin: var(--s1) 0 0; }
  .md :global(li) > :global(p) { margin: 0 0 var(--s1); }
  .md :global(li::marker) { color: var(--faint); }
  .md :global(a) { color: var(--primary); text-underline-offset: 3px;
    text-decoration-color: var(--outline); }
  .md :global(a:hover) { text-decoration-color: var(--primary); }
  .md :global(code) { background: var(--surface-container-highest); border-radius: var(--shape-xs);
    padding: 1px 5px; font-family: var(--mono); font-size: 0.9em; }
  .md :global(pre) { background: var(--surface-container-highest); border-radius: var(--shape-sm);
    padding: var(--s3); overflow-x: auto; margin: 0 0 var(--s2); white-space: pre;
    font-family: var(--mono); font-size: 12.5px; }
  .md :global(pre code) { background: none; padding: 0; }
  /* A code block is read, not skimmed: room between lines and two-space tabs, so
     indentation lines up for every language without a highlighter. */
  .md :global(.code pre) { line-height: 1.55; tab-size: 2; }
  .md :global(.code) { border-radius: var(--shape-sm); margin: 0 0 var(--s2); overflow: hidden;
    background: var(--surface-container-highest); }
  .md :global(.code .bar) { display: flex; align-items: center; justify-content: space-between;
    padding: 2px var(--s3); background: var(--surface-container); color: var(--on-surface-variant);
    font-family: var(--mono); font-size: 10px; text-transform: uppercase; letter-spacing: 0.14em; }
  .md :global(.code-copy) { background: none; border: 0; color: var(--on-surface-variant);
    border-radius: var(--shape-full); font: inherit; font-size: 10px; padding: 0 var(--s2);
    min-height: 0; cursor: pointer; }
  .md :global(.code-copy:hover) { color: var(--primary); }
  .md :global(.code pre) { margin: 0; border-radius: 0; background: none; }
  .md :global(blockquote) { margin: 0 0 var(--s2); padding-left: var(--s3);
    border-left: 2px solid var(--primary-container); color: var(--dim); }
  /* An image in a reply is content, not an icon: full width of the column up to
     its own size, rounded, and it opens on click (the delegated listener below
     turns a click on one into a new tab). */
  .md :global(img) { display: block; max-width: 100%; height: auto; margin: var(--s2) 0;
    border-radius: var(--shape-sm); border: 1px solid var(--outline-variant);
    background: var(--surface-container-high); cursor: zoom-in; }
  .md :global(img:hover) { border-color: var(--primary); }
  .md :global(a img) { border-color: transparent; }
  /* A framed picture — `![]()`, a link to an image, or a path to one on this
     machine — is capped: a 1080×1920 screenshot is a screen and a half tall, and
     an answer is read, not scrolled through. The caption under it is the file, so
     the frame never claims to be something it is not. */
  .md :global(figure.fig img) { max-height: 22rem; width: auto; max-width: 100%; }
  .md :global(figure.fig figcaption) { font-family: var(--mono); font-size: 10px;
    overflow: hidden; text-overflow: ellipsis; white-space: nowrap; max-width: 100%; }
  /* ── html5 replies ─────────────────────────────────────────────────────
     In `html` mode the model lays the answer out itself. Inline `style` is
     stripped by the sanitiser — `position:fixed;inset:0` over the approval card
     is a real attack, not a hypothetical — so these classes are the whole
     stylesheet a reply can reach, and the prompt tells the model they exist.
     Everything a model is likely to reach for unasked (p, h1-h3, lists, code,
     pre, tables, blockquote, img) is already covered by the `.md` rules above. */
  .md :global(hr) { border: 0; border-top: 1px solid var(--rule); margin: var(--s3) 0; }
  .md :global(small) { color: var(--faint); font-size: 11px; }
  .md :global(kbd) { font-family: var(--mono); font-size: 10.5px; border: 1px solid var(--outline-variant);
    border-bottom-width: 2px; border-radius: var(--shape-xs); padding: 0 4px; color: var(--on-surface-variant); }
  .md :global(mark) { background: color-mix(in srgb, var(--primary) 24%, transparent); color: inherit;
    border-radius: 2px; padding: 0 2px; }
  .md :global(details) { border-left: 2px solid var(--outline-variant); padding-left: var(--s3); margin: 0 0 var(--s2); }
  .md :global(summary) { color: var(--on-surface-variant); cursor: pointer; }
  .md :global(figure) { margin: 0 0 var(--s2); }
  .md :global(figcaption) { color: var(--faint); font-size: 11px; margin-top: 4px; }
  .md :global(progress) { width: 100%; height: 6px; accent-color: var(--primary);
    border-radius: var(--shape-full); background: var(--surface-container-high); }
  .md :global(.card) { background: var(--surface-container); border-radius: var(--shape-md);
    padding: var(--s3); margin: 0 0 var(--s2); }
  .md :global(.grid) { display: grid; grid-template-columns: repeat(auto-fit, minmax(8.5rem, 1fr));
    gap: var(--s2); margin: 0 0 var(--s2); }
  .md :global(.grid .card) { margin: 0; }
  .md :global(.stat) { display: grid; gap: 1px; }
  .md :global(.stat b) { font-family: var(--display); font-size: 1.4em; color: var(--primary);
    font-variant-numeric: tabular-nums; letter-spacing: -0.01em; }
  .md :global(.pill) { display: inline-block; border-radius: var(--shape-full);
    background: var(--surface-container-highest); color: var(--on-surface-variant);
    font-family: var(--mono); font-size: 9px; text-transform: uppercase; letter-spacing: 0.1em;
    padding: 2px 8px; }
  /* Tones. A status that cannot be told from another status is decoration, so the
     pill carries three meanings straight from the theme rather than a new palette. */
  .md :global(.pill.ok) { color: var(--primary);
    background: color-mix(in srgb, var(--primary) 14%, transparent); }
  .md :global(.pill.warn) { color: var(--tertiary);
    background: color-mix(in srgb, var(--tertiary) 16%, transparent); }
  .md :global(.pill.bad) { color: var(--error);
    background: color-mix(in srgb, var(--error) 16%, transparent); }
  /* A column of numbers reads only when the digits share a face and a right edge. */
  .md :global(th.num), .md :global(td.num) { text-align: right; font-family: var(--mono);
    font-variant-numeric: tabular-nums; }
  /* A dashboard is not a grid of equals: one main column and one rail. */
  .md :global(.grid.wide) { grid-template-columns: 1.6fr 1fr; align-items: start; }
  @media (max-width: 34rem) { .md :global(.grid.wide) { grid-template-columns: 1fr; } }
  .md :global(figure) { margin: 0 0 var(--s2); }
  .md :global(figcaption) { color: var(--faint); font-family: var(--mono); font-size: 10px;
    margin-top: 2px; }
  /* A destination that stood alone on its line is a card: the host named, the
     path behind it, one click out. Inline links stay links — a card mid-sentence
     would break the paragraph it sits in. */
  .md :global(a.card) { display: inline-flex; align-items: baseline; gap: var(--s2);
    max-width: 100%; margin: var(--s1) 0; padding: var(--s1) var(--s3);
    background: var(--surface-container-low); border: 1px solid var(--outline-variant);
    border-radius: var(--shape-full); text-decoration: none; font-family: var(--mono);
    font-size: 11.5px; }
  .md :global(a.card:hover) { border-color: var(--primary); }
  .md :global(a.card b) { color: var(--primary); font-weight: 500; flex: none; }
  .md :global(a.card span) { color: var(--faint); overflow: hidden; text-overflow: ellipsis;
    white-space: nowrap; }
  /* A wide table scrolls inside its own box: the transcript itself must never
     gain a horizontal scrollbar over one column too many. A tall one is capped,
     so a 60-row dump cannot push the answer out of reach. */
  .md :global(.table-wrap) { max-height: 24rem; overflow: auto; margin: 0 0 var(--s2);
    border-radius: var(--shape-sm); }
  .md :global(.table-wrap) :global(table) { display: table; overflow: visible; margin: 0; }
  .md :global(table) { border-collapse: collapse; margin: 0 0 var(--s2); font-size: 0.95em;
    display: block; max-width: 100%; overflow-x: auto; }
  .md :global(th), .md :global(td) { border-bottom: 1px solid var(--rule); padding: 3px var(--s2);
    text-align: left; }
  .md :global(th) { color: var(--faint); font-family: var(--mono); font-size: 10px;
    text-transform: uppercase; letter-spacing: 0.1em; position: sticky; top: 0;
    background: var(--surface); white-space: nowrap; }
  .md :global(tbody tr:nth-child(even)) { background: var(--surface-container-low); }
  .md :global(hr) { border: 0; border-top: 1px solid var(--rule); margin: var(--s4) 0; }

  /* A floating action for "take me back to the live edge" — M3 elevation level 2. */
  .jump { position: absolute; left: 50%; transform: translateX(-50%);
    bottom: calc(var(--composer-h, 8rem) + var(--s2)); z-index: 10;
    background: var(--surface-container-highest); color: var(--on-surface); border: 0;
    border-radius: var(--shape-full); padding: var(--s2) var(--s4); font: inherit; font-size: 12px;
    cursor: pointer; box-shadow: 0 2px 6px 2px #0006, 0 1px 2px #0008;
    animation: rise var(--motion-short) var(--ease); }
  .jump:hover { color: var(--primary); }

  /* Material: every button presses with a ripple. It is the one interaction
     animation in the page, and it is the one that carries meaning. The span and
     its animation are drawn from `ripple()`; only the containing box is CSS. */
  button { position: relative; overflow: hidden; }

  /* ── the dock ──────────────────────────────────────────────────────────
     The row under the field is where a turn is shaped: attach, record, mode,
     effort, tools. Ordered by how early the choice applies — the model sits far
     right because it is the environment, not this turn. */
  .dock { display: flex; flex-wrap: wrap; align-items: center; gap: var(--s2);
    padding: var(--s2) clamp(1rem, 4vw, 3rem) var(--s3); }
  .dock .modelbtn { margin-left: auto; }
  .ico.rec { color: var(--error); }
  .ico.rec.live { width: auto; gap: var(--s1); padding: 0 var(--s2) 0 var(--s3);
    background: var(--error-container); color: var(--error); display: flex; }
  .rec-ms { font-family: var(--mono); font-size: 11px; font-variant-numeric: tabular-nums; }
  .rec-stop { width: 8px; height: 8px; border-radius: 2px; background: var(--error);
    animation: pulse 1.2s ease-in-out infinite; }
  /* One control for one choice. The dock has room for a button, not a segmented
     row, and the menu is the only place with space to say what each mode means. */
  .modepick { position: relative; }
  .modemenu { position: absolute; bottom: calc(100% + var(--s2)); left: 0; z-index: 20;
    display: grid; gap: 2px; padding: var(--s1); min-width: 15rem;
    background: var(--surface-container-high); border: 1px solid var(--outline-variant);
    border-radius: var(--shape-md); box-shadow: 0 12px 32px rgb(0 0 0 / 0.45);
    animation: rise var(--motion-short) var(--ease); }
  .modemenu button { display: grid; grid-template-columns: 1.15rem 1fr; gap: 0 var(--s2);
    align-items: center; background: none; border: 0; color: var(--on-surface-variant); font: inherit;
    text-align: left; padding: var(--s2); border-radius: var(--shape-xs); cursor: pointer;
    transition: background var(--motion-short) var(--ease), color var(--motion-short) var(--ease); }
  .modemenu button:hover { background: var(--state-hover); color: var(--on-surface); }
  .modemenu button.on { color: var(--primary); background: var(--surface-container-highest); }
  .modemenu .gi { grid-row: 1; align-self: center; }
  .modemenu .gi :global(svg) { width: 14px; height: 14px; }
  .modemenu b { font-weight: 500; font-size: 12px; letter-spacing: 0.01em; }
  .modemenu small { grid-column: 2; color: var(--faint); font-size: 11px; line-height: 1.3; }
  /* The rail's row menu is the same list opening the other way: downward from a
     26px trigger, right-aligned, and narrow enough to fit a 235px rail. */
  .moremenu { top: calc(100% + 4px); bottom: auto; left: auto; right: 0;
    min-width: 9.5rem; z-index: 30; animation: pop var(--motion-short) var(--ease); }
  .moremenu.up { top: auto; bottom: calc(100% + 4px); }
  .moremenu button { padding: var(--s1) var(--s2); }
  .moremenu button.danger:hover { color: var(--error); }

  /* The theme menu is the mode menu pinned to the top bar: same rows, opening
     downward, right-aligned to the button that opens it. */
  .themepick { position: relative; display: flex; }
  .thememenu { position: absolute; top: calc(100% + var(--s2)); right: 0; z-index: 30;
    display: grid; gap: 2px; padding: var(--s1); min-width: 15rem;
    background: var(--surface-container-high); border: 1px solid var(--outline-variant);
    border-radius: var(--shape-md); box-shadow: 0 12px 32px rgb(0 0 0 / 0.45);
    animation: pop var(--motion-short) var(--ease); }
  .thememenu button { display: grid; grid-template-columns: 1.15rem 1fr; gap: 0 var(--s2);
    align-items: center; background: none; border: 0; color: var(--on-surface-variant); font: inherit;
    text-align: left; padding: var(--s2); border-radius: var(--shape-xs); cursor: pointer;
    transition: background var(--motion-short) var(--ease), color var(--motion-short) var(--ease); }
  .thememenu button:hover { background: var(--state-hover); color: var(--on-surface); }
  .thememenu button.on { color: var(--primary); background: var(--surface-container-highest); }
  .thememenu b { font-weight: 500; font-size: 12px; letter-spacing: 0.01em; }
  .thememenu small { grid-column: 2; color: var(--faint); font-size: 11px; line-height: 1.3; }
  /* The plan is prose, not menu rows: one wrapped, scrollable block. */
  .planmenu { min-width: 26rem; max-width: min(38rem, 80vw); max-height: 55vh; overflow: auto;
    white-space: pre-wrap; font-family: var(--mono); font-size: 12px; line-height: 1.55;
    color: var(--on-surface-variant); }
  /* Three dots of the theme's own surface / primary / tertiary. */
  .swatch { grid-row: 1; display: grid; grid-template-columns: repeat(3, 5px); gap: 1px; }
  .swatch i { width: 5px; height: 1.15rem; border-radius: 1px; }
  .sw-mint i:nth-child(1) { background: #0c1210; } .sw-mint i:nth-child(2) { background: #4edea3; }
  .sw-mint i:nth-child(3) { background: #e8c268; }
  .sw-dark i:nth-child(1) { background: #1e1e1e; } .sw-dark i:nth-child(2) { background: #4daafc; }
  .sw-dark i:nth-child(3) { background: #d7ba7d; }
  .sw-monokai i:nth-child(1) { background: #272822; } .sw-monokai i:nth-child(2) { background: #a6e22e; }
  .sw-monokai i:nth-child(3) { background: #ff6188; }
  .sw-light i:nth-child(1) { background: #ffffff; border: 1px solid #dcdcdf; } .sw-light i:nth-child(2) { background: #0060b0; }
  .sw-light i:nth-child(3) { background: #8a5300; }

  .seg { display: inline-flex; gap: 2px; padding: 2px; background: var(--surface-container);
    border-radius: var(--shape-full); flex: 0 0 auto; }
  .seg button { background: none; border: 0; color: var(--on-surface-variant); font: inherit;
    font-size: 12px; padding: 0 var(--s3); min-height: 1.8rem; border-radius: var(--shape-full);
    cursor: pointer; transition: background var(--motion-short) var(--ease), color var(--motion-short) var(--ease); }
  .seg button:hover { background: var(--state-hover); }
  .seg button.on { background: var(--primary); color: var(--on-primary); }
  /* In a dialog the same control is a full-width row of equal choices. */
  .seg.wide { display: flex; width: 100%; margin-bottom: var(--s2); }
  .seg.wide button { flex: 1; display: inline-flex; align-items: center; justify-content: center;
    gap: var(--s1); font-family: var(--mono); }
  .modelbtn { background: var(--surface-container); border: 0; color: var(--on-surface-variant);
    border-radius: var(--shape-full); font: inherit; font-family: var(--mono); font-size: 11px;
    padding: 0 var(--s3); min-height: 2.2rem; min-width: 0; flex: 0 1 auto; overflow: hidden;
    text-overflow: ellipsis; white-space: nowrap; cursor: pointer;
    transition: background var(--motion-short) var(--ease), color var(--motion-short) var(--ease); }
  .modelbtn:hover { background: var(--surface-container-high); color: var(--primary); }
  .modelbtn .gi { margin-left: var(--s1); }

  /* Icons, checkboxes, `.dim`, `.none` and `.linky` are in src/app.css: a
     component's <style> is scoped to that component, so a second consumer could
     only copy them — which is how the settings checkboxes lost their box when
     the tools dialog moved out. */

  .chips { display: flex; flex-wrap: wrap; gap: var(--s1) var(--s2); }
  .chip { background: var(--surface-container-high); color: var(--on-surface-variant);
    border: 1px solid transparent; border-radius: var(--shape-full); font: inherit;
    font-family: var(--mono); font-size: 11px; padding: 0 var(--s3); min-height: 1.9rem;
    cursor: pointer; display: inline-flex; align-items: center; gap: var(--s1);
    transition: background var(--motion-short) var(--ease), color var(--motion-short) var(--ease); }
  .chip:hover { background: var(--surface-container-highest); color: var(--on-surface); }
  .chip.on { background: var(--secondary-container); color: var(--on-secondary-container);
    border-color: var(--primary); }

  .row { display: flex; align-items: center; gap: 2px; }
  .row :global(.convo) { flex: 1; }
  /* Scoped, because `.mini` is also the composer's mid-turn icon: that one is a
     38px filled circle that is always visible. One name, two lives, and the
     later rule won — the row buttons took the circle's width and two invisible
     circles ate a third of every thread title. */
  .row .mini { flex: 0 0 auto; width: 1.6rem; min-height: 1.6rem; padding: 0;
    display: grid; place-items: center; background: none; border: 0;
    border-radius: var(--shape-full); color: var(--faint); font: inherit; cursor: pointer;
    opacity: 0; transition: opacity var(--motion-short) var(--ease),
      background var(--motion-short) var(--ease), color var(--motion-short) var(--ease); }
  .row:hover .mini, .row .mini:focus-visible { opacity: 1; }
  /* An open menu whose trigger vanished on mouse-out is a menu you cannot close
     by clicking the thing that opened it. */
  .row .mini.on { opacity: 1; background: var(--surface-container-high); color: var(--primary); }
  .row .mini:hover { background: var(--surface-container-high); color: var(--primary); }
  /* No hover to reveal them, so there is nothing to reveal: keep them shown. */
  @media (hover: none) { .row .mini { opacity: 1; } .shot button { opacity: 1; } }
  .morepick { position: relative; display: flex; flex: 0 0 auto; }
  .convo.editing { background: var(--surface-container-high); }
  .convo.editing input { width: 100%; background: var(--surface-container-highest); color: var(--on-surface);
    border: 0; border-radius: var(--shape-xs); font: inherit; font-size: 12px; padding: var(--s1) var(--s2); }
  /* Pinned to the foot of the rail: the two entries you look for at the bottom of
     a menu, not scrolled away above the history. */
  .side-foot { position: sticky; bottom: calc(-1 * var(--s3)); z-index: 1; margin-top: auto;
    display: grid; gap: 2px; padding-top: var(--s3); border-top: 1px solid var(--outline-variant);
    background: var(--surface-container-low); }
  .gear { display: flex; align-items: center; gap: var(--s2); width: 100%; text-align: left;
    background: none; border: 0; color: var(--on-surface-variant); border-radius: var(--shape-full);
    font: inherit; font-size: 12px; padding: var(--s2) var(--s3); min-height: 2rem; cursor: pointer;
    transition: background var(--motion-short) var(--ease), color var(--motion-short) var(--ease); }
  .gear.on { color: var(--on-surface); background: var(--surface-container-high); }
  .gear.on .gi { color: var(--primary); }
  .gear:hover { color: var(--primary); background: var(--state-hover); }
  .gear span { width: 1em; text-align: center; opacity: 0.75; }

  /* ── tool rows ─────────────────────────────────────────────────────────
     A tool call is a tick off the spine, not a card: the state is the colour of
     its marker, the duration is the number beside the name, and the payload is
     behind a disclosure because the payload is the evidence, not the message. */
  .tool, .act, .think { position: relative; margin: 0 0 2px; padding: 0; border-top: 0; }
  /* The marker is the event's own glyph, coloured by what the call did, so a
     scan down the spine reads as a sequence of actions — not a row of identical
     dots that could only say "something happened". */
  .ev { color: var(--tertiary); }
  .tool.ok .ev { color: var(--primary); }
  .tool.fail .ev { color: var(--error); }
  .tool.run .ev { animation: pulse 1.2s ease-in-out infinite; }
  /* A call in flight also draws a hairline along its own row: the marker says
     "running", the sweep says "and it is still going". A solid block rather than
     a gradient — one keyframe, and nothing the minifier can mistranslate. */
  .tool.run summary::after { content: ""; position: absolute; left: 0; bottom: 0; height: 1px; width: 40%;
    background: var(--primary); opacity: 0.5; animation: glide 1.6s var(--ease) infinite; }
  .think .ev, .act .ev { color: var(--outline); }
  .ev :global(svg) { width: 13px; height: 13px; }
  /* The current thinking state: a slow turn, not a blink, because it has to look
     alive for as long as the model takes. */
  .spin { color: var(--primary); animation: turn 1.6s linear infinite; }
  .spin :global(svg) { width: 13px; height: 13px; }
  @keyframes turn { to { transform: rotate(360deg); } }
  .tool summary, .act summary, .think summary { cursor: pointer; list-style: none; display: flex;
    align-items: center; gap: var(--s2); padding: 3px 0; color: var(--on-surface-variant);
    font-family: var(--mono); font-size: 12px; }
  .tool summary::-webkit-details-marker, .act summary::-webkit-details-marker,
  .think summary::-webkit-details-marker { display: none; }
  .tool summary b { font-weight: 500; color: var(--on-surface); }
  .tool.ok summary b { color: var(--on-surface); }
  .tool.fail summary b { color: var(--error); }
  /* The wire name, quiet, beside the sentence: it is what a re-run sends back and
     what an expert scans for, but the row is a sentence first. */
  .tname { color: var(--faint); font-size: 10px; }
  .dur { color: var(--faint); font-size: 10px; font-variant-numeric: tabular-nums; }
  /* A chevron, not "▸": the glyph is absent from some mono fonts and renders as tofu. */
  .tool summary::before, .act summary::before, .think summary::before { content: ""; flex: none;
    width: 7px; height: 7px; background: var(--faint);
    -webkit-mask: var(--chev) center / contain no-repeat; mask: var(--chev) center / contain no-repeat;
    transition: transform 0.12s ease; }
  .tool[open] summary::before, .act[open] summary::before,
  .think[open] summary::before { transform: rotate(90deg); }
  .tool pre, .act pre { margin: var(--s1) 0 var(--s2); padding: var(--s2) var(--s3);
    background: var(--surface-container-low); border-radius: var(--shape-sm); color: var(--dim);
    font-family: var(--mono); font-size: 11.5px; max-height: 18rem; overflow: auto; white-space: pre-wrap; }
  .tool .out { max-height: 24rem; }
  /* JSON token colours. Muted on purpose: this is evidence you scan, and the
     keys are the only part that needs to stand out. One rule for both halves of
     the report — the input is JSON as often as the result is. */
  .tool pre :global(.jk) { color: var(--primary); }
  .tool pre :global(.js) { color: var(--on-surface-variant); }
  .tool pre :global(.jn) { color: var(--tertiary); }
  .tool pre :global(.jb) { color: var(--error); }
  /* An open card is a panel, and its left edge is the outcome: mint for a call
     that returned, rose for one that did not. Nothing moved when closed, so the
     spine still reads as one column. */
  .tool[open] { border-left: 2px solid var(--outline-variant); padding-left: var(--s3);
    margin-bottom: var(--s2); }
  .tool[open].ok { border-left-color: var(--primary); }
  .tool[open].fail { border-left-color: var(--error); }
  /* The two halves of the report, labelled and each with its own copy. Colour is
     the difference: what was asked arrives in the tertiary hue, what came back in
     the primary one — so a long card can be read by its edges alone. */
  .io { display: flex; align-items: center; gap: var(--s2); margin: var(--s2) 0 2px; }
  .io .lbl { font-family: var(--mono); font-size: 9px; font-weight: 600; letter-spacing: 0.16em;
    text-transform: uppercase; color: var(--faint); }
  .io.inp .lbl { color: var(--tertiary); }
  .io.outp .lbl { color: var(--primary); }
  .io .linky { margin-left: auto; }
  .tool pre.args { border-left: 2px solid var(--tertiary); }
  .tool pre.out { border-left: 2px solid var(--primary); }
  /* A failed call's output is the thing that went wrong, so its edge says so. */
  .tool.fail pre.out { border-left-color: var(--error); }
  .pill { font-family: var(--mono); font-size: 9px; letter-spacing: 0.12em; text-transform: uppercase;
    border: 1px solid currentColor; border-radius: var(--shape-full); padding: 1px 6px;
    color: var(--faint); }
  .pill.ok { color: var(--primary); }
  .pill.bad { color: var(--error); }
  .pill.mode { color: var(--tertiary); }
  .act { color: var(--faint); font-size: 11px; font-family: var(--mono); }
  .think { color: var(--faint); font-size: 12px; }
  /* Dimmed and clamped: a long thought is context, not the answer, so it must
     never be able to push the answer off the screen. */
  .think .body { margin: var(--s1) 0 var(--s2); padding: var(--s2) var(--s3);
    max-height: 18rem; overflow: auto; border-left: 2px solid var(--outline-variant);
    border-radius: 0 var(--shape-sm) var(--shape-sm) 0; color: var(--dim); font-size: 12px; }

  /* Sources: chips, because a url is a thing you click, not a line you read. */
  .src { display: flex; flex-wrap: wrap; gap: var(--s1); margin: 0 0 var(--s2); }
  .src .chip { text-decoration: none; max-width: 22rem; overflow: hidden; text-overflow: ellipsis;
    white-space: nowrap; display: inline-block; line-height: 1.9rem; }
  /* A picture's box exists before its pixels do. Without a tone the row has an
     empty hole in it for as long as the fetch takes, which reads as a broken
     image; a flat container colour reads as "not yet". No shimmer: an `<img>`
     cannot host a pseudo-element, and a moving placeholder behind an image that
     is already painted would only flicker under it. */
  .shot img, .src .chip .fav { background: var(--surface-container-high); }
  /* The page's own preview image, beside its title: a chip that says
     "Tom &amp; Jerry" is only checkable if you can see it is the same Tom. */
  .src .chip .fav { width: 1.15rem; height: 1.15rem; object-fit: cover; border-radius: 3px;
    vertical-align: -0.22rem; margin-right: 0.35rem; }
  /* A chip whose card has not arrived yet: a slow sheen, so an expanded row reads
     as "still fetching" instead of "this link has no title". */
  .src .chip.wait::after { content: ""; position: absolute; inset: 0 auto 0 0; width: 40%; pointer-events: none;
    background: var(--state-hover); animation: glide 1.5s var(--ease) infinite; }
  /* The ripple is appended inside the target, so a link or a disclosure row must
     clip it the way a button already does. */
  a.chip, summary { position: relative; overflow: hidden; }

  /* ── generative UI ─────────────────────────────────────────────────────
     A result's shape picks its view. None of these knows a tool by name, so an
     unfamiliar payload falls through to <pre>, which is always correct. */
  .table-wrap { max-height: 24rem; overflow: auto; border-radius: var(--shape-sm);
    background: var(--surface-container-low); margin: 0 0 var(--s2); }
  .table-wrap table { border-collapse: collapse; font-family: var(--mono); font-size: 11.5px; width: 100%; }
  .table-wrap th { position: sticky; top: 0; background: var(--surface-container); color: var(--faint);
    text-transform: uppercase; font-size: 9px; letter-spacing: 0.12em; text-align: left;
    padding: var(--s1) var(--s3); border-bottom: 1px solid var(--outline-variant); white-space: nowrap; }
  .table-wrap td { padding: var(--s1) var(--s3); border-bottom: 1px solid var(--outline-variant);
    max-width: 22rem; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
  .table-wrap tr:last-child td { border-bottom: 0; }
  .kv { display: grid; grid-template-columns: minmax(6rem, auto) 1fr; gap: 2px var(--s3);
    margin: 0 0 var(--s2); padding: var(--s2) var(--s3); border-radius: var(--shape-sm);
    background: var(--surface-container-low); font-family: var(--mono); font-size: 11.5px; }
  .kv :global(dt) { color: var(--faint); }
  .kv :global(dd) { margin: 0; overflow: hidden; text-overflow: ellipsis; }

  /* ── evidence and next steps ───────────────────────────────────────────
     Both are derived from the turn, never generated: the sources are the urls
     tools returned, the suggestions are what those results make possible. */
  .evidence { margin-top: var(--s4); border-top: 1px solid var(--rule); padding-top: var(--s3); }
  /* A disclosure whose header is the old heading: the marker is replaced by the
     chevron below, so the row reads as one line whether it is open or shut. */
  .evidence > summary { display: flex; align-items: center; gap: var(--s2); cursor: pointer;
    list-style: none; }
  .evidence > summary::-webkit-details-marker { display: none; }
  .evidence > summary::before { content: "▸"; font-size: 9px; color: var(--faint); }
  .evidence[open] > summary::before { content: "▾"; }
  .evidence h3 { display: flex; gap: var(--s2); align-items: baseline; margin: 0;
    font-family: var(--mono); font-size: 9px; font-weight: 600; text-transform: uppercase;
    letter-spacing: 0.18em; color: var(--faint); }
  .evidence ol { margin: var(--s2) 0 0; padding: 0; list-style: none; display: grid; gap: 2px;
    font-family: var(--mono); font-size: 11.5px; }
  .evidence li { display: flex; gap: var(--s2); align-items: baseline; }
  .evidence li a { color: var(--primary); text-decoration: none; }
  .evidence li a:hover { text-decoration: underline; text-underline-offset: 3px; }
  .evidence li .dim { font-size: 10px; }
  .evidence li .fav { width: 1.15rem; height: 1.15rem; object-fit: cover; border-radius: 3px; }
  .next { display: flex; flex-wrap: wrap; align-items: center; gap: var(--s2); margin-top: var(--s3); }
  .eyebrow { font-family: var(--mono); font-size: 9px; text-transform: uppercase;
    letter-spacing: 0.18em; color: var(--faint); }
  .next .chip { color: var(--on-surface); }

  /* A failure's reason is one line here and in full on hover: an MCP error is a
     paragraph, and a paragraph inside a summary row turns one step into four. */
  .bad { color: var(--error); font-size: 11px; min-width: 0; max-width: 26rem;
    overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
  /* Only the failure note may give up width. The sentence, the marker, the pill
     and the duration are the row's identity — a shrunk pill reads "FA…". */
  .tool summary > b, .tool summary > .ev, .tool summary > .tname,
  .tool summary > .dur, .tool summary > .pill { flex: none; }
  .tool summary > .bad:not(.pill) { flex: 0 1 auto; }
  .usage { border-top: 1px dashed var(--rule); padding-top: var(--s1); color: var(--dim);
    font-size: 11px; font-family: var(--mono); margin-bottom: var(--s2); }
  /* The turn's route. Wraps rather than scrolls: a 12-tool turn is a paragraph of
     steps, and hiding half of it would defeat the point of showing it. */
  .steps { display: flex; flex-wrap: wrap; align-items: center; gap: var(--s2);
    margin: var(--s2) 0; font-family: var(--mono); font-size: 10.5px; }
  .steps .route { display: flex; flex-wrap: wrap; align-items: center; gap: 4px; min-width: 0; }
  /* Where an answer's claims came from. Sits under the body like `.steps` sits
     above it: same eyebrow, same chips, so a cited answer reads as one row with
     two facts attached rather than four new styles. */
  .cites { display: flex; flex-wrap: wrap; align-items: center; gap: var(--s2);
    margin: var(--s2) 0 0; font-family: var(--mono); font-size: 10.5px; }
  .cites .cite { max-width: 22rem; padding: 2px 8px; border-radius: var(--shape-full);
    background: var(--surface-container-low); color: var(--on-surface-variant);
    text-decoration: none; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
  .cites a.cite:hover { color: var(--on-surface); text-decoration: underline; }
  .steps .arrow { color: var(--faint); }
  .steps .stp { display: inline-flex; align-items: center; gap: 5px; max-width: 16rem;
    padding: 2px 8px; border-radius: var(--shape-full); background: var(--surface-container-low);
    color: var(--on-surface-variant); overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
  .steps .stp i { flex: none; width: 6px; height: 6px; border-radius: 50%; background: var(--faint); }
  .steps .stp.ok i { background: var(--primary); }
  .steps .stp.fail { color: var(--error); }
  .steps .stp.fail i { background: var(--error); }
  .steps .stp u { text-decoration: none; color: var(--faint); font-size: 9.5px;
    font-variant-numeric: tabular-nums; }
  .note { color: var(--faint); font-size: 12px; border-left: 2px solid var(--outline-variant);
    padding: 0 var(--s3); margin-bottom: var(--s2); word-break: break-word; }

  /* An inventory you can act on. Rows are buttons, so the whole line is the hit
     target — a 12px switch would be a lie about how hard it is to press. */
  .listcard { display: grid; gap: 1px; margin: var(--s2) 0; padding: var(--s2);
    border: 1px solid var(--outline-variant); border-radius: var(--shape-md);
    background: var(--surface-container-low); }
  .listcard > .eyebrow { padding: 0 var(--s1) var(--s1); }
  .listrow { display: flex; align-items: center; gap: var(--s2); width: 100%;
    padding: var(--s1) var(--s2); border: 0; border-radius: var(--shape-sm);
    background: transparent; color: var(--on-surface); font: inherit; text-align: left; cursor: pointer; }
  .listrow:hover { background: var(--surface-container); }
  .listrow b { font-family: var(--mono); font-size: 12px; font-weight: 500; }
  .listrow .state { margin-left: auto; font-family: var(--mono); font-size: 10px;
    text-transform: uppercase; letter-spacing: 0.1em; color: var(--primary); }
  .listrow.off b, .listrow.off .state { color: var(--faint); }
  .listrow .sw { width: 8px; height: 8px; border-radius: 50%; flex: none;
    background: var(--primary); box-shadow: 0 0 0 3px color-mix(in srgb, var(--primary) 22%, transparent); }
  .listrow.off .sw { background: var(--outline-variant); box-shadow: none; }
  .listcard .none { margin: var(--s1) var(--s2); }

  /* The editable arguments of a tool row: same box as the read-only pre, but a
     real field, because fixing a selector is the whole point of it. */
  .argedit { width: 100%; box-sizing: border-box; margin: 0 0 var(--s2);
    padding: var(--s2) var(--s3); border: 1px solid var(--outline-variant);
    border-radius: var(--shape-sm); background: var(--surface-container-lowest);
    color: var(--on-surface); font-family: var(--mono); font-size: 12px; line-height: 1.5;
    resize: vertical; }
  .argedit:focus { outline: 2px solid var(--primary); outline-offset: -1px; }

  /* The queue: prompts already accepted by the runtime, waiting behind the turn
     in flight. Each one can be promoted, which is the only action it has. */
  .qrail { display: flex; flex-wrap: wrap; align-items: center; gap: var(--s2);
    margin: 0 0 var(--s2); padding: var(--s2) var(--s3);
    border: 1px dashed var(--outline-variant); border-radius: var(--shape-md); }
  .qchip { display: inline-flex; align-items: center; gap: var(--s2); max-width: 100%;
    padding: 2px var(--s2) 2px var(--s3); border-radius: var(--shape-full);
    background: var(--surface-container-low); font-size: 11px; color: var(--on-surface-variant); }
  .qchip .qtext { overflow: hidden; text-overflow: ellipsis; white-space: nowrap; max-width: 22rem; }
  .qchip button { border: 0; background: transparent; color: var(--primary);
    font-family: var(--mono); font-size: 10px; text-transform: uppercase;
    letter-spacing: 0.1em; cursor: pointer; }
  .qchip button:hover { text-decoration: underline; }
  /* A `pick` row is the action plus, when the runtime offers one, the larger
     version of the same action ("…and files"). */
  .pickrow { display: flex; align-items: center; gap: var(--s1); }
  .listrow.sub { width: auto; flex: none; color: var(--primary);
    font-family: var(--mono); font-size: 10px; text-transform: uppercase;
    letter-spacing: 0.1em; }
  .runhint { margin: 0 0 var(--s2); padding: var(--s1) var(--s3); font-size: 11px;
    color: var(--faint); border-left: 2px solid var(--tertiary); }
  .runhint b { color: var(--on-surface-variant); font-weight: 500; }

  /* ── empty state ───────────────────────────────────────────────────────
     The one place with a display face. A page that will be full of monospace
     evidence can afford three words of serif at the start. */
  .empty { display: grid; gap: var(--s3); max-width: min(44rem, 100%);
    margin: clamp(1.5rem, 9vh, 4rem) 0 0; }
  .empty h1 { font-family: var(--display); font-size: clamp(1.6rem, 3.4vw, 2.3rem); line-height: 1.15;
    font-weight: 400; margin: 0; letter-spacing: -0.02em; }
  .empty .lede { color: var(--on-surface-variant); margin: 0; max-width: 30rem; }
  .starters { display: grid; gap: var(--s2); margin-top: var(--s2); }
  .starter { text-align: left; background: var(--surface-container-low); color: var(--on-surface);
    border: 0; border-left: 2px solid var(--outline-variant); border-radius: 0 var(--shape-sm) var(--shape-sm) 0;
    padding: var(--s2) var(--s3); font: inherit; font-size: 13px; cursor: pointer;
    transition: border-color var(--motion-short) var(--ease), background var(--motion-short) var(--ease); }
  .starter:hover { border-left-color: var(--primary); background: var(--surface-container); }
  .starter b { display: block; color: var(--primary); font-family: var(--mono); font-size: 10px;
    text-transform: uppercase; letter-spacing: 0.14em; margin-bottom: 3px; }
  .starter span { color: var(--on-surface-variant); }

  /* ── composer ──────────────────────────────────────────────────────────
     One fused surface, M3 search-bar shaped: the field and its dock are the
     same object, so the dock cannot drift away from what it shapes. The bar
     spans the page, but its content belongs to the transcript column — when the
     rail opens the field has to shrink with the transcript, not stay full width
     and slide out of alignment. */
  /* 12, not 3: the dock's panels (context, mode) open upward over the transcript,
     and the "latest" button is 10 — inside a 3 the popover painted under it. */
  #composer { position: absolute; left: var(--rail-w, 16rem); right: var(--inst-w, 15rem);
    bottom: 0; z-index: 12; background: var(--surface-container-low);
    border-top: 1px solid var(--outline-variant); }
  /* The field belongs to the column between the rails, so it follows the same two
     numbers the grid does — no padding hack, and nothing to drift. */
  :global(#app:not(:has(.deck.open)) #composer) { left: 0; }
  @media (max-width: 1100px) { #composer { right: 0; } }
  @media (max-width: 860px) { #composer { left: 0; } }
  /* The drag band on the field's top edge. Thin, because it sits over the
     transcript's last line, and it only shows itself on hover or focus. */
  .cgrab { position: absolute; inset: 0 0 auto; height: 9px; z-index: 14; cursor: ns-resize;
    border: 0; padding: 0; background: none; }
  .cgrab::after { content: ""; position: absolute; left: 50%; top: 4px; width: 2.6rem;
    height: 2px; margin-left: -1.3rem; border-radius: 1px; background: var(--outline-variant);
    transition: background var(--motion-short) var(--ease); }
  .cgrab:hover::after, .cgrab:focus-visible::after, .cgrab:active::after {
    background: var(--primary); }
  .cgrab:focus-visible { outline: none; }
  /* The corner button shares the field's top edge, so it never sits in the
     middle of a tall box with nothing to do. */
  #composer .size { flex: 0 0 auto; align-self: flex-start; width: 2rem; min-height: 2rem;
    padding: 0; display: grid; place-items: center; background: none; border: 0;
    border-radius: var(--shape-full); color: var(--faint); cursor: pointer;
    transition: background var(--motion-short) var(--ease), color var(--motion-short) var(--ease); }
  #composer .size:hover { background: var(--state-hover); color: var(--primary); }
  #composer .size:focus-visible { outline: 2px solid var(--primary); outline-offset: 1px; }
  .attached { display: flex; flex-wrap: wrap; align-items: center; gap: var(--s1);    padding: var(--s2) clamp(1rem, 4vw, 3rem) 0; }
  .attached .chip { cursor: default; border-left: 3px solid var(--hue, var(--outline));
    display: inline-flex; align-items: center; gap: var(--s1); }
  /* An image attachment is a tile, not a chip with a 24px thumbnail beside a
     truncated filename: the reason to attach a screenshot is to check it is the
     right one. Still a blob URL — no round trip, and it dies with the list. */
  .shot { position: relative; margin: 0; width: 4.5rem; height: 4.5rem; flex: 0 0 auto;
    border-radius: var(--shape-sm); overflow: hidden; border: 1px solid var(--outline-variant);
    background: var(--surface-container-high); }
  .shot img { width: 100%; height: 100%; object-fit: cover; display: block; }
  .shot button { position: absolute; top: 2px; right: 2px; width: 1.2rem; height: 1.2rem;
    min-height: 0; padding: 0; display: grid; place-items: center; cursor: pointer;
    border: 0; border-radius: var(--shape-full); font-size: 12px; line-height: 1;
    background: #000000b3; color: #fff; opacity: 0;
    transition: opacity var(--motion-short) var(--ease); }
  .shot:hover button, .shot button:focus-visible { opacity: 1; }
  /* The todo rail: same chips as the queue, one line, above the attachments. */
  .todorail { border-style: solid; display: block; }
  /* One line folded, the list opened — the shape the Copilot chat todo list
     uses. `<details>` carries the open/closed state and the keyboard for free. */
  .todorail > summary { display: flex; align-items: center; gap: var(--s2);
    cursor: pointer; list-style: none; }
  .todorail > summary::-webkit-details-marker { display: none; }
  .todorail > summary::after { content: "▾"; margin-left: auto; color: var(--faint);
    font-size: 9px; transition: transform var(--motion-short) var(--ease); }
  .todorail[open] > summary::after { transform: rotate(180deg); }
  .todorail .qtext { border-left: 3px solid var(--tertiary); padding-left: var(--s2);
    overflow: hidden; text-overflow: ellipsis; white-space: nowrap; max-width: 30rem; }
  .todolist { list-style: none; margin: var(--s2) 0 0; padding: 0 0 0 var(--s2);
    display: grid; gap: 2px; max-height: 9rem; overflow-y: auto; }
  .todolist li { font-size: 12px; color: var(--on-surface-variant); }
  .todolist li.done { color: var(--faint); text-decoration: line-through; }
  /* The preview you see before sending. It is a blob URL — no round trip, and it
     dies with the list. */
  .attached .thumb { width: 1.5rem; height: 1.5rem; object-fit: cover; border-radius: 3px;
    flex: 0 0 auto; }
  /* One hue per kind of thing attached; the text stays neutral so contrast holds. */
  .k-img { --hue: var(--primary); }
  .k-aud { --hue: var(--tertiary); }
  .k-data { --hue: var(--on-secondary-container); }
  .k-code { --hue: var(--outline); }
  .k-doc { --hue: var(--on-surface-variant); }
  footer { display: flex; gap: var(--s2); align-items: center;
    padding: var(--s3) clamp(1rem, 4vw, 3rem) 0; }
  textarea { flex: 1; min-width: 0; resize: none; min-height: 2.6rem;
    height: var(--compose-h, auto); max-height: var(--compose-h, none); background: none;
    color: var(--on-surface); border: 0; border-radius: 0; padding: var(--s2) 0; font: inherit;
    caret-color: var(--primary);
    /* Above the tint layer: an absolutely positioned sibling paints over in-flow
       text, so a token whose tint was opaque hid its own letters. */
    position: relative; z-index: 1; }
  /* The tint layer. It repeats the draft in transparent ink — same padding,
     font, size and wrapping as the field — and paints only the token's
     background, so the letters you read are always the textarea's own. Every
     effect here is colour: no padding, no weight, nothing that would move a
     glyph out from under the caret.
     The size lives on this wrapper, not on either layer: when the two were set
     apart (field 15px, tint 14px) every box was narrower than its word and the
     tint slid into the next one. */
  .markwrap { position: relative; flex: 1; min-width: 0; display: flex; font-size: 14px; }
  .marks { position: absolute; inset: 0; overflow: hidden; pointer-events: none;
    padding: var(--s2) 0; font: inherit; color: transparent;
    white-space: pre-wrap; overflow-wrap: break-word; }
  /* `<mark>` ships a UA background that is literally yellow, and it survives a
     rule that only sets `background-image` — that is what painted every token
     as a highlighter. Cleared here, the gradient is the only paint. */
  .marks :global(mark) { color: transparent; background-color: transparent; border-radius: 0.34em;
    -webkit-box-decoration-break: clone; box-decoration-break: clone;
    background-image: linear-gradient(var(--tint), var(--tint));
    background-repeat: no-repeat; background-position: 0 94%;
    /* 62% of the mark's own box, which is its line box: the pill covers the
       letters and not the leading, so it fits the word at any zoom, font size
       or device pixel ratio — nothing here is a pixel value. */
    background-size: 100% 62%;
    animation: tintin 180ms var(--ease) both; }
  /* One tint per sigil — the same three tokens the palette's badge uses, so a
     `/`, `#` or `@` is the same colour wherever it is drawn. A hairline ring in
     the same hue does the work an opaque fill used to: it reads as a token at a
     glance without turning the line into a highlighter. */
  .marks :global(mark.mc) { --tint: color-mix(in srgb, var(--m-cmd) 22%, transparent);
    box-shadow: inset 0 0 0 1px color-mix(in srgb, var(--m-cmd) 38%, transparent); }
  .marks :global(mark.mt) { --tint: color-mix(in srgb, var(--m-tool) 22%, transparent);
    box-shadow: inset 0 0 0 1px color-mix(in srgb, var(--m-tool) 38%, transparent); }
  .marks :global(mark.ms) { --tint: color-mix(in srgb, var(--m-skill) 24%, transparent);
    box-shadow: inset 0 0 0 1px color-mix(in srgb, var(--m-skill) 40%, transparent); }
  /* The wipe: the pill grows up from the baseline. Only the paint moves. */
  @keyframes tintin { from { background-size: 100% 0; } to { background-size: 100% 62%; } }
  /* The same three tints in a sent message. The composer's layer paints
     transparent glyphs behind a textarea, so the tokens it marks are re-painted
     here as real text — one rule per sigil over the same `--m-*` tokens, so a
     `/`, `#` or `@` is the same colour wherever it is drawn. */
  .msg.user .body :global(mark) { color: inherit; background-color: transparent;
    border-radius: 0.34em; padding: 0 0.16em;
    background-image: linear-gradient(var(--tint), var(--tint));
    background-repeat: no-repeat; background-position: 0 94%; background-size: 100% 62%; }
  .msg.user .body :global(mark.mc) { --tint: color-mix(in srgb, var(--m-cmd) 22%, transparent); }
  .msg.user .body :global(mark.mt) { --tint: color-mix(in srgb, var(--m-tool) 22%, transparent); }
  .msg.user .body :global(mark.ms) { --tint: color-mix(in srgb, var(--m-skill) 24%, transparent); }
  textarea:focus { outline: none; }
  textarea::placeholder { color: var(--faint); }
  .send { flex: 0 0 auto; display: inline-flex; align-items: center; gap: var(--s1);
    background: var(--primary); color: var(--on-primary); border: 0;
    border-radius: var(--shape-full); padding: 0 var(--s4); font: inherit; font-size: 13px;
    font-weight: 600; min-height: 2.6rem; cursor: pointer;
    transition: opacity var(--motion-short) var(--ease), box-shadow var(--motion-short) var(--ease); }
  .send svg { flex: 0 0 auto; }
  .send:hover:not(:disabled) { box-shadow: 0 1px 3px #0006; }
  .send:disabled { opacity: 0.4; cursor: default; }
  /* Stop is the same seat as Send, in the error colour: one thing occupies that
     slot, and which one tells you whether a turn is running. */
  .send.stop { background: var(--error); color: var(--error-container); }
  .send.stop:hover { box-shadow: 0 1px 3px #0006; }
  /* The mid-turn deliveries are icons, not labels: they appear only while a turn
     runs, so they have one job and no room to explain it twice. */
  #composer .mini { flex: 0 0 auto; width: 2.4rem; min-height: 2.4rem; padding: 0; display: grid;
    place-items: center; background: var(--surface-container); color: var(--on-surface-variant);
    border: 0; border-radius: var(--shape-full); cursor: pointer;
    transition: background var(--motion-short) var(--ease), color var(--motion-short) var(--ease); }
  #composer .mini:hover:not(:disabled) { background: var(--surface-container-high); color: var(--primary); }
  #composer .mini:disabled { opacity: 0.35; cursor: default; }
  .ghost { display: inline-flex; align-items: center; justify-content: center; gap: var(--s1);
    background: none; border: 1px solid var(--outline-variant); color: var(--on-surface-variant);
    border-radius: var(--shape-full); padding: 0 var(--s3); font: inherit; font-size: 12px;
    min-height: 2.2rem; white-space: nowrap; cursor: pointer;
    transition: color var(--motion-short) var(--ease), border-color var(--motion-short) var(--ease),
      background var(--motion-short) var(--ease); }
  .ghost:hover { color: var(--primary); border-color: var(--primary); }
  .ghost.on { background: var(--secondary-container); color: var(--on-secondary-container);
    border-color: transparent; }

  /* The command palette lives in Palette.svelte: it is the piece the page
     redraws on every keystroke, and its styles belong beside it. */
  /* ── dialogs ───────────────────────────────────────────────────────────
     A dialog interrupts, so it is the only surface allowed an elevation
     shadow. Everything else is tone. */
  /* One rule for every dialog. `#tools-modal` was missing from it, which is why
     its card sat at the left edge with no scrim — and why its own
     click-outside-to-close never fired: the container was not full-bleed.
     Flex + auto margins rather than `place-items: center`: a centred grid item
     taller than the window is clipped at both ends with nothing to scroll, so
     the action row at the bottom of a long dialog was unreachable. This centres
     while the card fits and scrolls the backdrop when it does not. */
  #modal { position: fixed; inset: 0; background: #000a;
    display: flex; overflow-y: auto; padding: var(--s4);
    backdrop-filter: blur(3px); animation: fade var(--motion-short) var(--ease); z-index: 40; }
  .card { margin: auto; }
  .card { background: var(--surface-container-high); border-radius: var(--shape-lg);
    padding: var(--s4) var(--s5, 20px); max-width: 44rem; width: 100%;
    box-shadow: 0 12px 32px #000b; animation: pop var(--motion-medium) var(--ease); }
  .card h2 { margin: 0 0 var(--s2); font-family: var(--display); font-size: 16px; font-weight: 600;
    color: var(--on-surface); }
  .card h2 .queued { float: right; font-family: var(--mono); font-size: 10px; font-weight: 400;
    color: var(--faint); }
  .card .q { margin: 0 0 var(--s3); white-space: pre-wrap; color: var(--on-surface-variant); }
  .card .answer { flex: 1; background: var(--surface-container-highest); color: var(--on-surface);
    border: 0; border-bottom: 1px solid var(--outline); border-radius: var(--shape-xs) var(--shape-xs) 0 0;
    padding: var(--s2) var(--s3); font: inherit; }
  .card .answer:focus { border-bottom-color: var(--primary); outline: none; }
  .card .row.choices { justify-content: flex-start; flex-wrap: wrap; }
  .card .row.choices button { background: var(--surface-container-highest); color: var(--on-surface);
    font-weight: 400; }
  .card pre { white-space: pre-wrap; word-break: break-word; color: var(--dim);
    font-family: var(--mono); font-size: 11.5px; max-height: 40vh; overflow: auto;
    background: var(--surface-container-lowest); border-radius: var(--shape-sm); padding: var(--s2) var(--s3); }

  /* ── approval ──────────────────────────────────────────────────────────
     The tool, what it will do, and the exact arguments it will do it with —
     built from the runtime's structured request instead of a Debug string. */
  .card.ask { max-width: 34rem; }
  .ask-head { display: flex; gap: var(--s3); align-items: flex-start; margin-bottom: var(--s3); }
  .seal { width: 2.2rem; height: 2.2rem; flex: 0 0 auto; display: grid; place-items: center;
    border-radius: var(--shape-full); background: var(--secondary-container);
    color: var(--on-secondary-container); }
  .seal :global(svg) { width: 17px; height: 17px; display: block; }
  .ask-id { min-width: 0; }
  .sub { display: flex; flex-wrap: wrap; align-items: center; gap: var(--s2); margin: 0;
    color: var(--faint); font-size: 11px; }
  .sub .mono { font-family: var(--mono); }
  .pill { border-radius: var(--shape-full); padding: 1px var(--s2); font-size: 9px;
    text-transform: uppercase; letter-spacing: 0.12em;
    background: var(--error-container); color: var(--error); }
  .pill.ro { background: var(--surface-container-highest); color: var(--on-surface-variant); }
  .card .args { margin: 0 0 var(--s3); padding: var(--s2) var(--s3); max-height: 12rem; overflow: auto;
    background: var(--surface-container-lowest); border-radius: var(--shape-sm); }
  .card .args :global(dd) { font-family: var(--mono); }
  .fine { margin: 0; color: var(--faint); font-size: 11px; line-height: 1.5; }
  /* The fact a memory write would store, quoted: it is the thing being decided,
     so it reads as the sentence it is rather than as an argument row. */
  .memfact { margin: 0 0 var(--s2); padding: var(--s2) var(--s3); font-size: 13px;
    line-height: 1.55; color: var(--on-surface); background: var(--surface-container-lowest);
    border-left: 2px solid var(--secondary-container); border-radius: var(--shape-sm); }

  /* The same approval, in the transcript: a card under the call that asked for
     it. The rows above keep the modal's styling, so only the frame is new — and
     the left edge stays hot until the question is answered. */
  .askcard { margin: 0 0 var(--s2); padding: var(--s3); border-radius: var(--shape-sm);
    background: var(--surface-container); border-left: 2px solid var(--secondary); }
  .askcard.held { border-left-color: var(--error); }
  .askcard .ask-head { margin-bottom: var(--s2); }
  .askcard .ask-id b { display: block; margin: 0 0 2px; font-family: var(--mono); font-size: 13px;
    font-weight: 600; letter-spacing: -0.01em; }
  .askcard .args { margin: 0 0 var(--s2); padding: var(--s2) var(--s3); max-height: 12rem;
    overflow: auto; background: var(--surface-container-lowest); border-radius: var(--shape-sm); }
  .askcard .args :global(dd) { font-family: var(--mono); }
  .askcard .row { display: flex; gap: var(--s2); flex-wrap: wrap; margin-top: var(--s2); }

  /* Session info: a ring that opens. It sits in the dock (the rail that used to
     hold it is hidden below 1100px), and the panel opens upward from it, the way
     the mode menu does. It carries the `auto` margin when it is present, so the
     ring and the model share the right corner; without a ring the model keeps it. */
  .ctxwrap { position: relative; margin-left: auto; }
  .dock:has(.ctxwrap) .modelbtn { margin-left: 0; }
  .ctxb { gap: var(--s1); font-variant-numeric: tabular-nums; }
  .ring { width: 1.35rem; height: 1.35rem; flex: 0 0 auto; transform: rotate(-90deg); }
  .ring circle { fill: none; stroke-width: 4; stroke: var(--surface-container-highest); }
  .ring circle + circle { stroke: var(--primary); stroke-linecap: round;
    transition: stroke-dasharray var(--motion-medium) var(--ease); }
  .ctxpop { position: absolute; bottom: calc(100% + var(--s2)); right: 0; z-index: 25;
    width: min(19rem, 88vw); padding: var(--s2) var(--s3); border-radius: var(--shape-md);
    background: var(--surface-container-high); border: 1px solid var(--outline-variant);
    box-shadow: 0 12px 32px rgb(0 0 0 / 0.45); animation: rise var(--motion-short) var(--ease); }
  /* Header says the window, rows say the share of it — the same reading as the
     Copilot chat's session-info panel, in the type this page already uses. */
  .ctx-title { margin: 0 0 var(--s2); font-family: var(--mono); font-size: 10px;
    font-weight: 700; letter-spacing: 0.14em; text-transform: uppercase;
    color: var(--on-surface); }
  .ctxpop-h { display: flex; align-items: baseline; justify-content: space-between;
    gap: var(--s2); margin: 0 0 var(--s2); font-size: 11.5px;
    font-variant-numeric: tabular-nums; }
  .ctxpop-h b { font-weight: 500; }
  .ctxpop-h span { color: var(--primary); }
  .ctx-h { margin: var(--s2) 0 var(--s1); color: var(--faint); font-size: 9px;
    text-transform: uppercase; letter-spacing: 0.14em; }
  /* The bar is the groups at a glance: system, the user's own words, then the
     output reservation. A share too small to see still gets 2px, because a
     segment that vanishes reads as zero. */
  .ctxbar { display: flex; gap: 1px; height: 4px; margin: 0 0 var(--s1);
    border-radius: var(--shape-full); overflow: hidden; background: var(--surface-container-highest); }
  .ctxbar i { display: block; min-width: 2px; }
  .ctxbar i.sys { background: var(--primary); }
  .ctxbar i.usr { background: var(--tertiary); }
  .ctxbar i.oth { background: var(--secondary-container); }
  /* Dashed, not filled: the reservation is not a share of the prompt it sits
     against — it is a band that overlaps it, and a solid block would read as
     tokens already spent. */
  .ctxbar i.res { background: repeating-linear-gradient(90deg,
    var(--outline) 0 2px, transparent 2px 5px); }
  .ctx-row { display: flex; justify-content: space-between; gap: var(--s2); margin: 0;
    font-size: 11px; color: var(--on-surface-variant); font-variant-numeric: tabular-nums; }
  .ctx-row b { color: var(--on-surface); font-weight: 500; }
  .ctxcompact { width: 100%; margin-top: var(--s2); padding: var(--s1) var(--s2);
    border-radius: var(--shape-full); background: var(--surface-container-highest);
    color: var(--on-surface); font-family: var(--mono); font-size: 10.5px; }
  .ctxcompact:disabled { opacity: 0.5; }
  .ctx-n { margin: var(--s1) 0 0; color: var(--faint); font-size: 10px;
    font-variant-numeric: tabular-nums; }

  .card.wide, .card.settings { max-width: 56rem; }
  /* M3 primary tabs: the active one carries an indicator, not a border.
     The row scrolls sideways with no scrollbar: drag it, or use the two edge
     buttons — each only exists while there is something that way. */
  .tabswrap { position: relative; margin-bottom: var(--s4); }
  .tabs { display: flex; gap: var(--s1); overflow-x: auto; scrollbar-width: none;
    border-bottom: 1px solid var(--outline-variant); cursor: grab; touch-action: pan-y; }
  .tabs::-webkit-scrollbar { display: none; }
  .tabs:active { cursor: grabbing; }
  /* A shadow of the dialog's own fill is the hint that the row continues. */
  .tabswrap::before, .tabswrap::after { content: ""; position: absolute; top: 0; bottom: 1px;
    width: 2.4rem; pointer-events: none; opacity: 0; z-index: 1;
    transition: opacity var(--motion-short) var(--ease); }
  .tabswrap::before { left: 0;
    background: linear-gradient(to right, var(--surface-container-high), transparent); }
  .tabswrap::after { right: 0;
    background: linear-gradient(to left, var(--surface-container-high), transparent); }
  .tabswrap.left::before, .tabswrap.right::after { opacity: 1; }
  .tabnav { position: absolute; top: 50%; transform: translateY(-50%) scale(0.85); z-index: 2;
    width: 1.9rem; height: 1.9rem; display: grid; place-items: center; padding: 0;
    background: var(--surface-container-highest); color: var(--on-surface-variant);
    border: 1px solid var(--outline-variant); border-radius: var(--shape-full); cursor: pointer;
    box-shadow: 0 2px 8px rgb(0 0 0 / 0.5); opacity: 0; pointer-events: none;
    transition: opacity var(--motion-short) var(--ease), transform var(--motion-short) var(--ease),
      color var(--motion-short) var(--ease), border-color var(--motion-short) var(--ease); }
  .tabnav :global(svg) { width: 13px; height: 13px; }
  .tabnav.l { left: -0.6rem; }
  .tabnav.r { right: -0.6rem; }
  .tabswrap.left .tabnav.l, .tabswrap.right .tabnav.r {
    opacity: 1; pointer-events: auto; transform: translateY(-50%) scale(1); }
  .tabnav:hover { color: var(--primary); border-color: var(--primary); }
  .tab { flex: 0 0 auto; background: none; border: 0; color: var(--on-surface-variant);
    border-radius: var(--shape-xs) var(--shape-xs) 0 0; font: inherit; font-size: 12px;
    padding: var(--s2) var(--s3); min-height: 2.4rem; cursor: pointer;
    border-bottom: 2px solid transparent;
    transition: color var(--motion-short) var(--ease), border-color var(--motion-short) var(--ease); }
  .tab:hover { color: var(--on-surface); background: var(--state-hover); }
  .tab.on { color: var(--primary); border-bottom-color: var(--primary); }
  /* Tabs carry a mark, so the row is a set of icons with names, not a list of
     words. The dot is the provider this session is actually using. */
  .tab { display: inline-flex; align-items: center; gap: var(--s1); }
  .tab .mark { display: grid; place-items: center; flex: 0 0 auto; opacity: 0.9; }
  .tab .mark :global(svg) { width: 15px; height: 15px; display: block; }
  /* The tick replaces the key dot on the row that is actually running: "has a
     key" and "is the one in use" are different facts and one slot cannot say
     both, so the running row gives up the dot. */
  .tab .cur { display: grid; place-items: center; flex: 0 0 auto; color: var(--primary); }
  .tab .cur :global(svg) { width: 14px; height: 14px; display: block; }
  .tab.on .cur { color: var(--primary); }
  /* Whether a key is already stored is the first thing you need before picking a
     provider, so every tab answers it: filled when there is one, hollow when not. */
  .kd { width: 5px; height: 5px; border-radius: 50%; border: 1px solid var(--outline);
    flex: 0 0 auto; }
  .kd.on { background: var(--tertiary); border-color: var(--tertiary); }
  .tab.plus { width: 2.4rem; padding: 0; font-size: 16px; margin-left: auto; justify-content: center; }
  /* The key field is the one thing in this dialog that writes to the vault, so it
     reads as an action row, not as another fact. */
  .keyrow { display: flex; gap: var(--s2); margin-top: var(--s3); }
  .keyrow input { flex: 1; min-width: 0; background: var(--surface-container-highest);
    color: var(--on-surface); border: 0; border-bottom: 1px solid var(--outline);
    border-radius: var(--shape-xs) var(--shape-xs) 0 0; padding: var(--s2) var(--s3);
    font: inherit; font-family: var(--mono); font-size: 12px; }
  .keyrow input:focus { border-bottom-color: var(--primary); outline: none; }
  .keyrow button { background: var(--primary); color: var(--on-primary); border: 0;
    border-radius: var(--shape-full); padding: 0 var(--s4); font: inherit; font-size: 12px;
    min-height: 2.2rem; cursor: pointer; }
  .keyrow button:disabled { background: var(--surface-container-highest);
    color: var(--on-surface-variant); cursor: default; }
  /* Whether a key exists is the question this dialog exists to answer, so it is
     a line of text with a glyph, not a 6px dot you have to hover to read. */
  .keysaved, .nokey { display: flex; align-items: center; gap: var(--s2); margin: var(--s2) 0 0;
    font-family: var(--mono); font-size: 11px; color: var(--primary); }
  .nokey { color: var(--tertiary); }
  /* The off-peak block: a fact about billing, so it sits on its own surface. */
  .offpeak { margin-top: var(--s4); padding: var(--s3); border-radius: var(--shape-md);
    background: var(--surface-container-highest); }
  .offpeak .op { margin: 0 0 var(--s2); font-family: var(--mono); font-size: 12px;
    letter-spacing: 0.04em; color: var(--primary); }
  .offpeak .op.peak { color: var(--tertiary); }
  .form { display: grid; gap: var(--s3); }
  .form input { background: var(--surface-container-highest); color: var(--on-surface); border: 0;
    border-bottom: 1px solid var(--outline); border-radius: var(--shape-xs) var(--shape-xs) 0 0;
    padding: var(--s3); font: inherit; transition: border-color var(--motion-short) var(--ease); }
  .form input:focus { border-bottom-color: var(--primary); outline: none; }
  /* A labelled field inside the settings form: label, control, one line of why. */
  .sfld { display: grid; gap: var(--s1); justify-items: start; }
  .sfld > span { font-family: var(--mono); font-size: 9px; text-transform: uppercase;
    letter-spacing: 0.16em; color: var(--faint); }
  .sfld small { color: var(--faint); font-size: 11px; line-height: 1.4; }
  .sfld textarea, .sfld input { width: 100%; background: var(--surface-container-highest);
    color: var(--on-surface); border: 0; border-bottom: 1px solid var(--outline);
    border-radius: var(--shape-xs) var(--shape-xs) 0 0; padding: var(--s2) var(--s3);
    font: inherit; font-size: 13px; min-height: 2.4rem; resize: vertical; }
  .sfld textarea { min-height: 7rem; line-height: 1.55; }
  .sfld textarea:focus, .sfld input:focus { border-bottom-color: var(--primary); outline: none; }
  .sfld textarea::placeholder, .sfld input::placeholder { color: var(--faint); }
  .sub-h { margin: var(--s4) 0 var(--s2); font-family: var(--mono); font-size: 9px;
    text-transform: uppercase; letter-spacing: 0.16em; color: var(--faint); }
  /* A shortcut row: what it does on the left, the key as a keycap on the right. */
  .krow { display: flex; align-items: center; justify-content: space-between;
    gap: var(--s3); width: 100%; font-size: 12px; color: var(--on-surface-variant); }
  .kbd { font-family: var(--mono); font-size: 11px; padding: 2px 9px; border-radius: 7px;
    border: 1px solid var(--outline-variant); background: var(--surface-container-highest);
    color: var(--on-surface); min-width: 5.5rem; }
  .kbd.capturing { border-color: var(--primary); color: var(--primary); }
  .linky.danger { color: var(--error); }
  .facts { display: grid; grid-template-columns: 8rem 1fr; gap: var(--s2) var(--s3); margin: 0;
    font-family: var(--mono); font-size: 12px; }
  .facts :global(dt) { color: var(--on-surface-variant); }
  .facts :global(dd) { margin: 0; color: var(--on-surface); word-break: break-all; }
  .card.settings { display: grid; grid-template-columns: 1fr; gap: var(--s4); }
  /* The same strip the provider picker uses: one row of 12px labels with a 2px
     underline for the active one, scrolling sideways instead of wrapping — eight
     tabs do not fit a phone, and a wrapped tab bar pushes the body down twice. */
  .stabs { display: flex; gap: var(--s1); overflow-x: auto; scrollbar-width: none;
    border-bottom: 1px solid var(--outline-variant); padding-right: 0; }
  .stabs::-webkit-scrollbar { display: none; }
  .stabs .tab { flex: 0 0 auto; width: auto; text-align: left; background: none;
    border: 0; border-bottom: 2px solid transparent; color: var(--on-surface-variant);
    font: inherit; font-size: 12px; min-height: 2.4rem; padding: var(--s2) var(--s3);
    border-radius: var(--shape-xs) var(--shape-xs) 0 0; cursor: pointer; }
  .stabs .tab:hover { color: var(--on-surface); }
  .stabs .tab.on { background: none; color: var(--on-surface); border-bottom-color: var(--primary); }
  .sbody { min-height: 9rem; }
  /* Automation tasks: the armed list on the left, the picked task and the new-task
     form on the right — the split an automation panel reads by. */
  .schedbody { display: grid; grid-template-columns: minmax(0, 1fr) minmax(0, 1.2fr);
    gap: var(--s4); align-items: start; }
  /* The history tab is one list, no detail pane beside it. */
  .schedbody.hist { grid-template-columns: 1fr; }
  .schedacts { display: flex; gap: var(--s3); align-items: center; }
  .schedlist { min-width: 0; display: grid; gap: var(--s2); }
  .schedlist li.sel { background: var(--surface-container); }
  .schedside { min-width: 0; display: grid; gap: var(--s4); }
  .schedmeta { display: grid; gap: 2px; font-family: var(--mono); font-size: 11px;
    color: var(--on-surface-variant); }
  .schedmeta b { color: var(--faint); font-weight: 600; text-transform: uppercase;
    font-size: 9px; letter-spacing: 0.14em; margin-right: var(--s2); }
  .schedkind { display: flex; gap: var(--s1); }
  .schedkind button { background: var(--surface-container-highest); color: var(--on-surface-variant);
    border: 0; border-radius: var(--shape-full); font: inherit; font-family: var(--mono);
    font-size: 10px; letter-spacing: 0.1em; text-transform: uppercase; padding: 5px 12px; cursor: pointer; }
  .schedkind button.on { background: var(--primary); color: var(--on-primary); }
  @media (max-width: 700px) { .schedbody { grid-template-columns: 1fr; } }

  /* Settings > Skills / MCP: one row per thing, one switch per row. The track is
     34×20 but the button is 44px, so a thumb finds it on a phone and a mouse
     still gets a target bigger than the paint. */
  .mng { list-style: none; margin: 0; padding: 0; display: flex; flex-direction: column; gap: 2px;
    /* The same window as the model picker's list: a long registry scrolls inside
       its box instead of pushing the form (and the Save under it) off the card. */
    max-height: 40vh; overflow-y: auto; }
  .mng li { display: flex; align-items: center; gap: var(--s3); min-height: 44px;
    padding: 0 var(--s1) 0 var(--s2); border-radius: var(--shape-md);
    transition: background var(--motion-short) var(--ease); }
  .mng li:hover { background: var(--state-hover); }
  .mngname { flex: 1; display: flex; flex-direction: column; min-width: 0; }
  .mngname b { font-weight: 600; font-size: 13.5px; letter-spacing: 0.1px; }
  .mngname small { color: var(--dim); font-size: 11.5px; }
  .mngempty { margin: var(--s3) var(--s2); color: var(--dim); font-size: 13px; }
  /* One spinner for every "this is still arriving": the rail's next page and the
     three registry tabs. A ring, because it says "working" without claiming how
     far along anything is. */
  .spin { display: inline-block; width: 11px; height: 11px; margin-right: var(--s2);
    vertical-align: -1px; border-radius: 50%; border: 2px solid var(--outline-variant);
    border-top-color: var(--primary); animation: turn 700ms linear infinite; }
  @keyframes turn { to { transform: rotate(360deg); } }
  .rspin { display: flex; align-items: center; padding: var(--s2); }
  .mswitch { flex: none; width: 44px; height: 44px; display: grid; place-items: center;
    border: 0; background: none; cursor: pointer; border-radius: var(--shape-full); }
  .mswitch i { width: 34px; height: 20px; border-radius: var(--shape-full);
    border: 2px solid var(--outline); position: relative; display: block;
    transition: background var(--motion-short) var(--ease),
      border-color var(--motion-short) var(--ease); }
  .mswitch i::after { content: ""; position: absolute; top: 2px; left: 2px;
    width: 12px; height: 12px; border-radius: 50%; background: var(--outline);
    transition: transform var(--motion-short) var(--ease),
      background var(--motion-short) var(--ease); }
  .mswitch.on i { background: var(--secondary-container); border-color: var(--secondary-container); }
  .mswitch.on i::after { transform: translateX(14px); background: var(--on-secondary-container); }
  /* The row's one text action (use / remove / revoke). Quiet until hovered: the
     switch is the primary control on these rows, and a second loud button on
     every line would read as two equal decisions. */
  .mact { flex: none; border: 0; background: none; cursor: pointer; padding: 8px 10px;
    border-radius: var(--shape-full); color: var(--dim); font: inherit; font-size: 12.5px;
    transition: background var(--motion-short) var(--ease), color var(--motion-short) var(--ease); }
  .mact:hover { background: var(--state-hover); color: var(--on-surface, inherit); }
  /* The form's own action — create skill, add server, create agent — is the same
     button the dialogs use for theirs (`Save`, `apply`). It was a bare <button>,
     which read as a quieter, different thing two tabs away from Save. */
  .sfld > button { background: var(--primary); color: var(--on-primary); border: 0;
    border-radius: var(--shape-full); padding: 0 var(--s4); font: inherit; font-weight: 600;
    cursor: pointer; min-height: 2.4rem; }
  .sfld > button:disabled { opacity: 0.5; cursor: default; }

  /* The snackbar lives in Toasts.svelte: one more presentational scope out of
     this file, and its styles with it. */

  /* Provider tab body: the live catalogue, filterable, one row per model. It is
     the provider's own list — not a copy of the default model in the config. */
  .mhead { display: flex; justify-content: space-between; margin: var(--s4) 0 var(--s2);
    font-family: var(--mono); font-size: 9px; text-transform: uppercase; letter-spacing: 0.16em;
    color: var(--faint); }
  .mfilter { width: 100%; background: var(--surface-container-highest); color: var(--on-surface);
    border: 0; border-bottom: 1px solid var(--outline); border-radius: var(--shape-xs) var(--shape-xs) 0 0;
    padding: var(--s2) var(--s3); font: inherit; font-family: var(--mono); font-size: 12px;
    margin-bottom: var(--s2); }
  .mfilter:focus { border-bottom-color: var(--primary); outline: none; }
  .mlist { max-height: 40vh; overflow-y: auto; display: grid; gap: 1px; }
  .m { display: flex; justify-content: space-between; gap: var(--s2); width: 100%; text-align: left;
    background: none; border: 0; color: var(--on-surface); border-radius: var(--shape-xs);
    padding: 3px var(--s2); font: inherit; font-family: var(--mono); font-size: 11.5px;
    cursor: pointer; min-height: 0; transition: background var(--motion-short) var(--ease); }
  .m:hover { background: var(--state-hover); color: var(--primary); }
  /* Staged: the row Save would apply. Its own state, because it is neither the
     running model nor a committed change. */
  .m.on { background: var(--secondary-container); color: var(--on-secondary-container); }
  .m .tag { color: var(--tertiary); font-size: 9px; text-transform: uppercase; letter-spacing: 0.1em;
    margin-left: var(--s1); }
  /* The row this session runs — the answer to "did my pick take?" without
     reopening anything. */
  .m .tag.on { color: var(--on-surface); background: var(--tertiary); padding: 0 4px;
    border-radius: var(--shape-full); letter-spacing: 0.06em; }
  /* A message rendered before the markdown chunk lands. */
  .md :global(pre.md-pending) { background: none; padding: 0; font-family: inherit;
    font-size: inherit; white-space: pre-wrap; }

  /* ── rail search ───────────────────────────────────────────────────────
     A filled field, pinned at the top of the rail. It replaces the list in
     place: matches are the list while there is a query, threads when there is
     not, so there is never a second surface competing for the same answer. */
  .rail-search { position: relative; display: flex; align-items: center; margin-bottom: var(--s3); }
  .rail-search .mag { position: absolute; left: var(--s2); color: var(--faint); font-size: 13px;
    pointer-events: none; }
  .rail-search input { width: 100%; background: var(--surface-container);
    border: 1px solid transparent; border-radius: var(--shape-full);
    color: var(--on-surface); padding: 0 var(--s5) 0 1.6rem; min-height: 2.1rem;
    font: inherit; font-size: 12px; font-family: var(--mono);
    transition: background var(--motion-short) var(--ease), border-color var(--motion-short) var(--ease); }
  .rail-search input::placeholder { color: var(--faint); }
  .rail-search input:focus { outline: none; background: var(--surface-container-high);
    border-color: var(--primary); }
  .clearq { position: absolute; right: 2px; width: 1.6rem; height: 1.6rem; padding: 0;
    display: grid; place-items: center; background: none; border: 0; color: var(--faint);
    border-radius: var(--shape-full); font: inherit; font-size: 10px; cursor: pointer; min-height: 0; }
  .clearq:hover { color: var(--primary); background: var(--state-hover); }
  .count { color: var(--faint); font-variant-numeric: tabular-nums; }
  .rhit { display: grid; gap: 1px; width: 100%; text-align: left; background: none;
    border: 0; border-left: 2px solid var(--outline-variant); border-radius: 0 var(--shape-xs) var(--shape-xs) 0;
    color: var(--on-surface); padding: var(--s1) var(--s2); font: inherit; font-size: 12px;
    cursor: pointer; min-height: 0; margin-bottom: 2px;
    transition: background var(--motion-short) var(--ease), border-color var(--motion-short) var(--ease); }
  .rhit:hover, .rhit:focus-visible { background: var(--state-hover); border-left-color: var(--primary); }
  /* The row ↵ would open. One state with hover, so moving with the keyboard and
     pointing at a row look like the same act — the accent edge is the tell. */
  .rhit.sel { background: var(--state-hover); border-left-color: var(--primary); }
  .rhit .rtitle { color: var(--primary); font-weight: 600; overflow: hidden;
    text-overflow: ellipsis; white-space: nowrap; }
  .rhit .rsnip { color: var(--on-surface-variant); font-size: 11px; overflow: hidden;
    text-overflow: ellipsis; white-space: nowrap; }
  /* The matched words: the theme's own accent, bold. `{@html}` builds these <b>
     nodes at run time, so they carry no svelte hash — the rule must be global
     or it matches nothing (same trap as the ripple's ::after). */
  .rhit :global(b.hl) { color: var(--primary); font-weight: 700; }
  /* Scoped to the dialog: `.row` is also the rail's list row, and an unscoped
     `button` rule here painted every thread with the primary fill. */
  .card .row { display: flex; gap: var(--s2); justify-content: flex-end; margin-top: var(--s3); }
  .card .row button { background: var(--primary); color: var(--on-primary); border: 0;
    border-radius: var(--shape-full); padding: 0 var(--s4); font: inherit; font-weight: 600;
    cursor: pointer; min-height: 2.4rem; }
  .card .row .deny { background: var(--surface-container-highest); color: var(--on-surface); }

  /* Two motion families and a ripple. Nothing else moves. */
  @keyframes rise { from { opacity: 0; transform: translateY(4px); } }
  @keyframes fade { from { opacity: 0; } }
  @keyframes pop { from { opacity: 0; transform: scale(0.985); } }
  @keyframes pulse { 50% { opacity: 0.35; } }
  /* Loading: one block travelling left to right, shared by the app bar, a running
     tool row and a chip still waiting on its card. It eases out and starts off
     screen, so nothing snaps back into view. */
  @keyframes glide { from { transform: translateX(-100%); } to { transform: translateX(250%); } }
  .caret { display: inline-block; width: 0.42em; height: 1.02em; margin-left: 2px; vertical-align: -0.17em;
    border-radius: 2px; background: var(--primary); animation: breathe 1.3s ease-in-out infinite; }
  /* A word the stream has just produced fades in once, because it is a node that
     was just created: the committed head above it is never re-rendered. */
  .body.md .w { animation: fade 140ms var(--ease); }
  /* What the agent is doing right now, arriving as a soft change rather than a
     swap. Keyed in the template, so the animation runs once per new step. */
  .step { animation: fade var(--motion-short) var(--ease); }
  /* The caret breathes instead of blinking on a step timer: text arriving one
     token at a time is already jumpy, and a hard on/off next to it reads as a
     glitch. The glow is what makes it feel like ink still flowing. */
  @keyframes breathe {
    0%, 100% { opacity: 1; box-shadow: 0 0 7px color-mix(in srgb, var(--primary) 45%, transparent); }
    50% { opacity: 0.32; box-shadow: none; }
  }

  /* Tablet: the instruments go, the transcript keeps the width. The rail column
     is reserved only while the rail is actually shown — `.deck:not(.open)` hides
     it, so a fixed 16rem there left the transcript in the sidebar's column and
     the 1fr empty: collapsing the rail squashed the chat instead of widening it. */
  @media (max-width: 1100px) {
    .deck.open { grid-template-columns: var(--rail-w, 16rem) minmax(0, 1fr); }
    .deck:not(.open) { grid-template-columns: minmax(0, 1fr); }
    /* One door per rail: the sessions rail slides in from the left, the
       instruments from the right. Both stop above the composer, and both are
       30 — above the composer's popovers, below the dialogs. */
    .instbtn { display: grid; }
    .inst { display: flex; flex-direction: column; position: fixed; top: 44px; right: 0;
      bottom: var(--composer-h, 8rem); z-index: 30; width: min(84vw, 17rem);
      border-left: 1px solid var(--outline-variant);
      transform: translateX(100%); transition: transform var(--motion-short) var(--ease); }
    .deck.instopen .inst { transform: none; box-shadow: 0 0 60px #000c; }
    .grip.r { display: none; }
  }

  /* Phone: the rail becomes an overlay drawer that stops above the composer —
     one that covers the field you are about to type into is a drawer you have to
     close twice. */
  @media (max-width: 860px) {
    .deck, .deck:not(.open) { grid-template-columns: minmax(0, 1fr); }
    .rail, .deck:not(.open) .rail {
      display: flex; position: fixed; top: 44px; bottom: var(--composer-h, 8rem); left: 0; z-index: 30;
      width: min(84vw, 17rem);
      border-right: 1px solid var(--outline-variant); transform: translateX(-100%);
      transition: transform var(--motion-short) var(--ease); }
    .deck.open .rail { transform: none; box-shadow: 0 0 60px #000c; }
    /* A drawer over the transcript has nothing to be dragged against. */
    .grip { display: none; }
    .side-foot { bottom: 0; }
    main { padding: var(--s2) var(--s3) calc(var(--composer-h, 8rem) + var(--s2)) 2.6rem; }
    main::before { left: 1.55rem; }
    .msg::after { left: -1.14rem; }
    .tool::after, .act::after, .think::after { left: -0.99rem; }
    .topbar { padding: 0 var(--s2); }
    .meter-inline { display: none; }
    .dock { padding-inline: var(--s3); gap: var(--s1) var(--s2); }
    footer { padding: var(--s2) var(--s3) 0; }
    .attached { padding-inline: var(--s3); }
    .card { padding: var(--s4); }
    .card.settings { grid-template-columns: 1fr; }
    /* The strip is already horizontal and scrolls; a phone only needs it shorter. */
    .stabs .tab { padding: var(--s2); }
    .ghost { padding: 0 var(--s2); }
    .dock { justify-content: flex-start; }
  }

  /* Small phone: the dock stacks and the dialog sheds its padding. */
  @media (max-width: 560px) {
    .dock { gap: var(--s1); }
    .dock .modelbtn { margin-left: 0; flex: 1 1 100%; }
    .modemenu { min-width: 0; width: min(88vw, 17rem); }
    .card { padding: var(--s4); border-radius: var(--shape-md); }
    #modal { padding: var(--s2); }
  }

  /* Motion is decoration here: none of it carries meaning. */
  @media (prefers-reduced-motion: reduce) {
    .msg, .card, .starter, #modal { animation: none; }
    .caret, .rec-stop, .tool.run::after, .tool.run summary::before { animation: none; }
    .marks :global(mark) { animation: none; }
    /* Loading keeps its shape and loses the travel: a bar that jumps is worse
       than a bar that sits still. The two sweeps that only say "still going" go
       away entirely — the running marker and the pill already say it in words. */
    .loadbar i { animation: none; width: 100%; opacity: 0.5; }
    .tool.run summary::after, .src .chip.wait::after { content: none; }
    .body.md .w { animation: none; }
    .caret { display: none; }
    .rail { transition: none; }
  }
  /* ── scale pass ────────────────────────────────────────────────────────
     Type and hit targets, raised together. A UI feels expensive when nothing is
     small enough to squint at; these override the sizes above and nothing here
     changes a layout rule, only its measure. */
  .markwrap { font-size: 15px; }
  textarea { min-height: 3rem; }
  .md { font-size: 15px; }
  .md :global(pre) { font-size: 13.5px; }
  .md :global(h1) { font-size: 1.24em; }
  .md :global(code) { font-size: 0.92em; padding: 1px 6px; }

  .seg { padding: 3px; }
  .seg button { min-height: 2.1rem; font-size: 13px; padding: 0 var(--s4); }
  .ghost, .modelbtn { min-height: 2.5rem; font-size: 13px; }
  .send { min-height: 2.9rem; font-size: 14px; padding: 0 var(--s5); gap: var(--s2); }
  .send svg { width: 18px; height: 18px; }
  /* Send and dictate sit in the same row, so they get the same box: one 46px
     circle each, and the glyph inside them the same size too. */
  footer .send, footer .ico { width: 2.9rem; min-height: 2.9rem; padding: 0; justify-content: center; }
  footer .send svg, footer .ico svg { width: 18px; height: 18px; }
  /* The round controls around the composer and in the header carry the same
     18px glyph as Send and Dictate — at 15px they read as a second, smaller
     icon set sitting next to the first. */
  .topbar .icon .gi :global(svg), .dock .ico .gi :global(svg) { width: 18px; height: 18px; }
  .chip { min-height: 2.1rem; font-size: 12px; }
  .rail-search input { min-height: 2.5rem; font-size: 13px; }

  .convo { padding: var(--s2) var(--s3); }
  .convo .title { font-size: 13px; }
  .convo .meta { font-size: 12px; }
  .side-h { font-size: 10px; }
  .who { font-size: 10px; }
  .eyebrow { font-size: 10px; }
  .gear { font-size: 13px; min-height: 2.4rem; }
  .readout { font-size: 12px; }
  .readout :global(dt) { font-size: 10px; }
  .tool summary, .act summary, .think summary { font-size: 13px; padding: var(--s1) 0; }
  .empty h1 { font-size: clamp(1.9rem, 3.8vw, 2.7rem); }
  .empty .lede { font-size: 15px; max-width: 32rem; }
  .starter { font-size: 14px; padding: var(--s3) var(--s4); }
  .starter b { font-size: 11px; }
  .card { padding: var(--s5); }
  .fine, .sub { font-size: 12px; }
</style>
