// Render every skin, in a real DOM, against snapshots the server could send.
//
// A skin is HTML, CSS and JavaScript, so `cargo test` cannot reach it: the Rust
// suite proves the SHELL serves the right bytes and stops there. This proves the
// bytes work -- that each skin loads through `core.js`'s own loader, survives a
// snapshot with everything in it and one with almost nothing, wires its
// transport, and drives volume through the shared fader curve rather than a
// private copy of it `[REQ-VIS-160]`.
//
// It needs node and jsdom, which the player itself does not -- a Pi has no
// business installing a JavaScript test runner to play music. So
// `verify-targets.sh` runs it in the Linux image built for its stage A, which
// carries both (`build/Dockerfile.linux`), and fails if it cannot run. Until
// 2026-10-09 it ran on the host and skipped without jsdom, which went unseen
// while two of its fixtures drifted from the pages they check.
//
//   npm install jsdom && node build/verify-skins.js [snapshot.json]

const fs = require('fs');
const path = require('path');
// Exit 2, not 0, when the test cannot run. A harness that reports success
// because it did nothing is worse than no harness: this project has already
// been caught once committing on a verification that had quietly skipped.
let JSDOM;
try {
  ({ JSDOM } = require('jsdom'));
} catch {
  console.log('SKIPPED: jsdom is not installed (npm install jsdom)');
  process.exit(2);
}

const ROOT = path.join(__dirname, '..', 'player', 'src', 'web');

// A passage's uid, from a small number a fixture can be read by. Every page
// names a passage by its uid since 2026-11-16 -- the snapshot, every row, and
// every route, which refuses a number `[IMPL-UID-072]` -- and the pages match
// one only as 32 hex characters, so a fixture still naming `passage_id: 22`
// renders as nothing playing. That is how this file went two weeks failing.
// The number leads, in decimal digits (which are hex too), so the eight
// characters a page shows a person (`Lempi.shortUid`) read as the fixture's
// own number: U(999) is shown as 00000999.
const U = n => String(n).padStart(8, '0') + 'f'.repeat(24);
const UIDS = '[0-9a-f]{32}';

// An optional live capture, for checking a skin against real library data:
//   node build/verify-skins.js snapshot.json
// The built-in fixtures below are what actually gates the check, so that it
// needs no running player and no library.
const LIVE = process.argv[2]
  ? JSON.parse(fs.readFileSync(process.argv[2], 'utf8'))
  : null;

// `GET /power` from a node whose supply dipped recently `[APP-PWR-010]`:
// three dips this hour, the last two minutes before `now`, the processor
// found throttled twice, and the audio short in one minute.
const POWER = {
  available: true, state: 'recent', now: 1792250000, started: 1792240000, low_now: false,
  throttled: '0x50000', mhz: 1200, temp_c: 58.2,
  since_start: { dips: 26, low_secs: 120 },
  last_hour: { dips: 3, low_secs: 14, throttled_samples: 2, min_mhz: 800, underrun_samples: 512 },
  events: [{ at: 1792249880, secs: 6 }, { at: 1792249700, secs: 4 }],
  minutes: [{ at: 1792249820, dips: 1, low_secs: 6, throttled: 1, min_mhz: 800,
              max_temp_c: 58.2, underrun_samples: 512 }],
  // The day from the health log: 14 dips in one ten-minute cell four hours
  // back, with the audio short there too, and 2 in the last cell.
  day: { source: 'health-log', minutes: [
    { at: 1792250000 - 4 * 3600, dips: 9, throttled: true, mhz: 600, temp_c: 60, underruns: 1, playing: true },
    { at: 1792250000 - 4 * 3600 + 60, dips: 5, throttled: false, mhz: 1200, temp_c: 60, underruns: 0, playing: true },
    { at: 1792250000 - 120, dips: 2, throttled: false, mhz: 1200, temp_c: 58, underruns: 0, playing: true },
  ] },
};

// A second snapshot exercising branches a healthy player may not reach:
// nothing playing, nothing queued, no programme, no explanation, fade of zero.
const SPARSE = {
  playing: false, title: null, position_ms: 0, duration_ms: 0,
  // Nothing named, nothing counted: the branch where every connecting word and
  // the cover must disappear rather than dangle [REQ-VIS-170].
  passage_uid: null, artist: null, album: null, plays: 0, last_played: null,
  title_source: 'unknown', artist_source: 'unknown', album_source: 'unknown',
  queue_len: 0, queue: [], volume_db: -72.0, fader_min_db: -72.0,
  // The slot fields under their names since 2026-11-01, and the older names
  // the player still sends beside them for clients not yet updated.
  slot: null, slot_manual: false, slots: [],
  program: null, program_manual: false, programs: [],
  skip: { fade_ms: 0, lead_ms: 500, fade_max_ms: 10000, lead_min_ms: 100, lead_max_ms: 2000,
          resume_save_ms: 5000, resume_save_min_ms: 1000, resume_save_max_ms: 300000 },
  underrun_samples: 0, why: null, dev_mode: false, utc_offset: null,
  // Every host control offered -- the appliance case, so every check below
  // that drives one still finds it. The absent case is its own check
  // `[GDE-HST-360]`.
  capabilities: { restart: true, power_off: true, wifi: true, bluetooth: true,
                  led: true, radios: true, follow: true, writes_beside_audio: true },
  // Where nothing is watched, `null` `[APP-PWR-010]`.
  power: null,
  can_eq: false, can_tempo_pitch: false, can_ab_loop: false,
  tempo_milli: 1000, pitch_cents: 0,
  // What the engine sends `[SPEC-TPL-110]`, `[SPEC-EQ-030]`.
  ab_loop: { a_ms: null, b_ms: null },
  eq_preset: 'off',
  eq: {
    enabled: false, preamp_db: 0.0, auto_preamp: true,
    bands: [
      { kind: 'low_shelf', freq_hz: 60.0, gain_db: 0.0, q: 0.707, enabled: true },
      { kind: 'peaking', freq_hz: 250.0, gain_db: 0.0, q: 0.707, enabled: true },
      { kind: 'peaking', freq_hz: 1000.0, gain_db: 0.0, q: 0.707, enabled: true },
      { kind: 'peaking', freq_hz: 4000.0, gain_db: 0.0, q: 0.707, enabled: true },
      { kind: 'high_shelf', freq_hz: 12000.0, gain_db: 0.0, q: 0.707, enabled: true },
    ],
  },
};

// A snapshot carrying a full Program Director explanation -- the richest
// branch, and the one a live capture may not happen to include.
const RICH = {
  ...SPARSE,
  can_eq: true, can_tempo_pitch: true, can_ab_loop: true,
  // A dip in the last ten minutes `[APP-PWR-010]`.
  power: 'recent',
  playing: true, title: 'A Passage With Reasons', position_ms: 61000, duration_ms: 244000,
  // MusicBrainz for the recording and the artist, the file's tag for the album
  // -- which is exactly the mixed provenance the live library produces today.
  passage_uid: U(4242), artist: 'Some Performer', album: 'Some Release',
  plays: 12, last_played: 1735689600,
  title_source: 'musicbrainz', artist_source: 'musicbrainz', album_source: 'tags',
  queue_len: 3,
  // No shutdown queued [SPEC059]: the fields are carried, and every entry is
  // music, so the queue checks below count both rows.
  shutdown_queued: false,
  queue: [{ qid: 101, passage_uid: U(1), title: 'Next One', artist: 'Another', duration_ms: 180000,
            is_shutdown: false },
          { qid: 102, passage_uid: U(2), title: 'The One After', artist: null, duration_ms: 205000,
            is_shutdown: false }],
  volume_db: -12.5,
  // Rew can be pressed, and plays HISTORY's skip row next [SPEC-REW-070].
  // SPARSE carries no `rewind` at all, which must read as disabled.
  rewind: { available: true, reason: null, next_kind: 'skip', next_id: 7 },
  // UTC-05:00, from the OS [SPEC-DIR-183].
  utc_offset: { minutes: -300, by_hand: false },
  slot: 'Mellow', slot_manual: true,
  slots: [{ id: 1, name: 'Mellow', start: '20:00' }, { id: 2, name: 'Prog', start: '09:00' }],
  program: 'Mellow', program_manual: true,
  programs: [{ id: 1, name: 'Mellow', start: '20:00' }, { id: 2, name: 'Prog', start: '09:00' }],
  skip: { fade_ms: 2000, lead_ms: 500, fade_max_ms: 10000, lead_min_ms: 100, lead_max_ms: 2000,
          resume_save_ms: 5000, resume_save_min_ms: 1000, resume_save_max_ms: 300000 },
  why: {
    slot: 'Mellow', program: 'Mellow', weight: 0.8123, decayed_weight: 0.4211, pool_weight: 3120.5,
    pool_size: 8078, share_pct: 0.0135,
    artist_weight: 1.0, recording_restraint: 0.75, recording_ramp: 1.0,
    related_damping: 0.9, length_bonus: 1.08, occasion: 1.0,
    shaping: { bypassed: false, eligible_in: 8078, gathered: 400, seeds_used: 3, disliked_out: 12 },
    seed_distances: [0.21, 0.33, 0.41], flow_distance: 0.187, rank: 4,
    runners_up: [{ title: 'Nearly', weight: 0.41 }, { title: 'Also Nearly', weight: 0.39 }],
    stages: 'frequency → shaping → flow',
  },
};

// A page of play history `[REQ-VIS-250]`: one play, one skip, and a play
// written before the percentage columns existed -- the three shapes a row
// can actually be in.
const HISTORY = {
  entries: [
    { at: 1735689600, kind: 'play', title: 'A Song', artist: 'A Band',
      album: 'An Album', played_pct: 91.4, row_id: 12,
      flag_kind: 'recording', flag_id: 'aaaaaaaa-0000-0000-0000-000000000001', flagged: false },
    { at: 1735689500, kind: 'skip', title: 'Another Song', artist: 'A Band',
      album: null, played_pct: 4.2, row_id: 7,
      flag_kind: 'passage', flag_id: '42', flagged: true },
    // A row nothing survives to key a flag by `[REQ-VIS-265]`: the passage
    // was relinked away and no recording was ever attached to it. Its
    // `row_id` is a play's 7, the skip's number in the other table: Rew's
    // marker must tell the two apart by kind [SPEC-REW-070].
    { at: 1735689400, kind: 'play', title: null, artist: null, album: null,
      played_pct: null, row_id: 7, flag_kind: null, flag_id: null, flagged: false },
  ],
  total: 3, page: 1, size: 100,
};

const skins = fs.readdirSync(path.join(ROOT, 'skins'));
let failures = 0;

// Start core in a page and wait for its skin. Core runs skin.js itself -- it
// fetches markup, stylesheet and script together and runs the script once the
// markup is in `[REQ-VIS-162]` -- and opens the socket alongside rather than
// after, so a socket existing no longer means the skin has loaded. Wait on
// start()'s own promise instead, and catch what the skin throws as it runs.
// Returns why it failed, or null.
async function startCore(window, runScript) {
  let threw = null;
  const onError = e => { threw = threw || (e.error ? e.error.message : e.message); };
  window.addEventListener('error', onError);
  runScript(fs.readFileSync(path.join(ROOT, 'core.js'), 'utf8'));
  // Through a <script>: core's top-level `const` is in the shared script scope,
  // not on `window`. The page starts it exactly as shell.html does.
  runScript('window.__started = Lempi.start();');
  let failed = null;
  try {
    await Promise.race([window.__started,
      new Promise((_, no) => setTimeout(() => no(new Error('still waiting after 2 s')), 2000))]);
  } catch (e) {
    failed = e.message;
  }
  window.removeEventListener('error', onError);
  if (failed) return `core never finished loading the skin: ${failed}`;
  if (threw) return `skin.js threw on load: ${threw}`;
  return null;
}

