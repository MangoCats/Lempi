// The reference skin. Whatever a new skin needs from `core.js`, this one uses
// first -- so if something is missing from the contract, it shows up here.
(() => {
  const $ = id => document.getElementById(id);
  // Write only what changed `[LOG-SPK-900]`. A snapshot arrives every 500 ms
  // and nearly all of it repeats the last one, but assigning a value an
  // element already holds still replaces its text node or re-sets its
  // attribute, and the browser lays the page out again for each. Measured
  // 2026-09-26 by the churn check in build/verify-skins.js: 102 mutations per
  // snapshot where only the clock had moved -- on a phone, ~130% of a core.
  const setText = (el, v) => {
    const t = v == null ? '' : String(v);
    if (el.textContent !== t) el.textContent = t;
  };
  const setHidden = (el, v) => { if (el.hidden !== Boolean(v)) el.hidden = Boolean(v); };
  const setProp = (el, k, v) => { if (String(el[k]) !== String(v)) el[k] = v; };
  // A panel rebuilt only when what it shows has changed: `changed` answers
  // whether these inputs differ from the ones it was last drawn from.
  const drawn = new Map();
  const changed = (key, ...deps) => {
    const sig = JSON.stringify(deps);
    if (drawn.get(key) === sig) return false;
    drawn.set(key, sig);
    return true;
  };
  const { clock, overlap } = Lempi.fmt;

  // Volume, programme and the queue are the same behaviour in every skin, so
  // they come from core; this skin says only where they live and how a row
  // should read `[REQ-VIS-160]`.
  const showVolume = Lempi.bindVolume($('volume'), $('volnum'));
  const showSlot = Lempi.bindSlot($('prog'));
  // Which track the explanation panel is describing `[REQ-VIS-100]`.
  //
  // `null` means "whatever is playing", and it follows the track changes --
  // which is the behaviour this skin had before any of this, so doing nothing
  // still works the way it used to. Picking a queued row pins the panel to
  // that passage until something else is picked or it starts playing.
  let picked = null;
  let pickedWhy = null;          // fetched once; an explanation never changes

  const showQueue = Lempi.bindQueue(
    $('queue'), q => (q.artist ? `${q.title} — ${q.artist}` : q.title), 'li',
    'nothing queued',
    {
      // One control set beside the picked row instead of a set on every row.
      controls: false,
      selected: () => picked,
      onPick: (qid, item) => { pick(qid, item.passage_uid); },
      // Title/artist become their own clickable spans, reaching the
      // preference panel `[REQ-VIS-285]` -- they stop the click from also
      // firing `onPick` above, so the two features never compete.
      linkable: true,
    });

  // `qid` identifies the QUEUE ENTRY; `passageId` the recording it plays. The
  // selection follows the entry -- two copies of one passage are separately
  // pickable -- while the explanation is fetched for the passage, because an
  // explanation is about the recording and is the same for both copies.
  function pick(qid, passageId) {
    picked = qid;
    pickedWhy = null;
    if (qid != null && passageId != null) {
      // 404 is a real answer -- a resumed passage, or one queued before the
      // log began -- and renderWhy already says so for null.
      fetch(`/why/${passageId}`)
        .then(r => (r.ok ? r.json() : null))
        .then(w => { if (picked === qid) { pickedWhy = w; draw(); } })
        .catch(() => { if (picked === qid) draw(); });
    }
    draw();
  }
  $('nowrow').onclick = () => pick(null, null);
  // A link inside the row: following it must not also pick the row.
  $('lyricslink').onclick = e => e.stopPropagation();

  // The settings screen `[REQ-VIS-160]`. The skip shape and the programme are
  // set once and then left alone, so they no longer sit in the reading path
  // between the transport and the queue.
  //
  // A panel swap rather than a second page: the settings are driven by the
  // same snapshot as everything else, and a separate page would need its own
  // socket to show the programme currently in force. Both panels stay in the
  // DOM, so the bindings below attach once and keep working either way.
  //
  // History joins them as a third panel `[REQ-VIS-250]` rather than a fourth
  // shape: exactly one of the three is ever open, so opening one closes
  // whichever of the other two was showing instead of layering a screen on
  // top of it.
  const gear = $('gear'), histBtn = $('histbtn');
  function showPanel(which) {
    const settings = which === 'settings', history = which === 'history';
    setHidden($('panel-main'), settings || history);
    setHidden($('panel-settings'), !settings);
    setHidden($('panel-history'), !history);
    gear.setAttribute('aria-expanded', String(settings));
    histBtn.setAttribute('aria-expanded', String(history));
  }
  gear.onclick = () => showPanel(gear.getAttribute('aria-expanded') === 'true' ? 'main' : 'settings');
  histBtn.onclick = () => {
    const opening = histBtn.getAttribute('aria-expanded') !== 'true';
    showPanel(opening ? 'history' : 'main');
    // Freshest first every time it is opened: "history" that opened on
    // whatever page you last left is not what "recently played" promises.
    if (opening) { histPage = 1; loadHistory(); }
  };

  // Seconds here, milliseconds on the wire: seconds are what the listener is
  // choosing, milliseconds are what the mixer counts in.
  const skipFade = $('skipfade'), skipLead = $('skiplead');
  skipFade.onchange = () => Lempi.skipFade(skipFade.value * 1000);
  skipLead.onchange = () => Lempi.skipLead(skipLead.value * 1000);
  // This node's place in a fleet [SPEC-DLY-120], [SPEC-ECHO-010].
  const echoTrim = $('echotrim'), echoFollow = $('echofollow');
  echoTrim.onchange = () => Lempi.echoTrim(echoTrim.value || 0);
  $('echotrimreset').onclick = () => Lempi.echoTrimReset();
  // On change, not on every keystroke: a half-typed hostname is not a node
  // anyone meant to follow, and sending one would make the panel flicker
  // through states nobody chose.
  echoFollow.onchange = () => Lempi.echoFollow(echoFollow.value);
  const echoJoin = $('echojoin');
  echoJoin.onchange = () => Lempi.echoJoinNow(echoJoin.value === '1');

  const resumeSave = $('resumesave');
  resumeSave.onchange = () => Lempi.resumeSave(resumeSave.value * 1000);
  // A skip suppresses; it does not count as played `[SPEC-PLAY-050]`.
  const skipSuppress = $('skipsuppress');
  skipSuppress.onchange = () => Lempi.skipSuppress(skipSuppress.value);
  const dequeueSuppress = $('dequeuesuppress');
  dequeueSuppress.onchange = () => Lempi.dequeueSuppress(dequeueSuppress.value);
  const queueDepth = $('queuedepth');
  queueDepth.onchange = () => Lempi.queueDepth(queueDepth.value);
  // The clock's offset from UTC [SPEC-DIR-183]: typed as +HH:MM / -HH:MM
  // (or a bare number of hours), held by hand until "Resync from OS".
  const utcOffset = $('utcoffset');
  const utcSource = $('utcsource');
  const fmtOffset = m => {
    const a = Math.abs(m);
    return `${m < 0 ? '-' : '+'}${String(Math.floor(a / 60)).padStart(2, '0')}:${String(a % 60).padStart(2, '0')}`;
  };
  const parseOffset = t => {
    const m = /^\s*([+\-\u2212])?\s*(\d{1,2})(?::?(\d{2}))?\s*$/.exec(t);
    if (!m || (m[3] && +m[3] > 59)) return null;
    const minutes = (+m[2]) * 60 + (+(m[3] || 0));
    return minutes > 18 * 60 ? null : (m[1] && m[1] !== '+' ? -minutes : minutes);
  };
  // A note of the page's own -- a refusal, or "asking" -- shows for a few
  // seconds, then the snapshot's own reading of the offset returns.
  let utcNoteUntil = 0;
  const utcNote = t => { utcSource.textContent = t; utcNoteUntil = Date.now() + 4000; };
  utcOffset.onchange = () => {
    const m = parseOffset(utcOffset.value);
    if (m == null) { utcNote('write it as +HH:MM or -HH:MM'); return; }
    utcNote('setting…');
    Lempi.utcOffset(m);
  };
  $('utcresync').onclick = () => { utcNote('asking the OS…'); Lempi.utcOffset('os'); };
  const sampleInterval = $('sampleinterval');
  sampleInterval.onchange = () => Lempi.sampleInterval(sampleInterval.value * 1000);
  // Which backend is sounding `[SPEC-BK-030]`. Hidden entirely when no guest is
  // attached: a control that can only be refused is worse than no control.
  const cueSheets = $('cuesheets');
  cueSheets.onchange = () => Lempi.cueSheets(cueSheets.checked);

  const coversBox = $('covers');
  coversBox.onchange = () => Lempi.covers(coversBox.checked);

  const lyricsBox = $('lyricscache');
  lyricsBox.onchange = () => Lempi.lyricsCache(lyricsBox.checked);

  const sidecarBox = $('lyricssidecar');
  sidecarBox.onchange = () => Lempi.lyricsSidecar(sidecarBox.checked);

  $('underreset').onclick = () => Lempi.restartUnderruns();

  // Where the sound is coming from, in the file's own terms [REQ-VIS-235].
  // Hidden entirely when nothing is playing, rather than showing empty rows.
  function showSource(s) {
    const box = $('source');
    if (!s.file_path) { setHidden(box, true); return; }
    setHidden(box, false);
    setText($('srcpath'), s.file_path);
    const t = ms => Lempi.fmt.clock(ms);
    // The file's length is unknown where it was never probed, which is not
    // the same as a file of no length.
    const whole = s.file_ms ? t(s.file_ms) : 'unknown length';
    $('srcspan').textContent =
      `${t(s.file_start_ms)} – ${t(s.file_end_ms)} of ${whole}`;
  }

  const backendSel = $('backend');
  backendSel.onchange = () => Lempi.switchBackend(backendSel.value);

  // Copy the build to the clipboard `[REQ-VIS-200]`. The point of showing it is
  // that someone can quote it somewhere else, and retyping a twelve-character
  // hash is how the wrong one gets quoted. Confirms in place, because a copy
  // that says nothing is indistinguishable from a button that does nothing.
  const buildCopy = $('buildcopy');
  buildCopy.onclick = async () => {
    const text = $('buildtext').textContent;
    const said = t => { buildCopy.textContent = t;
                        setTimeout(() => { buildCopy.textContent = '⧉'; }, 1200); };
    // The async Clipboard API is restricted to secure contexts (https, or
    // localhost) -- this page reached over plain http on the appliance's
    // own LAN or AP address is neither, so this throws *every* time there,
    // not just when a user denies it. Confirmed live: on Windows/Chrome
    // against a plain http:// address, this always falls through below.
    try {
      await navigator.clipboard.writeText(text);
      said('✓');
      return;
    } catch { /* fall through */ }
    // `execCommand('copy')` is not gated by secure-context the way the
    // async API is above -- confirmed live to actually place text on the
    // clipboard over plain http on Windows/Chrome, which is exactly the
    // case the try above always hits there. A detached, off-screen textarea
    // avoids disturbing anything the user already had selected on the page.
    const ta = document.createElement('textarea');
    ta.value = text;
    ta.style.position = 'fixed';
    ta.style.left = '-9999px';
    document.body.appendChild(ta);
    ta.select();
    let copied = false;
    try { copied = document.execCommand('copy'); } catch { /* unsupported */ }
    document.body.removeChild(ta);
    if (copied) { said('✓'); return; }
    // Both copy paths failed outright -- select the visible text in place
    // so a manual copy is one keystroke (Ctrl/Cmd-C) rather than a careful
    // drag across a small monospace hash.
    const r = document.createRange();
    r.selectNodeContents($('buildtext'));
    const sel = window.getSelection();
    sel.removeAllRanges(); sel.addRange(r);
    said('✗');
  };

  // Each term is shown separately, never just the product: a single number
  // cannot be argued with, and arguing with it is the point [SPEC-DIR-190].
  // Terms sitting at 1.0 did nothing, and are dimmed rather than hidden --
  // "this did not apply" is itself part of the answer.
  const TERMS = [
    ['Artist recovery',     w => w.artist_weight],
    ['Recording restraint', w => w.recording_restraint],
    ['Recording recovery',  w => w.recording_ramp],
    ['Related damping',     w => w.related_damping],
    ['Length bonus',        w => w.length_bonus],
    ['Occasion',            w => w.occasion],
  ];


  // The <option> list is rebuilt only when it actually changes; replacing it on
  // every push would close the dropdown in the user's hand.
  let progSig = '';

  // Limits come from the engine, which is what actually enforces them.
  // Fields being edited are left alone, as the volume slider is while held.
  // **Fed the whole snapshot, not `s.skip`.** These three live at the top
  // level while the skip shape is a nested object, and reading them off the
  // nested one silently yielded `undefined` -- which hid the control rather
  // than erroring, so the page looked finished and offered nothing.
  // What drew this page `[REQ-VIS-200]`. Shown always, guest or no guest: the
  // question "which build am I looking at" is asked most often when something
  // expected is missing, which is exactly when the answer is hardest to get by
  // any other means.
  // What this host offers beyond playing `[GDE-HST-360]`, measured by the
  // server at start. A control the host cannot honour is hidden rather than
  // drawn to fail -- bose and lp3-wifi have no lempi-btctl, and their Wi-Fi,
  // speaker, LED and radio rows had never worked. Hidden only on an explicit
  // `false`: a snapshot without the field says nothing, and nothing is not
  // "absent".
  let caps = {};
  // One capability may govern several rows: `follow` hides every setting that
  // only means something inside an echo fleet [REQ-AND-170].
  const CAP_SECTIONS = {
    restart: ['restart'], power_off: ['power'], wifi: ['wifi-row'],
    bluetooth: ['speakers', 'output-volume-row', 'bt-timeout-row', 'preferred-wait-row'], led: ['led-row'], radios: ['radios'],
    follow: ['echo-trim-row', 'follow-row', 'join-row'],
    writes_beside_audio: ['sidecar-row'],
    rips_cds: ['rips-row'],
  };
  function renderCapabilities(c) {
    caps = c || {};
    for (const [cap, ids] of Object.entries(CAP_SECTIONS))
      for (const id of ids) setHidden($(id), caps[cap] === false);
  }

  function renderBuild(s) {
    if (s.build) $('buildtext').textContent = s.build;
    if (s.branch) $('branchtext').textContent = s.branch;
    if (s.commit_date) {
      $('commitdatetext').textContent = s.commit_subject
        ? `${s.commit_date} — ${s.commit_subject}`
        : s.commit_date;
    }
    if (typeof s.dirty_files === 'number') {
      $('workingtreetext').textContent = s.dirty_files === 0
        ? 'clean'
        : `${s.dirty_files} file${s.dirty_files === 1 ? '' : 's'} uncommitted`;
    }
  }

  function renderCue(s) {
    if (document.activeElement !== cueSheets) cueSheets.checked = !!s.cue_sheets;
    setText($('cuestatus'), s.cue_status || '');
    if (document.activeElement !== coversBox) coversBox.checked = !!s.covers;
    setText($('coversstatus'), s.covers_status || '');
    if (document.activeElement !== lyricsBox) lyricsBox.checked = !!s.lyrics_cache;
    setText($('lyricsstatus'), s.lyrics_status || '');
    if (document.activeElement !== sidecarBox) sidecarBox.checked = !!s.lyrics_sidecar;
    setText($('sidecarstatus'), s.sidecar_status || '');
  }

  function renderBackend(s) {
    // The whole block, not the control alone: each setting now carries its
    // own label and explanation, and hiding only the `<span>` would leave a
    // heading and a paragraph describing a control that is not there.
    const block = backendSel.closest('.setting');
    if (block) setHidden(block, !s.guest_available);
    // Name the guest rather than its category: "MPD at 127.0.0.1:6600" says
    // whether the thing behind the option is the one being looked at.
    const guestOpt = backendSel.querySelector('option[value=mpd]');
    if (guestOpt && s.guest_name) guestOpt.textContent = `${s.guest_name} (spans only)`;
    if (s.backend && document.activeElement !== backendSel) backendSel.value = s.backend;
    setText($('switchstatus'), s.switch_status || '');
  }

  // This node's place in a fleet [SPEC-DLY-050], [SPEC-ECHO-020].
  //
  // The note under the delay box is the whole point of the control. Three
  // different zeroes mean three different things -- measured, restored, and
  // never configured -- and they are indistinguishable as numbers, so the
  // provenance is said in words beside the value [GOV-SRC-040].
  function renderEchoNode(n) {
    if (!n) return;
    // The engine's own limit, not a copy of it kept here [GDE-ARC-033].
    if (n.trim_limit_ms) {
      setProp(echoTrim, 'min', -n.trim_limit_ms);
      setProp(echoTrim, 'max', n.trim_limit_ms);
    }
    if (document.activeElement !== echoTrim) echoTrim.value = n.trim_ms;
    if (document.activeElement !== echoFollow) echoFollow.value = n.follow_host || '';
    if (document.activeElement !== echoJoin) echoJoin.value = n.join_now ? '1' : '0';
    // The node's own rate, not an assumed 44.1 kHz.
    const ms = f => (f * 1000 / (n.rate || 44100)).toFixed(1);
    let note;
    if (n.measured_frames == null) {
      // Not "0 ms": this device reports no usable delay at all, so the whole
      // offset is whatever a listener set by ear [GDE-ECHO-290].
      note = n.trim_ms
        ? `Nothing here measures this device's delay, so this ${n.trim_ms} ms is the whole of it — set by ear.`
        : "Nothing here measures this device's delay, and none has been set. This speaker is using no delay at all.";
    } else if (n.trim_ms === 0) {
      note = `Measured at ${ms(n.measured_frames)} ms, with nothing added.`;
    } else {
      note = `Measured at ${ms(n.measured_frames)} ms, ${n.trim_ms > 0 ? 'plus' : 'minus'} `
           + `${Math.abs(n.trim_ms)} ms set here — ${ms(n.offset_frames)} ms in all.`;
    }
    // A clamp is reported, never silently applied: a node cannot sound before
    // it submits [SPEC-DLY-030].
    if (n.clamped) note += ' That is further back than the speaker can go; using none.';
    setText($('echotrimnote'), note);

    const st = $('echofollownote');
    if (!n.follow_host) {
      st.textContent = 'Playing this node’s own programme. '
        + 'Type the name of another player to follow it.';
    } else {
      // "Following" is a setting, not a state. Saying which of the two is
      // true is the difference between a working fleet and a silent failure.
      setText(st, n.follow_status || `Set to follow ${n.follow_host}; not connected yet.`);
    }
  }

  function renderUtcOffset(o) {
    utcOffset.disabled = $('utcresync').disabled = !o;
    if (!o) { utcSource.textContent = 'not read yet'; return; }
    if (document.activeElement !== utcOffset) utcOffset.value = fmtOffset(o.minutes);
    if (Date.now() >= utcNoteUntil) utcSource.textContent = o.by_hand ? 'set by hand' : 'from the OS';
  }

  function renderSkip(k) {
    if (!k) return;
    if (document.activeElement !== skipFade) {
      setProp(skipFade, 'min', 0);
      setProp(skipFade, 'max', k.fade_max_ms / 1000);
      skipFade.value = (k.fade_ms / 1000).toFixed(1);
    }
    if (document.activeElement !== skipLead) {
      setProp(skipLead, 'min', k.lead_min_ms / 1000);
      setProp(skipLead, 'max', k.lead_max_ms / 1000);
      skipLead.value = (k.lead_ms / 1000).toFixed(1);
    }
    setText($('skipoverlap'), overlap(k));
    if (k.resume_save_ms != null && document.activeElement !== resumeSave) {
      setProp(resumeSave, 'min', k.resume_save_min_ms / 1000);
      setProp(resumeSave, 'max', k.resume_save_max_ms / 1000);
      resumeSave.value = (k.resume_save_ms / 1000).toFixed(1);
    }
    if (k.skip_suppress_h != null && document.activeElement !== skipSuppress) {
      setProp(skipSuppress, 'min', k.skip_suppress_min_h);
      setProp(skipSuppress, 'max', k.skip_suppress_max_h);
      skipSuppress.value = k.skip_suppress_h;
    }
    if (k.dequeue_suppress_h != null && document.activeElement !== dequeueSuppress) {
      setProp(dequeueSuppress, 'min', k.dequeue_suppress_min_h);
      setProp(dequeueSuppress, 'max', k.dequeue_suppress_max_h);
      dequeueSuppress.value = k.dequeue_suppress_h;
    }
    if (k.queue_depth != null && document.activeElement !== queueDepth) {
      setProp(queueDepth, 'min', k.queue_depth_min);
      setProp(queueDepth, 'max', k.queue_depth_max);
      queueDepth.value = k.queue_depth;
    }
    if (k.sample_interval_ms != null && document.activeElement !== sampleInterval) {
      setProp(sampleInterval, 'min', k.sample_interval_min_ms / 1000);
      setProp(sampleInterval, 'max', k.sample_interval_max_ms / 1000);
      sampleInterval.value = (k.sample_interval_ms / 1000).toFixed(1);
    }
  }

  function renderWhy(w) {
    // Rebuilt only when the explanation itself changes: it was ~80 of the
    // 102 mutations each snapshot cost `[LOG-SPK-900]`, redrawing the same
    // table twice a second.
    if (!changed('why', w)) return;
    const terms = $('terms'), losers = $('losers');
    if (!w) {
      $('why').textContent =
        'This passage was not chosen by the Program Director — it was resumed, ' +
        'or queued before the log began.';
      terms.hidden = losers.hidden = true;
      $('stages').textContent = '';
      return;
    }
    const slot = w.slot ?? w.program;
    const prog = slot ? `${slot}: ` : '';
    $('why').textContent =
      `${prog}weight ${w.decayed_weight.toFixed(3)} of ${w.pool_weight.toFixed(1)} across ` +
      `${w.pool_size.toLocaleString()} candidates — a ` +
      `${w.share_pct.toFixed(2)}% chance of being picked.` + Lempi.christmasNote(w);

    const body = terms.querySelector('tbody');
    body.textContent = '';
    for (const [label, get] of TERMS) {
      const v = get(w);
      const tr = body.insertRow();
      if (Math.abs(v - 1) < 1e-9) tr.className = 'inert';
      setText(tr.insertCell(), label);
      setText(tr.insertCell(), '×' + v.toFixed(4));
    }
    const tot = body.insertRow();
    tot.className = 'total';
    setText(tot.insertCell(), 'Frequency weight');
    setText(tot.insertCell(), w.weight.toFixed(4));

    // Stage B/C terms: how it FIT, kept visually apart from how OFTEN it may
    // play. The two stories stay separate all the way to the screen.
    const add = (label, text) => {
      const tr = body.insertRow();
      setText(tr.insertCell(), label);
      setText(tr.insertCell(), text);
    };
    if (w.shaping && !w.shaping.bypassed) {
      add('Pool shaping', `${w.shaping.eligible_in.toLocaleString()} eligible → ` +
                         `${w.shaping.gathered} gathered, ${w.shaping.seeds_used} seeds`);
      if (w.shaping.disliked_out) add('Disliked out', String(w.shaping.disliked_out));
    }
    if (w.seed_distances && w.seed_distances.length) {
      add('Distance to seeds', w.seed_distances.map(d => d.toFixed(2)).join(', '));
    }
    if (w.flow_distance != null) add('Follows previous by', w.flow_distance.toFixed(3));
    add('Flow rank', `#${w.rank + 1}`);
    const decayed = body.insertRow();
    decayed.className = 'total';
    setText(decayed.insertCell(), 'Roulette weight');
    setText(decayed.insertCell(), w.decayed_weight.toFixed(4));
    setHidden(terms, false);

    const ol = losers.querySelector('ol');
    ol.textContent = '';
    for (const r of w.runners_up ?? []) {
      const li = document.createElement('li');
      // Title and artist, clickable through to the preference panel the
      // same way a queue row already is [REQ-VIS-285] -- one function,
      // not a second rendering of the same link.
      Lempi.linkableTrack(li, r);
      const span = document.createElement('span');
      span.className = 'w';
      setText(span, `(${r.weight.toFixed(3)})`);
      li.appendChild(span);
      ol.appendChild(li);
    }
    setHidden(losers, ol.children.length === 0);
    setText($('stages'), w.stages ?? '');
  }

  // The byline is two independent claims that happen to share a line, so each
  // half carries its own provenance: a MusicBrainz artist beside an album that
  // is only a file tag is the common case here, and averaging the two into one
  // marker would describe neither.
  function showByline(s) {
    if (!changed('byline', s.artist, s.artist_source, s.artist_mbid, s.mbid, s.album, s.album_source)) return;
    const el = $('byline');
    el.textContent = '';
    // `link` is only set for the artist -- an album has no mbid to open a
    // preference panel on `[REQ-VIS-285]`.
    const part = (text, source, what, link) => {
      if (!text) return;
      if (el.firstChild) el.appendChild(document.createTextNode(' — '));
      const span = document.createElement('span');
      Lempi.named(span, text, source, what);
      if (link) {
        span.classList.add('pref-link');
        span.onclick = e => {
          e.stopPropagation();
          // Every artist the recording credits, one panel each [SPEC-DIR-113].
          Lempi.editPreference('artist', link, text, { recording: s.mbid });
        };
      }
      el.appendChild(span);
    };
    part(s.artist, s.artist_source, 'artist', s.artist_mbid);
    part(s.album, s.album_source, 'album', null);
  }

  // Each message is a complete snapshot, so rendering is a pure function of
  // the last one received. No accumulated client state means no drift.
  // The last snapshot, so picking a row can redraw immediately instead of
  // waiting up to half a second for the next push.
  let latest = null;
  const draw = () => { if (latest) render(latest); };

  // The bar reads the same snapshot the display does, so a click can only
  // ever act on the track actually shown [REQ-VIS-225].
  Lempi.seekable($('bar'), () => latest);

  // ---- Tempo, pitch, A-B loop `[SPEC-TPL-120]` and the EQ `[SPEC-EQ-090]` --
  const audioBar = $('audio-controls-bar');
  const audioToggle = $('audio-controls-toggle');
  const audioDrawer = $('audio-controls-drawer');
  // Beside the button, in the same row [SPEC-PTL-020].
  const showProfanity = Lempi.profanityControl($('profanity'), $('profanitynum'),
    { note: $('profanityfollow') });
  // The Christmas reserve's switch, in Settings, with a note while this node
  // follows another [SPEC-XMR-080].
  const showChristmas = Lempi.christmasControl($('christmas'), $('christmasnum'),
                                               { note: $('christmasnote') });
  // How likeness is measured, and the rank decay, in Settings, with a note
  // while this node follows another or a decay is out of range
  // [SPEC-FDR-012], [SPEC-DIR-208].
  const showDirector = Lempi.directorControl($('similarity'), $('rankdecay'),
                                             { note: $('directornote') });
  // Recompute similar-song values, disabled with the reason until enough
  // songs are rated by hand [SPEC-SSD-060].
  Lempi.similarControl($('similarrecompute'), $('similarnote'));
  const warpBadge = $('warp-badge');
  const tplSection = $('tpl-section');
  const abLoopSection = $('ab-loop-section');
  const eqSection = $('eq-section');
  const tempoSlider = $('tempo-slider');
  const tempoReadout = $('tempo-readout');
  const pitchSlider = $('pitch-slider');
  const pitchReadout = $('pitch-readout');
  const loopReadout = $('loop-readout');
  const loopSetA = $('loop-set-a');
  const loopSetB = $('loop-set-b');
  const loopClear = $('loop-clear');
  const loopRangeEl = $('loop-range');
  const loopMarkA = $('loop-mark-a');
  const loopMarkB = $('loop-mark-b');
  const eqEnabled = $('eq-enabled');
  const eqAuto = $('eq-auto');
  const eqPreamp = $('eq-preamp');
  const eqPreampReadout = $('eq-preamp-readout');
  const eqPreset = $('eq-preset');
  const eqFlatBtn = $('eq-flat-btn');
  const eqCanvas = $('eq-canvas');
  const eqBandsBox = $('eq-bands');
  const eqSaveNote = $('eq-save-note');

  // The spec's bounds `[SPEC-EQ-030]`, `[SPEC-EQ-040]`. The server clamps
  // as well; these keep the controls from offering what it would not keep.
  const EQ_GAIN_DB = 12;
  const EQ_Q_MIN = 0.1;
  const EQ_Q_MAX = 18;
  // The canvas shows a little more than a band can do, so the curve's peak
  // with the preamp is still on it.
  const EQ_VIEW_DB = 15;
  const EQ_DEFAULT_BANDS = [
    { kind: 'low_shelf', freq_hz: 60, gain_db: 0, q: 0.707, enabled: true },
    { kind: 'peaking', freq_hz: 250, gain_db: 0, q: 0.707, enabled: true },
    { kind: 'peaking', freq_hz: 1000, gain_db: 0, q: 0.707, enabled: true },
    { kind: 'peaking', freq_hz: 4000, gain_db: 0, q: 0.707, enabled: true },
    { kind: 'high_shelf', freq_hz: 12000, gain_db: 0, q: 0.707, enabled: true },
  ];
  const freshBands = () => EQ_DEFAULT_BANDS.map(b => ({ ...b }));
  const clampNum = (v, lo, hi, fallback) => {
    const n = Number(v);
    return Number.isFinite(n) ? Math.min(hi, Math.max(lo, n)) : fallback;
  };

  let audioDrawerOpen = false;
  let holdingTempo = false;
  let holdingPitch = false;
  let holdingPreamp = false;
  let draggingBand = -1;
  let eqCurveDb = null;
  let currentEq = { enabled: false, preamp_db: 0, auto_preamp: true, bands: freshBands() };


  const fmtTempo = m => `${(Number(m) / 1000).toFixed(2)}×`;
  const fmtPitch = c => {
    const st = Number(c) / 100;
    return `${st > 0 ? '+' : st < 0 ? '−' : ''}${Math.abs(st).toFixed(1)} st`;
  };
  const fmtSignedDb = d => {
    const v = Number(d);
    return `${v > 0.04 ? '+' : v < -0.04 ? '−' : ''}${Math.abs(v).toFixed(1)} dB`;
  };

  function buildEqBandsDom() {
    if (!eqBandsBox || eqBandsBox.children.length) return;
    for (let i = 0; i < 5; i++) {
      const row = document.createElement('div');
      row.className = 'eq-band-row';
      row.dataset.band = String(i);
      row.innerHTML = `
        <span>B${i + 1}</span>
        <select class="eq-kind" aria-label="Band ${i + 1} filter kind">
          <option value="low_shelf">Low shelf</option>
          <option value="peaking">Peaking</option>
          <option value="high_shelf">High shelf</option>
        </select>
        <input type="number" class="eq-freq" min="20" max="20000" step="1" aria-label="Band ${i + 1} frequency Hz">
        <input type="range" class="eq-gain" min="${-EQ_GAIN_DB}" max="${EQ_GAIN_DB}" step="0.1" aria-label="Band ${i + 1} gain dB">
        <input type="number" class="eq-q" min="${EQ_Q_MIN}" max="${EQ_Q_MAX}" step="0.05" aria-label="Band ${i + 1} Q">`;
      const kindSel = row.querySelector('.eq-kind');
      const freqIn = row.querySelector('.eq-freq');
      const gainIn = row.querySelector('.eq-gain');
      const qIn = row.querySelector('.eq-q');
      const edited = () => { eqPreset.value = 'custom'; pushEq(); };
      kindSel.onchange = () => {
        currentEq.bands[i].kind = kindSel.value;
        edited();
      };
      freqIn.onchange = () => {
        currentEq.bands[i].freq_hz = clampNum(freqIn.value, 20, 20000, 1000);
        edited();
      };
      // Sent while it moves: the point of an EQ in the callback is hearing
      // the change as it is made `[SPEC-EQ-010]`. `pushEq` keeps it to one
      // request in flight.
      gainIn.oninput = () => {
        currentEq.bands[i].gain_db = clampNum(gainIn.value, -EQ_GAIN_DB, EQ_GAIN_DB, 0);
        drawEqCanvas();
        edited();
      };
      qIn.onchange = () => {
        currentEq.bands[i].q = clampNum(qIn.value, EQ_Q_MIN, EQ_Q_MAX, 0.707);
        edited();
      };
      eqBandsBox.appendChild(row);
    }
  }
  buildEqBandsDom();

  function syncEqDom() {
    if (!eqBandsBox) return;
    if (document.activeElement !== eqEnabled) eqEnabled.checked = Boolean(currentEq.enabled);
    if (eqAuto && document.activeElement !== eqAuto) eqAuto.checked = currentEq.auto_preamp !== false;
    if (!holdingPreamp && document.activeElement !== eqPreamp) {
      eqPreamp.value = String(currentEq.preamp_db ?? 0);
      setText(eqPreampReadout, fmtSignedDb(currentEq.preamp_db ?? 0));
    }
    const rows = eqBandsBox.querySelectorAll('.eq-band-row');
    for (let i = 0; i < rows.length && i < currentEq.bands.length; i++) {
      const b = currentEq.bands[i];
      const r = rows[i];
      const kindSel = r.querySelector('.eq-kind');
      const freqIn = r.querySelector('.eq-freq');
      const gainIn = r.querySelector('.eq-gain');
      const qIn = r.querySelector('.eq-q');
      if (document.activeElement !== kindSel) kindSel.value = b.kind;
      if (document.activeElement !== freqIn) freqIn.value = String(Math.round(b.freq_hz));
      if (document.activeElement !== gainIn) gainIn.value = String(b.gain_db);
      if (document.activeElement !== qIn) qIn.value = String(Number(b.q).toFixed(2));
    }
    drawEqCanvas();
  }

  // Log frequency across, gain up; shared by drawing and hit-testing so a
  // node is grabbed where it is drawn.
  const fToX = (f, w) => (Math.log10(Math.min(20000, Math.max(20, f)) / 20) / 3) * w;
  const gToY = (g, h) => (0.5 - Math.min(EQ_VIEW_DB, Math.max(-EQ_VIEW_DB, g)) / (2 * EQ_VIEW_DB)) * h;

  function drawEqCanvas() {
    if (!eqCanvas || typeof eqCanvas.getContext !== 'function') return;
    const ctx = eqCanvas.getContext('2d');
    if (!ctx) return;
    const w = eqCanvas.width, h = eqCanvas.height;
    ctx.clearRect(0, 0, w, h);

    ctx.strokeStyle = 'rgba(128,128,136,0.28)';
    ctx.lineWidth = 1;
    for (const f of [50, 100, 250, 500, 1000, 2000, 5000, 10000]) {
      const x = fToX(f, w);
      ctx.beginPath(); ctx.moveTo(x, 0); ctx.lineTo(x, h); ctx.stroke();
    }
    for (const g of [-12, -6, 0, 6, 12]) {
      const y = gToY(g, h);
      ctx.beginPath(); ctx.moveTo(0, y); ctx.lineTo(w, y); ctx.stroke();
    }

    ctx.strokeStyle = currentEq.enabled ? '#4c9a5a' : 'rgba(128,128,136,0.6)';
    ctx.lineWidth = 2;
    ctx.beginPath();
    if (Array.isArray(eqCurveDb) && eqCurveDb.length > 1) {
      for (let i = 0; i < eqCurveDb.length; i++) {
        const x = (i / (eqCurveDb.length - 1)) * w;
        const y = gToY(eqCurveDb[i], h);
        if (i === 0) ctx.moveTo(x, y); else ctx.lineTo(x, y);
      }
    } else {
      const y = gToY(currentEq.enabled ? (currentEq.preamp_db || 0) : 0, h);
      ctx.moveTo(0, y); ctx.lineTo(w, y);
    }
    ctx.stroke();

    for (let i = 0; i < currentEq.bands.length; i++) {
      const b = currentEq.bands[i];
      ctx.fillStyle = currentEq.enabled ? '#4c9a5a' : '#888';
      ctx.beginPath();
      ctx.arc(fToX(b.freq_hz, w), gToY(b.gain_db, h), i === draggingBand ? 7 : 5, 0, Math.PI * 2);
      ctx.fill();
    }
  }

  // Sent as it changes, never more than one request in flight: a drag makes
  // events far faster than a round trip, and only the latest one matters.
  let eqSending = false;
  let eqQueued = false;
  // Applied whether or not it could be kept; said when it was not
  // `[SPEC-EQ-080]`, since it would otherwise vanish at the next restart.
  const showEqSaved = res => {
    const why = res && res.saved === false ? (res.save_error || 'not saved') : '';
    setText(eqSaveNote, why ? `Applied, but not saved: ${why}` : '');
    setHidden(eqSaveNote, !why);
  };

  function pushEq() {
    if (eqSending) { eqQueued = true; return; }
    eqSending = true;
    Lempi.setEq(currentEq).then(res => {
      showEqSaved(res);
      if (res && Array.isArray(res.curve_db)) {
        eqCurveDb = res.curve_db;
        drawEqCanvas();
      }
    }).catch(() => {}).finally(() => {
      eqSending = false;
      if (eqQueued) { eqQueued = false; pushEq(); }
    });
  }
  function fetchEqCurve() {
    Lempi.getEq().then(res => {
      if (res && Array.isArray(res.curve_db)) {
        eqCurveDb = res.curve_db;
        drawEqCanvas();
      }
    }).catch(() => {});
  }

  if (audioToggle) {
    audioToggle.onclick = () => {
      audioDrawerOpen = !audioDrawerOpen;
      audioToggle.setAttribute('aria-expanded', String(audioDrawerOpen));
      setHidden(audioDrawer, !audioDrawerOpen);
      if (audioDrawerOpen && latest && latest.can_eq) fetchEqCurve();
    };
  }

  if (tempoSlider) {
    tempoSlider.oninput = () => {
      holdingTempo = true;
      setText(tempoReadout, fmtTempo(tempoSlider.value));
    };
    // On release only: each change is a cut of the ring `[SPEC-TPL-060]`,
    // and a cut per pixel of drag would be heard as stutter.
    tempoSlider.onchange = () => {
      holdingTempo = false;
      Lempi.setTempo(Number(tempoSlider.value));
    };
  }
  $('tempo-reset').onclick = () => {
    tempoSlider.value = '1000';
    setText(tempoReadout, fmtTempo(1000));
    Lempi.setTempo(1000);
  };
  for (const btn of document.querySelectorAll('[data-tempo]')) {
    btn.onclick = () => {
      const m = Number(btn.dataset.tempo);
      tempoSlider.value = String(m);
      setText(tempoReadout, fmtTempo(m));
      Lempi.setTempo(m);
    };
  }

  if (pitchSlider) {
    pitchSlider.oninput = () => {
      holdingPitch = true;
      setText(pitchReadout, fmtPitch(pitchSlider.value));
    };
    pitchSlider.onchange = () => {
      holdingPitch = false;
      Lempi.setPitch(Number(pitchSlider.value));
    };
  }
  const stepPitch = delta => {
    const next = Math.min(1200, Math.max(-1200, (Number(pitchSlider.value) || 0) + delta));
    pitchSlider.value = String(next);
    setText(pitchReadout, fmtPitch(next));
    Lempi.setPitch(next);
  };
  $('pitch-down').onclick = () => stepPitch(-100);
  $('pitch-up').onclick = () => stepPitch(100);
  $('pitch-reset').onclick = () => {
    pitchSlider.value = '0';
    setText(pitchReadout, fmtPitch(0));
    Lempi.setPitch(0);
  };

  // Both mark where the listener is now. The engine owns the rules -- `B`
  // without `A` loops from the start, a span under 200 ms is refused
  // `[SPEC-TPL-020]` -- so a refused `B` simply leaves the readout as it was.
  if (loopSetA) {
    loopSetA.onclick = () => { if (latest) Lempi.setLoopA(latest.position_ms || 0); };
  }
  if (loopSetB) {
    loopSetB.onclick = () => { if (latest) Lempi.setLoopB(latest.position_ms || 0); };
  }
  if (loopClear) {
    loopClear.onclick = () => Lempi.clearLoop();
  }

  if (eqEnabled) {
    eqEnabled.onchange = () => {
      currentEq.enabled = eqEnabled.checked;
      pushEq();
    };
  }
  if (eqAuto) {
    eqAuto.onchange = () => {
      currentEq.auto_preamp = eqAuto.checked;
      pushEq();
    };
  }
  if (eqPreamp) {
    eqPreamp.oninput = () => {
      holdingPreamp = true;
      currentEq.preamp_db = clampNum(eqPreamp.value, -EQ_GAIN_DB, EQ_GAIN_DB, 0);
      setText(eqPreampReadout, fmtSignedDb(currentEq.preamp_db));
      pushEq();
    };
    eqPreamp.onchange = () => {
      holdingPreamp = false;
      currentEq.preamp_db = clampNum(eqPreamp.value, -EQ_GAIN_DB, EQ_GAIN_DB, 0);
      pushEq();
    };
  }
  // The curves are the server's `[SPEC-EQ-085]`, defined once for this skin
  // and the framebuffer UI alike; a preset resets frequency, Q and kind as
  // well as gain. What comes back is the configuration now in force.
  const applyEqPreset = name => {
    if (!name || name === 'custom') return;
    Lempi.setEqPreset(name).then(res => {
      showEqSaved(res);
      if (!res || !res.eq) return;
      currentEq = res.eq;
      if (Array.isArray(res.curve_db)) eqCurveDb = res.curve_db;
      syncEqDom();
    }).catch(() => {});
  };
  if (eqPreset) {
    eqPreset.onchange = () => applyEqPreset(eqPreset.value);
  }
  if (eqFlatBtn) {
    eqFlatBtn.onclick = () => {
      eqPreset.value = 'flat';
      applyEqPreset('flat');
    };
  }
  if (eqCanvas) {
    const posFromEvent = e => {
      const rect = eqCanvas.getBoundingClientRect();
      const w = rect.width || eqCanvas.width || 520;
      const h = rect.height || eqCanvas.height || 150;
      const x = Math.min(w, Math.max(0, e.clientX - rect.left));
      const y = Math.min(h, Math.max(0, e.clientY - rect.top));
      const freq = Math.round(20 * Math.pow(10, (x / w) * 3));
      const gain = Math.round((0.5 - y / h) * 2 * EQ_VIEW_DB * 10) / 10;
      return {
        x, y, w, h,
        freq: Math.min(20000, Math.max(20, freq)),
        gain: Math.min(EQ_GAIN_DB, Math.max(-EQ_GAIN_DB, gain)),
      };
    };
    // The node under the pointer, or -1. A press on empty canvas moves
    // nothing: a band is taken hold of, not summoned.
    const nodeAt = (p, reach) => {
      let best = -1, bestDist = reach;
      currentEq.bands.forEach((b, i) => {
        const d = Math.hypot(fToX(b.freq_hz, p.w) - p.x, gToY(b.gain_db, p.h) - p.y);
        if (d < bestDist) { bestDist = d; best = i; }
      });
      return best;
    };
    eqCanvas.addEventListener('pointerdown', e => {
      const p = posFromEvent(e);
      const i = nodeAt(p, 16);
      if (i < 0) return;
      draggingBand = i;
      if (eqCanvas.setPointerCapture) eqCanvas.setPointerCapture(e.pointerId);
      // Taking hold of a band means wanting to hear it.
      currentEq.enabled = true;
      eqPreset.value = 'custom';
      syncEqDom();
    });
    eqCanvas.addEventListener('pointermove', e => {
      if (draggingBand < 0) return;
      const p = posFromEvent(e);
      currentEq.bands[draggingBand].freq_hz = p.freq;
      currentEq.bands[draggingBand].gain_db = p.gain;
      syncEqDom();
      pushEq();
    });
    const endDrag = () => {
      if (draggingBand < 0) return;
      draggingBand = -1;
      syncEqDom();
      pushEq();
    };
    eqCanvas.addEventListener('pointerup', endDrag);
    eqCanvas.addEventListener('pointercancel', endDrag);
    // The wheel over a node widens or narrows it `[SPEC-EQ-090]`.
    eqCanvas.addEventListener('wheel', e => {
      const i = nodeAt(posFromEvent(e), 24);
      if (i < 0) return;
      e.preventDefault();
      const b = currentEq.bands[i];
      b.q = clampNum(Math.round(b.q * (e.deltaY < 0 ? 1.12 : 1 / 1.12) * 100) / 100,
                     EQ_Q_MIN, EQ_Q_MAX, 0.707);
      eqPreset.value = 'custom';
      syncEqDom();
      pushEq();
    }, { passive: false });
  }

  function renderAudioControls(s) {
    if (!changed('audio-controls', s.can_eq, s.can_tempo_pitch, s.can_ab_loop,
                 s.tempo_milli, s.pitch_cents, s.ab_loop, s.eq, s.duration_ms)) return;
    const anyAudio = Boolean(s.can_eq || s.can_tempo_pitch || s.can_ab_loop);
    // The row carries the profanity slider too, so it shows always and only
    // the button waits on a backend with audio controls [SPEC-PTL-020].
    setHidden(audioBar, false);
    setHidden(audioToggle, !anyAudio);
    setHidden(audioDrawer, !anyAudio || !audioDrawerOpen);
    setHidden(tplSection, !s.can_tempo_pitch);
    setHidden(abLoopSection, !s.can_ab_loop);
    setHidden(eqSection, !s.can_eq);

    const tm = s.tempo_milli ?? 1000;
    const pc = s.pitch_cents ?? 0;
    if (!holdingTempo && tempoSlider) {
      tempoSlider.value = String(tm);
      setText(tempoReadout, fmtTempo(tm));
    }
    if (!holdingPitch && pitchSlider) {
      pitchSlider.value = String(pc);
      setText(pitchReadout, fmtPitch(pc));
    }

    // `{ a_ms, b_ms }`, either null `[SPEC-TPL-110]`: a loop is active when
    // both are set, and half-set with `A` alone.
    const ab = s.ab_loop || {};
    const hasA = ab.a_ms != null;
    const active = hasA && ab.b_ms != null;
    const dur = s.duration_ms || 0;
    const pct = ms => Math.min(100, Math.max(0, (ms / dur) * 100));
    setText(loopReadout, active ? `${clock(ab.a_ms)} – ${clock(ab.b_ms)}`
                         : hasA ? `A: ${clock(ab.a_ms)}` : 'Off');
    loopClear.disabled = !hasA;
    const showA = Boolean(s.can_ab_loop && hasA && dur > 0);
    const showB = Boolean(s.can_ab_loop && active && dur > 0);
    if (showA) loopMarkA.style.left = `${pct(ab.a_ms)}%`;
    if (showB) {
      loopMarkB.style.left = `${pct(ab.b_ms)}%`;
      loopRangeEl.style.left = `${pct(ab.a_ms)}%`;
      loopRangeEl.style.width = `${Math.max(0, pct(ab.b_ms) - pct(ab.a_ms))}%`;
    }
    setHidden(loopMarkA, !showA);
    setHidden(loopMarkB, !showB);
    setHidden(loopRangeEl, !showB);

    if (s.eq && draggingBand < 0) {
      currentEq = JSON.parse(JSON.stringify(s.eq));
      syncEqDom();
      // By name, from the server, which owns the presets `[SPEC-EQ-085]`.
      if (eqPreset && document.activeElement !== eqPreset) {
        eqPreset.value = s.eq_preset || 'custom';
      }
      // A profile changed somewhere else -- another browser, or a switch of
      // output `[SPEC-EQ-060]` -- needs its curve, which only the server draws.
      if (changed('eq-curve', s.eq) && audioDrawerOpen && s.can_eq) fetchEqCurve();
    }

    const tags = [];
    if (tm !== 1000) tags.push(fmtTempo(tm));
    if (pc !== 0) tags.push(fmtPitch(pc));
    if (active) tags.push('A–B');
    else if (hasA) tags.push('A…');
    if (s.eq && s.eq.enabled) tags.push('EQ');
    setText(warpBadge, tags.join(' · '));
    setHidden(warpBadge, tags.length === 0);
  }

  Lempi.subscribe(s => { latest = s; render(s); });

  function render(s) {
    if (changed('title', s.title, s.title_source)) {
      Lempi.named($('title'), s.title ?? '—', s.title_source, 'title');
    }
    // The title reaches a recording preference panel when a recording is
    // actually behind it `[REQ-VIS-285]` -- `stopPropagation` so this does
    // not also fire `#nowrow`'s own click (the "explain this pick" panel,
    // below): the two features coexist rather than compete for one click.
    $('title').classList.toggle('pref-link', !!s.mbid);
    $('title').onclick = s.mbid
      ? e => { e.stopPropagation(); Lempi.editPreference('recording', s.mbid, s.title, { passage: s.passage_uid }); }
      : null;
    showByline(s);
    setText($('plays'), Lempi.fmt.plays(s.plays, s.last_played));
    Lempi.lyricsLink($('lyricslink'), s.passage_uid, s.capabilities);
    Lempi.showArt($('art'), s.passage_uid);
    setText($('time'), `${clock(s.position_ms)} / ${clock(s.duration_ms)}`);
    $('fill').style.width =
      s.duration_ms ? `${(s.position_ms / s.duration_ms) * 100}%` : '0';
    // Offered only where the live backend can honour it [SPEC-BK-040].
    $('bar').classList.toggle('seekable', Boolean(s.can_seek && s.duration_ms));
    renderAudioControls(s);
    showProfanity(s);
    showChristmas(s);
    showDirector(s);
    setText($('state'), s.playing ? 'playing' : 'paused');
    // The ground shifts with it, so the state is legible without reading.
    setHidden($('devmode'), !s.dev_mode);
    document.body.classList.toggle('dev', Boolean(s.dev_mode));
    setText($('under'), s.underruns_since_reset ?? s.underrun_samples);
    const since = Lempi.since(s.underruns_since);
    setText($('undersince'), since ? `since ${since}` : '');
    showSource(s);
    showQueue(s);
    showSlot(s);
    showVolume(s);
    const slot = Lempi.slotOf(s);
    setText($('progmode'), slot
      ? (Lempi.slotManual(s) ? `${slot}, chosen` : `${slot}, by the clock`)
      : '');
    renderSkip(s.skip);
    renderUtcOffset(s.utc_offset);
    renderEchoNode(s.echo_node);
    renderBackend(s);
    renderCue(s);
    renderBuild(s);
    renderCapabilities(s.capabilities);
    renderPick(s);
    // [APP-PWR-010]: the supply said where the eye already goes; the detail
    // is the Power row in Settings.
    const pwSaid = s.power === 'low' ? ' · power low now'
      : s.power === 'recent' ? ' · power dipped recently' : '';
    setText($('link'),
      (Lempi.status === 'connected' ? 'Connected' : 'Reconnecting…') + pwSaid);
    $('link').classList.toggle('pw-low', s.power === 'low');
    $('link').classList.toggle('pw-recent', s.power === 'recent');
  }

  // The explanation panel, and the one control set that goes with it.
  //
  // `qpickSig` is the same guard `bindQueue` keeps, for the same reason: this
  // box was emptied and refilled on every snapshot, so its buttons were
  // replaced twice a second, and a press that spanned a replacement was never
  // delivered as a click at all.
  let qpickSig = null;
  function renderPick(s) {
    // A pinned passage that has since started playing, or left the queue
    // entirely, falls back to following the current passage rather than
    // explaining something no longer there.
    const queued = (s.queue || []).some(q => q.qid === picked);
    if (picked != null && !queued) picked = null;

    $('nowrow').classList.toggle('picked', picked == null);
    const on = picked != null ? (s.queue || []).find(q => q.qid === picked) : null;
    setText($('whotitle'), on
      ? (on.is_shutdown ? 'Shutdown' : (on.artist ? `${on.title} — ${on.artist}` : on.title))
      : 'this passage');
    renderWhy(picked == null ? s.why : pickedWhy);

    // Controls belong to a queued row; the playing one cannot be moved or
    // dropped, which is why picking it hides them rather than disabling them.
    const box = $('qpick');
    setHidden(box, !on);
    if (!on) {
      qpickSig = null;
      return;
    }
    // Which shift verbs can do anything from where this entry sits, so the
    // ones that cannot come up disabled rather than answering silently.
    const items = s.queue || [];
    const at = items.indexOf(on);
    const ends = { first: at === 0, last: at === items.length - 1 };
    const sig = JSON.stringify([on.qid, on.editable, ends, on.is_shutdown]);
    if (sig === qpickSig) return;
    qpickSig = sig;
    box.textContent = '';
    box.appendChild(Lempi.queueControls(on.qid, on.editable, ends, on.is_shutdown));
  }

  // ------------------------------------------------------------- speakers
  // Choosing a speaker `[PI3-UI-010]`. The states shown are the ones the
  // system reports, not the ones we hoped for: 'playing' and 'connected' are
  // different rows because a speaker can be linked while the audio goes
  // somewhere else entirely, and showing a tick for that is the lie that hid
  // this fault for two days `[PI3-WHY-010]`.
  const STATE_TEXT = {
    playing:   ['Playing here', null],
    connected: ['Connected, but silent', 'Use this one'],
    paired:    ['Known', 'Connect'],
    found:     ['In range', 'Pair'],
    stale:     ['Needs re-pairing', 'Repair'],
  };
  const VERB = { connected: 'use', paired: 'use', found: 'pair', stale: 'repair' };

  let previous = null;   // the speaker to fall back to, for confirm-or-revert
  let countdown = null;

  function speakerRow(d, output) {
    const li = document.createElement('li');
    // A device is only 'playing' if the audio is demonstrably reaching it.
    const playing = d.state === 'connected' && output &&
                    output.sink && output.sink === d.name;
    const state = playing ? 'playing' : d.state;
    const [label, action] = STATE_TEXT[state] || [state, null];
    li.className = 'bt ' + state;

    const name = document.createElement('span');
    name.className = 'btname';
    setText(name, d.name || d.address);
    const said = document.createElement('span');
    said.className = 'btstate';
    setText(said, label);
    li.append(name, said);

    if (action) {
      const b = document.createElement('button');
      b.type = 'button';
      setText(b, action);
      b.onclick = () => choose(d, VERB[state] || 'use');
      li.appendChild(b);
    }
    if (state !== 'found') {
      const f = document.createElement('button');
      f.type = 'button';
      f.className = 'btforget';
      setText(f, 'Forget');
      f.onclick = () => act('forget', d.address);
      li.appendChild(f);
    }
    return li;
  }

  async function act(verb, address) {
    hint(verb === 'pair' ? 'Pairing — this takes about half a minute…'
                         : 'Working…');
    try {
      const r = await fetch(`/audio/speakers/${verb}/${address}`, { method: 'POST' });
      const body = await r.json().catch(() => null);
      if (!r.ok) { hint(body || 'That did not work.'); return null; }
      return body;
    } catch (e) {
      hint('Could not reach the player.');
      return null;
    }
  }

  // Confirm or revert `[PI3-UI-030]`. Switching speakers can destroy the very
  // means of hearing whether the switch worked, so the change is provisional
  // until someone says they can hear it, and an unanswered question puts the
  // old one back rather than leaving a silent appliance.
  async function choose(device, verb) {
    const before = await sinkNow();
    const body = await act(verb, device.address);
    await updateOutputVolume();
    if (!body) { refresh(); return; }
    if (body.audible === false) {
      hint('Connected, but the sound is not reaching it yet.');
      refresh();
      return;
    }
    previous = before;
    askConfirm(device);
    refresh();
  }

  function askConfirm(device) {
    setHidden($('bt-confirm'), false);
    let left = parseInt($('bt-timeout-input')?.value, 10) || 30;
    const tick = () => {
      $('bt-countdown').textContent =
        `Going back to what worked in ${left}s if you do not answer.`;
      if (left-- <= 0) revert();
    };
    clearInterval(countdown);
    tick();
    countdown = setInterval(tick, 1000);
    $('bt-yes').onclick = () => { settle(); hint(`Playing on ${device.name}.`); };
    $('bt-no').onclick = () => revert();
  }

  function settle() {
    clearInterval(countdown);
    setHidden($('bt-confirm'), true);
    previous = null;
  }

  async function revert() {
    const back = previous;
    settle();
    hint('Putting the old speaker back…');
    // Nothing to go back TO is a real case: the previous sink may have been
    // the dummy, which is to say silence. Reopening is still right -- it is
    // how the player is told to look again.
    if (back && back.address) await act('use', back.address);
    else await fetch('/audio/output/use/dac', { method: 'POST' });
    await updateOutputVolume();
    refresh();
  }

  function dacRow(volStatus, output) {
    const li = document.createElement('li');
    const isDac = !volStatus || volStatus.output_id === 'dac';
    const playing = isDac && output && (!output.dummy);
    li.className = 'bt ' + (playing ? 'playing' : (isDac ? 'connected' : 'paired'));

    const name = document.createElement('span');
    name.className = 'btname';
    setText(name, 'DAC / Onboard Audio');
    const said = document.createElement('span');
    said.className = 'btstate';
    setText(said, playing ? 'Playing here' : (isDac ? 'Connected, but silent' : 'Available'));
    li.append(name, said);

    if (!isDac) {
      const b = document.createElement('button');
      b.type = 'button';
      setText(b, 'Use this one');
      b.onclick = async () => {
        hint('Switching to DAC / Onboard Audio…');
        const before = await sinkNow();
        try {
          const r = await fetch('/audio/output/use/dac', { method: 'POST' });
          if (r.ok) {
            previous = before;
            askConfirm({ name: 'DAC / Onboard Audio' });
          } else {
            const why = await r.json().catch(() => ({}));
            hint(why.error ? `Not switched: ${why.error}.` : 'Could not switch to DAC.');
          }
        } catch (e) {
          hint('Could not switch to DAC.');
        }
        await updateOutputVolume();
        refresh();
      };
      li.appendChild(b);
    }
    return li;
  }

  async function updateOutputVolume() {
    try {
      const r = await fetch('/audio/output/volume');
      if (!r.ok) return null;
      const v = await r.json();
      if ($('outvol-name')) setText($('outvol-name'), v.name);
      if ($('outvol-status')) {
        if (v.has_pinned && v.pinned_db !== null && v.pinned_db !== undefined) {
          setText($('outvol-status'), `Pinned (${v.pinned_db.toFixed(1)} dB)`);
          setHidden($('outvol-clear'), false);
        } else if (v.last_used_db !== null && v.last_used_db !== undefined) {
          setText($('outvol-status'), `Last used (${v.last_used_db.toFixed(1)} dB)`);
          setHidden($('outvol-clear'), true);
        } else {
          setText($('outvol-status'), `${v.current_db.toFixed(1)} dB`);
          setHidden($('outvol-clear'), true);
        }
      }
      if ($('bt-timeout-input')) {
        $('bt-timeout-input').value = v.connect_timeout_s;
      }
      if ($('preferred-wait-input') && v.preferred_wait_s != null &&
          document.activeElement !== $('preferred-wait-input')) {
        $('preferred-wait-input').value = v.preferred_wait_s;
      }
      return v;
    } catch (e) {
      return null;
    }
  }

  async function sinkNow() {
    try {
      const r = await fetch('/audio/sink');
      const s = await r.json();
      const list = await (await fetch('/audio/speakers')).json();
      const match = (list.devices || []).find(d => d.name === s.sink);
      return match || null;
    } catch (e) { return null; }
  }

  function hint(text) { $('bt-hint').textContent = text; }

  async function refresh(scan) {
    const list = $('bt-list');
    if (scan) hint('Looking for speakers — about twenty seconds…');
    try {
      const volStatus = await updateOutputVolume();
      const r = await fetch(scan ? '/audio/speakers/scan' : '/audio/speakers',
                            { method: scan ? 'POST' : 'GET' });
      const body = await r.json();
      list.textContent = '';
      // [PI3-FOUND-820]: no entry for a DAC this player does not have --
      // only a definite `false` hides it; `null` means it could not tell.
      if (body.has_dac !== false) list.appendChild(dacRow(volStatus, body.output));
      const devices = body.devices || [];
      for (const d of devices) list.appendChild(speakerRow(d, body.output));
      // **`[PI3-FOUND-740]`, `[REQ-VIS-268]` A scan that did not happen must not read as one
      // that found nothing.** The helper still sends the remembered speakers
      // when discovery never started -- they are still selectable -- so the
      // rows above are right either way, and it is the hint that has to
      // carry the difference. Checked before the empty case, because "the
      // adapter refused" is the true answer even when the list is also
      // empty, and "put yours in pairing mode" is the sentence that sent the
      // listener after the wrong problem for an afternoon.
      if (body.error) { hint(body.error); return; }
      if (!devices.length) {
        hint('No speakers known yet. Put yours in pairing mode, then look.');
        return;
      }
      if (!scan) {
        const out = body.output;
        hint(out && out.dummy
             ? 'Nothing can hear the music right now.'
             : out && out.sink ? `Playing on ${out.sink}.` : 'Where the music is playing.');
      } else {
        hint('Pick yours from the list.');
      }
    } catch (e) {
      hint('Could not reach the player.');
    }
  }

  // ----------------------------------------------------------------- power
  // Two steps, because there is no third. An appliance reached only through
  // this page cannot be switched back on from it, so a misclick costs a walk
  // to the plug -- the same reason the speaker change asks "can you hear it?"
  // rather than trusting one press `[PI3-UI-030]`.
  // The same ask-then-confirm shape as shutting down: both stop the music,
  // and neither should happen on one stray click.
  $('rs-ask').onclick = () => {
    setHidden($('rs-confirm'), false);
    $('rs-ask').disabled = true;
  };
  $('rs-no').onclick = () => {
    setHidden($('rs-confirm'), true);
    $('rs-ask').disabled = false;
  };
  $('rs-yes').onclick = async () => {
    $('rs-yes').disabled = true;
    $('rs-no').disabled = true;
    setText($('rs-hint'), 'Saving where you were, then restarting…');
    try {
      const r = await fetch('/power/restart', { method: 'POST' });
      $('rs-hint').textContent = r.ok
        ? 'Restarting. This page reconnects on its own in a few seconds.'
        : `Could not restart: ${await r.text()}`;
    } catch (e) {
      // The socket dying is the expected ending, not a failure.
      $('rs-hint').textContent =
        'Restarting. This page reconnects on its own in a few seconds.';
    }
    setHidden($('rs-confirm'), true);
    $('rs-yes').disabled = false;
    $('rs-no').disabled = false;
    $('rs-ask').disabled = false;
  };

  $('pw-ask').onclick = () => {
    setHidden($('pw-confirm'), false);
    $('pw-ask').disabled = true;
  };
  $('pw-no').onclick = () => {
    setHidden($('pw-confirm'), true);
    $('pw-ask').disabled = false;
  };
  $('pw-yes').onclick = async () => {
    $('pw-yes').disabled = true;
    $('pw-no').disabled = true;
    setText($('pw-hint'), 'Saving where you were, then shutting down…');
    try {
      const r = await fetch('/power/off', { method: 'POST' });
      // 202, not 204: accepted. The process answering is about to be stopped,
      // so it cannot honestly report that the machine finished the job.
      $('pw-hint').textContent = r.ok
        ? 'Shutting down. Wait for the light to go out before pulling power.'
        : `Could not shut down: ${await r.text()}`;
    } catch (e) {
      // The socket dying IS the expected ending here, so it is not an error.
      $('pw-hint').textContent =
        'Shutting down. Wait for the light to go out before pulling power.';
    }
    setHidden($('pw-confirm'), true);
  };

  // --------------------------------------------------------------- backups
  // `[REQ-LIB-160]`. A restore is staged, never run beneath this player: it
  // writes the same file as it plays and keeps its queue and its Director in
  // memory. The player puts a staged one back as it next starts, after
  // keeping the listening as it was.
  const bkWhen = secs => new Date(secs * 1000).toLocaleString(undefined, {
    weekday: 'short', day: 'numeric', month: 'short', year: 'numeric',
    hour: '2-digit', minute: '2-digit',
  });
  const bkNum = x => Number(x).toLocaleString();

  function bkButton(label, onclick) {
    const b = document.createElement('button');
    b.type = 'button';
    b.textContent = label;
    b.onclick = onclick;
    return b;
  }

  // What is staged, or else what the last restore did.
  function bkStatus(body) {
    const p = $('bk-status');
    p.textContent = '';
    if (body.staged) {
      const copy = body.snapshots.find(x => x.name === body.staged);
      const b = document.createElement('b');
      b.textContent = 'Staged: ';
      p.append(b, `the copy from ${copy ? bkWhen(copy.taken_at) : body.staged} is put back when Lempi next starts. `);
      if (caps.restart !== false) {
        // The restart row's own two steps, not a second way to restart.
        p.append(bkButton('Restart now', () => {
          $('rs-ask').onclick();
          $('rs-confirm').scrollIntoView({ block: 'nearest' });
        }), ' ');
      } else {
        p.append('Restart Lempi to put it back. ');
      }
      const cancel = bkButton('Cancel', async () => {
        cancel.disabled = true;
        await fetch('/backups/stage', { method: 'DELETE' });
        backups();
      });
      p.append(cancel);
    } else if (body.last) {
      p.append(`Last restore, ${bkWhen(body.last.at)}: ${body.last.said}`);
    }
    setHidden(p, !body.staged && !body.last);
  }

  function bkRow(copy, staged) {
    const li = document.createElement('li');
    const b = document.createElement('b');
    b.textContent = bkWhen(copy.taken_at);
    li.append(b, copy.error
      ? ` — cannot be read: ${copy.error}`
      : ` — ${bkNum(copy.plays)} plays, ${bkNum(copy.preferences)} preferences` +
        `${copy.before_restore ? ' (kept from before a restore)' : ''} `);
    if (copy.error || copy.name === staged) return li;
    const said = document.createElement('small');
    const put = bkButton('Put this back at restart', async () => {
      put.disabled = true;
      const r = await fetch(`/backups/${encodeURIComponent(copy.name)}/stage`, { method: 'POST' });
      if (r.ok) { backups(); return; }
      setText(said, `Not staged: ${await r.text()}`);
      put.disabled = false;
    });
    setHidden(put, true);
    const ask = bkButton('What would this do?', async () => {
      ask.disabled = true;
      const r = await fetch(`/backups/${encodeURIComponent(copy.name)}/rehearse`, { method: 'POST' });
      if (r.ok) {
        const x = await r.json();
        setText(said, `Puts back ${bkNum(x.plays)} plays` +
          (x.remapped ? `, ${bkNum(x.remapped)} of them moved to tracks renumbered since` : '') +
          (x.orphaned ? `, and keeps ${bkNum(x.orphaned)} whose recording has left the library` : '') +
          '. Anything played after this copy is set aside with the listening as it is now.');
        setHidden(put, false);
      } else {
        setText(said, `Cannot be put back: ${await r.text()}`);
      }
      ask.disabled = false;
    });
    li.append(ask, ' ', said, ' ', put);
    return li;
  }

  async function backups() {
    let body;
    try {
      const r = await fetch('/backups');
      if (!r.ok) return;
      body = await r.json();
    } catch { /* leave whatever it last showed */ return; }
    const n = body.snapshots.length;
    setText($('bk-count'), n ? `${n} kept` : 'none yet');
    bkStatus(body);
    const list = $('bk-list');
    list.textContent = '';
    for (const copy of body.snapshots) list.appendChild(bkRow(copy, body.staged));
  }

  // ------------------------------------------------------------- integrity
  // [GDE-INT-135]: how much of the music has been read back, and every file
  // not whole -- withheld from playing until a good copy is sent again.
  const IC_SAID = { damaged: 'changed since it arrived', missing: 'not found',
                    unreadable: 'could not be read', retagged: 'its tags changed (still plays)' };
  async function integrity() {
    let body;
    try {
      const r = await fetch('/integrity');
      if (!r.ok) return;
      body = await r.json();
    } catch { return; }
    // A re-tag is shown, and is not counted with the damage: the audio is
    // intact, and it plays [GDE-INT-135].
    const bad = body.not_ok.filter(x => x.outcome !== 'retagged').length;
    const tags = body.not_ok.length - bad;
    const since = body.oldest ? ` since ${body.oldest.slice(0, 10)}` : '';
    const of = body.files == null ? '' : ` of ${body.files}`;
    setText($('ic-count'), body.rate_kib_per_s === 0 ? 'checking is off'
      : `${body.checked}${of} read back${since}` + (bad ? ` · ${bad} not whole` : '')
        + (tags ? ` · ${tags} re-tagged` : '')
        + (body.untagged ? ` · ${body.untagged} without album tags yet` : ''));
    const list = $('ic-list');
    list.textContent = '';
    for (const x of body.not_ok) {
      const li = document.createElement('li');
      li.textContent = `${(x.path || x.audio_md5).split(/[\/]/).slice(-2).join(' / ')}: ${IC_SAID[x.outcome] || x.outcome}`;
      list.appendChild(li);
    }
  }

  // ----------------------------------------------------------------- power
  // [APP-PWR-010]: whether this player's supply has dipped below what the Pi
  // needs, and when -- beside the audio's own underruns, so a glitch heard at
  // a given time can be read against both [LP3-PWR-030]. The row stays
  // hidden where there is no voltage monitor to read.
  const pwClock = (t, secs) => new Date(t * 1000).toTimeString().slice(0, secs ? 8 : 5);
  const pwTimes = n => `${n} time${n === 1 ? '' : 's'}`;
  async function power() {
    let b;
    try {
      const r = await fetch('/power');
      if (!r.ok) return;
      b = await r.json();
    } catch { return; }
    if (!b.available) { setHidden($('power-row'), true); return; }
    setHidden($('power-row'), false);
    const hour = b.last_hour || {}, last = (b.events || [])[0];
    const dips = hour.dips || 0, total = (b.since_start || {}).dips || 0;
    let said;
    if (b.state === 'low') said = 'Supply too low right now';
    else if (b.state === 'recent')
      said = `Supply dipped ${pwTimes(dips)} in the last hour, the last ${Math.max(0, Math.round((b.now - last.at) / 60))} min ago`;
    else if (total) said = `OK now · ${total} dip${total === 1 ? '' : 's'} since ${pwClock(b.started)}, ${dips} in the last hour`;
    else said = `OK · no dips since ${pwClock(b.started)}`;
    const parts = [said];
    if (hour.throttled_samples) parts.push(`processor slowed in ${hour.throttled_samples} of this hour's checks`);
    const short = (b.minutes || []).filter(m => m.at > b.now - 3600 && m.underrun_samples > 0).length;
    if (short) parts.push(`audio ran short in ${short} of the last hour's minutes`);
    if (b.mhz) parts.push(`${b.mhz} MHz`);
    if (b.temp_c != null) parts.push(`${Math.round(b.temp_c)} °C`);
    setText($('pw-state'), parts.join(' · '));
    pwDay(b);
    const list = $('pw-list');
    list.textContent = '';
    for (const d of (b.events || []).slice(0, 10)) {
      const li = document.createElement('li');
      li.textContent = `${pwClock(d.at, true)} — ${d.secs == null ? 'still low' : `${d.secs} s low`}`;
      list.appendChild(li);
    }
  }
  // The day, in 144 ten-minute cells, shaded by how many dips fell in each,
  // with a blue edge where the audio ran short -- so whether the two went
  // together is one look. From the health log where there is one, so it
  // reaches back past the player's own start; the note says which.
  function pwDay(b) {
    const box = $('pw-day');
    const day = b.day || { source: 'watch', minutes: [] };
    const start = b.now - 24 * 3600;
    const cells = Array.from({ length: 144 }, () => ({ seen: false, dips: 0, under: 0 }));
    for (const m of day.minutes || []) {
      const i = Math.floor((m.at - start) / 600);
      if (i < 0 || i >= 144) continue;
      cells[i].seen = true;
      cells[i].dips += m.dips || 0;
      cells[i].under += m.underruns || 0;
    }
    box.textContent = '';
    let total = 0, worst = -1;
    cells.forEach((c, i) => {
      const span = document.createElement('span');
      const level = !c.seen ? 'pw-none' : c.dips === 0 ? '' : c.dips <= 3 ? 'pw-1' : c.dips <= 12 ? 'pw-2' : 'pw-3';
      if (level) span.classList.add(level);
      if (c.under) span.classList.add('pw-u');
      const at = start + i * 600;
      span.title = `${pwClock(at)}–${pwClock(at + 600)}: ` +
        (c.seen ? `${c.dips} dip${c.dips === 1 ? '' : 's'}${c.under ? `, audio short ${c.under}×` : ''}` : 'no record');
      box.appendChild(span);
      total += c.dips;
      if (c.dips && (worst < 0 || c.dips > cells[worst].dips)) worst = i;
    });
    const from = day.source === 'health-log' ? 'from the health log' : `since the player started at ${pwClock(b.started)}`;
    setText($('pw-day-note'), `Last 24 h: ${total} dip${total === 1 ? '' : 's'}` +
      (worst >= 0 ? ` · most in ten minutes: ${cells[worst].dips}, at ${pwClock(start + worst * 600)}` : '') + ` · ${from}`);
  }
  setInterval(() => { if (!$('panel-settings').hidden && caps.power !== false) power(); }, 15000);

  // ---------------------------------------------------------------- radios
  // A blocked radio looks exactly like a broken button `[PI3-FOUND-050]`: the
  // speaker was paired, bonded, trusted and flashing, and Connect did nothing
  // because hci0 was soft-blocked. Say so here, where the hand already is.
  const RADIO_NAME = { bluetooth: 'Bluetooth', wlan: 'Wi-Fi', wwan: 'Mobile' };

  async function radios() {
    const box = $('radio-controls');
    try {
      const body = await (await fetch('/audio/radios')).json();
      const list = body.radios || [];
      box.textContent = '';
      let blocked = 0;
      for (const r of list) {
        const label = RADIO_NAME[r.kind] || r.kind;
        const off = r.soft === 1 || r.hard === 1;
        if (off) blocked++;
        const b = document.createElement('button');
        b.type = 'button';
        setText(b, `${label}: ${off ? 'off' : 'on'}`);
        // Two reasons a switch is refused, and they are not the same thing.
        // A hardware switch cannot be overridden from here at all. A radio
        // carrying the default route could be switched and must not be: it is
        // the way this page is reached, and on the appliance there is no other
        // `[PI3-RF-030]`. The player would answer with the same refusal; this
        // just does not offer the trap.
        if (r.hard === 1) {
          b.disabled = true;
          b.title = 'Held off by a hardware switch.';
        } else if (r.carries_route) {
          b.disabled = true;
          b.title = `${label} carries this connection. Switching it off here `
                  + 'would cut the link to this page, and nothing short of '
                  + 'physical access would bring it back.';
        } else {
          b.onclick = async () => {
            b.disabled = true;
            await fetch(`/audio/radio/${r.kind}/${off ? 'on' : 'off'}`,
                        { method: 'POST' });
            // The speaker cannot come back before its radio does.
            setTimeout(() => { radios(); refresh(); }, 1200);
          };
        }
        box.appendChild(b);
      }
      $('radio-hint').textContent = blocked
        ? 'A radio is switched off. Nothing on it can connect until it is on.'
        : 'Aerials are on.';
    } catch (e) {
      box.textContent = '';
      setText($('radio-hint'), 'Could not ask about the radios.');
    }
  }

  $('bt-scan').onclick = () => refresh(true);
  $('outvol-remember').onclick = async () => {
    try {
      await fetch('/audio/output/volume/remember', { method: 'POST' });
      await updateOutputVolume();
    } catch {}
  };
  $('outvol-clear').onclick = async () => {
    try {
      await fetch('/audio/output/volume/clear', { method: 'POST' });
      await updateOutputVolume();
    } catch {}
  };
  $('bt-timeout-input').onchange = async () => {
    const secs = parseInt($('bt-timeout-input').value, 10);
    if (!isNaN(secs)) {
      try {
        await fetch(`/audio/output/timeout/${secs}`, { method: 'POST' });
        await updateOutputVolume();
      } catch {}
    }
  };
  // [PI3-AIM-110]: the server clamps to 1-60 and answers with what it kept,
  // which updateOutputVolume() then shows.
  $('preferred-wait-input').onchange = async () => {
    const secs = parseInt($('preferred-wait-input').value, 10);
    if (!isNaN(secs)) {
      try {
        await fetch(`/audio/output/preferred-wait/${secs}`, { method: 'POST' });
        await updateOutputVolume();
      } catch {}
    }
  };

  // ------------------------------------------------------------------- led
  // Four modes, not a checkbox `[PI3-LED-010]`: solid on (with a
  // brightness), the appliance's existing live Wi-Fi indicator, solid off,
  // or hands-off. Fetched when the panel opens, the same reason `radios()`
  // is: it costs a round trip to the database, and most sessions never
  // open Settings.
  const ledMode = $('led-mode');
  const ledBrightness = $('led-brightness');
  const ledBrightnessLabel = $('led-brightness-label');
  // The brightness with no Wi-Fi link `[PI3-LED-020]`: stored here, applied
  // by the appliance's Wi-Fi keeper, which is the one watching the link.
  const ledNowifiRow = $('led-nowifi-row');
  const ledNowifi = $('led-nowifi');
  const ledNowifiLabel = $('led-nowifi-label');

  function showBrightness(show) {
    setHidden(ledBrightness, !show);
    setHidden(ledBrightnessLabel, !show);
    setHidden(ledNowifiRow, !show);
  }

  async function led() {
    try {
      const body = await (await fetch('/led')).json();
      ledMode.value = body.mode ?? 'on';
      ledBrightness.value = body.brightness ?? 100;
      setText(ledBrightnessLabel, `${ledBrightness.value}%`);
      ledNowifi.value = body.nowifi;
      setText(ledNowifiLabel, `${ledNowifi.value}%`);
      showBrightness(ledMode.value === 'on');
    } catch { /* leave whatever it last showed */ }
  }

  async function postLed(mode, pct) {
    const q = mode === 'on' ? `?pct=${pct}` : '';
    await fetch(`/led/${mode}${q}`, { method: 'POST' });
  }

  ledMode.onchange = async () => {
    showBrightness(ledMode.value === 'on');
    ledMode.disabled = true;
    try {
      await postLed(ledMode.value, ledBrightness.value);
    } finally {
      ledMode.disabled = false;
    }
  };
  // Only posted on release, the same reasoning `Lempi.bindVolume` already
  // gives for the volume slider -- dragging must not spam the appliance
  // with a request (and a subprocess) per pixel.
  ledBrightness.onchange = () => {
    setText(ledBrightnessLabel, `${ledBrightness.value}%`);
    postLed('on', ledBrightness.value);
  };
  ledBrightness.oninput = () => {
    setText(ledBrightnessLabel, `${ledBrightness.value}%`);
  };
  // Posted on release too. This page is reached over a Wi-Fi link, so the
  // light it changes is not the one showing; it is saved for when there is
  // none.
  ledNowifi.onchange = () => {
    setText(ledNowifiLabel, `${ledNowifi.value}%`);
    fetch(`/led/on?pct=${ledBrightness.value}&nowifi=${ledNowifi.value}`, { method: 'POST' });
  };
  ledNowifi.oninput = () => {
    setText(ledNowifiLabel, `${ledNowifi.value}%`);
  };

  // ------------------------------------------------------------------ wifi
  // Moving the appliance to a new Wi-Fi network, or serving its own
  // `[SPEC034]`. Every action that can disconnect this very page has
  // already scheduled a hard, server-side revert before it ever touches
  // anything -- this banner and its countdown are the confirm half of
  // that, a convenience for cancelling it early, never the safety net
  // itself. If this page is closed or this browser never gets back here
  // at all, the revert still fires on its own.
  const wifiKnownList = $('wifi-known-list');
  const wifiScanList = $('wifi-scan-list');
  const wifiScanBtn = $('wifi-scan-btn');
  const wifiManualEntryBtn = $('wifi-manual-entry-btn');
  const wifiConnectForm = $('wifi-connect-form');
  const wifiManualSsidRow = $('wifi-manual-ssid-row');
  const wifiManualSsidInput = $('wifi-manual-ssid-input');
  const wifiConnectSsid = $('wifi-connect-ssid');
  const wifiConnectPasswordLabel = $('wifi-connect-password-label');
  const wifiConnectPassword = $('wifi-connect-password');
  const apSsid = $('ap-ssid');
  const apPassword = $('ap-password');
  const apStartBtn = $('ap-start-btn');
  const apStopBtn = $('ap-stop-btn');

  const offlineBanner = $('offline-banner');
  const wifiPivotBtn = $('wifi-pivot-btn');
  const offlineDismissBtn = $('offline-dismiss-btn');
  const wifiPivotModal = $('wifi-pivot-modal');
  const pivotTargetSsid = $('pivot-target-ssid');
  const pivotCountdown = $('pivot-countdown');
  const pivotDismissBtn = $('pivot-dismiss-btn');

  if (offlineDismissBtn) {
    offlineDismissBtn.onclick = () => { setHidden(offlineBanner, true); };
  }
  if (pivotDismissBtn) {
    pivotDismissBtn.onclick = () => { setHidden(wifiPivotModal, true); };
  }
  if (wifiPivotBtn) {
    wifiPivotBtn.onclick = () => {
      if ($('panel-settings').hidden) {
        gear.click();
      }
      $('wifi-row').scrollIntoView({ behavior: 'smooth' });
      wifiScanBtn.click();
    };
  }
  if (wifiManualEntryBtn) {
    wifiManualEntryBtn.onclick = () => {
      wifiConnectForm.dataset.manual = '1';
      setHidden(wifiManualSsidRow, false);
      setText(wifiConnectSsid, '');
      if (wifiConnectPasswordLabel) setText(wifiConnectPasswordLabel, 'Password:');
      setHidden(wifiConnectForm, false);
      wifiManualSsidInput.value = '';
      wifiConnectPassword.value = '';
      wifiManualSsidInput.focus();
    };
  }

  // A password field with no way to check what you actually typed means the
  // only way to catch a mistake is to retype it and hope -- worse than usual
  // here, since a wrong Wi-Fi password is exactly the kind of mistake that
  // can only be found out once the radio has already switched away from
  // whatever was reachable a moment ago.
  function wirePasswordToggle(input, button) {
    button.onclick = () => {
      const shown = input.type === 'text';
      input.type = shown ? 'password' : 'text';
      setText(button, shown ? '👁' : '🙈');
      button.title = shown ? 'Show password' : 'Hide password';
      button.setAttribute('aria-pressed', String(!shown));
    };
  }
  wirePasswordToggle(wifiConnectPassword, $('wifi-connect-password-toggle'));
  wirePasswordToggle(apPassword, $('ap-password-toggle'));

  const wifiConfirmBox = $('wifi-confirm');
  const wifiConfirmYes = $('wifi-confirm-yes');
  const wifiConfirmCountdown = $('wifi-confirm-countdown');

  let confirmTimer = null;
  let pivotTimer = null;

  function showPivotModal(ssid, minutes) {
    clearInterval(pivotTimer);
    if (!wifiPivotModal) return;
    setText(pivotTargetSsid, ssid);
    setHidden(wifiPivotModal, false);
    let remaining = (minutes || 3) * 60;
    const tick = () => {
      const m = Math.floor(remaining / 60), s = remaining % 60;
      setText(pivotCountdown, `Safety timer: reverting automatically in ${m}:${String(s).padStart(2, '0')} unless confirmed.`);
      if (remaining <= 0) {
        clearInterval(pivotTimer);
        setHidden(wifiPivotModal, true);
      }
      remaining--;
    };
    tick();
    pivotTimer = setInterval(tick, 1000);
  }

  function showWifiConfirm(changeId, minutes, exactSeconds) {
    clearInterval(confirmTimer);
    let remaining = exactSeconds != null ? exactSeconds : minutes * 60;
    setHidden(wifiConfirmBox, false);
    const tick = () => {
      const m = Math.floor(remaining / 60), s = remaining % 60;
      wifiConfirmCountdown.textContent =
        `Reverts automatically in ${m}:${String(s).padStart(2, '0')} unless confirmed.`;
      if (remaining <= 0) { clearInterval(confirmTimer); wifiConfirmBox.hidden = true; }
      remaining--;
    };
    tick();
    confirmTimer = setInterval(tick, 1000);
    wifiConfirmYes.onclick = async () => {
      wifiConfirmYes.disabled = true;
      try {
        await fetch(`/wifi/confirm/${changeId}`, { method: 'POST' });
      } finally {
        clearInterval(confirmTimer);
        clearInterval(pivotTimer);
        setHidden(wifiConfirmBox, true);
        if (wifiPivotModal) setHidden(wifiPivotModal, true);
        wifiConfirmYes.disabled = false;
        checkWifiState();
      }
    };
  }

  async function checkWifiPending() {
    try {
      const r = await fetch('/wifi/pending');
      if (!r.ok) return;
      const data = await r.json();
      if (data && data.pending && data.change_id) {
        const secs = data.remaining_seconds != null ? data.remaining_seconds : 180;
        showWifiConfirm(data.change_id, Math.max(1, Math.ceil(secs / 60)), secs);
      }
    } catch { /* unsupported or network down */ }
  }

  async function checkWifiState() {
    try {
      const rows = await (await fetch('/wifi/known')).json();
      const activeRow = rows.find(r => r.active === 'yes');
      const onOwnAp = activeRow && activeRow.name === 'lempi-ap';
      setHidden(offlineBanner, !onOwnAp);
    } catch { /* unsupported */ }
  }

  // One fetch feeds both the known-networks list and "what's active right
  // now" -- there is nothing about NetworkManager's own connection state
  // that changes between reading it twice a moment apart.
  // Trusted networks [SPEC-TN-060]: a toggle per connection, and one line
  // saying whether this node takes part in the mesh here -- a dormant node
  // says why rather than looking broken. Granting trust needs the pairing
  // window; the refusal is shown as it comes, so the page says what to do.
  function trustButton(uuid, trusted, onDone) {
    const b = document.createElement('button');
    b.type = 'button';
    setText(b, trusted ? 'mesh: trusted' : 'mesh: not trusted');
    b.onclick = async () => {
      b.disabled = true;
      const r = await fetch(`/network/trust/${encodeURIComponent(uuid)}/${trusted ? 'off' : 'on'}`, { method: 'POST' });
      if (!r.ok) {
        let msg = `HTTP ${r.status}`;
        try { msg = (await r.json()).error || msg; } catch { /* keep the status */ }
        showTrust(msg);
      }
      onDone();
    };
    return b;
  }

  function showTrust(text) {
    const p = $('wifi-trust-status');
    setText(p, text);
    setHidden(p, !text);
  }

  async function wifiKnown() {
    let rows = [];
    try {
      rows = await (await fetch('/wifi/known')).json();
    } catch { /* leave whatever it last showed */ return; }
    let trust = null;
    try {
      const r = await fetch('/network/trust');
      if (r.ok) trust = await r.json();
    } catch { /* an older player: no trust column */ }
    const trustOf = uuid => trust && trust.applies
      ? (trust.networks.find(n => n.uuid === uuid) || null) : null;
    if (trust && trust.applies) {
      showTrust(trust.participating
        ? 'Taking part in the mesh on this network.'
        : `Dormant: not taking part in the mesh, because ${trust.why}. It keeps playing.`);
    }

    wifiKnownList.textContent = '';
    // An active wired connection is not in the Wi-Fi list, but trust counts
    // it: shown so a node on one can be told why it is dormant.
    for (const n of (trust && trust.applies ? trust.networks : [])) {
      if (n.type === 'wifi' || !n.active) continue;
      const li = document.createElement('li');
      li.append(`${n.name} (${n.type}, active) `);
      li.appendChild(trustButton(n.uuid, n.trusted, wifiKnown));
      wifiKnownList.appendChild(li);
    }
    for (const r of rows) {
      const li = document.createElement('li');
      const active = r.active === 'yes';
      li.append(`${r.name}${active ? ' (active)' : ''} `);
      const t = trustOf(r.uuid);
      if (t) li.appendChild(trustButton(t.uuid, t.trusted, wifiKnown));
      const auto = document.createElement('button');
      auto.type = 'button';
      setText(auto, r.autoconnect === 'yes' ? 'auto: on' : 'auto: off');
      auto.onclick = async () => {
        auto.disabled = true;
        const want = r.autoconnect === 'yes' ? 'off' : 'on';
        await fetch(`/wifi/autoconnect/${encodeURIComponent(r.name)}/${want}`, { method: 'POST' });
        wifiKnown();
      };
      li.appendChild(auto);
      if (!active) {
        const forget = document.createElement('button');
        forget.type = 'button';
        forget.textContent = 'forget';
        forget.onclick = async () => {
          forget.disabled = true;
          await fetch(`/wifi/forget/${encodeURIComponent(r.name)}`, { method: 'POST' });
          wifiKnown();
        };
        li.appendChild(forget);
      }
      wifiKnownList.appendChild(li);
    }

    const activeRow = rows.find(r => r.active === 'yes');
    setText($('wifi-current'), activeRow ? activeRow.name : 'not connected');
    const onOwnAp = activeRow && activeRow.name === 'lempi-ap';
    setHidden(apStartBtn, !!onOwnAp);
    setHidden(apStopBtn, !onOwnAp);
    setHidden(offlineBanner, !onOwnAp);
  }

  async function wifiScan() {
    wifiScanList.textContent = '';
    let rows = [];
    try {
      rows = await (await fetch('/wifi/scan')).json();
    } catch { return; }
    const seen = new Set(); // the same network answers on more than one channel
    for (const r of rows) {
      if (seen.has(r.ssid) || !r.ssid) continue;
      seen.add(r.ssid);
      const li = document.createElement('li');
      const btn = document.createElement('button');
      btn.type = 'button';
      setText(btn, `${r.ssid} (${r.security || 'open'}, ${r.signal}%)`);
      btn.onclick = () => {
        wifiConnectForm.dataset.manual = '0';
        wifiConnectForm.dataset.ssid = r.ssid;
        if (wifiManualSsidRow) setHidden(wifiManualSsidRow, true);
        setText(wifiConnectSsid, r.ssid);
        if (wifiConnectPasswordLabel) setText(wifiConnectPasswordLabel, `Password for ${r.ssid}:`);
        setHidden(wifiConnectForm, false);
        wifiConnectPassword.value = '';
        wifiConnectPassword.focus();
      };
      li.appendChild(btn);
      wifiScanList.appendChild(li);
    }
  }

  wifiScanBtn.onclick = () => {
    wifiScanBtn.disabled = true;
    setText(wifiScanBtn, 'scanning…');
    wifiScan().finally(() => {
      wifiScanBtn.disabled = false;
      setText(wifiScanBtn, 'Scan for networks');
    });
  };
  $('wifi-connect-cancel').onclick = () => {
    wifiConnectForm.hidden = true;
    if (wifiManualSsidRow) wifiManualSsidRow.hidden = true;
  };
  $('wifi-connect-go').onclick = async () => {
    const isManual = wifiConnectForm.dataset.manual === '1';
    const ssid = isManual ? (wifiManualSsidInput ? wifiManualSsidInput.value.trim() : '') : wifiConnectForm.dataset.ssid;
    if (!ssid) {
      alert('Please enter a network name (SSID)');
      return;
    }
    const btn = $('wifi-connect-go');
    btn.disabled = true;
    try {
      // The password goes in the body, not the URL [SPEC-SEC-070].
      const body = await (await fetch('/wifi/connect', {
        method: 'POST', headers: { 'Content-Type': 'application/json' },
        body: JSON.stringify({ ssid, password: wifiConnectPassword.value }),
      })).json();
      if (body.error) throw new Error(body.error);
      setHidden(wifiConnectForm, true);
      showWifiConfirm(body.change_id, body.minutes);
      showPivotModal(ssid, body.minutes);
    } catch (e) {
      alert(`Could not connect: ${e.message}`);
    } finally {
      btn.disabled = false;
    }
  };

  apStartBtn.onclick = async () => {
    apStartBtn.disabled = true;
    try {
      // ssid and password go in the body, not the URL [SPEC-SEC-070].
      const payload = {};
      if (apSsid.value) payload.ssid = apSsid.value;
      if (apPassword.value) payload.password = apPassword.value;
      const body = await (await fetch('/wifi/ap/start', {
        method: 'POST', headers: { 'Content-Type': 'application/json' },
        body: JSON.stringify(payload),
      })).json();
      if (body.error) throw new Error(body.error);
      showWifiConfirm(body.change_id, body.minutes);
    } catch (e) {
      alert(`Could not start the access point: ${e.message}`);
    } finally {
      apStartBtn.disabled = false;
    }
  };
  apStopBtn.onclick = async () => {
    apStopBtn.disabled = true;
    try {
      const body = await (await fetch('/wifi/ap/stop', { method: 'POST' })).json();
      if (body.error) throw new Error(body.error);
      showWifiConfirm(body.change_id, body.minutes);
    } catch (e) {
      alert(`Could not stop the access point: ${e.message}`);
    } finally {
      apStopBtn.disabled = false;
    }
  };

  checkWifiPending();
  checkWifiState();

  // Populated when the panel is opened rather than at load: it costs a
  // subprocess on the appliance, and most sessions never open the settings.
  gear.addEventListener('click', () => {
    // Not asked where the host cannot answer: each would only come back as an
    // error written into a row that is hidden anyway.
    if (!$('panel-settings').hidden) {
      if (caps.radios !== false) radios();
      if (caps.bluetooth !== false) refresh();
      if (caps.led !== false) led();
      if (caps.wifi !== false) wifiKnown();
      backups();
      integrity();
      if (caps.power !== false) power();
    }
  });

  // --------------------------------------------------------------- Vipunen
  // `[REQ-VIS-325]`: the row appears only where this player can start
  // Vipunen, as the browse page's link does `[REQ-VIS-320]`. A build without
  // vipunen-support has no `/vipunen/available` at all, and that 404 hides the
  // row exactly as "not available" does.
  //
  // Vipunen's console listens on this computer's loopback only
  // `[SPEC-SUI-010]`, so from any other device the button could only open a
  // dead tab. There the row says why instead, and the button is off.
  const vipunenRow = $('vipunen-row'), vipunenBtn = $('vipunen-open');
  const vipunenLocal = ['localhost', '127.0.0.1', '[::1]', '::1'].includes(location.hostname);
  fetch('/vipunen/available')
    .then(r => (r.ok ? r.json() : { available: false }))
    .then(body => {
      setHidden(vipunenRow, !body.available);
      if (body.available && !vipunenLocal) {
        vipunenBtn.disabled = true;
        $('vipunen-note').textContent = 'Vipunen answers only on the computer this player runs on. ' +
          'Open Lempi there (http://localhost/) to use it.';
      }
    })
    .catch(() => {}); // stays hidden
  vipunenBtn.onclick = async () => {
    if (vipunenBtn.disabled) return;
    // The tab is opened now, while this is still the click: one opened after
    // the await below is no longer the user's doing, and a browser may block it.
    const tab = window.open('about:blank', '_blank');
    vipunenBtn.disabled = true;
    const was = vipunenBtn.textContent;
    vipunenBtn.textContent = 'Starting Vipunen…';
    try {
      const body = await (await fetch('/vipunen/ensure', { method: 'POST' })).json();
      if (!body.ok) throw new Error(body.error || 'it did not start');
      const url = `http://127.0.0.1:${body.port}/`;
      if (tab) tab.location.href = url; else window.location.href = url;
    } catch (e) {
      if (tab) tab.close();
      alert(`Could not reach Vipunen: ${e.message}`);
    } finally {
      vipunenBtn.textContent = was;
      vipunenBtn.disabled = false;
    }
  };

  // ------------------------------------------------------------- discovery
  // `[SPEC050]`, `[SPEC-MTR-020]`: whether a hub looking for Lempi players on
  // this network sees this one. On unless switched off here. Shown only where
  // this player answers at all; a phone's never does.
  const announce = $('announce');
  const groups = fp => fp.slice(0, 32).match(/.{4}/g).join(' ');
  function discovery() {
    fetch('/discovery').then(r => (r.ok ? r.json() : null)).then(d => {
      if (!d || !d.answering) return;
      setHidden($('discovery-row'), false);
      announce.checked = !!d.announce;
      $('discovery-note').textContent = `This player is ${d.name}` +
        (d.fingerprint ? `, fingerprint ${groups(d.fingerprint)}` : '') +
        '. While this is on, a hub’s mesh page lists it among the devices it could include.';
    }).catch(() => {});
  }
  discovery();

  // `[SPEC-MTR-130]`: a hub invites this player; a person compares the code
  // here with the one on the hub's mesh page and confirms on both. Polled
  // while Settings is open, since an invitation arrives from outside.
  const short = fp => (fp || '').slice(0, 8).replace(/(.{4})/, '$1 ');
  let meshShown = '';
  async function mesh() {
    let d;
    try {
      const probe = await (await fetch('/discovery')).json();
      if (!probe.answering) return;
      d = await (await fetch('/mesh')).json();
    } catch { return; }
    const key = JSON.stringify(d);
    if (key === meshShown) return;       // unchanged: leave the buttons under the finger alone
    meshShown = key;
    setHidden($('mesh-row'), false);
    const buttons = $('mesh-buttons'), note = $('mesh-note');
    buttons.replaceChildren();
    // `body`, when given, carries the value this page already shows -- the
    // invite code, or the mesh fingerprint -- so a click confirms or leaves
    // exactly as before, while a blind POST from elsewhere on the LAN, which
    // never read it, is refused `[SPEC-SEC-100]`.
    const button = (label, path, ask, body) => {
      const b = document.createElement('button');
      b.type = 'button';
      b.textContent = label;
      b.onclick = async () => {
        if (ask && !confirm(ask)) return;
        const opts = { method: 'POST' };
        if (body) { opts.headers = { 'Content-Type': 'application/json' }; opts.body = JSON.stringify(body); }
        const r = await fetch(`/mesh/${path}`, opts);
        if (!r.ok) alert(((await r.json().catch(() => ({}))).error) || 'Refused.');
        meshShown = '';
        mesh();
      };
      buttons.append(b);
    };
    const inv = d.invite && ['comparing', 'confirmed'].includes(d.invite.state) ? d.invite : null;
    // The pairing window [SPEC-SEC-100]: enrolling or leaving needs it open
    // (opened only by the pair button on the device), unless this is a local
    // loopback host that needs no window.
    const p = d.pairing || {};
    let pairMsg = '';
    if (p.required) {
      pairMsg = p.open
        ? ` Pairing is open for about ${Math.max(1, Math.ceil((p.remaining_secs || 0) / 60))} more min.`
        : ' Pairing is closed — press the pair button on the device to enrol or leave.';
    }
    if (d.member) {
      const m = d.member;
      note.textContent = `A member of “${m.mesh}” (mesh ${short(m.mesh_fp)}), whose hub is ${short(m.hub_fp)}` +
        ` at ${m.hub_address || 'its address'}; roster version ${m.version}, ${(m.members || []).length} member(s).` + pairMsg;
      button('Leave the mesh', 'leave', 'Forget this mesh here? The hub lists this player until someone removes it there.', { mesh_fp: m.mesh_fp });
    } else if (inv && inv.state === 'comparing') {
      note.textContent = `Invited to join “${inv.mesh}” by hub ${short(inv.hub_fp)}. Code ${inv.code} — ` +
        'confirm only if the hub’s mesh page shows the same code.' + pairMsg;
      button('The codes match', `invite/${inv.id}/confirm`, null, { code: inv.code });
      button('Reject', `invite/${inv.id}/reject`);
    } else if (inv) {
      note.textContent = `Confirmed here (code ${inv.code}); waiting for the hub to accept.`;
    } else {
      note.textContent = 'In no mesh. A hub’s mesh page can invite this player, and the code is compared here.' + pairMsg;
    }
  }
  mesh();
  setInterval(() => { if (!$('panel-settings').hidden) mesh(); }, 3000);
  announce.onchange = async () => {
    const r = await fetch(`/discovery/announce/${announce.checked ? 1 : 0}`, { method: 'POST' });
    if (!r.ok) { alert('Could not change it.'); discovery(); }
  };

  // ---------------------------------------------------- the picture frame
  // [SPEC068]: shown wherever the player answers /frame/settings, which is
  // every machine but a phone; the switch disabled, with the reason, where no
  // frame can be shown. A refusal stays in view for ten seconds, over the
  // panel's own refresh.
  const frameOn = $('frameon'), frameFolder = $('framefolder'), frameClock = $('frameclock');
  let frameError = null;
  function frameShow(d) {
    for (const id of ['frame-row', 'frame-folder-row', 'frame-clock-row']) setHidden($(id), false);
    frameOn.checked = !!d.on;
    frameOn.disabled = !d.available;
    frameFolder.placeholder = d.default_folder || '';
    if (document.activeElement !== frameFolder) frameFolder.value = d.folder || '';
    frameClock.min = d.clock_min;
    frameClock.max = d.clock_max;
    if (document.activeElement !== frameClock) frameClock.value = d.clock_pct;
    const err = frameError && Date.now() - frameError.at < 10000 ? frameError.text + ' — ' : '';
    setText($('framestatus'), err + (d.status || ''));
  }
  function frameLoad() {
    fetch('/frame/settings').then(r => (r.ok ? r.json() : null)).then(d => { if (d) frameShow(d); }).catch(() => {});
  }
  async function frameSend(path, body) {
    const r = await fetch(path, body === undefined ? { method: 'POST' }
      : { method: 'POST', headers: { 'Content-Type': 'application/json' }, body: JSON.stringify(body) });
    const d = await r.json().catch(() => null);
    frameError = r.ok ? null : { text: (d && d.error) || 'could not save', at: Date.now() };
    if (r.ok && d) frameShow(d); else frameLoad();
  }
  frameLoad();
  setInterval(() => { if (!$('panel-settings').hidden) frameLoad(); }, 3000);
  frameOn.onchange = () => frameSend(`/frame/on/${frameOn.checked ? 'on' : 'off'}`);
  frameFolder.onchange = () => frameSend('/frame/folder', { folder: frameFolder.value });
  $('framefolderdefault').onclick = () => frameSend('/frame/folder', { folder: '' });
  frameClock.onchange = () => frameSend(`/frame/clock/${parseInt(frameClock.value, 10) || 0}`);

  // -------------------------------------------------------------- CD rips
  // [SPEC-CDI-058]: a lossless FLAC copy of each CD rip Vipunen adds, or not.
  // A standing choice, off unless ticked; shown only on a player built beside
  // Vipunen, which answers 404 everywhere else.
  const keepLossless = $('keeplossless');
  function keepLosslessLoad() {
    fetch('/rips/keep-lossless').then(r => (r.ok ? r.json() : null)).then(d => {
      if (!d) return;
      setHidden($('rips-row'), false);
      keepLossless.checked = !!d.on;
      setText($('keeplosslessstatus'), '');
    }).catch(() => {});
  }
  keepLosslessLoad();
  keepLossless.onchange = async () => {
    const r = await fetch(`/rips/keep-lossless/${keepLossless.checked ? 'on' : 'off'}`, { method: 'POST' });
    setText($('keeplosslessstatus'), r.ok ? 'saved' : 'could not save');
    if (!r.ok) keepLosslessLoad();
  };

  // [SPEC-NAM-010]: how long an album name a rip's folder and files get.
  // Shown, like the switch above, only where the player answers for it.
  const albumNameMax = $('albumnamemax');
  function albumNameMaxLoad() {
    fetch('/rips/album-name-max').then(r => (r.ok ? r.json() : null)).then(d => {
      if (!d) return;
      setHidden($('albumname-row'), false);
      albumNameMax.min = d.least;
      albumNameMax.max = d.most;
      albumNameMax.value = d.max;
    }).catch(() => {});
  }
  albumNameMaxLoad();
  albumNameMax.onchange = async () => {
    const n = Math.round(Number(albumNameMax.value));
    const r = await fetch(`/rips/album-name-max/${n}`, { method: 'POST' });
    setText($('albumnamestatus'), r.ok ? 'saved'
      : r.status === 400 ? `between ${albumNameMax.min} and ${albumNameMax.max}` : 'could not save');
    if (!r.ok) albumNameMaxLoad();
  };

  // --------------------------------------------------------------- history
  // Its own fetch rather than the socket's snapshot `[REQ-VIS-250]`: a page
  // of what has already happened is not "what is true right now", and
  // teaching the wire format to page would serve nowhere else it is used.
  let histPage = 1;

  const HIST_COLS = 7;

  function histRow(cells) {
    const tr = document.createElement('tr');
    for (const cell of cells) {
      const td = document.createElement('td');
      // A cell is plain text, or a node this function no longer has to
      // understand -- `histCell` below builds the clickable ones.
      if (cell instanceof Node) td.appendChild(cell);
      else setText(td, cell);
      tr.appendChild(td);
    }
    return tr;
  }

  // One history cell's content: clickable when a mbid is known, reaching
  // the same preference panel every other skin and view does
  // `[REQ-VIS-285]`, plain text otherwise (unidentified audio, an
  // uncredited artist, or nothing played at all).
  function histCell(text, kind, id, recording) {
    if (!id) return document.createTextNode(text || (kind === 'recording' ? '(unknown)' : ''));
    const span = document.createElement('span');
    span.className = 'pref-link';
    setText(span, text);
    span.onclick = () => Lempi.editPreference(kind, id, text, { recording });
    return span;
  }

  // "Flag this for review" `[REQ-VIS-265]`. Keyed by recording when the row
  // has one, by passage when it does not -- the same fallback the server
  // resolves, so an unidentified track is exactly as flaggable as a named one.
  // Absent entirely (row.flag_kind is null) only for a play whose passage was
  // relinked away with no recording ever attached to it, which has nothing
  // left to flag `[SPEC-DF-035]`.
  function flagCell(row) {
    const td = document.createElement('td');
    if (!row.flag_kind) {
      td.title = 'nothing stable enough to flag survives for this row';
      return td;
    }
    const box = document.createElement('input');
    box.type = 'checkbox';
    box.checked = !!row.flagged;
    box.title = 'flag this track for review in Vipunen';
    box.onchange = async () => {
      const want = box.checked;
      box.disabled = true;
      try {
        await Lempi.setFlag(row.flag_kind, row.flag_id, want);
      } catch (e) {
        box.checked = !want;   // put it back; the server never saw the change
      }
      box.disabled = false;
    };
    td.appendChild(box);
    return td;
  }

  function histMessage(text) {
    const tr = document.createElement('tr');
    tr.className = 'empty';
    const td = document.createElement('td');
    td.colSpan = HIST_COLS;
    setText(td, text);
    tr.appendChild(td);
    return tr;
  }

  async function loadHistory() {
    const size = Number($('histsize').value);
    const body = $('histtable').querySelector('tbody');
    let data;
    try {
      data = await Lempi.history(histPage, size);
    } catch (e) {
      body.textContent = '';
      body.appendChild(histMessage('Could not reach the player.'));
      return;
    }
    // The server clamps an unrecognised size rather than refusing it, so the
    // control is put back in step with what was actually asked for.
    if (data.size !== size) $('histsize').value = String(data.size);
    const pages = Math.max(1, Math.ceil(data.total / data.size));
    // A page that emptied out from under us -- the listener paged forward,
    // then something aged out, or they picked a bigger size -- settles on
    // the new last page rather than showing nothing.
    if (histPage > pages) { histPage = pages; return loadHistory(); }

    body.textContent = '';
    if (!data.entries.length) {
      body.appendChild(histMessage('Nothing played yet.'));
    }
    for (const row of data.entries) {
      const pct = row.played_pct == null ? '—' : `${Math.round(row.played_pct)}%`;
      const tr = histRow([
        Lempi.since(row.at),
        histCell(row.title || '(unknown)', 'recording', row.mbid),
        histCell(row.artist || '', 'artist', row.artist_mbid, row.mbid),
        row.album || '',
        pct,
        row.kind === 'play' ? 'Played' : 'Skipped',
      ]);
      tr.className = row.kind === 'play' ? 'hit' : 'miss';
      // Which row this is, for Rew's marker `[SPEC-REW-070]`.
      tr.dataset.kind = row.kind;
      tr.dataset.row = String(row.row_id);
      tr.appendChild(flagCell(row));
      body.appendChild(tr);
    }
    setText($('histpage'), `Page ${histPage} of ${pages}`);
    $('histprev').disabled = histPage <= 1;
    $('histnext').disabled = histPage >= pages;
    markRewind(Lempi.snapshot);
  }

  // ⟲ on the row the next Rew plays `[SPEC-REW-070]`. From the socket, so it
  // moves with each press and each passage that ends, without the page being
  // fetched again; a row on another page simply has no marker here. Only a
  // row whose state changes is touched, so a snapshot that moved only the
  // clock rewrites nothing here.
  function markRewind(s) {
    const r = (s && s.rewind) || {};
    for (const tr of $('histtable').querySelectorAll('tbody tr[data-row]')) {
      const next = !!r.available && tr.dataset.kind === r.next_kind && tr.dataset.row === String(r.next_id);
      if (tr.classList.contains('rew-next') === next) continue;
      tr.classList.toggle('rew-next', next);
      if (next) tr.title = 'Rew plays this next';
      else tr.removeAttribute('title');
    }
  }
  Lempi.subscribe(markRewind);

  $('histsize').onchange = () => { histPage = 1; loadHistory(); };
  $('histprev').onclick = () => { if (histPage > 1) { histPage--; loadHistory(); } };
  $('histnext').onclick = () => { histPage++; loadHistory(); };

})();