async function run(skin) {
  // The shell starts core with an inline script. Here core is injected by hand
  // (jsdom fetches no subresources), so that call would fire before core exists
  // and print a ReferenceError that means nothing. Drop it; we call start below.
  const shell = fs.readFileSync(path.join(ROOT, 'shell.html'), 'utf8')
    .replace('<script>Lempi.start();</script>', '');
  const dom = new JSDOM(shell,
                        { runScripts: 'dangerously', url: 'http://localhost/?skin=' + skin });
  const { window } = dom;
  const errors = [];
  window.console.error = (...a) => errors.push(a.join(' '));
  const check = (cond, msg) => { if (!cond) errors.push(msg); };

  // jsdom does not fetch subresources, so <link>/<script> onload would never
  // fire and core's loader would wait forever. Fire them; we run skin.js below.
  const create = window.document.createElement.bind(window.document);
  window.document.createElement = tag => {
    const el = create(tag);
    if (tag === 'link' || tag === 'script') setTimeout(() => el.onload && el.onload(), 0);
    return el;
  };

  const posted = [];
  let refuse = false;                    // make the POST stub answer as refused
  window.fetch = (url, opts) => {
    if (opts && opts.method === 'POST') {
      posted.push(url);
      return Promise.resolve({ ok: !refuse, status: refuse ? 404 : 204 });
    }
    if (url === '/skins') {
      return Promise.resolve({ json: () => Promise.resolve(skins.map(n => ({ name: n, label: n }))) });
    }
    const m = /^\/skin\/([^/]+)\/(.+)$/.exec(url);
    if (m) return Promise.resolve({ ok: true, text: () => Promise.resolve(fs.readFileSync(path.join(ROOT, 'skins', m[1], m[2]), 'utf8')) });
    if (/^\/art\//.test(url)) return Promise.reject(new Error('no art in a test DOM'));
    // An explanation for a queued passage, so the panel's fetch path is
    // exercised rather than only its failure path.
    if (new RegExp(`^/why/${UIDS}$`).test(url)) {
      return Promise.resolve({ ok: true, json: () => Promise.resolve(
        { ...RICH.why, slot: 'Queued Reasons', program: 'Queued Reasons' }) });
    }
    if (/^\/history\?/.test(url)) {
      return Promise.resolve({ ok: true, json: () => Promise.resolve(HISTORY) });
    }
    // The node's power `[APP-PWR-010]`: a supply that dipped recently.
    if (url === '/power') {
      return Promise.resolve({ ok: true, json: () => Promise.resolve(POWER) });
    }
    return Promise.reject(new Error('unexpected fetch ' + url));
  };

  let sock = null;
  window.WebSocket = function () { sock = this; this.close = () => {}; };

  // As a <script>, not eval: a classic script's top-level `const` lands in the
  // shared script scope where later scripts can see it, and eval's does not.
  const runScript = src => {
    const el = create('script');
    el.textContent = src;
    window.document.body.appendChild(el);
  };
  const why = await startCore(window, runScript);
  if (why || !sock) {
    console.log(`${skin.padEnd(11)} FAIL  ${why || 'core never opened its socket'}`);
    failures++;
    return;
  }

  const cases = [['sparse', SPARSE], ['rich', RICH]];
  if (LIVE) cases.push(['live', LIVE]);
  // Rew, leftmost of the transport in every skin, and disabled saying why
  // until the snapshot says it can be pressed [SPEC-REW-060], [SPEC-REW-070].
  const rew = window.document.querySelector('[data-cmd="rew"]');
  const transport = [...window.document.querySelectorAll('[data-cmd]')].map(b => b.dataset.cmd);
  check(rew, 'every skin offers Rew');
  check(transport[0] === 'rew', `Rew must be leftmost of the transport, got ${transport.join(', ')}`);
  for (const [label, snap] of cases) {
    sock.onopen && sock.onopen();
    try {
      sock.onmessage({ data: JSON.stringify(snap) });
    } catch (e) {
      errors.push(`${label} snapshot threw: ${e.message}`);
    }
    if (rew && label === 'sparse') {
      check(rew.disabled && rew.title, 'with no rewind in the snapshot, Rew is disabled and says why');
    }
    if (rew && label === 'rich') {
      check(!rew.disabled, 'Rew is pressable when the snapshot says it can be');
    }
  }
  // A skin with a connection line says a recent dip there `[APP-PWR-010]`.
  const link = window.document.getElementById('link');
  if (link && skin === 'lempi' && !LIVE) {
    check(link.classList.contains('pw-recent') && link.textContent.includes('power dipped recently'),
          `the connection line must say a recent dip, got "${link.textContent}"`);
  }

  // Cover art: jsdom never loads images, so the browser's load event has to be
  // faked. Without this the check would pass on a skin that can never show a
  // cover -- which is exactly the failure being guarded against.
  const art = window.document.getElementById('art');
  const layers = box => [...box.querySelectorAll('img')];
  const requested = box => layers(box).find(i => i.getAttribute('src'));
  let artOk = 'no #art element';
  if (art) {
    if (!art.classList.contains('artbox')) {
      artOk = 'not built as a crossfade box';
    } else if (layers(art).length < 2) {
      // One layer cannot fade to another: swapping a src is instantaneous.
      artOk = 'only one layer, so nothing can cross-fade';
    } else if (!art.querySelector('.ph svg')) {
      // The mark is what keeps the box occupied. Without it the element
      // collapses between covers and everything below jumps `[REQ-VIS-127]`.
      artOk = 'no placeholder mark beneath the layers';
    } else if (!requested(art)) {
      artOk = 'src never set';
    } else if (art.querySelector('img.on')) {
      artOk = 'shown before it loaded';
    } else {
      const first = requested(art);
      first.dispatchEvent(new window.Event('load'));
      artOk = art.querySelector('img.on') === first ? null : 'not shown after load';
      if (!artOk) {
        check(art.classList.contains('has-art'),
              'the mark must retire once a cover is actually up');
        // A passage whose file has no picture is the ordinary case here --
        // about a third of the library -- and must fall back to the mark
        // rather than to an empty box. Driven by pushing a snapshot, so what
        // is under test is the path the skin really takes.
        sock.onmessage({ data: JSON.stringify({ ...RICH, passage_uid: U(999) }) });
        const second = layers(art).find(i => i !== first);
        check(second && second.getAttribute('src'),
              'the incoming cover must load on the OTHER layer, or there is no fade');
        if (second) second.dispatchEvent(new window.Event('error'));
        artOk = art.classList.contains('has-art')
              ? 'a 404 must fall back to the mark' : null;
      }
    }
    // Whatever happens above, the box itself must never be taken out of the
    // layout -- that is the entire point of the change.
    check(!art.hidden, 'the art box must never be hidden; it reserves the space');
    const svg = art.querySelector('.ph svg');
    check(svg && svg.getAttribute('stroke') === 'currentColor',
          'the mark must be drawn in currentColor so each skin colours it');
  }
  if (artOk) errors.push('cover art: ' + artOk);

  // A skin that shows the back of the sleeve must ask the back route for it.
  // MuLibPlay put front and back side by side and 559 of its 675 albums had a
  // back; pointing both boxes at the same URL would show the front twice and
  // look deliberate.
  const back = window.document.getElementById('artback');
  if (back) {
    const front = art && requested(art) && requested(art).getAttribute('src');
    const bimg = requested(back);
    const bsrc = bimg && bimg.getAttribute('src');
    check(new RegExp(`/art/${UIDS}/back$`).test(bsrc || ''),
          `back cover should come from the back route, got ${bsrc}`);
    check(bsrc !== front, 'front and back must not be the same image');
    // Absent is the common case, so it must fall back to the mark rather than
    // render broken beside a good cover.
    if (bimg) bimg.dispatchEvent(new window.Event('error'));
    check(!back.classList.contains('has-art'),
          'a missing back cover must fall back to the mark, not render broken');
    check(!back.hidden, 'the back box must also keep its space');
  }

  // The transport must be wired, and the picker populated from the catalogue.
  const skipBtn = window.document.querySelector('[data-cmd="skip"]');
  skipBtn.onclick();
  // Skip is momentary -- no snapshot field reports that one happened -- so it
  // carries the same receipt the queue verbs do, and for the same 700 ms. The
  // class comes from core in every skin; whether it is drawn is each skin's
  // own business, which is why this asserts the class and not a colour.
  check(skipBtn.classList.contains('acked'),
        'Skip must acknowledge the press: nothing else reports that it landed');
  // Volume must round-trip through the shared fader curve, not a per-skin copy.
  const vol = window.document.getElementById('volume');
  vol.value = 0.5;
  vol.oninput();
  vol.onchange();
  // After the volume post, deliberately: the ordering check below reads
  // `posted[1]` as the volume, and these presses would displace it.
  //
  // Play and Pause must NOT flash. `playing` already comes back in the snapshot
  // and every skin draws it one way or another, so a second signal over the top
  // would be answering a question already answered.
  for (const cmd of ['play', 'pause']) {
    const b = window.document.querySelector(`[data-cmd="${cmd}"]`);
    if (!b) continue;
    b.onclick();
    check(!b.classList.contains('acked'),
          `${cmd} reports itself through the snapshot and must not also flash`);
  }
  // Rew is momentary, as Skip is, and asks the player through the same route
  // [SPEC-REW-070]. After the volume, for the same reason as Play and Pause.
  if (rew) {
    rew.onclick();
    check(rew.classList.contains('acked'), 'Rew must acknowledge the press as Skip does');
    check(posted.includes('/command/rew'), 'Rew must post /command/rew');
  }
  const picker = window.document.querySelector('[data-skins]');
  const opts = picker ? picker.options.length : 0;

  const title = window.document.getElementById('title');
  const queue = window.document.getElementById('queue');

  // Provenance must be VISIBLE, not a tooltip `[REQ-VIS-120]` -- that is the
  // whole point of the change, and a badge that renders nowhere would still
  // leave every other assertion here passing. The fixture names a MusicBrainz
  // title against a tag-sourced album, so a skin that hard-codes one marker
  // for the whole snapshot fails: at least two different sources must show.
  //
  // MuLibPlay is exempt by decision `[REQ-VIS-122]`: it reproduces the face of
  // the original, which had no such marks. The requirement is met by the other
  // skins, and the exemption is named here rather than implied by a skin that
  // quietly renders none -- so that a skin which is SUPPOSED to mark names and
  // stops doing so still fails.
  const marksProvenance = skin !== 'mulibplay';
  const badges = [...window.document.querySelectorAll('.src')];
  if (marksProvenance) {
    check(badges.length > 0, 'no provenance badge rendered anywhere');
    check(badges.some(b => b.dataset.src === 'musicbrainz'),
          'the MusicBrainz-sourced name is not marked as one');
  } else {
    check(badges.length === 0,
          `${skin} is exempt from provenance marks but rendered ${badges.length}`);
  }
  check(badges.every(b => b.textContent.trim()),
        'a provenance badge rendered empty');
  check(badges.every(b => b.title && /from /.test(b.title)),
        'a provenance badge carries no explanation on hover');
  // The badge must not be mistakeable for part of the name: it is a separate
  // element, so anything wanting the bare name can still get it.
  if (title) {
    check([...title.childNodes].some(n => n.nodeType === 3 &&
          n.textContent.includes('A Passage With Reasons')),
          'the title text is not a text node of its own');
  }

  // A skin that moves settings behind a gear must be able to open it again.
  // The controls stay in the DOM either way -- the bindings attach once at
  // load -- so the check is that the panels actually swap.
  const gear = window.document.getElementById('gear');
  if (gear) {
    const main = window.document.getElementById('panel-main');
    const set = window.document.getElementById('panel-settings');
    check(main && set, 'a gear needs both panels to switch between');
    check(!main.hidden && set.hidden, 'settings must start closed');
    // A real click, not `onclick()`: what the panel loads when it opens hangs
    // off a second listener, which a direct call never reached -- so until
    // 2026-10-17 no row filled on opening was ever exercised here.
    gear.dispatchEvent(new window.MouseEvent('click', { bubbles: true }));
    check(main.hidden && !set.hidden, 'the gear must open the settings screen');
    check(gear.getAttribute('aria-expanded') === 'true', 'aria-expanded must follow');
    // The controls moved there must still be wired to the engine.
    const fade = window.document.getElementById('skipfade');
    check(fade && typeof fade.onchange === 'function',
          'the skip control must still be bound after the move');
    fade.value = 3;
    fade.onchange();
    // The resume interval is bound in the same panel and must reach the engine.
    const rs = window.document.getElementById('resumesave');
    if (rs) {
      check(rs.value === '5.0', `resume interval should show 5.0 s, got ${rs.value}`);
      rs.value = 30; rs.onchange();
      check(posted.includes('/resume/save/30000'),
            `resume interval must post, got ${JSON.stringify(posted)}`);
    }
    check(posted.includes('/skip/fade/3000'),
          `a moved control must still reach the engine, posted ${JSON.stringify(posted)}`);
    // A skin with a Power row shows the supply's recent dips once the panel
    // opens `[APP-PWR-010]`.
    const pw = window.document.getElementById('pw-state');
    if (pw) {
      for (let i = 0; i < 5; i++) await new Promise(r => setTimeout(r, 0));
      const row = window.document.getElementById('power-row');
      check(row && !row.hidden, 'the Power row must show where /power has a monitor');
      check(pw.textContent.includes('Supply dipped 3 times in the last hour, the last 2 min ago'),
            `the Power row must say the recent dips, got "${pw.textContent}"`);
      check(pw.textContent.includes('processor slowed in 2 of this hour'),
            `the Power row must say the throttling, got "${pw.textContent}"`);
      check(pw.textContent.includes('audio ran short in 1 of'),
            `the Power row must put the underruns beside it, got "${pw.textContent}"`);
      const items = window.document.querySelectorAll('#pw-list li');
      check(items.length === 2 && items[0].textContent.endsWith('6 s low'),
            `the Power row must list the dips newest first, got ${items.length}`);
      const cells = window.document.querySelectorAll('#pw-day span');
      check(cells.length === 144, `the day must be 144 ten-minute cells, got ${cells.length}`);
      check(window.document.querySelectorAll('#pw-day span.pw-3.pw-u').length === 1,
            'the worst cell must read red, edged where the audio ran short');
      const note = window.document.getElementById('pw-day-note').textContent;
      check(note.includes('Last 24 h: 16 dips') && note.includes('most in ten minutes: 14') &&
            note.includes('from the health log'),
            `the day's note must total it and say its source, got "${note}"`);
    }
    gear.onclick();
    check(!main.hidden && set.hidden, 'the gear must close it again');
  }

  // A skin offering play history must be able to open it, fetch a page, and
  // close again without disturbing the other two panels `[REQ-VIS-250]`.
  const histBtn = window.document.getElementById('histbtn');
  if (histBtn) {
    const main = window.document.getElementById('panel-main');
    const hist = window.document.getElementById('panel-history');
    check(main && hist, 'a history button needs both panels to switch between');
    check(!main.hidden && hist.hidden, 'history must start closed');
    histBtn.onclick();
    await new Promise(r => setTimeout(r, 20));
    check(main.hidden && !hist.hidden, 'the history button must open the history screen');
    check(histBtn.getAttribute('aria-expanded') === 'true', 'aria-expanded must follow');
    const rows = () => [...window.document.querySelectorAll('#histtable tbody tr')];
    check(rows().length === HISTORY.entries.length,
          `history should render ${HISTORY.entries.length} rows, got ${rows().length}`);
    check(rows().some(r => /Played/.test(r.textContent)), 'a play must read as Played');
    check(rows().some(r => /Skipped/.test(r.textContent)), 'a skip must read as Skipped');
    check(rows().some(r => /91%|91\.4%/.test(r.textContent)), 'a known percentage must be shown');
    check(rows().some(r => /—/.test(r.textContent)),
          'a row with no percentage must read as absent, not 0%');
    // ⟲ on the one row Rew plays next, told from a play with the same id by
    // its kind [SPEC-REW-070].
    const marked = rows().filter(r => r.classList.contains('rew-next'));
    check(marked.length === 1 && /Another Song/.test(marked[0].textContent),
          `Rew's marker must sit on the skip row alone, got ${marked.length} row(s)`);

    // "Flag this for review" `[REQ-VIS-265]`: a checkbox where a stable
    // subject exists, nothing where it does not, and toggling it posts the
    // new state -- checking and unchecking are the same call either way.
    const boxes = () => rows().map(r => r.querySelector('input[type=checkbox]'));
    check(boxes().filter(Boolean).length === 2,
          `expected 2 flaggable rows, got ${boxes().filter(Boolean).length}`);
    check(boxes()[2] === null, 'a row with no stable subject must offer no checkbox at all');
    check(boxes()[0].checked === false && boxes()[1].checked === true,
          'the checkbox must start in the state the server reported');
    boxes()[0].checked = true;
    boxes()[0].onchange();
    await new Promise(r => setTimeout(r, 20));
    check(posted.some(u => u === '/history/flag/recording/' +
                            'aaaaaaaa-0000-0000-0000-000000000001?flagged=true'),
          `expected a flag POST, got ${JSON.stringify(posted)}`);

    histBtn.onclick();
    check(!main.hidden && hist.hidden, 'the history button must close it again');
  }

  // The clock's offset from UTC, where a skin offers it [SPEC-DIR-183]:
  // shown as RICH says, typed by hand, and resynced from the OS.
  const utcBox = window.document.getElementById('utcoffset');
  if (utcBox) {
    check(utcBox.value === '-05:00', `the offset should read -05:00, got "${utcBox.value}"`);
    check(window.document.getElementById('utcsource').textContent === 'from the OS',
          'and say it came from the OS');
    // Its own posts only, taken back out after: the run's tally of what a
    // skin posts is checked below and knows nothing of this control.
    const before = posted.length;
    const mine = () => posted.slice(before);
    utcBox.value = '+05:30';
    utcBox.onchange();
    check(mine().includes('/clock/utc-offset/330'), `typing +05:30 posts 330, posted ${JSON.stringify(mine())}`);
    utcBox.value = 'noon';
    utcBox.onchange();
    check(mine().length === 1, 'something that is not an offset posts nothing');
    window.document.getElementById('utcresync').onclick();
    check(mine().includes('/clock/utc-offset/os'), `resync posts os, posted ${JSON.stringify(mine())}`);
    posted.splice(before);
  }

  // The programme list orders by engagement time, not by name, and the
  // times beside each button carry whether the schedule is actually the
  // thing choosing right now.
  const stations = window.document.getElementById('stations');
  if (stations) {
    const rows = () => [...stations.querySelectorAll('.stationrow')];
    check(rows().length === RICH.slots.length,
          `stations should render ${RICH.slots.length} rows, got ${rows().length}`);
    const starts = rows().map(r => r.querySelector('.engagetime').textContent);
    const sorted = [...starts].sort();
    check(JSON.stringify(starts) === JSON.stringify(sorted),
          `programmes should be ordered by start time, got ${JSON.stringify(starts)}`);
    // RICH sets slot_manual: true -- the clock is not the one choosing.
    check(rows().every(r => r.querySelector('.engagetime').classList.contains('dim')),
          'engagement times must read as inert while a manual pick is in force');
    sock.onmessage({ data: JSON.stringify({ ...RICH, slot_manual: false, program_manual: false }) });
    check(rows().every(r => !r.querySelector('.engagetime').classList.contains('dim')),
          'engagement times must read as live once the clock is choosing again');
    // Restore the state later checks in this run expect.
    sock.onmessage({ data: JSON.stringify(RICH) });

    // Unchecking must freeze on whatever is engaged right now, not do
    // nothing and let the next snapshot spring the box back on -- the
    // control being a dead end in that direction is the bug this guards.
    sock.onmessage({ data: JSON.stringify({ ...RICH, slot_manual: false, program_manual: false }) });
    const autoclock = window.document.getElementById('autoclock');
    autoclock.checked = false;
    autoclock.onchange({ target: autoclock });
    const active = RICH.slots.find(p => p.name === RICH.slot);
    check(posted.includes(`/programme/slot/${active.id}`),
          `unchecking must freeze on the active slot, posted ${JSON.stringify(posted)}`);
  }

  // Picking which passage the explanation panel describes `[REQ-VIS-100]`.
  // The skin that does this shows ONE control set beside the picked row, so
  // the rows must not carry their own -- two ways to move a passage is how they
  // drift apart.
  const nowrow = window.document.getElementById('nowrow');
  if (nowrow) {
    const rows = () => [...window.document.querySelectorAll('#queue li')];
    check(nowrow.classList.contains('picked'),
          'the playing passage must be picked to begin with');
    check(rows().every(r => !r.querySelector('.qedit')),
          'rows must not carry controls when the skin uses one shared set');
    check(window.document.getElementById('qpick').hidden,
          'the shared controls belong to a queued row, not the playing one');

    rows()[0].onclick();
    await new Promise(r => setTimeout(r, 20));
    check(!nowrow.classList.contains('picked'), 'picking a queued row unpicks the playing one');
    check(rows()[0].classList.contains('picked'), 'the picked row must be marked');
    const qp = window.document.getElementById('qpick');
    check(!qp.hidden, 'picking a queued row must reveal the controls');
    check(qp.querySelector('.qedit'), 'the shared set must hold the edit controls');
    // They ride the heading rather than taking a line of their own, so the
    // queue does not shift as rows are picked.
    const head = qp.closest('.qhead');
    check(head && head.querySelector('h2'),
          'the shared controls must sit on the section heading row');
    // The picked row is the one highlighted, so the controls must not name it
    // again: that repetition was removed and should not come back.
    check(!/Next One/.test(qp.textContent),
          `the controls must not repeat the picked title, got ${JSON.stringify(qp.textContent)}`);
    // The panel must now describe the PICKED passage, not the playing one.
    check(/Queued Reasons/.test(window.document.getElementById('why').textContent),
          'the explanation must follow the pick');
    check(/Next One/.test(window.document.getElementById('whotitle').textContent),
          'the heading must name the passage being explained');
    // And they must act on the picked passage, not on whatever was first.
    //
    // A real dispatched click, not a direct `onclick()` call: the handler is
    // delegated to the document in the capture phase precisely so it survives
    // the buttons being rebuilt, and reaching for a property no button carries
    // any more would test nothing at all. This is the path a listener uses.
    const fire = b => b.dispatchEvent(new window.MouseEvent('click', { bubbles: true }));

    // The press is acknowledged the moment the pointer lands, before the
    // request goes anywhere and before any snapshot could come back. That is
    // the point of raising it there: it is the one signal that cannot be lost
    // to a rebuild or held up by a round trip.
    const first = qp.querySelectorAll('button')[0];
    first.dispatchEvent(new window.MouseEvent('pointerdown', { bubbles: true }));
    check(first.classList.contains('acked'),
          'a pointer landing on a queue verb must acknowledge it at once');

    fire(qp.querySelectorAll('button')[0]);
    // The ENTRY's id, not the passage's `[REQ-VIS-186]`. The fixture gives them
    // different values precisely so a control still addressing the passage
    // fails here rather than passing by coincidence.
    check(posted.some(u => u === '/queue/101/remove'),
          `the shared controls must act on the picked entry, posted ${JSON.stringify(posted)}`);

    // The fault all of this exists to close: the control set was emptied and
    // refilled on every snapshot, twice a second, so a press whose mousedown
    // and mouseup fell either side of one was never delivered as a click at
    // all -- which is what made these controls feel intermittent. Push the
    // same snapshot twice: the queue has not changed, so the buttons must be
    // the same objects afterwards, and must still act.
    sock.onmessage({ data: JSON.stringify(RICH) });
    await new Promise(r => setTimeout(r, 20));
    const held = qp.querySelectorAll('button')[0];
    sock.onmessage({ data: JSON.stringify(RICH) });
    await new Promise(r => setTimeout(r, 20));
    check(qp.querySelectorAll('button')[0] === held,
          'a snapshot that does not change the queue must not replace the controls');
    fire(qp.querySelectorAll('button')[0]);
    check(posted.filter(u => u === '/queue/101/remove').length === 2,
          `a control must still act after a snapshot, posted ${JSON.stringify(posted)}`);

    // A shift that the engine would clamp answers 204 like any other, so a
    // live-looking button at the end of the queue is one that can never do
    // anything `[REQ-VIS-185]`. The picked entry is first, so `sooner` is the
    // one with nowhere to go.
    const verbs = [...qp.querySelectorAll('button')];
    check(verbs[1] && verbs[1].disabled,
          'the first queued entry cannot be moved sooner, and must say so');
    check(verbs[2] && !verbs[2].disabled,
          'it can still be moved later, so that verb must stay live');

    // A refused request must not look like a taken one. The engine answers 404
    // for an entry that has already left the queue, which is exactly the race a
    // listener runs into by pressing twice.
    refuse = true;
    fire(verbs[2]);
    await new Promise(r => setTimeout(r, 20));
    check(!verbs[2].classList.contains('acked') && verbs[2].classList.contains('failed'),
          'a refused queue edit must say so rather than fading out like a success');
    refuse = false;

    nowrow.onclick();
    await new Promise(r => setTimeout(r, 20));
    check(nowrow.classList.contains('picked'), 'the playing passage must be pickable again');
    // And the controls go away with the selection. Only the appearing half was
    // asserted before, so a skin that revealed them and never hid them again
    // would have passed.
    check(window.document.getElementById('qpick').hidden,
          'unpicking the queued row must hide the controls again');
  }

  // A host control the host cannot honour is hidden, not drawn to fail
  // `[GDE-HST-360]` -- and only on an explicit false, so a snapshot that does
  // not carry `capabilities` at all hides nothing.
  // One capability can govern several rows: `follow` hides every setting that
  // only means something inside an echo fleet `[REQ-AND-170]`. And a host
  // that forbids writing beside the audio hides that setting `[REQ-AND-200]`.
  const capRows = { restart: ['restart'], power_off: ['power'], wifi: ['wifi-row'],
                    bluetooth: ['speakers'], led: ['led-row'], radios: ['radios'],
                    follow: ['echo-trim-row', 'follow-row', 'join-row'],
                    writes_beside_audio: ['sidecar-row'] };
  const eachRow = (fn) => { for (const [cap, ids] of Object.entries(capRows)) for (const id of ids) fn(cap, id); };
  if (window.document.getElementById('power')) {
    const row = id => window.document.getElementById(id);
    const none = Object.fromEntries(Object.keys(capRows).map(k => [k, false]));
    sock.onmessage({ data: JSON.stringify({ ...RICH, capabilities: none }) });
    eachRow((cap, id) =>
      check(row(id) && row(id).hidden, `#${id} must be hidden when capabilities.${cap} is false`));
    const { capabilities, ...older } = RICH;
    sock.onmessage({ data: JSON.stringify(older) });
    eachRow((cap, id) =>
      check(row(id) && !row(id).hidden, `#${id} must show when the snapshot says nothing of ${cap}`));
    sock.onmessage({ data: JSON.stringify(RICH) });
    eachRow((cap, id) =>
      check(row(id) && !row(id).hidden, `#${id} must show when capabilities.${cap} is true`));
  }

  // Development mode must be visible, not remembered `[PI-SET-016]`: a
  // notation that names it and a ground that shifts, both driven by the
  // snapshot so a mode left on cannot look like a mode switched off.
  const dev = window.document.getElementById('devmode');
  if (dev) {
    check(dev.hidden, 'diagnostics notation must be hidden when dev_mode is false');
    check(!window.document.body.classList.contains('dev'),
          'the wine ground must be off when dev_mode is false');
    sock.onmessage({ data: JSON.stringify({ ...RICH, dev_mode: true }) });
    check(!dev.hidden, 'diagnostics notation must appear when dev_mode is true');
    check(window.document.body.classList.contains('dev'),
          'the ground must shift when dev_mode is true');
    sock.onmessage({ data: JSON.stringify(RICH) });
    check(dev.hidden, 'and clear again when it goes off');
  }

  // Startup: the web server binds before the Program Director is built, so for
  // those seconds the snapshot reports no programmes because none are KNOWN
  // yet. Rendering that as a silently blank panel read as the feature having
  // broken, and keeping the previous rows on screen instead would be worse --
  // `/programme/slot/{id}` validates against this very list, so a press in that
  // window is answered 404 and dropped without a word.
  //
  // `pool` is absent exactly while there is no Director, which is what tells
  // "not yet" apart from "none configured" without resorting to a timer.
  {
    const prog = window.document.getElementById('prog');
    const starting = { ...RICH, slots: [], slot: null, programs: [], program: null, pool: null };
    sock.onmessage({ data: JSON.stringify(starting) });
    await new Promise(r => setTimeout(r, 20));
    if (stations) {
      check(/starting/i.test(stations.textContent),
            `an empty list must say the Director is starting, got ${JSON.stringify(stations.textContent)}`);
      check(window.document.getElementById('autoclock').disabled,
            'the autoselect box must not accept a choice it cannot name a programme for');
    }
    if (prog) {
      check(prog.disabled, 'the picker must not look usable while it can offer nothing');
      check(/starting/i.test(prog.textContent),
            `the picker must say why it is empty, got ${JSON.stringify(prog.textContent)}`);
    }

    // A Director that IS there and still reports none means the programme has
    // no time slots `[ENT-SLOT-010]`. Saying "starting" for ever would be a lie
    // on such a system.
    sock.onmessage({ data: JSON.stringify({ ...starting, pool: [0, 0] }) });
    await new Promise(r => setTimeout(r, 20));
    const shown = stations ? stations.textContent : (prog ? prog.textContent : '');
    check(/no time slots/i.test(shown) && !/starting/i.test(shown),
          `a Director reporting none must not read as starting up, got ${JSON.stringify(shown)}`);

    // And it all comes back when the programmes do.
    sock.onmessage({ data: JSON.stringify(RICH) });
    await new Promise(r => setTimeout(r, 20));
    if (stations) {
      check(stations.querySelectorAll('.button, .buttonOn').length === RICH.slots.length,
            'the station buttons must return when the Director does');
      check(!window.document.getElementById('autoclock').disabled,
            'and the autoselect box must be usable again');
    }
    if (prog) check(!prog.disabled, 'the picker must be usable again');
  }

  // The same guarantee for the skins that put a control set on every row
  // rather than one beside the picked one. A queue that has not changed must
  // come through a snapshot as the very same rows: rebuilding them regardless
  // is what dropped presses that spanned a push.
  const qlist = window.document.getElementById('queue');
  if (qlist && qlist.firstElementChild) {
    sock.onmessage({ data: JSON.stringify(RICH) });
    await new Promise(r => setTimeout(r, 20));
    const firstRow = qlist.firstElementChild;
    sock.onmessage({ data: JSON.stringify(RICH) });
    await new Promise(r => setTimeout(r, 20));
    check(qlist.firstElementChild === firstRow,
          'a snapshot that does not change the queue must not rebuild its rows');
    // And a queue that HAS changed must still be redrawn -- a guard that never
    // lets go is the same bug wearing the opposite coat.
    sock.onmessage({ data: JSON.stringify({ ...RICH, queue: RICH.queue.slice(1) }) });
    await new Promise(r => setTimeout(r, 20));
    check(qlist.children.length === 1,
          `a changed queue must redraw, got ${qlist.children.length} rows`);
    sock.onmessage({ data: JSON.stringify(RICH) });
    await new Promise(r => setTimeout(r, 20));
  }

  // `+1` when a history panel exists: the flag-checkbox toggle above posts
  // once, on top of whatever this skin's other controls already send
  // `[REQ-VIS-265]`.
  // The shared-control skin sends three: a remove, the same remove again to
  // prove the buttons still work after a snapshot, and a shift the stub
  // refuses so the failed state has something to report.
  // `+2` for the Play and Pause presses above, which exist to prove they do
  // NOT flash; they still reach the engine like any other press.
  // Churn: what one snapshot rewrites when nothing but the clock has moved
  // `[LOG-SPK-900]`. The player pushes one every 500 ms, and on a phone the
  // lempi skin cost ~130% of a core to draw them. A mutation the browser has
  // to lay out again is the unit that cost is paid in.
  let churn = null;
  {
    const settle = () => new Promise(r => setTimeout(r, 20));
    sock.onmessage({ data: JSON.stringify(RICH) });
    await settle();
    const records = [];
    const obs = new window.MutationObserver(rs => records.push(...rs));
    obs.observe(window.document.body,
                { subtree: true, childList: true, characterData: true, attributes: true });
    sock.onmessage({ data: JSON.stringify({ ...RICH, position_ms: RICH.position_ms + 500 }) });
    await settle();
    records.push(...obs.takeRecords());
    obs.disconnect();
    const where = n => {
      for (let e = n.nodeType === 1 ? n : n.parentElement; e; e = e.parentElement) {
        if (e.id) return '#' + e.id;
      }
      return '(no id)';
    };
    const by = {};
    for (const r of records) {
      const k = `${where(r.target)} ${r.type}${r.attributeName ? `(${r.attributeName})` : ''}`;
      by[k] = (by[k] || 0) + 1;
    }
    churn = { total: records.length, by };
    // The reference skin is held to the minimum: a clock-only snapshot moves
    // the clock and the bar, and nothing else. Measured 102 before
    // 2026-09-26. The others are reported, not yet held.
    if (skin === 'lempi') {
      const extra = Object.keys(by).filter(k => !/^#(time|fill) /.test(k));
      check(extra.length === 0,
            `a clock-only snapshot rewrote more than the clock: ${extra.join(', ')}`);
    }
  }

  const expectedPosts = 2 + (gear ? (nowrow ? 7 : 4) : 2) + (stations ? 1 : 0) + (histBtn ? 1 : 0)
                        + (rew ? 1 : 0);
  const ok = errors.length === 0 && posted.length === expectedPosts
             && opts === skins.length && posted[1] === '/volume/-18';
  if (!ok) failures++;
  console.log(
    `${skin.padEnd(11)} ${ok ? 'OK  ' : 'FAIL'}  ` +
    `title=${JSON.stringify((title && title.textContent) || '').slice(0, 30).padEnd(32)} ` +
    `badges=${badges.length} ` +
    `queue=${queue ? queue.children.length : '-'} rows  posted=${JSON.stringify(posted)}  ` +
    `picker=${opts}`);
  for (const e of errors) console.log('    ! ' + e);
  if (churn) {
    const top = Object.entries(churn.by).sort((a, b) => b[1] - a[1]);
    console.log(`    churn: ${churn.total} mutation(s) for a snapshot where only the clock moved`);
    for (const [k, n] of top.slice(0, 25)) console.log(`      ${String(n).padStart(4)}  ${k}`);
  }
}


// ---------------------------------------------------------------------------
// The browse page. Its own check, because it is not a skin: it has no socket,
// it drives three listings and a selection, and it is where the last several
// faults landed -- an empty listing that was really a failed query, a dead end
// on an artist, and an order that came out backwards.
async function runBrowse() {
  const html = fs.readFileSync(path.join(ROOT, 'browse.html'), 'utf8');
  const dom = new JSDOM(html, { runScripts: 'dangerously', url: 'http://localhost/browse' });
  const { window } = dom;
  const errors = [];
  window.console.error = (...a) => errors.push(a.join(' '));

  const create = window.document.createElement.bind(window.document);
  window.document.createElement = tag => {
    const el = create(tag);
    if (tag === 'link' || tag === 'script') setTimeout(() => el.onload && el.onload(), 0);
    return el;
  };

  const ARTISTS = [{ name: 'ABBA', artist: null, passages: 3, plays: 9 },
                   { name: 'Steely Dan', artist: null, passages: 8, plays: 40 }];
  // Each by its identity [SPEC-AID-020]. Heart's two Greatest Hits share a
  // name and a credit, and are told apart by year [SPEC-AID-050]; ZZ Top's
  // shares only the name, and needs none.
  const ALBUMS = [{ name: 'Aja', artist: 'Steely Dan', passages: 7, plays: 30, id: 'r:aja', year: '1977' },
                  { name: 'Greatest Hits', artist: 'Heart', passages: 15, plays: 0, id: 'r:h86', year: '1986' },
                  { name: 'Greatest Hits', artist: 'Heart', passages: 17, plays: 0, id: 'r:h98', year: '1998' },
                  { name: 'Greatest Hits', artist: 'ZZ Top', passages: 18, plays: 0, id: 'r:zz', year: '1992' }];
  // Opened as an album, each names its album passage [SPEC-ALB-010]: the
  // third is held with a stand-in on another album, the fourth held with
  // none, and the fifth is a join with no album passage [SPEC-ALB-040].
  // The second is credited to a guest, as a compilation's tracks each are,
  // so an album opened from Steely Dan opens with it unticked [SPEC-ALB-025].
  const TRACKS = [
    // `album_passage` is a uid on the wire, under its old name.
    { passage_uid: U(11), title: 'Black Cow', artist: 'Steely Dan', album: 'Aja', plays: 4, track_no: 1, disc_no: 1,
      album_passage: U(21) },
    { passage_uid: U(12), title: 'Aja', artist: 'Wayne Shorter', album: 'Aja', plays: 2, track_no: 2, disc_no: 1,
      album_passage: U(22) },
    { passage_uid: U(13), title: 'Deacon Blues', artist: 'Steely Dan', album: 'Aja', plays: 0, track_no: 3, disc_no: 1,
      album_passage: U(23), album_hold: 'damaged rip', stand_in: { passage_uid: U(33), album: 'Gold' } },
    { passage_uid: U(14), title: 'Peg', artist: 'Steely Dan', album: 'Aja', plays: 0, track_no: 4, disc_no: 1,
      album_passage: U(24), album_hold: 'damaged rip' },
    { passage_uid: U(15), title: 'Home at Last', artist: 'Steely Dan', album: 'Aja', plays: 0, track_no: 5, disc_no: 1 },
  ];
  // What is ticked, or sent, as the fixture's numbers.
  const us = (...ns) => ns.map(U).join(',');

  const posted = [];
  const asked = [];                      // every /browse/tracks request, as sent
  let fail = null;                       // set to make /browse/* answer 500
  window.fetch = (url, opts) => {
    if (opts && opts.method === 'POST') { posted.push(url); return Promise.resolve({ ok: true }); }
    if (url === '/skins') return Promise.resolve({ json: () => Promise.resolve([]) });
    const m = /^\/browse\/(\w+)/.exec(url);
    if (m) {
      if (m[1] === 'tracks') asked.push(url);
      if (fail) return Promise.resolve({ ok: false, status: fail });
      const rows = { artists: ARTISTS, albums: ALBUMS, tracks: TRACKS }[m[1]] || [];
      return Promise.resolve({ ok: true, json: () => Promise.resolve(rows) });
    }
    return Promise.reject(new Error('unexpected fetch ' + url));
  };

  const runScript = src => {
    const el = create('script');
    el.textContent = src;
    window.document.body.appendChild(el);
  };
  runScript(fs.readFileSync(path.join(ROOT, 'core.js'), 'utf8'));
  runScript(fs.readFileSync(path.join(ROOT, 'browse.js'), 'utf8'));

  const settle = () => new Promise(r => setTimeout(r, 30));
  await settle(); await settle();

  const $ = id => window.document.getElementById(id);
  // Rows of the listing itself: not the letter headings, and not an album's
  // sleeve, which sits above its first track [REQ-VIS-184].
  const rows = () => [...window.document.querySelectorAll('#rows li')]
    .filter(li => !li.classList.contains('letter') && !li.classList.contains('sleeves'));
  const check = (cond, msg) => { if (!cond) errors.push(msg); };

  // Artists list, with the alphabet built from what is actually there.
  check(rows().length === 2, `artists: ${rows().length} rows, want 2`);
  const az = [...window.document.querySelectorAll('#az button')];
  check(az.length === 27, `alphabet: ${az.length} letters, want 27`);
  check(az.some(b => b.textContent === 'A' && !b.disabled), 'A should be live');
  check(az.some(b => b.textContent === 'Q' && b.disabled), 'Q should be disabled');
  check($('verbs').hidden, 'the verbs belong to the track listing only');
  check($('v-all').hidden && $('v-none').hidden, 'Select and Unselect all belong to an opened album only');

  // An artist narrows to albums; an album narrows to its tracks.
  rows()[1].onclick();
  await settle();
  check($('crumbs').textContent.includes('Steely Dan'), 'crumb trail should name the artist');
  rows()[0].onclick();
  await settle();
  check(!$('verbs').hidden, 'the verbs appear on tracks');
  check(!$('v-all').hidden && !$('v-all').disabled, 'an opened album offers Select all');
  check(!$('v-none').hidden, 'an opened album offers Unselect all');
  check(rows().length === 5, `album tracks: ${rows().length}, want 5`);
  // Asked for whole: the artist it was reached through is not a filter, or
  // a compilation shows only that artist's tracks [REQ-VIS-183].
  check(asked[asked.length - 1] === '/browse/tracks?album_id=r%3Aaja',
        `an opened album is asked for whole, by its identity, got ${asked[asked.length - 1]}`);
  check($('crumbs').textContent.includes('Steely Dan'), 'the trail still names the artist it came through');
  // Opened from an artist, only that artist's tracks are ticked, as Select
  // all would tick them: Black Cow, and Deacon Blues by its stand-in. Not
  // the guest's track, the held one with no stand-in, or the join.
  const ticked = () => [...window.document.querySelectorAll('.pick:checked')].map(b => b.value).join(',');
  check(ticked() === us(21, 33), `opened from Steely Dan, want 21,33 ticked, got ${ticked()}`);
  check(!$('v-now').disabled && !$('v-none').disabled, 'an album opened ticked arms the verbs');
  check(!$('v-all').disabled, 'Select all still offers the whole album');

  // Unselect all clears it, and is then disabled like the verbs.
  $('v-none').onclick();
  check(ticked() === '', `Unselect all must untick everything, got ${ticked()}`);
  check($('v-none').disabled, 'Unselect all is disabled with nothing ticked');
  // The album's sleeve, front and back, through its first track's passage.
  const sleeve = [...window.document.querySelectorAll('#rows li.sleeves img')].map(i => i.getAttribute('src'));
  check(sleeve.join(' ') === `/art/${U(11)} /art/${U(11)}/back`,
        `an opened album shows its sleeve through its first track, got ${sleeve.join(' ') || 'none'}`);
  // Album order, so the number leads and the alphabet is gone.
  check(rows()[0].textContent.includes('1. Black Cow'), 'track number should lead in album order');
  check(window.document.querySelectorAll('#az button').length === 0,
        'no alphabet over a running order');

  // A passage's own facts [REQ-VIS-270] are one tap away, without also
  // ticking the row's checkbox underneath it.
  const info = rows()[0].querySelector('a.info');
  check(!!info, 'each track row must carry an info link');
  check(info && info.getAttribute('href') === `/passage/${U(11)}`,
        `the info link must name this row's own passage, got ${info && info.getAttribute('href')}`);
  // Not a real dispatched click -- jsdom attempts actual navigation for an
  // `<a href>`'s default action, which it does not implement and would log
  // as a spurious error here. Checking that the handler itself calls
  // `stopPropagation` is what actually matters: that call is the only thing
  // standing between a real tap and also ticking the row underneath it.
  let stopped = false;
  info.onclick({ stopPropagation: () => { stopped = true; } });
  check(stopped, "the info link's own click handler must call stopPropagation");

  // Nothing selected: the verbs must refuse rather than act.
  check($('v-now').disabled && $('v-next').disabled && $('v-last').disabled,
        'verbs must start disabled');
  $('v-next').onclick();
  check(posted.length === 0, 'a disabled verb must not post');

  // Tick two by hand, in listing order, and queue them as one request -- as
  // their album passages, since this is an opened album [SPEC-ALB-010].
  rows()[0].onclick();
  rows()[1].onclick();
  check(!$('v-next').disabled, 'a selection must arm the verbs');
  $('v-next').onclick();
  await settle();
  check(posted.length === 1, `one request, got ${posted.length}`);
  check(posted[0] === `/queue/${us(21, 22)}/next`,
        `must send the album passages in listing order, got ${posted[0]}`);
  check(window.document.querySelectorAll('.pick:checked').length === 0, 'queueing clears the selection');

  // The fallbacks are said on the row, not silently equivalent.
  check(/radio cut/.test(rows()[4].textContent), 'a track with no album passage says it plays its radio cut');
  check(/from Gold/.test(rows()[2].textContent), 'a held track names where its stand-in comes from');

  // Select all: the whole album, a stand-in for the held track that has one,
  // and neither the held track without one nor the join [SPEC-ALB-050].
  $('v-all').onclick();
  check($('v-all').disabled, 'with the whole album ticked, Select all has nothing left to do');
  check(/3 tracks selected · 2 left out/.test($('picked').textContent),
        `what it leaves out is counted, got "${$('picked').textContent}"`);
  $('v-last').onclick();
  await settle();
  check(posted[1] === `/queue/${us(21, 22, 33)}/last`, `Select all must send 21,22,33, got ${posted[1]}`);

  // Unselect all after Select all; a held track ticked by hand is the held
  // passage itself, which a person may still choose.
  $('v-all').onclick();
  $('v-none').onclick();
  check(ticked() === '', 'Unselect all must untick the whole album');
  rows()[3].onclick();
  $('v-now').onclick();
  await settle();
  check(posted[2] === `/queue/${U(24)}/now`, `a held track ticked by hand is itself, got ${posted[2]}`);

  // From the Album tab, an album opens wholly ticked, guest and all, and its
  // trail leads back to the albums rather than naming an artist.
  window.document.querySelector('[data-kind="albums"]').onclick();
  await settle();
  rows()[0].onclick();
  await settle();
  check(asked[asked.length - 1] === '/browse/tracks?album_id=r%3Aaja',
        `from the Album tab, asked for whole, by its identity, got ${asked[asked.length - 1]}`);
  // Same-named albums: the year only where name and credit are the same.
  const sub = i => rows()[i].querySelector('.name span').textContent;
  window.document.querySelector('[data-kind="albums"]').onclick();
  await settle();
  check(sub(1) === 'Heart · 1986' && sub(2) === 'Heart · 1998' && sub(3) === 'ZZ Top',
        `same-named albums told apart, got ${[1, 2, 3].map(sub).join(' | ')}`);
  rows()[2].onclick();
  await settle();
  check(asked[asked.length - 1] === '/browse/tracks?album_id=r%3Ah98',
        `a Greatest Hits opens as itself, got ${asked[asked.length - 1]}`);
  window.document.querySelector('[data-kind="albums"]').onclick();
  await settle();
  rows()[0].onclick();
  await settle();
  check(ticked() === us(21, 22, 33), `from the Album tab, want 21,22,33 ticked, got ${ticked()}`);
  check($('v-all').disabled, 'opened whole, Select all has nothing left to do');
  check(/^All albums › Aja$/.test($('crumbs').textContent),
        `the trail leads back to the albums, got "${$('crumbs').textContent}"`);
  // A search inside the album does not tick it all again.
  $('v-none').onclick();
  $('q').value = 'a';
  $('q').oninput();
  await new Promise(r => setTimeout(r, 260));
  check(ticked() === '', `a search inside an album must not re-tick it, got ${ticked()}`);

  // Each track's artist is a link to that artist's page, the guest's too,
  // and following it does not tick the row underneath.
  const by = rows()[1].querySelector('a.artist');
  check(by && by.textContent === 'Wayne Shorter',
        `an opened album's artist must be a link, got ${by && by.textContent}`);
  let followed = { stopped: false, prevented: false };
  by && by.onclick({ stopPropagation: () => { followed.stopped = true; },
                     preventDefault: () => { followed.prevented = true; } });
  await settle();
  check(followed.stopped && followed.prevented, "the artist link's handler must not tick the row or navigate");
  check(ticked() === '', `following an artist must not tick the row, got ${ticked()}`);
  check(window.document.querySelector('[data-kind="albums"]').getAttribute('aria-selected') === 'true'
        && /^All artists › Wayne Shorter$/.test($('crumbs').textContent),
        `the link leads to the artist's page, got "${$('crumbs').textContent}"`);

  // In the Track tab a track's album is a link to it, and its artist to
  // theirs [REQ-VIS-198]. A search carries across tabs, but not into what a
  // link opens: an album followed from a searched track is the whole album.
  $('q').value = 'cow';
  window.document.querySelector('[data-kind="tracks"]').onclick();
  await settle();
  check(asked[asked.length - 1] === '/browse/tracks?q=cow',
        `a search carries across tabs, got ${asked[asked.length - 1]}`);
  const on = rows()[0].querySelector('a.album');
  check(on && on.textContent === 'Aja', `a track's album must be a link, got ${on && on.textContent}`);
  check((rows()[0].querySelector('a.artist') || {}).textContent === 'Steely Dan',
        "a track's artist must be a link too");
  on && on.onclick({ stopPropagation() {}, preventDefault() {} });
  await settle();
  check(asked[asked.length - 1] === `/browse/tracks?album_of=${U(11)}` && $('q').value === '',
        `the album opens whole, not searched, got ${asked[asked.length - 1]} q="${$('q').value}"`);
  check(ticked() === us(21, 22, 33), `followed from all tracks, it opens wholly ticked, got ${ticked()}`);
  check(/^All albums › Aja$/.test($('crumbs').textContent),
        `followed from all tracks, the trail leads to the albums, got "${$('crumbs').textContent}"`);
  window.document.querySelector('[data-kind="tracks"]').onclick();
  await settle();
  rows()[1].querySelector('a.artist').onclick({ stopPropagation() {}, preventDefault() {} });
  await settle();
  check(/^All artists › Wayne Shorter$/.test($('crumbs').textContent),
        `a track's artist leads to their page, got "${$('crumbs').textContent}"`);

  // A failed query must say so, not render as an empty library.
  fail = 500;
  $('q').value = 'zzz';
  $('q').oninput();
  await new Promise(r => setTimeout(r, 260));
  check(/could not read/i.test($('note').textContent),
        `a failed query must be reported, got "${$('note').textContent}"`);

  console.log(`${'browse'.padEnd(11)} ${errors.length ? 'FAIL' : 'OK  '}  ` +
              `${rows().length} rows rendered, posted=${JSON.stringify(posted)}`);
  for (const e of errors) console.log('    ! ' + e);
  if (errors.length) failures++;
}

// ---------------------------------------------------------------------------
// The review page. It records judgements that later change what a passage IS,
// so the things worth pinning are the refusals: only contradictions listed, no
// reassignment without a chosen candidate, and a failed write that does not
// leave a card looking decided.
async function runReview() {
  const html = fs.readFileSync(path.join(ROOT, 'review.html'), 'utf8');
  const dom = new JSDOM(html, { runScripts: 'dangerously', url: 'http://localhost/review' });
  const { window } = dom;
  const errors = [];
  window.console.error = (...a) => errors.push(a.join(' '));
  const create = window.document.createElement.bind(window.document);
  window.document.createElement = tag => {
    const el = create(tag);
    if (tag === 'link' || tag === 'script') setTimeout(() => el.onload && el.onload(), 0);
    return el;
  };

  const QUEUE = {
    progress: { ran: true, checked: 8078, confirmed: 6500, contradicted: 2, decided: 0 },
    items: [
      { passage_uid: U(21), stored_mbid: 'rec-wrong', title: 'Wrong Song',
        artist: 'Some Band', album: 'Some Record', score: 0.97,
        severity: 'wrong-song', rank: 0,
        suggested: [{ mbid: 'rec-real', title: 'Right Song', artist: 'A Band', score: 0.97 }] },
      // A real MusicBrainz id -- the artist-fix panel is only offered
      // against one of these, never a placeholder [SPEC-SUI-197].
      { passage_uid: U(22), stored_mbid: 'aaaaaaaa-0000-0000-0000-000000000022',
        title: 'Another', artist: null,
        album: null, score: 0.93, severity: 'wrong-song', rank: 0, suggested: [] },
      // The bulk of a real library, and off by default: if these render
      // without being asked for, the serious cases are buried again.
      { passage_uid: U(23), stored_mbid: 'rec-press', title: 'Why Worry',
        artist: 'Dire Straits', album: 'Brothers in Arms', score: 0.99,
        severity: 'different-id', rank: 3,
        suggested: [{ mbid: 'rec-51', title: 'Why Worry (5.1 mix)',
                      artist: 'Dire Straits', score: 0.99 }] },
      { passage_uid: U(24), stored_mbid: 'rec-unk', title: 'Obscure', artist: null,
        album: null, score: null, severity: 'unverified', rank: 5, suggested: [] },
      // Already judged in an earlier session, and already written into the
      // library -- the case undo must refuse rather than silently drop.
      { passage_uid: U(25), stored_mbid: 'rec-done', title: 'Settled', artist: 'Someone',
        album: null, score: 0.95, severity: 'wrong-song', rank: 1, suggested: [],
        decision: 'reassigned', chosen_mbid: 'rec-new', applied: true },
    ],
  };
  const RELEASES = [
    { mbid: 'rel-1', title: 'The Album', date: '1985-01-01', status: 'Official',
      track_count: 12, chosen: false },
    { mbid: 'rel-2', title: 'A Later Compilation', date: '2004-01-01',
      status: 'Official', track_count: 20, chosen: false },
  ];
  const posted = [];
  let writeFails = false;
  window.fetch = (url, opts) => {
    if (opts && opts.method === 'POST') {
      posted.push(url);
      if (url.endsWith(`/${U(25)}/reopen`)) {
        // What the server says about withdrawing an applied decision.
        return Promise.resolve({ ok: false, status: 409,
          text: () => Promise.resolve('already applied to the library; use --revert') });
      }
      return Promise.resolve({ ok: !writeFails, status: writeFails ? 500 : 204,
                               text: () => Promise.resolve('') });
    }
    if (url === '/skins') return Promise.resolve({ json: () => Promise.resolve([]) });
    if (url === '/review/queue')
      return Promise.resolve({ ok: true, json: () => Promise.resolve(QUEUE) });
    if (url.startsWith('/review/releases/'))
      return Promise.resolve({ ok: true, json: () => Promise.resolve(RELEASES) });
    if (url.startsWith('/api/musicbrainz/search'))
      return Promise.resolve({ ok: true, json: () => Promise.resolve(
        /q=nothing/.test(url) ? [] : [
          { mbid: 'rec-searched', title: 'Found By Search', artist: 'Some Artist', score: 0.8 },
        ]) });
    return Promise.resolve({ ok: false, status: 404 });
  };
  // jsdom does not fetch `<script src>`; the page's scripts are injected the
  // same way the other checks do it, as classic scripts so `Lempi` is visible.
  const runScript = src => {
    const el = create('script');
    el.textContent = src;
    window.document.body.appendChild(el);
  };
  runScript(fs.readFileSync(path.join(ROOT, 'core.js'), 'utf8'));
  runScript(fs.readFileSync(path.join(ROOT, 'review.js'), 'utf8'));

  const $ = id => window.document.getElementById(id);
  const settle = () => new Promise(r => setTimeout(r, 30));
  await settle(); await settle();

  const check = (cond, msg) => { if (!cond) errors.push(msg); };
  const cards = () => [...window.document.querySelectorAll('.card')];
  const chip = name => [...window.document.querySelectorAll('.chip')]
                         .find(b => b.className.includes(name));

  // Severity triage is the point of the page: on this library the serious
  // cases are 41 against 526, so anything that renders the bulk by default
  // buries them.
  check(cards().length === 2, `${cards().length} cards shown, want the 2 serious ones`);
  check(!cards().some(c => c.dataset.passage === U(23)),
        'a different-pressing case must not show until asked for');
  check(/8,?078/.test($('tally').textContent), 'the tally should report what was checked');

  // Every grade gets a chip carrying its own count, so the size of each kind
  // of problem is visible before choosing what to work through.
  check(chip('different-id'), 'no chip for different-id');
  check(/1\b/.test(chip('different-id').textContent),
        `the chip should carry its count, got "${chip('different-id').textContent}"`);
  check(chip('different-id').getAttribute('aria-pressed') === 'false',
        'different-id must start off');
  check(chip('wrong-song').getAttribute('aria-pressed') === 'true',
        'wrong-song must start on');

  chip('different-id').onclick();
  check(cards().length === 3, `after enabling, ${cards().length} cards, want 3`);
  chip('wrong-song').onclick();
  check(cards().length === 1, `after disabling wrong-song, ${cards().length}, want 1`);
  chip('wrong-song').onclick();          // back to the starting selection
  chip('different-id').onclick();
  check(cards().length === 2, 'toggling back must restore the original list');

  const first = cards()[0];
  const btn = label => [...first.querySelectorAll('button')]
                         .find(b => b.textContent === label);

  // A reassignment with nothing chosen must be impossible to send.
  check(btn('Use the match').disabled, '"Use the match" must start disabled');
  check(/choose one/i.test(btn('Use the match').title || ''),
        'a disabled button must say what would enable it');
  btn('Use the match').onclick();
  check(posted.length === 0, 'an unarmed reassignment must not post');

  // Passage 22 has no candidates at all -- 23 of the 44 no-mbid cards on the
  // real library are like this, and no-mbid leads the queue, so it is the
  // first thing a reviewer meets. A control that can never work must not be
  // offered: greyed says "not yet", and the truth is "not ever, here".
  const noCand = cards().find(c => c.dataset.passage === U(22));
  const noCandUse = [...noCand.querySelectorAll('button')]
                      .find(b => b.textContent === 'Use the match');
  check(noCandUse && noCandUse.hidden,
        '"Use the match" must be hidden when there is nothing to match to');
  check(/nothing to compare|nothing here to reassign/i.test(noCand.textContent),
        'a card with no candidates must say why, not just show an empty list');

  // Searching MusicBrainz directly finds something the fingerprint queue
  // could not `[SPEC-SUI-196]` -- on the same no-candidate card.
  const searchIn = card => card.querySelector('.search input');
  const searchGo = card => [...card.querySelectorAll('.search button')][0];
  searchIn(noCand).value = 'nothing';
  searchGo(noCand).onclick();
  await settle();
  check(/no results/i.test(noCand.querySelector('.search').textContent),
        'a search with nothing found must say so');
  check(noCandUse.hidden, 'zero results must not un-hide "Use the match"');

  searchIn(noCand).value = 'a real title';
  searchGo(noCand).onclick();
  await settle();
  check(!noCandUse.hidden, 'a found result must un-hide "Use the match"');
  check(!noCand.querySelector('li.none'),
        '"nothing to compare" must be removed once something was found');
  const found = noCand.querySelector('input[value="rec-searched"]');
  check(found, 'the searched result must be selectable exactly like a suggestion');
  if (found) {
    found.click();
    check(!noCandUse.disabled, 'choosing a searched result must arm the button the same way');
  }

  // Every mbid on a card is a real MusicBrainz link, not plain text
  // `[SPEC-SUI-195]`.
  const mbidLinks = [...window.document.querySelectorAll('a.mbid')];
  check(mbidLinks.length > 0, 'no mbid links were rendered at all');
  check(mbidLinks.every(a => a.href.startsWith('https://musicbrainz.org/') && a.target === '_blank'),
        'every mbid must link to its own MusicBrainz page in a new tab');

  // Auditioning goes through the ordinary queue verb rather than a new route.
  btn('Play now').onclick();
  check(posted[0] === `/queue/${U(21)}/now`, `audition should queue the passage, got ${posted[0]}`);

  // A real click, not a synthesised change event: dispatching `change` by
  // hand proves the handler works, which is not the same as proving a person
  // clicking the control reaches it.
  const radio = first.querySelector('input[type=radio]');
  radio.click();
  check(!btn('Use the match').disabled, 'choosing a candidate must arm the button');

  // Choosing a candidate offers the albums it appears on. Without an answer
  // the album is picked by release date, which is a guess.
  await settle();
  const sel = first.querySelector('.albums select');
  check(sel, 'choosing a candidate should offer which album to call it');
  if (sel) {
    check(sel.options.length === RELEASES.length + 1,
          `${sel && sel.options.length} album options, want ${RELEASES.length + 1} with "leave as is"`);
    check(sel.options[0].value === '', 'leaving the album alone must be an option');
    sel.value = 'rel-2';
  }

  btn('Use the match').onclick();
  await settle();
  check(posted[1] === `/review/${U(21)}/reassigned?mbid=rec-real&release=rel-2`,
        `reassignment must carry recording and album, got ${posted[1]}`);
  check(first.classList.contains('done'), 'a settled card should read as settled');

  // Undo. It appears only once a decision exists, and puts the card back.
  const undo = () => btn('Undo');
  check(undo() && !undo().hidden, 'a settled card must offer an undo');
  undo().onclick();
  await settle();
  check(posted[2] === `/review/${U(21)}/reopen`, `undo should reopen, got ${posted[2]}`);
  const reopened = cards().find(c => c.dataset.passage === U(21));
  check(reopened && !reopened.classList.contains('done'),
        'after undo the card must be answerable again');

  // Fixing the artist credit `[SPEC-SUI-197]` -- independent of the recording
  // decision above, offered because passage 22's stored id is now a real
  // MusicBrainz id rather than a placeholder. Placed after every posted[N]
  // index check above: this itself posts, and would shift them. Re-fetched
  // fresh rather than reusing the `noCand` captured earlier: passage 21's
  // own undo just called `showCards()`, which rebuilds every card's DOM.
  const freshNoCand = cards().find(c => c.dataset.passage === U(22));
  const fixPanel = freshNoCand.querySelector('.artistfix');
  check(fixPanel, 'a card with a real MusicBrainz id must offer the artist-fix panel');
  const fixSearchIn = fixPanel.querySelector('.search input');
  const fixSearchGo = fixPanel.querySelector('.search button');
  fixSearchIn.value = 'the real artist';
  fixSearchGo.onclick();
  await settle();
  const confirmBtn = [...fixPanel.querySelectorAll('button')]
                       .find(b => b.textContent.startsWith('Confirm'));
  check(confirmBtn, 'a found artist must offer a way to confirm it');
  if (confirmBtn) {
    confirmBtn.onclick();
    await settle();
    check(posted.some(u => u.startsWith(`/review/${U(22)}/artist/correct`)),
          `expected an artist correction to post, got ${JSON.stringify(posted)}`);
    check(/corrected to/i.test(fixPanel.textContent),
          'a confirmed correction must read back as corrected');
    const undoBtn = [...fixPanel.querySelectorAll('button')]
                      .find(b => b.textContent.includes('Undo'));
    check(undoBtn, 'an unapplied correction must offer an undo');
    if (undoBtn) {
      undoBtn.onclick();
      await settle();
      check(posted.some(u => u === `/review/${U(22)}/artist/reopen`),
            `expected the correction to be withdrawn, got ${JSON.stringify(posted)}`);
      check(!/corrected to/i.test(fixPanel.textContent),
            'after undo the panel must offer the search again, not the corrected state');
    }
  }

  // Decided cards from earlier sessions are off by default and reachable.
  check(!cards().some(c => c.dataset.passage === U(25)),
        'a previously-decided card must not clutter the working queue');
  const decidedChip = [...window.document.querySelectorAll('.chip')]
                        .find(b => b.className.includes('decided'));
  check(decidedChip, 'no chip for decided');
  decidedChip.onclick();
  await settle();
  const settled = cards().find(c => c.dataset.passage === U(25));
  check(settled, 'the decided chip must reveal earlier judgements');
  if (settled) {
    check(/applied/.test(settled.textContent),
          'a decision already written to the library must say so');
    // Undo must refuse it, and the reason has to be readable.
    const u = [...settled.querySelectorAll('button')].find(b => b.textContent === 'Undo');
    u.onclick();
    await settle();
    check(/--revert/.test(settled.textContent),
          `a refused undo must explain itself, got "${settled.textContent.slice(-80)}"`);
  }

  // A card with no candidates can still be kept -- that is a real answer.
  const second = cards()[1];
  const keep = [...second.querySelectorAll('button')].find(b => b.textContent === 'Keep ours');
  writeFails = true;
  keep.onclick();
  await settle();
  check(!second.classList.contains('done'),
        'a FAILED write must not leave the card looking decided');
  check(!keep.disabled, 'a failed write must re-arm the controls');

  console.log(`${'review'.padEnd(11)} ${errors.length ? 'FAIL' : 'OK  '}  ` +
              `${cards().length} cards, posted=${JSON.stringify(posted)}`);
  for (const e of errors) console.log('    ! ' + e);
  if (errors.length) failures++;
}

// ---------------------------------------------------------------------------
// A handoff lands on one passage, not the whole queue `[SPEC-SUI-150]`. Its
// own small fixture and its own JSDOM instance, since the query string has to
// be present before the page's own script ever runs.
async function runReviewHandoff() {
  const html = fs.readFileSync(path.join(ROOT, 'review.html'), 'utf8');
  const dom = new JSDOM(html, { runScripts: 'dangerously', url: `http://localhost/review?passage=${U(22)}` });
  const { window } = dom;
  const errors = [];
  window.console.error = (...a) => errors.push(a.join(' '));
  const create = window.document.createElement.bind(window.document);
  window.document.createElement = tag => {
    const el = create(tag);
    if (tag === 'link' || tag === 'script') setTimeout(() => el.onload && el.onload(), 0);
    return el;
  };

  const QUEUE = {
    progress: { ran: true, checked: 10, confirmed: 8, contradicted: 2, decided: 0 },
    items: [
      { passage_uid: U(22), stored_mbid: 'rec-other', title: 'Another', artist: null,
        album: null, score: 0.93, severity: 'wrong-song', rank: 0, suggested: [] },
      { passage_uid: U(23), stored_mbid: 'rec-press', title: 'Why Worry',
        artist: 'Dire Straits', album: 'Brothers in Arms', score: 0.99,
        severity: 'different-id', rank: 3, suggested: [] },
    ],
  };
  // A passage the queue never carries at all -- never fingerprinted -- but
  // that the on-demand route `[SPEC-SUI-199]` still has a real card for.
  const ON_DEMAND = { passage_uid: U(30), stored_mbid: 'aaaaaaaa-0000-0000-0000-000000000030',
    checked_at: 'never', title: 'Opened By Hand', artist: 'Some Artist', album: null,
    score: null, suggested: [], severity: 'on-demand', rank: 6, decision: null,
    chosen_mbid: null, chosen_release_mbid: null, applied: false,
    artist_review: null, artist_review_applied: false };
  window.fetch = url => {
    if (url === '/skins') return Promise.resolve({ json: () => Promise.resolve([]) });
    if (url === '/review/queue')
      return Promise.resolve({ ok: true, json: () => Promise.resolve(QUEUE) });
    if (url === `/review/passage/${U(30)}`)
      return Promise.resolve({ ok: true, json: () => Promise.resolve(ON_DEMAND) });
    return Promise.resolve({ ok: false, status: 404 });
  };
  const runScript = src => {
    const el = create('script');
    el.textContent = src;
    window.document.body.appendChild(el);
  };
  runScript(fs.readFileSync(path.join(ROOT, 'core.js'), 'utf8'));
  runScript(fs.readFileSync(path.join(ROOT, 'review.js'), 'utf8'));
  await new Promise(r => setTimeout(r, 30));

  const check = (cond, msg) => { if (!cond) errors.push(msg); };
  const cards = () => [...window.document.querySelectorAll('.card')];

  check(cards().length === 1, `a handoff should show exactly one card, got ${cards().length}`);
  check(cards()[0] && cards()[0].dataset.passage === U(22),
        `the one card shown must be the named passage, got ${cards()[0] && cards()[0].dataset.passage}`);
  check(window.document.getElementById('filters').hidden,
        'the grade filters belong to the whole-queue view, not a handoff');
  check(/show the whole queue/i.test(window.document.getElementById('note').textContent),
        'a way back to the full queue must be offered');

  // A passage the queue does not carry -- confirmed, unchecked, or simply not
  // this library's numbering -- must explain itself, not render as empty.
  const dom2 = new JSDOM(html, { runScripts: 'dangerously', url: `http://localhost/review?passage=${U(999)}` });
  dom2.window.console.error = (...a) => errors.push('(999) ' + a.join(' '));
  const create2 = dom2.window.document.createElement.bind(dom2.window.document);
  dom2.window.document.createElement = tag => {
    const el = create2(tag);
    if (tag === 'link' || tag === 'script') setTimeout(() => el.onload && el.onload(), 0);
    return el;
  };
  dom2.window.fetch = window.fetch;
  const runScript2 = src => {
    const el = create2('script');
    el.textContent = src;
    dom2.window.document.body.appendChild(el);
  };
  runScript2(fs.readFileSync(path.join(ROOT, 'core.js'), 'utf8'));
  runScript2(fs.readFileSync(path.join(ROOT, 'review.js'), 'utf8'));
  await new Promise(r => setTimeout(r, 30));
  check([...dom2.window.document.querySelectorAll('.card')].length === 0,
        'a passage absent from the queue must render no card');
  check(/999/.test(dom2.window.document.getElementById('note').textContent),
        'the explanation must name the passage that was not found');

  // A passage never in the queue at all, but reachable on demand
  // `[SPEC-SUI-199]` -- the case `profile.html`'s "Review in Lempi" button
  // could not actually serve before this route existed.
  const dom3 = new JSDOM(html, { runScripts: 'dangerously', url: `http://localhost/review?passage=${U(30)}` });
  dom3.window.console.error = (...a) => errors.push('(30) ' + a.join(' '));
  const create3 = dom3.window.document.createElement.bind(dom3.window.document);
  dom3.window.document.createElement = tag => {
    const el = create3(tag);
    if (tag === 'link' || tag === 'script') setTimeout(() => el.onload && el.onload(), 0);
    return el;
  };
  dom3.window.fetch = window.fetch;
  const runScript3 = src => {
    const el = create3('script');
    el.textContent = src;
    dom3.window.document.body.appendChild(el);
  };
  runScript3(fs.readFileSync(path.join(ROOT, 'core.js'), 'utf8'));
  runScript3(fs.readFileSync(path.join(ROOT, 'review.js'), 'utf8'));
  await new Promise(r => setTimeout(r, 30));
  const onDemandCards = [...dom3.window.document.querySelectorAll('.card')];
  check(onDemandCards.length === 1,
        `an on-demand passage must render its own card, got ${onDemandCards.length}`);
  check(onDemandCards[0] && /opened by hand/i.test(onDemandCards[0].textContent),
        'an on-demand card must say it was opened by hand, not read as a real finding');
  check(onDemandCards[0] && onDemandCards[0].querySelector('.search input'),
        'the search-and-reassign box must be offered on an on-demand card too');

  console.log(`${'handoff'.padEnd(11)} ${errors.length ? 'FAIL' : 'OK  '}  ` +
              `deep-linked to passage 22, an absent 999, and an on-demand 30`);
  for (const e of errors) console.log('    ! ' + e);
  if (errors.length) failures++;
}

// ---------------------------------------------------------------------------
// `fade.js`'s ramp formulas against the same fixtures `fade.rs`'s own test
// checks Rust against `[SPEC021 §4]`, `[SPEC-SUI-226]` -- the one part of
// the editor's math this harness can verify without a real browser's Web
// Audio, since it is pure arithmetic and `fade.js` is written to run under
// plain Node too. One fixture file per curve, `gainIn`/`gainOut` now taking
// the curve name as their first argument.
function runFadeFixture() {
  const errors = [];
  let total = 0;
  delete require.cache[require.resolve(path.join(ROOT, 'fade.js'))];
  const { gainIn, gainOut } = require(path.join(ROOT, 'fade.js'));
  for (const curve of ['linear', 'cosine', 'exponential']) {
    const rows = JSON.parse(
      fs.readFileSync(path.join(__dirname, '..', 'fixtures', 'fade', `${curve}.json`), 'utf8'));
    total += rows.length;
    for (const { t, gain_in, gain_out } of rows) {
      const gotIn = gainIn(curve, t), gotOut = gainOut(curve, t);
      if (Math.abs(gotIn - gain_in) > 1e-5)
        errors.push(`gainIn(${curve}, ${t}): got ${gotIn}, want ${gain_in}`);
      if (Math.abs(gotOut - gain_out) > 1e-5)
        errors.push(`gainOut(${curve}, ${t}): got ${gotOut}, want ${gain_out}`);
    }
  }
  console.log(`${'fade'.padEnd(11)} ${errors.length ? 'FAIL' : 'OK  '}  ` +
              `${total} points checked against the Rust-side fixtures`);
  for (const e of errors) console.log('    ! ' + e);
  if (errors.length) failures++;
}

// `boundary.js`'s detection against the cases `analyze_amplitude.py`'s own
// test checks Python against `[SPEC-SUI-229]` -- one algorithm in two
// languages, the same arrangement as `fade.js` above. Each case's signal is
// synthesised here from its segment list, exactly as the Python test does.
function runBoundaryFixture() {
  const errors = [];
  delete require.cache[require.resolve(path.join(ROOT, 'boundary.js'))];
  const { detect } = require(path.join(ROOT, 'boundary.js'));
  const defaults = JSON.parse(fs.readFileSync(path.join(ROOT, 'boundary-params.json'), 'utf8'));
  const { cases } = JSON.parse(fs.readFileSync(
    path.join(__dirname, '..', 'fixtures', 'boundary', 'vectors.json'), 'utf8'));
  for (const c of cases) {
    const total = c.segments.reduce((s, [ms]) => s + ms, 0);
    const mono = new Float32Array(Math.round((total * c.sr) / 1000));
    let k = 0;
    for (const [ms, db] of c.segments) {
      const a = db == null ? 0 : Math.pow(10, db / 20);
      for (let i = 0; i < Math.round((ms * c.sr) / 1000); i++, k++) mono[k] = k % 2 ? -a : a;
    }
    if (!defaults[c.params]) { errors.push(`${c.name}: no "${c.params}" defaults`); continue; }
    const got = detect(mono, c.sr, c.t0_ms, {
      loMs: c.ctx.lo_ms, hiMs: c.ctx.hi_ms,
      loIsFileEdge: c.ctx.lo_is_file_edge, hiIsFileEdge: c.ctx.hi_is_file_edge,
    }, { ...defaults[c.params], ...c.overrides });
    for (const [field, want] of Object.entries(c.expect)) {
      if (got[field] !== want) errors.push(`${c.name}: ${field} got ${got[field]}, want ${want}`);
    }
  }
  // A fixture that read no cases would otherwise pass by finding no fault.
  if (cases.length < 5) errors.push(`only ${cases.length} cases read`);
  console.log(`${'boundary'.padEnd(11)} ${errors.length ? 'FAIL' : 'OK  '}  ` +
              `${cases.length} cases checked against the Python-side fixture`);
  for (const e of errors) console.log('    ! ' + e);
  if (errors.length) failures++;
}

// The skins' side of the snapshot contract `[GDE-HST-060]`. Every skin check
// above renders SPARSE and RICH; if those two describe a field the server does
// not send, every skin passes against a player that does not exist. So the
// fields they carry must be exactly the fixture's `skins` list, which Rust's
// `the_snapshot_carries_every_field_its_readers_read` checks the server sends.
// `why` is a free-form object the server builds elsewhere, so only its
// presence is part of the contract, not its insides.
function runSnapshotFixture() {
  const errors = [];
  const want = JSON.parse(fs.readFileSync(
    path.join(__dirname, '..', 'fixtures', 'snapshot', 'consumers.json'), 'utf8')).skins || [];
  const OPAQUE = new Set(['why']);
  const got = new Set();
  const walk = (obj, prefix) => {
    for (const [k, v] of Object.entries(obj)) {
      const p = prefix + k;
      got.add(p);
      if (OPAQUE.has(p) || v === null || typeof v !== 'object') continue;
      if (Array.isArray(v)) {
        for (const e of v) if (e && typeof e === 'object') walk(e, p + '[].');
      } else {
        walk(v, p + '.');
      }
    }
  };
  walk(SPARSE, '');
  walk(RICH, '');
  if (!want.length) errors.push('the fixture names no fields for skins');
  for (const p of want) if (!got.has(p)) errors.push(`the fixture records "${p}", which no test snapshot carries`);
  for (const p of got) if (!want.includes(p)) errors.push(`the test snapshots carry "${p}", which the fixture does not record`);
  console.log(`${'snapshot'.padEnd(11)} ${errors.length ? 'FAIL' : 'OK  '}  ` +
              `${got.size} fields in the test snapshots, ${want.length} in the fixture`);
  for (const e of errors) console.log('    ! ' + e);
  if (errors.length) failures++;
}

// ---------------------------------------------------------------------------
// The waveform editor's read-only stage `[REQ-LIB-175]`, `[SPEC021]`. jsdom
// has no Web Audio, so decoding and drawing the waveform itself is out of
// reach here -- that seam is left to a person with a real browser. What this
// checks is the seam jsdom *can* see: the facts line renders exactly what
// `/edit/:id/info` reported (the "two views of one row" claim `[IMPL004]`
// makes), and a passage the server does not have explains itself instead of
// sitting blank.
async function runEdit() {
  const html = fs.readFileSync(path.join(ROOT, 'edit.html'), 'utf8');
  const dom = new JSDOM(html, { runScripts: 'dangerously', url: `http://localhost/edit/${U(22)}` });
  const { window } = dom;
  const errors = [];
  window.console.error = (...a) => errors.push(a.join(' '));
  const create = window.document.createElement.bind(window.document);
  window.document.createElement = tag => {
    const el = create(tag);
    if (tag === 'link' || tag === 'script') setTimeout(() => el.onload && el.onload(), 0);
    return el;
  };

  const INFO = { passage_uid: U(22), start_ms: 1000, end_ms: 181000, file_ms: 200000,
                 lead_in_ms: 5, lead_out_ms: 946, gain_db: -1.2,
                 fade_in_ms: 20, fade_out_ms: 20,
                 fade_in_curve: 'exponential', fade_out_curve: 'exponential',
                 kind: 'album', boundary_src: 'inherited:mulib',
                 prev_end_ms: null, next_start_ms: null };
  const BOUNDARY_PARAMS = fs.readFileSync(path.join(ROOT, 'boundary-params.json'), 'utf8');
  const posted = [];
  let audioUrl = null;
  window.fetch = (url, opts) => {
    if (opts && opts.method === 'POST') { posted.push(url); return Promise.resolve({ ok: true }); }
    if (url === '/skins') return Promise.resolve({ json: () => Promise.resolve([]) });
    if (url === `/edit/${U(22)}/info`)
      return Promise.resolve({ ok: true, json: () => Promise.resolve(INFO) });
    if (url === '/boundary-params.json')
      return Promise.resolve({ ok: true, json: () => Promise.resolve(JSON.parse(BOUNDARY_PARAMS)) });
    // A windowed request now, not the bare route -- `from_ms`/`to_ms`
    // query params around the passage, never the whole file [SPEC-SUI-224].
    if (url.startsWith(`/edit/${U(22)}/audio?`)) {
      audioUrl = url;
      return Promise.resolve({ ok: true, arrayBuffer: () => Promise.resolve(new ArrayBuffer(8)) });
    }
    return Promise.resolve({ ok: false, status: 404 });
  };
  const runScript = src => {
    const el = create('script');
    el.textContent = src;
    window.document.body.appendChild(el);
  };
  runScript(fs.readFileSync(path.join(ROOT, 'core.js'), 'utf8'));
  runScript(fs.readFileSync(path.join(ROOT, 'boundary.js'), 'utf8'));
  runScript(fs.readFileSync(path.join(ROOT, 'edit.js'), 'utf8'));
  await new Promise(r => setTimeout(r, 30));

  const check = (cond, msg) => { if (!cond) errors.push(msg); };
  const facts = window.document.getElementById('facts').textContent;
  check(facts.includes('5 ms'), `facts missing lead-in, got "${facts}"`);
  check(facts.includes('946 ms'), `facts missing lead-out, got "${facts}"`);
  check(facts.includes('-1.20 dB'), `facts missing gain, got "${facts}"`);

  // A windowed request, padded around the passage `[SPEC-SUI-224]` -- not
  // the bare file. `start_ms=1000` padded 60s under clamps to 0; `end_ms=
  // 181000` padded 60s over would exceed `file_ms=200000`, so it clamps
  // there instead.
  check(audioUrl === `/edit/${U(22)}/audio?from_ms=0&to_ms=200000`,
        `expected a padded, clamped window, got ${audioUrl}`);

  // The precise ms fields `[SPEC-SUI-219]` populate from the same `/info`
  // response the facts line reads, and are usable before the audio itself
  // ever decodes -- neither depends on Web Audio, unlike the canvas below.
  const $ = id => window.document.getElementById(id);
  check($('startms').value === '1000', `start field should read 1000, got ${$('startms').value}`);
  check($('endms').value === '181000', `end field should read 181000, got ${$('endms').value}`);
  check($('leadinms').value === '5', `lead-in field should read 5, got ${$('leadinms').value}`);
  check($('leadoutms').value === '946', `lead-out field should read 946, got ${$('leadoutms').value}`);
  check(!$('leadoutms').disabled, 'the precise fields must be usable once /info has loaded');

  // Fade-in/fade-out `[SPEC-SUI-226]`: independent of lead, their own
  // precise fields and curve pickers, populated from the same `/info`.
  check($('fadeinms').value === '20', `fade-in field should read 20, got ${$('fadeinms').value}`);
  check($('fadeoutms').value === '20', `fade-out field should read 20, got ${$('fadeoutms').value}`);
  check($('fadeincurve').value === 'exponential',
        `fade-in curve should read exponential, got ${$('fadeincurve').value}`);
  check($('fadeoutcurve').value === 'exponential',
        `fade-out curve should read exponential, got ${$('fadeoutcurve').value}`);
  check(!$('fadeinms').disabled, 'the fade fields must be usable once /info has loaded');
  check(!$('fadeincurve').disabled, 'the fade curve pickers must be usable once /info has loaded');

  $('fadeoutms').value = '500';
  $('fadeoutms').dispatchEvent(new window.Event('change'));
  check($('facts').textContent.includes('500 ms'), 'a fade-out edit must reach the facts line');
  check(!$('undo').disabled, 'a completed fade edit must arm undo');
  $('undo').dispatchEvent(new window.Event('click'));
  check($('fadeoutms').value === '20', 'undo must restore the fade-out field along with the draft');

  $('fadeincurve').value = 'linear';
  $('fadeincurve').dispatchEvent(new window.Event('change'));
  check($('facts').textContent.includes('linear'), 'a fade-in curve edit must reach the facts line');
  $('undo').dispatchEvent(new window.Event('click'));
  check($('fadeincurve').value === 'exponential', 'undo must restore the fade-in curve too');

  // Undo `[SPEC-SUI-220]`: a completed field edit is undoable, and the undo
  // button reflects whether there is anything to undo.
  check($('undo').disabled, 'undo must start with nothing to undo');
  $('leadoutms').value = '2000';
  $('leadoutms').dispatchEvent(new window.Event('change'));
  check(!$('undo').disabled, 'a completed edit must arm undo');
  check($('facts').textContent.includes('2000 ms'), 'the edit must reach the facts line');
  $('undo').dispatchEvent(new window.Event('click'));
  check($('facts').textContent.includes('946 ms'), 'undo must restore the prior value');
  check($('leadoutms').value === '946', 'undo must restore the field along with the draft');
  check($('undo').disabled, 'undo must disable itself once the stack is empty again');

  // The flavor-refresh suggestion: quiet for a small move, present for a
  // substantial one, gone again once undone -- compared against the
  // boundary as loaded, not the last save.
  // `startms`, not `endms`: the end field clamps against `totalMs()`, which
  // is 0 with no decoded buffer here (jsdom has no Web Audio) and would
  // clamp any value down to almost nothing -- the start field's own clamp
  // does not depend on it.
  check($('flavornote').textContent === '', 'no suggestion before any edit');
  $('startms').value = '1400';   // 400ms off the loaded 1000 -- small
  $('startms').dispatchEvent(new window.Event('change'));
  check($('flavornote').textContent === '', 'a small move must not suggest a re-analysis');
  $('startms').value = '12000';  // 11000ms off the loaded 1000 -- substantial
  $('startms').dispatchEvent(new window.Event('change'));
  check(/re-analyz/i.test($('flavornote').textContent),
        `a substantial move must suggest one, got "${$('flavornote').textContent}"`);
  $('undo').dispatchEvent(new window.Event('click'));
  $('undo').dispatchEvent(new window.Event('click'));
  check($('flavornote').textContent === '',
        'undoing back to the loaded boundary must clear the suggestion');

  // The detection panel `[SPEC-SUI-230]`: present once `/info` and the
  // defaults have loaded, on the passage's own kind, before any audio -- the
  // detection itself needs Web Audio, the parameters do not.
  check(!$('detect').hidden, 'the detection panel must show once /info and the defaults load');
  check($('detkind').value === 'album', `the panel must open on the passage's own kind, got ${$('detkind').value}`);
  check(/album cut/.test($('detkindnote').textContent), `the kind note must name it, got "${$('detkindnote').textContent}"`);
  check($('facts').textContent.includes('inherited:mulib'), 'the facts line must say where the span came from');
  const trimEnd = window.document.querySelector('#detparams [data-key="trim_end"]');
  check(trimEnd && trimEnd.checked === false, 'album trims nothing at the file edge by default');
  const silence = window.document.querySelector('#detparams [data-key="end_silence_db"]');
  check(silence && silence.value === '60', `the end silence level must read 60, got ${silence && silence.value}`);
  silence.value = '50';
  silence.dispatchEvent(new window.Event('input'));
  check(silence.classList.contains('changed'), 'a parameter tuned off its default must say so');
  check(/50/.test(window.localStorage.getItem('lempi.edit.detectParams.v1') || ''),
        'a tuned parameter must be remembered in this browser');
  $('detkind').value = 'radio';
  $('detkind').dispatchEvent(new window.Event('change'));
  const radioTrim = window.document.querySelector('#detparams [data-key="trim_end"]');
  check(radioTrim && radioTrim.checked === true, 'switching to radio must show the radio set, which trims');
  check(/showing what the radio parameters/.test($('detkindnote').textContent),
        'looking at the other kind\'s parameters must be said');
  $('detkind').value = 'album';
  $('detkind').dispatchEvent(new window.Event('change'));
  $('detreset').dispatchEvent(new window.Event('click'));
  const silenceAgain = window.document.querySelector('#detparams [data-key="end_silence_db"]');
  check(silenceAgain.value === '60' && !silenceAgain.classList.contains('changed'),
        'reset must put the default back and clear the mark');
  check($('detuse').disabled, 'with no audio decoded there is nothing to use');
  check(/waiting/i.test($('detsteps').textContent), 'with no audio yet the panel must say what it waits for');

  // jsdom has no `AudioContext`; decoding fails there the same way it would
  // in a browser without Web Audio, and that must read as an explanation, not
  // a crash the page swallows silently.
  const note = window.document.getElementById('note').textContent;
  check(note.length > 0, 'a page that cannot decode audio must say so, not sit blank');

  // The main transport is silenced on entry regardless of whether the audio
  // itself ever decodes `[SPEC-SUI-217]` -- it happens before the audio
  // fetch, not after.
  // Its own command, not a person's Pause, which a Pause slot would remember
  // as a choice [SPEC-PAU-030].
  check(posted.includes('/command/editor-pause') && !posted.includes('/command/pause'),
        `expected the editor's own pause, got ${JSON.stringify(posted)}`);
  check(/paused/i.test($('pausenote').textContent), 'the page must say the main player was paused');

  // A second instance for the passage the server does not have -- its own
  // fixture, since the query differs before the page's own script ever runs.
  const dom2 = new JSDOM(fs.readFileSync(path.join(ROOT, 'edit.html'), 'utf8'),
    { runScripts: 'dangerously', url: `http://localhost/edit/${U(999)}` });
  dom2.window.console.error = (...a) => errors.push('(999) ' + a.join(' '));
  const create2 = dom2.window.document.createElement.bind(dom2.window.document);
  dom2.window.document.createElement = tag => {
    const el = create2(tag);
    if (tag === 'link' || tag === 'script') setTimeout(() => el.onload && el.onload(), 0);
    return el;
  };
  dom2.window.fetch = url => {
    if (url === '/skins') return Promise.resolve({ json: () => Promise.resolve([]) });
    return Promise.resolve({ ok: false, status: 404 });
  };
  const runScript2 = src => {
    const el = create2('script');
    el.textContent = src;
    dom2.window.document.body.appendChild(el);
  };
  runScript2(fs.readFileSync(path.join(ROOT, 'core.js'), 'utf8'));
  runScript2(fs.readFileSync(path.join(ROOT, 'edit.js'), 'utf8'));
  await new Promise(r => setTimeout(r, 30));
  const note2 = dom2.window.document.getElementById('note').textContent;
  check(/999/.test(note2), `an unknown passage must name itself, got "${note2}"`);

  console.log(`${'edit'.padEnd(11)} ${errors.length ? 'FAIL' : 'OK  '}  ` +
              `facts line matches /info for passage 22, and 999 explains itself`);
  for (const e of errors) console.log('    ! ' + e);
  if (errors.length) failures++;
}

// ---------------------------------------------------------------------------
// Vipunen's flags page: the pending-edit review `[REQ-VIS-275]`, `[REQ-VIS-277]`. Every value
// applying would write is listed, gain marked; each row re-opens Lempi's own
// editor (or id review) through the handoff, under that row; and once one
// is opened, writing waits until the list is read again, since what is
// pending may have changed in a frame this page cannot see `[SPEC-SUI-145]`.
// Found 2026-10-18: four edits that would each turn a passage down 20 dB
// were listed as small trims. The console's pages are served by Python, but
// they are browser code like the skins, so they are checked here.
async function runConsoleFlagsPending() {
  const errors = [];
  const web = path.join(__dirname, '..', 'tools', 'console_web');
  let html = fs.readFileSync(path.join(web, 'flags.html'), 'utf8')
    .replace('<script src="/console.js"></script>', '');
  const dom = new JSDOM(html, { runScripts: 'outside-only', url: 'http://127.0.0.1:5730/flags' });
  const { window } = dom;
  const check = (c, m) => { if (!c) errors.push(m); };

  let detail = {
    boundary: [
      { passage_id: 18069, passage_uid: U(18069), title: 'We Can Funk', span: [1428200, 1756560, 1428200, 1756560],
        lead_in: [0, 0], lead_out: [0, 0], gain_db: [null, -20.0], fade_in: [20, 20],
        fade_out: [20, 7000], fade_in_curve: ['exponential', 'exponential'],
        fade_out_curve: ['exponential', 'cosine'], decided_at: '2026-10-18 16:41:25' },
      { passage_id: 16410, passage_uid: U(16410), title: 'Spaced Out', span: [0, 242265, 525, 235500],
        lead_in: [0, 265], lead_out: [7600, 900], gain_db: [null, 0.0], fade_in: [20, 20],
        fade_out: [20, 20], fade_in_curve: ['exponential', 'exponential'],
        fade_out_curve: ['exponential', 'exponential'], decided_at: '2026-10-18 16:57:36' },
    ],
    id: [{ passage_id: 17911, passage_uid: U(17911), decision: 'reassigned', chosen_mbid: 'fa8b', chosen_title: 'Somewhere Here on Earth',
           decided_at: '2026-10-18 10:00:00' }],
    artist: [], id_recorded_only: {},
    counts: { boundary: 2, id: 1, artist: 0 }, total: 3,
  };
  let detailAsks = 0;
  const handoffs = [];
  window.fetch = async (url, opts) => {
    const json = d => ({ ok: true, json: async () => d });
    if (url === '/api/pending/detail') { detailAsks++; return json(detail); }
    if (url === '/api/handoff/ensure') { handoffs.push(opts && opts.method); return json({ ok: true, port: 5720, started: false }); }
    return json([]);
  };
  window.eval(fs.readFileSync(path.join(web, 'console.js'), 'utf8').replace(/^const S =/m, 'window.S ='));
  const inline = [...html.matchAll(/<script>([\s\S]*?)<\/script>/g)].map(m => m[1]).join('\n');
  try { window.eval(inline); } catch (e) { errors.push('page script threw: ' + e.message); }

  const $ = id => window.document.getElementById(id);
  const wait = ms => new Promise(r => setTimeout(r, ms));
    await wait(50);
    $('review-pending').disabled = false;
    $('review-pending').onclick();
    await wait(50);
    const rows = [...window.document.querySelectorAll('table.pending tbody > tr')];
    check(rows.length === 3, `three pending rows, got ${rows.length}`);
    const text = rows.map(r => r.textContent);
    check(/gain\s*none → -20\.0 dB/.test(text[0]), `the gain change must show, got "${text[0]}"`);
    check(rows[0].querySelector('.chg.loud'), 'a gain change must be marked');
    check(/fade-out\s*20 ms exponential → 7000 ms cosine/.test(text[0]), `fade-out and its curve, got "${text[0]}"`);
    check(!/gain/.test(text[1]), `none to 0 dB is no change and must not be listed, got "${text[1]}"`);
    check(/start\s*0:00\.000 → 0:00\.525/.test(text[1]) && /lead-in\s*0 ms → 265 ms/.test(text[1]),
          `start and lead-in for 16410, got "${text[1]}"`);
    check(/recording id/.test(text[2]) && /Somewhere Here on Earth/.test(text[2]), `the id row, got "${text[2]}"`);
    check(rows[0].querySelector('a[href="/profile/18069"]'), 'the passage must link to its profile');
    check(!$('do-apply').disabled, 'the write button starts usable');

    // Re-edit: the editor opens under its row, and the write button waits.
    const btn = rows[0].querySelector('button');
    check(btn && btn.textContent === 're-edit', `a boundary row offers re-edit, got ${btn && btn.textContent}`);
    btn.onclick();
    await wait(50);
    const frame = window.document.querySelector('tr.reedit iframe');
    check(frame && frame.getAttribute('src') === `http://localhost:5720/edit/${U(18069)}`,
          `the editor must open on that passage, got ${frame && frame.getAttribute('src')}`);
    check(handoffs[0] === 'POST', 'it must go through the handoff');
    check($('do-apply').disabled, 'with an editor opened, writing must wait for a refresh');
    check(!$('stale-note').hidden, 'and say why');
    const idBtn = rows[2].querySelector('button');
    check(idBtn && idBtn.textContent === 're-review', 'an id row offers re-review');
    idBtn.onclick();
    await wait(50);
    const frames = [...window.document.querySelectorAll('tr.reedit iframe')].map(f => f.getAttribute('src'));
    check(frames.includes(`http://localhost:5720/review?passage=${U(17911)}`), `id review opens, got ${frames}`);
    btn.onclick();
    check(window.document.querySelectorAll('tr.reedit').length === 1, 'close removes that editor only');

    // Saved in the editor: the server now says something else, and refresh shows it.
    detail = JSON.parse(JSON.stringify(detail));
    detail.boundary[0].gain_db = [null, 0.0];
    const before = detailAsks;
    $('refresh-pending').onclick();
    await wait(50);
    check(detailAsks === before + 1, 'refresh must read the list again');
    const row0 = window.document.querySelector('table.pending tbody > tr').textContent;
    check(!/gain/.test(row0), `after refresh the changed gain is gone, got "${row0}"`);
    check(!$('do-apply').disabled, 'after refresh, writing is allowed again');

  console.log(`${'flags'.padEnd(11)} ${errors.length ? 'FAIL' : 'OK  '}  ` +
              'pending edits: every change and gain listed, re-edit opens Lempi, writing waits for a refresh');
  for (const e of errors) console.log('    ! ' + e);
  if (errors.length) failures++;
}

// ---------------------------------------------------------------------------
// Navigating the whole file `[SPEC-SUI-232]`, on a passage shaped like 18069:
// 23:48.200-29:16.560 inside a 68:32.627 file. The audio stand-in decodes
// at 1000 samples a second, one per ms of the window asked for, so every
// window the page asks for is a window it really gets; the overview is one
// min/max pair per 100 ms. What is checked is which windows the page asks
// for as the view moves, and that a boundary may go past the first one.
async function runEditNavigate() {
  const errors = [];
  const dom = new JSDOM(fs.readFileSync(path.join(ROOT, 'edit.html'), 'utf8'),
    { runScripts: 'dangerously', url: `http://localhost/edit/${U(77)}` });
  const { window } = dom;
  window.console.error = (...a) => errors.push(a.join(' '));
  const create = window.document.createElement.bind(window.document);
  window.document.createElement = tag => {
    const el = create(tag);
    if (tag === 'link' || tag === 'script') setTimeout(() => el.onload && el.onload(), 0);
    return el;
  };
  window.HTMLCanvasElement.prototype.getContext = () => null;
  window.AudioContext = class {
    decodeAudioData(bytes) {
      const n = bytes.byteLength;
      const data = new Float32Array(n);
      for (let i = 0; i < n; i++) data[i] = i % 2 ? -0.5 : 0.5;
      return Promise.resolve({ sampleRate: 1000, length: n, duration: n / 1000,
                               numberOfChannels: 1, getChannelData: () => data });
    }
  };
  const FILE_MS = 4112627;
  const INFO = { passage_uid: U(77), start_ms: 1428200, end_ms: 1756560, file_ms: FILE_MS,
                 lead_in_ms: 0, lead_out_ms: 0, gain_db: 0, fade_in_ms: 20, fade_out_ms: 20,
                 fade_in_curve: 'exponential', fade_out_curve: 'exponential',
                 kind: 'radio', boundary_src: 'imported:eac-cue',
                 prev_end_ms: 1428200, next_start_ms: 1756560 };
  const defaults = JSON.parse(fs.readFileSync(path.join(ROOT, 'boundary-params.json'), 'utf8'));
  const windows = [];
  let overviewAsked = false;
  window.fetch = (url, opts) => {
    if (opts && opts.method === 'POST') return Promise.resolve({ ok: true });
    if (url === '/skins') return Promise.resolve({ json: () => Promise.resolve([]) });
    if (url === `/edit/${U(77)}/info`) return Promise.resolve({ ok: true, json: () => Promise.resolve(INFO) });
    if (url === '/boundary-params.json') return Promise.resolve({ ok: true, json: () => Promise.resolve(defaults) });
    if (url === `/edit/${U(77)}/overview`) {
      overviewAsked = true;
      const peaks = new Int8Array(2 * Math.ceil(FILE_MS / 100)).fill(40);
      return Promise.resolve({ ok: true,
        headers: { get: k => ({ 'x-bucket-ms': '100', 'x-decoded-ms': String(FILE_MS) })[k] || null },
        arrayBuffer: () => Promise.resolve(peaks.buffer) });
    }
    const m = new RegExp(`^/edit/${U(77)}/audio\\?from_ms=(\\d+)&to_ms=(\\d+)$`).exec(url);
    if (m) {
      const [from, to] = [Number(m[1]), Number(m[2])];
      windows.push([from, to]);
      return Promise.resolve({ ok: true, arrayBuffer: () => Promise.resolve(new ArrayBuffer(to - from)) });
    }
    return Promise.resolve({ ok: false, status: 404 });
  };
  try { window.localStorage.clear(); } catch (e) { /* none to clear */ }
  for (const f of ['core.js', 'boundary.js', 'edit.js']) {
    const el = create('script');
    el.textContent = fs.readFileSync(path.join(ROOT, f), 'utf8');
    window.document.body.appendChild(el);
  }
  const wait = ms => new Promise(r => setTimeout(r, ms));
  await wait(100);

  const $ = id => window.document.getElementById(id);
  const check = (cond, msg) => { if (!cond) errors.push(msg); };
  const click = id => $(id).dispatchEvent(new window.Event('click'));
  const last = () => windows[windows.length - 1] || [];

  check(windows.length === 1 && last()[0] === 1368200 && last()[1] === 1816560,
        `the page must open on the passage with a minute either side, got ${JSON.stringify(windows)}`);
  check(overviewAsked, 'the whole-file overview must be asked for');
  check(!$('zoomorig').disabled && !$('zoomfile').disabled, 'Original extents and Whole file must be usable');
  check($('zoomfile').textContent === 'Whole file', `the whole-file button must say so, got "${$('zoomfile').textContent}"`);

  click('zoomfile');
  await wait(350);
  const vr = $('viewrange').textContent;
  check(vr.includes('0:00.000') && vr.includes('68:32.627'), `Whole file must show all of it, got "${vr}"`);
  check(/whole-file outline/.test(vr), `a view past the detail must say where the rest comes from, got "${vr}"`);
  check(windows.length === 1, `a view wider than 5 minutes must not ask for audio, got ${JSON.stringify(windows)}`);

  // Four halvings of 68.5 minutes: a 4.3-minute view around 34:16, far
  // from the passage -- too far to hold both, so the view's own window.
  for (let i = 0; i < 4; i++) click('zoomin');
  await wait(350);
  check(windows.length === 2 && last()[0] > 1816560 && last()[0] < 2056313 && last()[1] > 2056313,
        `a narrow view elsewhere must bring its own audio, got ${JSON.stringify(windows)}`);
  check(/Not run/.test($('detsteps').textContent),
        `with the passage no longer decoded, detection must say it did not run, got "${$('detsteps').textContent}"`);

  click('zoomorig');
  await wait(350);
  const back = $('viewrange').textContent;
  check(back.includes('22:48.200') && back.includes('30:16.560'), `Original extents must put the opening view back, got "${back}"`);
  check(last()[0] === 1368200 && last()[1] === 1816560,
        `Original extents must bring the passage's audio back, got ${JSON.stringify(windows)}`);
  check(!/Not run/.test($('detsteps').textContent), 'with the passage decoded again, detection must run');

  // A start four minutes before anything first decoded: accepted, not held
  // at the window's edge, and its audio fetched.
  $('startms').value = '1200000';
  $('startms').dispatchEvent(new window.Event('change'));
  check($('startms').value === '1200000', `a start outside the first window must be kept, got ${$('startms').value}`);
  await wait(350);
  check(last()[0] <= 1140000 && last()[1] >= 1756560,
        `a start moved outside the decoded audio must bring that audio in, got ${JSON.stringify(windows)}`);
  $('endms').value = '4200000';
  $('endms').dispatchEvent(new window.Event('change'));
  check($('endms').value === String(FILE_MS), `an end past the file must stop at its end, got ${$('endms').value}`);

  console.log(`${'edit/nav'.padEnd(11)} ${errors.length ? 'FAIL' : 'OK  '}  ` +
              'a 68-minute file: whole view, a far window, back to the original, a start moved past it');
  for (const e of errors) console.log('    ! ' + e);
  if (errors.length) failures++;
}

// ---------------------------------------------------------------------------
// The editor's detection panel end to end `[SPEC-SUI-230]`. jsdom has no Web
// Audio, so `AudioContext` is stood in for by one that hands back a buffer
// of the first fixture case's signal -- a radio passage whose stored end
// (30 s) cuts into a fade that runs to 39.5 s, the shape of passage 7439.
// The canvas is out of reach here (no 2D context), the rest is not: the
// table, "Use suggested" reaching the draft, undo, and "keep my start/end".
async function runEditDetect() {
  const errors = [];
  const { cases } = JSON.parse(fs.readFileSync(
    path.join(__dirname, '..', 'fixtures', 'boundary', 'vectors.json'), 'utf8'));
  const fadeCase = cases[0];
  const sr = fadeCase.sr;
  const total = fadeCase.segments.reduce((s, [ms]) => s + ms, 0);
  const data = new Float32Array((total * sr) / 1000);
  let k = 0;
  for (const [ms, db] of fadeCase.segments) {
    const a = db == null ? 0 : Math.pow(10, db / 20);
    for (let i = 0; i < (ms * sr) / 1000; i++, k++) data[k] = k % 2 ? -a : a;
  }

  const dom = new JSDOM(fs.readFileSync(path.join(ROOT, 'edit.html'), 'utf8'),
    { runScripts: 'dangerously', url: `http://localhost/edit/${U(40)}` });
  const { window } = dom;
  window.console.error = (...a) => errors.push(a.join(' '));
  const create = window.document.createElement.bind(window.document);
  window.document.createElement = tag => {
    const el = create(tag);
    if (tag === 'link' || tag === 'script') setTimeout(() => el.onload && el.onload(), 0);
    return el;
  };
  // No 2D context in jsdom; `draw()` already treats null as "nowhere to draw".
  window.HTMLCanvasElement.prototype.getContext = () => null;
  window.AudioContext = class {
    decodeAudioData() {
      return Promise.resolve({ sampleRate: sr, length: data.length, duration: data.length / sr,
                               numberOfChannels: 1, getChannelData: () => data });
    }
  };
  const INFO = { passage_uid: U(40), start_ms: 0, end_ms: 30000, file_ms: total,
                 lead_in_ms: 0, lead_out_ms: 0, gain_db: 0,
                 fade_in_ms: 20, fade_out_ms: 20,
                 fade_in_curve: 'exponential', fade_out_curve: 'exponential',
                 kind: 'radio', boundary_src: 'inherited:mulib',
                 prev_end_ms: null, next_start_ms: null };
  const defaults = JSON.parse(fs.readFileSync(path.join(ROOT, 'boundary-params.json'), 'utf8'));
  window.fetch = (url, opts) => {
    if (opts && opts.method === 'POST') return Promise.resolve({ ok: true });
    if (url === '/skins') return Promise.resolve({ json: () => Promise.resolve([]) });
    if (url === `/edit/${U(40)}/info`) return Promise.resolve({ ok: true, json: () => Promise.resolve(INFO) });
    if (url === '/boundary-params.json') return Promise.resolve({ ok: true, json: () => Promise.resolve(defaults) });
    if (url.startsWith(`/edit/${U(40)}/audio?`))
      return Promise.resolve({ ok: true, arrayBuffer: () => Promise.resolve(new ArrayBuffer(8)) });
    return Promise.resolve({ ok: false, status: 404 });
  };
  // A fresh browser: nothing tuned by an earlier instance on this origin.
  try { window.localStorage.clear(); } catch (e) { /* none to clear */ }
  for (const f of ['core.js', 'boundary.js', 'edit.js']) {
    const el = create('script');
    el.textContent = fs.readFileSync(path.join(ROOT, f), 'utf8');
    window.document.body.appendChild(el);
  }
  await new Promise(r => setTimeout(r, 60));

  const $ = id => window.document.getElementById(id);
  const check = (cond, msg) => { if (!cond) errors.push(msg); };
  const row = label => [...$('detresult').rows].find(r => r.cells[0].textContent === label);
  const cells = label => (row(label) ? [...row(label).cells].map(c => c.textContent) : []);

  check(cells('end')[1] === '0:39.700', `suggested end should be 0:39.700, got ${cells('end')[1]}`);
  check(cells('end')[2] === '0:30.000', `the end now should be 0:30.000, got ${cells('end')[2]}`);
  check(/\+9,?700 ms/.test(cells('end')[3] || ''), `the end should differ by +9700 ms, got ${cells('end')[3]}`);
  check(cells('lead-out')[1] === '3300 ms', `suggested lead-out should be 3300 ms, got ${cells('lead-out')[1]}`);
  check(/end silence|-60 dBFS/.test($('detsteps').textContent) || /until 39\.5 s/.test($('detsteps').textContent),
        `the steps must say where the end came from, got "${$('detsteps').textContent}"`);
  check(!$('detuse').disabled, 'a suggestion that differs must be usable');

  $('detuse').dispatchEvent(new window.Event('click'));
  check($('endms').value === '39700', `Use suggested must reach the end field, got ${$('endms').value}`);
  check($('startms').value === '500', `and the start field, got ${$('startms').value}`);
  check($('leadoutms').value === '3300', `and the lead-out field, got ${$('leadoutms').value}`);
  check(!$('commit').disabled, 'a used suggestion is an edit Save can record');
  check(cells('end')[3] === 'same', `the table must follow the draft, got ${cells('end')[3]}`);
  $('undo').dispatchEvent(new window.Event('click'));
  check($('endms').value === '30000', `one undo must put every point back, got end ${$('endms').value}`);

  $('detspan').checked = true;
  $('detspan').dispatchEvent(new window.Event('change'));
  check(cells('end')[1] === '0:30.000', `"keep my start/end" must not move the end, got ${cells('end')[1]}`);
  check(cells('lead-out')[1] === '0 ms',
        `measured on the cut span the lead-out is a quick ramp, got ${cells('lead-out')[1]}`);

  console.log(`${'edit/detect'.padEnd(11)} ${errors.length ? 'FAIL' : 'OK  '}  ` +
              'suggested end 0:39.700 over a stored 0:30.000, used, undone, and kept');
  for (const e of errors) console.log('    ! ' + e);
  if (errors.length) failures++;
}

// ---------------------------------------------------------------------------
// The passage-info page [REQ-VIS-270] -- the appliance-side sibling of
// Vipunen's profile page, reached from a browse row's own info link. Unlike
// `runEdit`, this one page has no seam jsdom cannot see: no Web Audio, no
// canvas, nothing decoded -- a plain fetch and a plain render, checkable
// end to end.
async function runPassage() {
  const html = fs.readFileSync(path.join(ROOT, 'passage.html'), 'utf8');
  const dom = new JSDOM(html, { runScripts: 'dangerously', url: `http://localhost/passage/${U(22)}` });
  const { window } = dom;
  const errors = [];
  window.console.error = (...a) => errors.push(a.join(' '));
  const create = window.document.createElement.bind(window.document);
  window.document.createElement = tag => {
    const el = create(tag);
    if (tag === 'link' || tag === 'script') setTimeout(() => el.onload && el.onload(), 0);
    return el;
  };

  const INFO = {
    passage_uid: U(22), path: '/m/song.mp3', format: 'mp3', duration_ms: 240000,
    audio_md5: 'deadbeef', kind: 'radio', start_ms: 1000, end_ms: 200000,
    lead_in_ms: 250, lead_out_ms: 1800, gain_db: -1.2,
    fade_in_ms: 20, fade_out_ms: 20, fade_in_curve: 'exponential', fade_out_curve: 'exponential',
    boundary_src: 'inherited:mulib', tag_title: 'Fallback Title', tag_artist: null, tag_album: null,
    recordings: [{
      mbid: '68684e6b-37d2-487e-8ee2-d21e28fa1589', weight: 1.0, source: 'inherited:mulib',
      title: 'A Passage With Reasons', artists: [{ name: 'A Band', weight: 1.0 }],
    }],
    sibling: { passage_uid: U(23), kind: 'album' },
  };
  window.fetch = url => {
    if (url === '/skins') return Promise.resolve({ json: () => Promise.resolve([]) });
    if (url === `/passage/${U(22)}/info`) return Promise.resolve({ ok: true, json: () => Promise.resolve(INFO) });
    return Promise.resolve({ ok: false, status: 404 });
  };
  const runScript = src => {
    const el = create('script');
    el.textContent = src;
    window.document.body.appendChild(el);
  };
  runScript(fs.readFileSync(path.join(ROOT, 'core.js'), 'utf8'));
  runScript(fs.readFileSync(path.join(ROOT, 'passage.js'), 'utf8'));
  await new Promise(r => setTimeout(r, 30));

  const $ = id => window.document.getElementById(id);
  const check = (cond, msg) => { if (!cond) errors.push(msg); };

  check($('title').textContent === 'A Passage With Reasons',
        `title should prefer the recording's own, got "${$('title').textContent}"`);
  check($('subtitle').textContent.includes('A Band'), `subtitle should name the artist, got "${$('subtitle').textContent}"`);
  check(!$('sibling').hidden && $('sibling').textContent.includes('album'),
        `the sibling cut must be offered, got "${$('sibling').textContent}"`);
  check($('sibling').querySelector('a').getAttribute('href') === `/passage/${U(23)}`,
        'the sibling link must point at its own passage id');
  const spanText = $('span').textContent;
  check(spanText.includes('radio'), 'facts must show the passage kind');
  check(spanText.includes('250') && spanText.includes('1800'), 'facts must show lead-in/out');
  check(spanText.includes('20 ms exponential'), 'facts must show fade-in/out');
  // Directly under lead in/out, before gain -- matching Vipunen's own profile
  // page row order [REQ-VIS-270], so the two read side by side comparable.
  check(spanText.indexOf('lead in') < spanText.indexOf('fade in')
        && spanText.indexOf('fade in') < spanText.indexOf('gain'),
        `fade in/out must sit directly under lead in/out, before gain, got:\n${spanText}`);
  check(/see the selection reasoning/.test(spanText), 'a link to /why must be offered');
  check($('span').querySelector('a').getAttribute('href') === `/why/${U(22)}`,
        'the why-link must name this passage');
  // The way to the words of a passage that is not playing [SPEC-LYR-181].
  const links = [...$('span').querySelectorAll('a')].map(a => a.getAttribute('href'));
  check(links.includes(`/lyrics/${U(22)}/edit`), `the lyric editor must be one link away, got ${JSON.stringify(links)}`);
  check($('file').textContent.includes('/m/song.mp3'), 'file facts must show the path');
  const cards = window.document.querySelectorAll('#recordings .card');
  check(cards.length === 1, `expected 1 recording card, got ${cards.length}`);
  check(cards[0] && cards[0].textContent.includes('A Band'),
        'the recording card must show its credited artist');
  // A real MusicBrainz id links out; this project's own local placeholders
  // (`local:audio:...`) must not, since nothing there would resolve.
  check(!!cards[0].querySelector('a[href*="musicbrainz.org"]'),
        'a real mbid must link to musicbrainz.org');

  // A second instance for the passage the server does not have -- its own
  // fixture, since the query differs before the page's own script ever runs.
  const dom2 = new JSDOM(fs.readFileSync(path.join(ROOT, 'passage.html'), 'utf8'),
    { runScripts: 'dangerously', url: `http://localhost/passage/${U(999)}` });
  dom2.window.console.error = (...a) => errors.push('(999) ' + a.join(' '));
  const create2 = dom2.window.document.createElement.bind(dom2.window.document);
  dom2.window.document.createElement = tag => {
    const el = create2(tag);
    if (tag === 'link' || tag === 'script') setTimeout(() => el.onload && el.onload(), 0);
    return el;
  };
  dom2.window.fetch = url => {
    if (url === '/skins') return Promise.resolve({ json: () => Promise.resolve([]) });
    return Promise.resolve({ ok: false, status: 404 });
  };
  const runScript2 = src => {
    const el = create2('script');
    el.textContent = src;
    dom2.window.document.body.appendChild(el);
  };
  runScript2(fs.readFileSync(path.join(ROOT, 'core.js'), 'utf8'));
  runScript2(fs.readFileSync(path.join(ROOT, 'passage.js'), 'utf8'));
  await new Promise(r => setTimeout(r, 30));
  const note2 = dom2.window.document.getElementById('note').textContent;
  check(/not found/i.test(note2), `an unknown passage must say so, got "${note2}"`);

  console.log(`${'passage'.padEnd(11)} ${errors.length ? 'FAIL' : 'OK  '}  ` +
              `facts and recording card match /info for passage 22, and 999 explains itself`);
  for (const e of errors) console.log('    ! ' + e);
  if (errors.length) failures++;
}

// The preference panel `[REQ-VIS-290]`, `[SPEC-PREF-080]`, `[SPEC-PREF-090]`
// -- built in core.js and shared by every skin that carries the slot, so it is
// checked once against each skin rather than being a fourth thing `run()` has
// to know about. What is under test is what `cargo test` structurally cannot
// reach: that the server's own JSON becomes the right controls, and that Save
// turns those controls back into the three-way query `preference.rs` parses.
const PREFERENCE = {
  rotation: null, recovery: null, restraint: null,
  defaults: { rotation: 2.0, recovery: 2.6, restraint: 0.0 },
  subject: { title: 'Fairytale of New York', artist: 'The Pogues',
             album: 'If I Should Fall from Grace with God' },
  // A passage of the recording, for a caller that named none [SPEC-PREF-055].
  passage_uid: U(4711),
  specials: [
    // Tagged by the MuLibPlay migration, never touched by this listener.
    { characteristic: 'user.christmas', class: 'christmasy', label: 'Christmas',
      inherited: 1.0, value: null },
    // Inherited nothing, set by hand. That is profanity's real shape today
    // only because `migrate_mulib.py` drops MuLibPlay's 69 values as a dead
    // field `[SPEC-PREF-082]`; what is under test is a special with no
    // inherited value, whichever special happens to be in that state.
    { characteristic: 'user.profanity', class: 'profane', label: 'Profanity',
      inherited: null, value: 0.5 },
  ],
};

async function runPreference(skin) {
  const shell = fs.readFileSync(path.join(ROOT, 'shell.html'), 'utf8')
    .replace('<script>Lempi.start();</script>', '');
  const dom = new JSDOM(shell,
                        { runScripts: 'dangerously', url: 'http://localhost/?skin=' + skin });
  const { window } = dom;
  const errors = [];
  window.console.error = (...a) => errors.push(a.join(' '));
  const check = (cond, msg) => { if (!cond) errors.push(msg); };

  const create = window.document.createElement.bind(window.document);
  window.document.createElement = tag => {
    const el = create(tag);
    if (tag === 'link' || tag === 'script') setTimeout(() => el.onload && el.onload(), 0);
    return el;
  };

  const posted = [];
  window.fetch = (url, opts) => {
    if (opts && opts.method === 'POST') { posted.push(url); return Promise.resolve({ ok: true }); }
    if (url === '/skins') {
      return Promise.resolve({ json: () => Promise.resolve(skins.map(n => ({ name: n, label: n }))) });
    }
    const m = /^\/skin\/([^/]+)\/(.+)$/.exec(url);
    if (m) return Promise.resolve({ ok: true, text: () => Promise.resolve(fs.readFileSync(path.join(ROOT, 'skins', m[1], m[2]), 'utf8')) });
    if (/^\/preference\//.test(url)) {
      return Promise.resolve({ ok: true, json: () => Promise.resolve(PREFERENCE) });
    }
    // Its own independent fetch, deliberately not awaited by the panel
    // `[REQ-VIS-300]` -- answered here so the panel's real path runs.
    if (/^\/play-frequency\//.test(url)) {
      return Promise.resolve({ ok: true, json: () => Promise.resolve(
        [{ label: 'All', counts: [0, 1, 2, 3, 4] }]) });
    }
    if (/^\/art\//.test(url)) return Promise.reject(new Error('no art in a test DOM'));
    return Promise.reject(new Error('unexpected fetch ' + url));
  };

  let sock = null;
  window.WebSocket = function () { sock = this; this.close = () => {}; };
  const runScript = src => {
    const el = create('script');
    el.textContent = src;
    window.document.body.appendChild(el);
  };
  const why = await startCore(window, runScript);
  if (why || !sock) {
    console.log(`${('pref/' + skin).padEnd(11)} FAIL  ${why || 'core never opened its socket'}`);
    failures++;
    return;
  }
  sock.onopen && sock.onopen();
  sock.onmessage({ data: JSON.stringify(RICH) });

  const panel = window.document.getElementById('pref-panel');
  // WinAmp carries no slot, and that is designed rather than missed
  // `[SPEC-PREF-070]`: its marquee concatenates artist and title into one
  // scrolling string with no separate node to hang a link on. Opening the
  // panel there must be a silent no-op, not a crash.
  if (!panel) {
    try {
      runScript("Lempi.editPreference('recording', 'rec-1', 'Whatever');");
      await new Promise(r => setTimeout(r, 30));
    } catch (e) {
      errors.push(`a skin with no panel slot must not throw: ${e.message}`);
    }
    console.log(`${('pref/' + skin).padEnd(11)} ${errors.length ? 'FAIL' : 'OK  '}  ` +
                `no panel slot, and opening one is a silent no-op`);
    for (const e of errors) console.log('    ! ' + e);
    if (errors.length) failures++;
    return;
  }

  // Through a <script>, not `window.Lempi`: core.js's own top-level `const`
  // lives in the shared script scope, which is exactly why this harness
  // already starts core with `runScript('Lempi.start();')` above.
  runScript("Lempi.editPreference('recording', 'rec-1', 'A Fallback Label');");
  await new Promise(r => setTimeout(r, 30));

  check(!panel.hidden, 'the panel must be open');
  const heading = panel.querySelector('.pref-heading').textContent;
  check(/Fairytale of New York/.test(heading),
        `the heading must name the recording the server named, got "${heading}"`);
  check(!/A Fallback Label/.test(heading),
        "the library's own title must replace the caller's label once it arrives");
  const subject = panel.querySelector('.pref-subject');
  check(!subject.hidden, 'the artist/album line must be shown when both are known');
  check(/by The Pogues/.test(subject.textContent) &&
        /from If I Should Fall from Grace with God/.test(subject.textContent),
        `the artist and album must both appear, got "${subject.textContent}"`);

  // The way to the passage's own page [SPEC-PREF-055]: the mark a Browse row
  // carries. Opened with no passage named, it leads to the one the server
  // names for the recording.
  const info = panel.querySelector('.pref-info');
  check(info && !info.hidden && info.textContent === 'ⓘ' && info.getAttribute('href') === `/passage/${U(4711)}`,
        `the panel must lead to the recording's passage page, got hidden=${info && info.hidden} "${info && info.getAttribute('href')}"`);
  // And the programme's time slots are no longer offered here [SPEC-PGM-420].
  check(!/Seed of/.test(panel.textContent) && !panel.querySelector('.pref-seeds'),
        'the panel must not offer the programme\'s time slots to seed');

  const specials = panel.querySelector('.pref-specials');
  check(!specials.hidden, 'the specials section must be shown when any are registered');
  const rows = [...specials.querySelectorAll('.pref-field')];
  check(rows.length === 2, `two specials were served, ${rows.length} rendered`);
  const labels = rows.map(r => r.querySelector('label').textContent);
  check(labels.join(',') === 'Christmas,Profanity',
        `the specials must be named as the server named them, got "${labels.join(',')}"`);
  // The whole point of two values rather than one: an inherited value must
  // not read as a choice this listener made.
  const christmasReadout = rows[0].querySelector('.pref-readout').textContent;
  check(christmasReadout === '100% (inherited)',
        `an untouched special must show the inherited value as inherited, got "${christmasReadout}"`);
  const profanityReadout = rows[1].querySelector('.pref-readout').textContent;
  check(profanityReadout === '50%',
        `a hand-set special must show as chosen, not inherited, got "${profanityReadout}"`);

  // Drag Christmas down, and Reset a special that was set -- the two edits that
  // must reach the server, beside the three fields left alone, which must not.
  const slider = rows[0].querySelector('input');
  slider.value = '0.25';
  slider.dispatchEvent(new window.Event('input'));
  check(rows[0].querySelector('.pref-readout').textContent === '25%',
        'dragging a special must stop calling it inherited');
  rows[1].querySelector('.pref-reset').click();
  check(rows[1].querySelector('.pref-readout').textContent === '0% (inherited)',
        'Reset must fall back to the inherited value, which here is nothing');

  panel.querySelector('.pref-save').click();
  await new Promise(r => setTimeout(r, 30));
  const save = posted.find(u => /^\/preference\//.test(u));
  check(save, 'Save must post to /preference');
  if (save) {
    const q = new window.URLSearchParams(save.split('?')[1] ?? '');
    check(q.get('special:user.christmas:christmasy') === '0.25',
          `the dragged special must be sent as a number, got "${q.get('special:user.christmas:christmasy')}"`);
    check(q.get('special:user.profanity:profane') === '',
          'a Reset special must be sent empty, which is what the server reads as "use the inherited value"');
    check(!q.has('rotation') && !q.has('recovery') && !q.has('restraint'),
          'a field nobody touched must be absent, not resent');
  }
  check(posted.every(u => !/^\/programme\//.test(u)), `Save must send nothing to the programme, got ${JSON.stringify(posted)}`);

  // Opened from the title of what is playing, the ⓘ leads to THAT passage,
  // which the skin hands on, not to whichever the server would name.
  sock.onmessage({ data: JSON.stringify({ ...RICH, mbid: 'rec-1' }) });
  window.document.getElementById('title').click();
  await new Promise(r => setTimeout(r, 30));
  check(!panel.hidden && !info.hidden && info.getAttribute('href') === `/passage/${RICH.passage_uid}`,
        `from now playing the panel must lead to the passage playing, got "${info.getAttribute('href')}"`);
  // An artist is no one passage: its panel carries no mark.
  runScript("Lempi.editPreference('artist', 'art-1', 'Some Performer');");
  await new Promise(r => setTimeout(r, 30));
  check(info.hidden && !info.hasAttribute('href'), 'an artist\'s panel must carry no way to a passage');

  console.log(`${('pref/' + skin).padEnd(11)} ${errors.length ? 'FAIL' : 'OK  '}  ` +
              `heading="${heading.slice(-34)}"  specials=${rows.length}  ` +
              `saved=${save ? save.split('?')[1] : 'nothing'}`);
  for (const e of errors) console.log('    ! ' + e);
  if (errors.length) failures++;
}

// **A snapshot that arrives before the skin has loaded `[GDE-HST-365]`.**
// Everything above sends its snapshots once the skin is in, which is the order
// a fast connection gives. lp3-wifi, 2026-10-16, gave the other: the player's
// first snapshot beat the 77 KB skin.js, `subscribe` handed it to the Lempi
// skin's renderer while the skin's own script was still running, and the
// renderer reached a `let` forty lines further down that had not run yet --
// "Cannot access 'qpickSig' before initialization". The script died there, so
// the socket's status, the settings panel's speaker list and everything else
// set up below that line never happened. It took three reloads to win the race.
// Here the socket answers in a microtask, before core can run the skin.
async function runEarlySnapshot(skin) {
  const shell = fs.readFileSync(path.join(ROOT, 'shell.html'), 'utf8')
    .replace('<script>Lempi.start();</script>', '');
  const dom = new JSDOM(shell,
                        { runScripts: 'dangerously', url: 'http://localhost/?skin=' + skin });
  const { window } = dom;
  const errors = [];
  window.console.error = (...a) => errors.push(a.join(' '));
  const create = window.document.createElement.bind(window.document);
  window.document.createElement = tag => {
    const el = create(tag);
    if (tag === 'link' || tag === 'script') setTimeout(() => el.onload && el.onload(), 0);
    return el;
  };
  window.fetch = url => {
    if (url === '/skins') {
      return Promise.resolve({ json: () => Promise.resolve(skins.map(n => ({ name: n, label: n }))) });
    }
    const m = /^\/skin\/([^/]+)\/(.+)$/.exec(url);
    if (m) return Promise.resolve({ ok: true, text: () => Promise.resolve(fs.readFileSync(path.join(ROOT, 'skins', m[1], m[2]), 'utf8')) });
    // Whatever a skin asks for as it starts is beside the point here.
    return Promise.resolve({ ok: false, status: 404, json: () => Promise.resolve({}), text: () => Promise.resolve('') });
  };
  let delivered = false;
  window.WebSocket = function () {
    const ws = this;
    ws.close = () => {};
    Promise.resolve().then(() => {
      ws.onopen && ws.onopen();
      ws.onmessage && ws.onmessage({ data: JSON.stringify(RICH) });
      delivered = true;
    });
  };
  const runScript = src => {
    const el = create('script');
    el.textContent = src;
    window.document.body.appendChild(el);
  };
  const why = await startCore(window, runScript);
  if (!delivered) errors.push('the snapshot never went out before the skin loaded -- the race was not staged');
  if (why) errors.push(why);
  console.log(`${('early/' + skin).padEnd(11)} ${errors.length ? 'FAIL' : 'OK  '}  ` +
              'a snapshot before the skin loaded');
  for (const e of errors) console.log('    ! ' + e);
  if (errors.length) failures++;
}

// ---------------------------------------------------------------------------
// Custom Audio Controls `[SPEC064]`, `[SPEC065]`: Tempo, Pitch, A-B Loop, and
// 5-Band Parametric EQ in the Lempi reference skin.
async function runAudioControls() {
  const shell = fs.readFileSync(path.join(ROOT, 'shell.html'), 'utf8')
    .replace('<script>Lempi.start();</script>', '');
  const dom = new JSDOM(shell,
                        { runScripts: 'dangerously', url: 'http://localhost/?skin=lempi' });
  const { window } = dom;
  const errors = [];
  window.console.error = (...a) => errors.push(a.join(' '));
  const check = (cond, msg) => { if (!cond) errors.push(msg); };
  const create = window.document.createElement.bind(window.document);
  window.document.createElement = tag => {
    const el = create(tag);
    if (tag === 'link' || tag === 'script') setTimeout(() => el.onload && el.onload(), 0);
    return el;
  };
  window.HTMLCanvasElement.prototype.getContext = () => null;

  const posted = [];
  // What the server says of the save; switched off below to see the page say so.
  let eqSaved = true;
  const eqPayload = {
    output_id: 'dac',
    eq: RICH.eq,
    curve_db: new Array(64).fill(0),
  };
  window.fetch = (url, opts) => {
    if (opts && opts.method === 'POST') {
      posted.push({ url, body: opts.body || null });
      if (url === '/audio/eq' || url.startsWith('/audio/eq/preset/')) {
        const answer = eqSaved ? { ...eqPayload, saved: true } : { ...eqPayload, saved: false, save_error: 'disk full' };
        return Promise.resolve({ ok: true, status: 200, json: () => Promise.resolve(answer) });
      }
      return Promise.resolve({ ok: true, status: 202 });
    }
    if (url === '/audio/eq') {
      return Promise.resolve({ ok: true, status: 200, json: () => Promise.resolve(eqPayload) });
    }
    if (url === '/skins') {
      return Promise.resolve({ json: () => Promise.resolve(skins.map(n => ({ name: n, label: n }))) });
    }
    const m = /^\/skin\/([^/]+)\/(.+)$/.exec(url);
    if (m) return Promise.resolve({ ok: true, text: () => Promise.resolve(fs.readFileSync(path.join(ROOT, 'skins', m[1], m[2]), 'utf8')) });
    return Promise.resolve({ ok: false, status: 404, json: () => Promise.resolve({}), text: () => Promise.resolve('') });
  };

  let sock = null;
  window.WebSocket = function () { sock = this; this.close = () => {}; };
  const runScript = src => {
    const el = create('script');
    el.textContent = src;
    window.document.body.appendChild(el);
  };
  const why = await startCore(window, runScript);
  if (why || !sock) {
    console.log(`${'audio'.padEnd(11)} FAIL  ${why || 'core never opened its socket'}`);
    failures++;
    return;
  }

  const $ = id => window.document.getElementById(id);

  // SPARSE has can_eq/can_tempo_pitch/can_ab_loop = false: the button and drawer
  // must be hidden. The row itself stays, for the profanity slider in it
  // `[SPEC-PTL-020]`.
  sock.onopen && sock.onopen();
  sock.onmessage({ data: JSON.stringify(SPARSE) });
  check(!$('audio-controls-bar').hidden, 'the row must show for the profanity slider');
  check($('audio-controls-toggle').hidden, 'audio button must hide when no audio capability is true');
  check($('audio-controls-drawer').hidden, 'audio drawer must hide when no audio capability is true');

  // RICH enables all three: bar is shown, drawer starts closed, warp badge hidden at neutral.
  sock.onmessage({ data: JSON.stringify(RICH) });
  check(!$('audio-controls-toggle').hidden, 'audio button must show when capabilities are true');
  check($('audio-controls-drawer').hidden, 'audio drawer must start closed');
  check($('warp-badge').hidden, 'warp badge must hide at neutral');

  // Open drawer and exercise Tempo, Pitch, A-B Loop, and 5-band EQ.
  $('audio-controls-toggle').onclick();
  await new Promise(r => setTimeout(r, 20));
  check(!$('audio-controls-drawer').hidden, 'clicking toggle must open the audio drawer');
  check($('audio-controls-toggle').getAttribute('aria-expanded') === 'true', 'aria-expanded must be true');

  $('tempo-slider').value = '1250';
  $('tempo-slider').onchange();
  check(posted.some(p => p.url === '/tempo/1250'), 'tempo slider must post to /tempo/1250');

  $('pitch-up').onclick();
  check(posted.some(p => p.url === '/pitch/100'), 'pitch +1 st must post to /pitch/100');

  $('loop-set-a').onclick();
  check(posted.some(p => p.url === '/loop/a/61000'), 'Set A must post current position_ms');

  // Push active loop + warped tempo/pitch/EQ snapshot and check markers & badge.
  sock.onmessage({ data: JSON.stringify({
    ...RICH,
    tempo_milli: 1250,
    pitch_cents: -200,
    ab_loop: { a_ms: 61000, b_ms: 122000 },
    eq: { ...RICH.eq, enabled: true },
  }) });
  check(!$('loop-mark-a').hidden && !$('loop-mark-b').hidden && !$('loop-range').hidden,
        'active A-B loop must show A, B, and range markers on progress bar');
  check(!$('warp-badge').hidden && $('warp-badge').textContent.includes('1.25×') &&
        $('warp-badge').textContent.includes('A–B') && $('warp-badge').textContent.includes('EQ'),
        `warp badge must summarize active controls, got "${$('warp-badge').textContent}"`);

  $('loop-clear').onclick();
  check(posted.some(p => p.url === '/loop/clear'), 'Clear loop must post to /loop/clear');

  $('eq-preset').value = 'bass';
  $('eq-preset').onchange();
  await new Promise(r => setTimeout(r, 20));
  // The curves are the server's `[SPEC-EQ-085]`: a preset is chosen by name,
  // not built here and sent as a curve.
  check(posted.some(p => p.url === '/audio/eq/preset/bass' && !p.body),
        `selecting the bass preset must POST /audio/eq/preset/bass, got ${JSON.stringify(posted.map(p => p.url))}`);

  // A curve edited by hand is still sent whole, and every band complete:
  // the server parses bands strictly, and one missing `enabled` was a
  // request it could not read.
  posted.length = 0;
  $('eq-enabled').checked = true;
  $('eq-enabled').onchange();
  await new Promise(r => setTimeout(r, 20));
  const eqPost = posted.find(p => p.url === '/audio/eq');
  check(!!eqPost, 'switching the EQ on must POST the curve to /audio/eq');
  if (eqPost) {
    const sent = JSON.parse(eqPost.body);
    check(sent.enabled === true && sent.bands.length === 5 &&
          sent.bands.every(b => b.enabled === true && b.freq_hz > 0 && b.q > 0),
          `every band sent must be complete, got ${eqPost.body}`);
  }

  check($('eq-save-note').hidden, 'a curve that was saved says nothing about saving');

  // Applied but not kept: said, since it would vanish at the next restart
  // `[SPEC-EQ-080]`.
  eqSaved = false;
  $('eq-enabled').checked = false;
  $('eq-enabled').onchange();
  await new Promise(r => setTimeout(r, 20));
  check(!$('eq-save-note').hidden && $('eq-save-note').textContent.includes('disk full'),
        `a save that failed must be said, got "${$('eq-save-note').textContent}"`);
  eqSaved = true;

  // Shown by the name the server gives it.
  sock.onmessage({ data: JSON.stringify({ ...RICH, eq_preset: 'vocal', eq: { ...RICH.eq, enabled: true } }) });
  check($('eq-preset').value === 'vocal', `the preset list must show the server's eq_preset, got ${$('eq-preset').value}`);

  console.log(`${'audio'.padEnd(11)} ${errors.length ? 'FAIL' : 'OK  '}  ` +
              `tempo, pitch, A-B loop markers, and 5-band EQ verified`);
  for (const e of errors) console.log('    ! ' + e);
  if (errors.length) failures++;
}

// The Program Director's profanity tolerance `[SPEC-PTL-020]`: in MuLibPlay
// and Lempi, absent from WinAmp. It shows the value the server holds, says it,
// sends what is set on release, and stands disabled while this node follows
// another, showing that node's setting, the one that applies `[SPEC-PTL-040]`.
async function runProfanity(skin) {
  const shell = fs.readFileSync(path.join(ROOT, 'shell.html'), 'utf8')
    .replace('<script>Lempi.start();</script>', '');
  const dom = new JSDOM(shell,
                        { runScripts: 'dangerously', url: `http://localhost/?skin=${skin}` });
  const { window } = dom;
  const errors = [];
  window.console.error = (...a) => errors.push(a.join(' '));
  const check = (cond, msg) => { if (!cond) errors.push(msg); };
  const create = window.document.createElement.bind(window.document);
  window.document.createElement = tag => {
    const el = create(tag);
    if (tag === 'link' || tag === 'script') setTimeout(() => el.onload && el.onload(), 0);
    return el;
  };
  window.HTMLCanvasElement.prototype.getContext = () => null;
  const posted = [];
  window.fetch = (url, opts) => {
    if (opts && opts.method === 'POST') {
      posted.push(url);
      return Promise.resolve({ ok: true, status: 204 });
    }
    if (url === '/skins') {
      return Promise.resolve({ json: () => Promise.resolve(skins.map(n => ({ name: n, label: n }))) });
    }
    const m = /^\/skin\/([^/]+)\/(.+)$/.exec(url);
    if (m) return Promise.resolve({ ok: true, text: () => Promise.resolve(fs.readFileSync(path.join(ROOT, 'skins', m[1], m[2]), 'utf8')) });
    return Promise.resolve({ ok: false, status: 404, json: () => Promise.resolve({}), text: () => Promise.resolve('') });
  };
  let sock = null;
  window.WebSocket = function () { sock = this; this.close = () => {}; };
  const runScript = src => {
    const el = create('script');
    el.textContent = src;
    window.document.body.appendChild(el);
  };
  const why = await startCore(window, runScript);
  const label = `profanity ${skin}`.padEnd(11);
  if (why || !sock) {
    console.log(`${label} FAIL  ${why || 'core never opened its socket'}`);
    failures++;
    return;
  }
  const $ = id => window.document.getElementById(id);
  sock.onopen && sock.onopen();
  sock.onmessage({ data: JSON.stringify(SPARSE) });

  if (skin === 'winamp') {
    check(!$('profanity'), 'the WinAmp skin shows no profanity control');
  } else {
    const input = $('profanity');
    check(!!input, 'the skin must offer the profanity slider');
    if (input) {
      check(input.value === '1' && $('profanitynum').textContent === 'any',
            `a snapshot without the field reads as any, got ${input.value} "${$('profanitynum').textContent}"`);
      sock.onmessage({ data: JSON.stringify({ ...SPARSE, profanity_tolerance: 0.5 }) });
      check(input.value === '0.5' && $('profanitynum').textContent === '50%',
            `the server's 0.5 must show as 50%, got ${input.value} "${$('profanitynum').textContent}"`);
      sock.onmessage({ data: JSON.stringify({ ...SPARSE, profanity_tolerance: 0 }) });
      check($('profanitynum').textContent === 'none', `0 must read as none, got "${$('profanitynum').textContent}"`);
      check(!input.disabled, 'an independent node may set its own');
      input.value = '0.25';
      input.dispatchEvent(new window.Event('change'));
      check(posted.includes('/director/profanity/0.25'),
            `releasing the slider must POST it, got ${JSON.stringify(posted)}`);
      input.blur();
      const follow = extra => sock.onmessage({ data: JSON.stringify({
        ...SPARSE, profanity_tolerance: 1,
        echo_node: { ...(SPARSE.echo_node || {}), follow_host: 'bose', ...extra } }) });
      // Before the leader has said: unknown, not this node's "any".
      follow({});
      check(input.disabled && input.title.includes('bose'),
            `a follower's slider must be disabled and name its leader, got disabled=${input.disabled} "${input.title}"`);
      check($('profanitynum').textContent === '?',
            `a follower whose leader has not said must read "?", got "${$('profanitynum').textContent}"`);
      // Then the leader's own setting, over this node's own.
      follow({ leader_profanity: 0 });
      check(input.value === '0' && $('profanitynum').textContent === 'none',
            `a follower must show its leader's 0 as none, not its own 1, got ${input.value} "${$('profanitynum').textContent}"`);
      const note = $('profanityfollow');
      if (skin === 'lempi') {
        check(note && !note.hidden && note.textContent === 'Following bose',
              `Lempi must say whom it follows beside the slider, got ${note ? `hidden=${note.hidden} "${note.textContent}"` : 'no element'}`);
      }
      sock.onmessage({ data: JSON.stringify({ ...SPARSE, profanity_tolerance: 0.5 }) });
      check(!input.disabled && $('profanitynum').textContent === '50%',
            `going independent must show its own again, got disabled=${input.disabled} "${$('profanitynum').textContent}"`);
      if (skin === 'lempi') {
        check(note && note.hidden, 'an independent node must not say it follows');
      }
    }
  }
  console.log(`${label} ${errors.length ? 'FAIL' : 'OK  '}  ` +
              (skin === 'winamp' ? 'no control, as designed'
                                 : 'value, readout, release, follower and leader\'s value verified'));
  for (const e of errors) console.log('    ! ' + e);
  if (errors.length) failures++;
}

// The Christmas reserve switch `[SPEC-XMR-080]`: beside the profanity slider
// in MuLibPlay and Lempi, absent from WinAmp. On when the snapshot says
// nothing, its readout the ramp now; a change posts; a follower's is disabled
// and names its leader. And "why this passage?" says when a pick came from a
// Christmas place `[SPEC-XMR-070]`.
async function runChristmas(skin) {
  const shell = fs.readFileSync(path.join(ROOT, 'shell.html'), 'utf8')
    .replace('<script>Lempi.start();</script>', '');
  const dom = new JSDOM(shell,
                        { runScripts: 'dangerously', url: `http://localhost/?skin=${skin}` });
  const { window } = dom;
  const errors = [];
  window.console.error = (...a) => errors.push(a.join(' '));
  const check = (cond, msg) => { if (!cond) errors.push(msg); };
  const create = window.document.createElement.bind(window.document);
  window.document.createElement = tag => {
    const el = create(tag);
    if (tag === 'link' || tag === 'script') setTimeout(() => el.onload && el.onload(), 0);
    return el;
  };
  window.HTMLCanvasElement.prototype.getContext = () => null;
  const posted = [];
  window.fetch = (url, opts) => {
    if (opts && opts.method === 'POST') {
      posted.push(url);
      return Promise.resolve({ ok: true, status: 204 });
    }
    if (url === '/skins') {
      return Promise.resolve({ json: () => Promise.resolve(skins.map(n => ({ name: n, label: n }))) });
    }
    const m = /^\/skin\/([^/]+)\/(.+)$/.exec(url);
    if (m) return Promise.resolve({ ok: true, text: () => Promise.resolve(fs.readFileSync(path.join(ROOT, 'skins', m[1], m[2]), 'utf8')) });
    return Promise.resolve({ ok: false, status: 404, json: () => Promise.resolve({}), text: () => Promise.resolve('') });
  };
  let sock = null;
  window.WebSocket = function () { sock = this; this.close = () => {}; };
  const runScript = src => {
    const el = create('script');
    el.textContent = src;
    window.document.body.appendChild(el);
  };
  const why = await startCore(window, runScript);
  const label = `christmas ${skin}`.padEnd(11);
  if (why || !sock) {
    console.log(`${label} FAIL  ${why || 'core never opened its socket'}`);
    failures++;
    return;
  }
  const $ = id => window.document.getElementById(id);
  sock.onopen && sock.onopen();
  sock.onmessage({ data: JSON.stringify(SPARSE) });

  // The clause the "why" line gains, from the shared helper every skin uses.
  // `Lempi` is a script-scope const, not a property of the window.
  const note = window.eval('Lempi').christmasNote;
  check(note({ christmas: { reserved: 0 }, place: 'flow' }) === '', 'nothing reserved says nothing');
  check(/rotation cut to an hour/.test(note({ christmas: { reserved: 96 }, place: 'filler' })),
        'a filler must say its rotation was cut to an hour');
  check(/96 of the places/.test(note({ christmas: { reserved: 96 }, place: 'moved_up' })),
        'a moved-up pick must say how many places were kept');

  const following = (ramp) => ({ ...SPARSE, christmas_ramp: ramp,
                                 echo_node: { ...(SPARSE.echo_node || {}), follow_host: 'bose' } });
  // Hidden by its own `hidden` or any ancestor's -- the Settings panel is.
  const shown = el => { for (let e = el; e; e = e.parentElement) if (e.hidden) return false; return true; };

  if (skin === 'winamp') {
    check(!$('christmas'), 'the WinAmp skin shows no Christmas control');
  } else {
    const input = $('christmas');
    check(!!input, 'the skin must offer the Christmas switch');
    if (input) {
      check(input.checked && $('christmasnum').textContent === 'on',
            `a snapshot without the fields reads as on, got ${input.checked} "${$('christmasnum').textContent}"`);
      sock.onmessage({ data: JSON.stringify({ ...SPARSE, christmas_reserve: true, christmas_ramp: 0.37 }) });
      check($('christmasnum').textContent === '37%', `the ramp must show as 37%, got "${$('christmasnum').textContent}"`);
      sock.onmessage({ data: JSON.stringify({ ...SPARSE, christmas_reserve: false, christmas_ramp: 0.37 }) });
      check(!input.checked && $('christmasnum').textContent === 'off',
            `off must read as off, got ${input.checked} "${$('christmasnum').textContent}"`);
      input.checked = true;
      input.dispatchEvent(new window.Event('change'));
      check(posted.includes('/director/christmas/on'), `checking it must POST on, got ${JSON.stringify(posted)}`);
      input.checked = false;
      input.dispatchEvent(new window.Event('change'));
      check(posted.includes('/director/christmas/off'), `clearing it must POST off, got ${JSON.stringify(posted)}`);
    }
    if (input && skin === 'lempi') {
      // In Settings, always; usable while following, with a note saying it
      // does nothing then.
      check($('panel-settings').contains(input), 'the Lempi switch must be on the Settings page');
      check(!$('audio-controls-bar').contains(input), 'and no longer in the audio row');
      sock.onmessage({ data: JSON.stringify({ ...SPARSE, christmas_ramp: 0 }) });
      check($('christmas-row') && !$('christmas-row').hidden, 'shown out of season too');
      check($('christmasnote').hidden, 'no note while independent');
      sock.onmessage({ data: JSON.stringify(following(0.37)) });
      check(!input.disabled, 'a follower may still set its own');
      check(!$('christmasnote').hidden && /bose/.test($('christmasnote').textContent) &&
            /no effect while following/.test($('christmasnote').textContent),
            `a follower must say it has no effect, got hidden=${$('christmasnote').hidden} "${$('christmasnote').textContent}"`);

      // Likeness and rank decay [SPEC-FDR-012], [SPEC-DIR-208]: in Settings,
      // read from the snapshot, sent on change, a decay out of range refused
      // with the range and the default, and a note while following.
      const sim = $('similarity'), decay = $('rankdecay'), dnote = $('directornote');
      check(sim && decay && dnote, 'the Lempi skin must offer likeness and rank decay');
      if (sim && decay && dnote) {
        check($('panel-settings').contains(sim) && $('panel-settings').contains(decay), 'both on the Settings page');
        sock.onmessage({ data: JSON.stringify(SPARSE) });
        check(sim.value === 'distance' && decay.value === '0.91',
              `a snapshot without the fields reads as distance and 0.91, got ${sim.value} ${decay.value}`);
        check(dnote.hidden, 'no note while independent and in range');
        check(/default is 0\.91/.test(decay.parentElement.parentElement.textContent),
              'the page must say the default is 0.91');
        sock.onmessage({ data: JSON.stringify({ ...SPARSE, director_similarity: 'direction', rank_decay: 0.95,
                                                rank_decay_min: 0.85, rank_decay_max: 0.98, rank_decay_default: 0.91 }) });
        check(sim.value === 'direction' && decay.value === '0.95' && decay.min === '0.85' && decay.max === '0.98',
              `the snapshot's values and range must show, got ${sim.value} ${decay.value} ${decay.min}..${decay.max}`);
        sim.value = 'distance';
        sim.dispatchEvent(new window.Event('change'));
        check(posted.includes('/director/similarity/distance'), `choosing distance must POST it, got ${JSON.stringify(posted)}`);
        sim.value = 'direction';
        sim.dispatchEvent(new window.Event('change'));
        check(posted.includes('/director/similarity/direction'), 'choosing direction must POST it');
        decay.value = '0.88';
        decay.dispatchEvent(new window.Event('change'));
        check(posted.includes('/director/decay/0.88'), `a decay in range must POST it, got ${JSON.stringify(posted)}`);
        const before = posted.length;
        decay.value = '0.80';
        decay.dispatchEvent(new window.Event('change'));
        check(posted.length === before, 'a decay out of range must not be sent');
        check(decay.value === '0.95', `and the box goes back to the value in force, got ${decay.value}`);
        check(!dnote.hidden && /0\.85 to 0\.98/.test(dnote.textContent) && /0\.91/.test(dnote.textContent),
              `and the note gives the range and the default, got hidden=${dnote.hidden} "${dnote.textContent}"`);
        decay.value = '0.98';
        decay.dispatchEvent(new window.Event('change'));
        check(posted.includes('/director/decay/0.98') && dnote.hidden, 'a good value clears the note');
        sock.onmessage({ data: JSON.stringify(following(0)) });
        check(!sim.disabled && !decay.disabled && !dnote.hidden && /bose/.test(dnote.textContent) &&
              /no effect while following/.test(dnote.textContent),
              `a follower may still set its own, with a note, got "${dnote.textContent}"`);
      }
    }
    if (input && skin === 'mulibplay') {
      // Only in season, and never while following.
      sock.onmessage({ data: JSON.stringify({ ...SPARSE, christmas_ramp: 0 }) });
      check(!shown(input), 'hidden while the ramp is zero');
      sock.onmessage({ data: JSON.stringify({ ...SPARSE, christmas_ramp: 0.01 }) });
      check(shown(input), 'shown once the ramp is above zero');
      sock.onmessage({ data: JSON.stringify(following(0.5)) });
      check(!shown(input), 'hidden on a follower, even in season');
      sock.onmessage({ data: JSON.stringify({ ...SPARSE, christmas_ramp: 0.5 }) });
      check(shown(input), 'and back when it stops following');
    }
  }
  console.log(`${label} ${errors.length ? 'FAIL' : 'OK  '}  ` +
              (skin === 'winamp' ? 'no control, as designed; note verified'
               : skin === 'lempi' ? 'in Settings: state, readout, change, follower note verified; likeness and rank decay too'
               : 'state, readout, change, in season only, hidden on a follower verified'));
  for (const e of errors) console.log('    ! ' + e);
  if (errors.length) failures++;
}

// The link to the lyric editor [SPEC-LYR-180]: in the Lempi and MuLibPlay
// skins beside what is playing, pointed at the passage playing, hidden while
// none is, and absent from WinAmp [SPEC-LYR-910].
async function runLyricsLink(skin) {
  const shell = fs.readFileSync(path.join(ROOT, 'shell.html'), 'utf8')
    .replace('<script>Lempi.start();</script>', '');
  const dom = new JSDOM(shell,
                        { runScripts: 'dangerously', url: `http://localhost/?skin=${skin}` });
  const { window } = dom;
  const errors = [];
  window.console.error = (...a) => errors.push(a.join(' '));
  const check = (cond, msg) => { if (!cond) errors.push(msg); };
  const create = window.document.createElement.bind(window.document);
  window.document.createElement = tag => {
    const el = create(tag);
    if (tag === 'link' || tag === 'script') setTimeout(() => el.onload && el.onload(), 0);
    return el;
  };
  window.HTMLCanvasElement.prototype.getContext = () => null;
  window.fetch = (url, opts) => {
    if (opts && opts.method === 'POST') return Promise.resolve({ ok: true, status: 204 });
    if (url === '/skins') {
      return Promise.resolve({ json: () => Promise.resolve(skins.map(n => ({ name: n, label: n }))) });
    }
    const m = /^\/skin\/([^/]+)\/(.+)$/.exec(url);
    if (m) return Promise.resolve({ ok: true, text: () => Promise.resolve(fs.readFileSync(path.join(ROOT, 'skins', m[1], m[2]), 'utf8')) });
    return Promise.resolve({ ok: false, status: 404, json: () => Promise.resolve({}), text: () => Promise.resolve('') });
  };
  let sock = null;
  window.WebSocket = function () { sock = this; this.close = () => {}; };
  const runScript = src => {
    const el = create('script');
    el.textContent = src;
    window.document.body.appendChild(el);
  };
  const why = await startCore(window, runScript);
  const label = `lyrics ${skin}`.padEnd(11);
  if (why || !sock) {
    console.log(`${label} FAIL  ${why || 'core never opened its socket'}`);
    failures++;
    return;
  }
  const $ = id => window.document.getElementById(id);
  sock.onopen && sock.onopen();
  sock.onmessage({ data: JSON.stringify(SPARSE) });
  const a = $('lyricslink');
  if (skin === 'winamp') {
    check(!a, 'the WinAmp skin has no lyrics link');
  } else {
    check(!!a, 'the skin must carry the lyrics link');
    if (a) {
      check(a.hidden, 'with no passage playing the link must be hidden');
      sock.onmessage({ data: JSON.stringify(RICH) });
      check(!a.hidden && a.getAttribute('href') === `/lyrics/${RICH.passage_uid}/edit`,
            `the link must open the editor for the passage playing, got hidden=${a.hidden} "${a.getAttribute('href')}"`);
      check(a.textContent.trim() === 'lyrics', `a small link named lyrics, got "${a.textContent}"`);
      sock.onmessage({ data: JSON.stringify({ ...RICH, passage_uid: U(77) }) });
      check(a.getAttribute('href') === `/lyrics/${U(77)}/edit`, 'the link must follow the passage playing');
      sock.onmessage({ data: JSON.stringify(SPARSE) });
      check(a.hidden, 'and hide again when nothing plays');
    }
  }
  console.log(`${label} ${errors.length ? 'FAIL' : 'OK  '}  ` +
              (skin === 'winamp' ? 'no link, as designed' : 'hidden with nothing playing, pointed at the passage playing'));
  for (const e of errors) console.log('    ! ' + e);
  if (errors.length) failures++;
}

// The lyric editor's page [SPEC-LYR-182..192]. What `cargo test` cannot
// reach: that the server's JSON becomes the editor, the reference box and its
// drop-down; that Save posts the one passage's words as a JSON body; and that
// the search is made for the title and the artist.
async function runLyricsEditor() {
  const VIEW = {
    passage_uid: U(22), kind: 'radio', title: 'King of Pain', artist: 'The Police', album: 'Synchronicity',
    own: null, shown_tier: 3,
    sources: [
      { tier: 2, text: 'the album cut’s words', kind: 'album', title: null, artist: null, album: null,
        imported: null, updated_at: '2026-11-12 10:00:00.000', origin: 'bose' },
      { tier: 3, text: 'imported words\nsecond line', kind: null, title: 'King of Pain', artist: 'The Police',
        album: 'Synchronicity', imported: 'mulibplay', updated_at: null, origin: null },
    ],
  };
  const open = async (url, view) => {
    const html = fs.readFileSync(path.join(ROOT, 'lyrics.html'), 'utf8');
    const dom = new JSDOM(html, { runScripts: 'dangerously', url });
    const { window } = dom;
    const errors = [];
    window.console.error = (...a) => errors.push(a.join(' '));
    const create = window.document.createElement.bind(window.document);
    window.document.createElement = tag => {
      const el = create(tag);
      if (tag === 'link' || tag === 'script') setTimeout(() => el.onload && el.onload(), 0);
      return el;
    };
    const posted = [];
    let answer = { own: { text: 'typed here', no_words: false, updated_at: 'now', origin: 'here' } };
    window.fetch = (u, opts) => {
      if (opts && opts.method === 'POST') {
        posted.push({ url: u, type: opts.headers && opts.headers['Content-Type'], body: JSON.parse(opts.body) });
        return Promise.resolve({ ok: true, status: 200, json: () => Promise.resolve(answer) });
      }
      if (u === '/skins') return Promise.resolve({ json: () => Promise.resolve([]) });
      if (view && u === `/lyrics/${view.passage_uid}/sources`) {
        return Promise.resolve({ ok: true, json: () => Promise.resolve(view) });
      }
      return Promise.resolve({ ok: false, status: 404, text: () => Promise.resolve('') });
    };
    let sock = null;
    window.WebSocket = function () { sock = this; this.close = () => {}; };
    let asked = 0;
    window.confirm = () => { asked++; return true; };
    const runScript = src => {
      const el = create('script');
      el.textContent = src;
      window.document.body.appendChild(el);
    };
    runScript(fs.readFileSync(path.join(ROOT, 'core.js'), 'utf8'));
    runScript(fs.readFileSync(path.join(ROOT, 'lyrics.js'), 'utf8'));
    await new Promise(r => setTimeout(r, 30));
    return { window, errors, posted, sock: () => sock, asked: () => asked, setAnswer: a => { answer = a; },
             $: id => window.document.getElementById(id) };
  };

  const p = await open(`http://localhost/lyrics/${U(22)}/edit`, VIEW);
  const { $, errors, posted, window } = p;
  const check = (cond, msg) => { if (!cond) errors.push(msg); };
  const settle = () => new Promise(r => setTimeout(r, 20));

  check($('heading').textContent === 'King of Pain by The Police from Synchronicity',
        `the heading names title, artist and album, got "${$('heading').textContent}"`);
  // Empty when the passage has none of its own, whatever the player shows
  // for it [SPEC-LYR-184].
  check($('editor').value === '', `the editor starts empty, got "${$('editor').value}"`);
  check(!$('nowords').checked && !$('editor').disabled, 'unmarked to begin with');

  // The reference box and its drop-down [SPEC-LYR-186].
  const options = [...$('source').options].map(o => o.textContent);
  check(options.length === 3, `two sources and None, got ${JSON.stringify(options)}`);
  check(/Same audio, the album cut/.test(options[0]) && /bose/.test(options[0]),
        `the first names the other cut and where it was saved, got "${options[0]}"`);
  check(/Same recording/.test(options[1]) && /imported from MuLibPlay/.test(options[1]),
        `the second names the recording and its import, got "${options[1]}"`);
  check(/^None/.test(options[2]), `None is offered though sources exist, got "${options[2]}"`);
  check(!$('reference').hidden && $('reference').textContent === VIEW.sources[0].text,
        'the page opens on the first source');
  check($('reference').tagName === 'PRE', 'the reference is text to select, not a field to edit');
  $('source').value = '1';
  $('source').dispatchEvent(new window.Event('change'));
  check($('reference').textContent === VIEW.sources[1].text, 'choosing a source shows it');
  $('source').value = '';
  $('source').dispatchEvent(new window.Event('change'));
  check($('reference').hidden && $('copyall').hidden, 'None hides the reference and its Copy button');
  check(!$('refrow').hidden, 'and leaves the drop-down, to choose again');

  // Copy all, then Save: one passage, a JSON body [SPEC-LYR-174].
  $('source').value = '1';
  $('source').dispatchEvent(new window.Event('change'));
  $('copyall').click();
  check($('editor').value === VIEW.sources[1].text && p.asked() === 0,
        'Copy all fills an empty editor without asking');
  $('copyall').click();
  check(p.asked() === 1, 'and asks before replacing what is there');
  $('editor').value = 'typed here';
  $('save').click();
  await settle();
  check(posted.length === 1 && posted[0].url === `/lyrics/${U(22)}` && posted[0].type === 'application/json'
        && posted[0].body.text === 'typed here' && posted[0].body.no_words === false,
        `Save posts this passage's words as JSON, got ${JSON.stringify(posted)}`);
  check($('status').textContent === 'Saved.', `Save says so, got "${$('status').textContent}"`);

  // The mark: ticked, the editor greys and keeps its text [SPEC-LYR-188].
  $('nowords').checked = true;
  $('nowords').dispatchEvent(new window.Event('change'));
  check($('editor').disabled && $('editor').value === 'typed here', 'the mark greys the editor and keeps the text');
  p.setAnswer({ own: { text: 'typed here', no_words: true, updated_at: 'now', origin: 'here' } });
  $('save').click();
  await settle();
  check(posted[1] && posted[1].body.no_words === true, 'the mark is saved');
  check(/no lyrics/.test($('status').textContent), `and said, got "${$('status').textContent}"`);

  // Saving empty clears, and the page says the lower tiers show again.
  $('nowords').checked = false;
  $('nowords').dispatchEvent(new window.Event('change'));
  $('editor').value = '';
  p.setAnswer({ own: null });
  $('save').click();
  await settle();
  check(posted[2] && posted[2].body.text === '' && /Cleared/.test($('status').textContent),
        `an empty save clears, got "${$('status').textContent}"`);

  // The search, already made [SPEC-LYR-192].
  const want = encodeURIComponent('lyrics King of Pain The Police');
  check($('search').getAttribute('src') === `https://www.google.com/search?igu=1&q=${want}`,
        `the frame searches for the title and artist, got "${$('search').getAttribute('src')}"`);
  check($('search').getAttribute('referrerpolicy') === 'no-referrer', 'the search is not told the player’s address');
  check($('searchlink').getAttribute('href') === `https://www.google.com/search?q=${want}`
        && $('searchlink').getAttribute('target') === '_blank',
        'the same search is offered in a new window');
  check($('about').getAttribute('href') === `/passage/${U(22)}`, 'the passage page is one link away');

  // Another passage starts playing: said, linked, and not followed
  // [SPEC-LYR-190].
  const sock = p.sock();
  check(!!sock, 'the editor opens the socket');
  if (sock) {
    sock.onmessage({ data: JSON.stringify({ ...RICH, passage_uid: U(22) }) });
    check($('now').hidden, 'nothing is said while this passage is the one playing');
    sock.onmessage({ data: JSON.stringify(RICH) });
    check(!$('now').hidden && $('nowlink').getAttribute('href') === `/lyrics/${RICH.passage_uid}/edit`,
          'another passage playing is named, with a link to its own page');
    check($('heading').textContent.startsWith('King of Pain'), 'and the page stays where it was');
  }

  // A passage with its own words and no other source; and one that is not here.
  const q = await open(`http://localhost/lyrics/${U(23)}/edit`,
    { ...VIEW, passage_uid: U(23), own: { text: 'its own', no_words: false, updated_at: 'x', origin: null }, sources: [] });
  if (!(q.$('editor').value === 'its own' && q.$('refrow').hidden && q.$('reference').hidden)) {
    errors.push('own words fill the editor, and with no source there is no reference or drop-down');
  }
  errors.push(...q.errors.map(e => '(23) ' + e));
  const r = await open(`http://localhost/lyrics/${U(999)}/edit`, null);
  if (!(/not found/i.test(r.$('status').textContent) && r.$('save').disabled)) {
    errors.push(`an unknown passage must say so and offer no Save, got "${r.$('status').textContent}"`);
  }
  errors.push(...r.errors.map(e => '(999) ' + e));

  console.log(`${'lyrics page'.padEnd(11)} ${errors.length ? 'FAIL' : 'OK  '}  ` +
              `editor, reference and drop-down, copy, save, mark and clear, the search, posted=${posted.length}`);
  for (const e of errors) console.log('    ! ' + e);
  if (errors.length) failures++;
}

// The Programme page's Pause box [SPEC-PAU-010]: ticking it on a slot with no
// name names it "Pause", and a second "Pause HH:MM" [SPEC-PAU-050]; a name a
// person gave stands; the flag is sent with the slot, and an unticked slot
// sends false.
async function runProgrammePause() {
  const html = fs.readFileSync(path.join(ROOT, 'programme.html'), 'utf8');
  const dom = new JSDOM(html, { runScripts: 'dangerously', url: 'http://localhost/programme' });
  const { window } = dom;
  const errors = [];
  window.console.error = (...a) => errors.push(a.join(' '));
  const check = (cond, msg) => { if (!cond) errors.push(msg); };
  const create = window.document.createElement.bind(window.document);
  const CURRENT = { name: 'Day', source: 'node', hub_version: null, fingerprint: 'f', slots: [
    { id: 1, name: 'Evening', start: '18:00', until: '18:00', pause: false,
      seeds: [{ mbid: 'm1', title: 'Dusk', has_flavor: true }] }] };
  let sent = null;
  window.fetch = (url, opts) => {
    if (url === '/skins') return Promise.resolve({ ok: true, json: () => Promise.resolve([]) });
    if (url === '/programme/current' && opts && opts.method === 'POST') {
      sent = JSON.parse(opts.body);
      return Promise.resolve({ ok: true, json: () => Promise.resolve(CURRENT) });
    }
    if (url === '/programme/current') return Promise.resolve({ ok: true, json: () => Promise.resolve(CURRENT) });
    if (url === '/programme/pending') {
      return Promise.resolve({ ok: true, json: () => Promise.resolve({ pending: null, current: CURRENT }) });
    }
    return Promise.reject(new Error('unexpected fetch ' + url));
  };
  const runScript = src => { const el = create('script'); el.textContent = src; window.document.body.appendChild(el); };
  runScript(fs.readFileSync(path.join(ROOT, 'core.js'), 'utf8'));
  runScript(fs.readFileSync(path.join(ROOT, 'programme.js'), 'utf8'));
  const settle = () => new Promise(r => setTimeout(r, 30));
  await settle(); await settle();
  const $ = id => window.document.getElementById(id);
  const cards = () => [...window.document.querySelectorAll('#slots .card')];
  const boxOf = card => card.querySelector('.slot-pause input');
  const nameOf = card => card.querySelector('.slot-name').value;
  const setStart = (card, t) => {
    const i = card.querySelector('.slot-start'); i.value = t; i.dispatchEvent(new window.Event('change'));
  };
  const tick = card => { const b = boxOf(card); b.checked = true; b.dispatchEvent(new window.Event('change')); };

  check(cards().length === 1 && boxOf(cards()[0]) && !boxOf(cards()[0]).checked,
        'each slot has a Pause box, unticked for a music slot');
  $('addslot').click();
  setStart(cards()[1], '23:00');
  tick(cards()[1]);
  check(nameOf(cards()[1]) === 'Pause', `an unnamed slot ticked is named Pause, got "${nameOf(cards()[1])}"`);
  check(/paused/.test(cards()[1].querySelector('.range').textContent), 'its range says it pauses');
  check(/slot before it/.test(cards()[1].querySelector('ol.seeds').textContent),
        'and, with no seeds, says whose seeds a Play would use');
  $('addslot').click();
  setStart(cards()[2], '01:00');
  tick(cards()[2]);
  check(nameOf(cards()[2]) === 'Pause 01:00', `a second is named for its start, got "${nameOf(cards()[2])}"`);
  $('addslot').click();
  const named = cards()[3];
  named.querySelector('.slot-name').value = 'Nap';
  named.querySelector('.slot-name').dispatchEvent(new window.Event('input'));
  setStart(cards()[3], '14:00');
  tick(cards()[3]);
  check(nameOf(cards()[3]) === 'Nap', 'a name a person gave stands');
  $('save').click();
  await settle();
  check(sent && sent.slots.length === 4, `the save sends every slot, got ${JSON.stringify(sent)}`);
  if (sent) {
    const by = Object.fromEntries(sent.slots.map(s => [s.name, s.pause]));
    check(by.Evening === false && by.Pause === true && by['Pause 01:00'] === true && by.Nap === true,
          `the flag goes with each slot, got ${JSON.stringify(by)}`);
  }
  console.log(`programme  ${errors.length ? 'FAIL' : 'OK  '}  Pause box: names "Pause", "Pause HH:MM", keeps a given name; sent with each slot`);
  for (const e of errors) console.log('    ! ' + e);
  if (errors.length) failures++;
}

(async () => {
  for (const s of skins) await run(s);
  for (const s of skins) await runLyricsLink(s);
  await runLyricsEditor();
  for (const s of skins) await runEarlySnapshot(s);
  for (const s of skins) await runPreference(s);
  for (const s of skins) await runProfanity(s);
  for (const s of skins) await runChristmas(s);
  await runAudioControls();
  await runBrowse();
  await runReview();
  await runReviewHandoff();
  runFadeFixture();
  runBoundaryFixture();
  runSnapshotFixture();
  await runEdit();
  await runEditDetect();
  await runEditNavigate();
  await runConsoleFlagsPending();
  await runPassage();
  await runProgrammePause();
  console.log(failures ? `\n${failures} skin(s) failed` : '\nall skins rendered without error');
  process.exit(failures ? 1 : 0);
})();
