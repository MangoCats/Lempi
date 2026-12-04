// The Programme page [SPEC-PGM-400]: edit the programme this node runs, and
// save it under its own name or as a new programme [SPEC-PGM-405].
//
// Words per SPEC023 [ENT-PROGRAMME-010]: the programme is the whole day, a
// time slot one timed part of it, a seed a recording that sets a slot's
// sound. The page holds one working copy and sends it whole; the player
// checks it and answers with the programme as saved, or a sentence saying
// why not.
(() => {
  const $ = id => document.getElementById(id);
  Lempi.startBare();

  let saved = null;    // the programme as the player last answered
  let work = null;     // the copy being edited

  const clone = v => JSON.parse(JSON.stringify(v));
  const changed = () => saved && JSON.stringify(payload(work)) !== JSON.stringify(payload(saved));
  // What is sent: the slots as edited, each seed by its recording id.
  const payload = (p, name) => ({
    name: name !== undefined ? name : (p.name || '').trim() || null,
    slots: p.slots.map(s => ({ id: s.id ?? null, name: s.name, start: s.start || null,
                               seeds: s.seeds.map(x => x.mbid), pause: Boolean(s.pause) })),
  });

  const note = (text, kind) => { const n = $('note'); n.textContent = text; n.className = 'note ' + (kind || ''); };

  const status = p => {
    const named = p.name ? `${p.name}` : 'Not named yet';
    const where = p.source === 'hub' && p.hub_version != null
      ? `the household's version ${p.hub_version}`
      : 'this node\'s own';
    return `${named} · ${where} · ${p.slots.length} time slot${p.slots.length === 1 ? '' : 's'}`;
  };

  const seedText = s => {
    if (!s.title) return s.mbid;
    return [s.title, s.artist, s.album].filter(Boolean).join(' — ');
  };

  // The range a slot is on air for, from the times as edited now.
  const ranges = slots => {
    const starts = slots.map(s => s.start).filter(Boolean).sort();
    return s => {
      if (!s.start) return 'needs a start time';
      if (starts.length < 2) return `from ${s.start}, all day`;
      const i = starts.indexOf(s.start);
      return `${s.start} – ${starts[(i + 1) % starts.length]}`;
    };
  };

  const button = (label, title, fn) => {
    const b = document.createElement('button');
    b.type = 'button'; b.textContent = label; if (title) b.title = title;
    b.onclick = fn; return b;
  };

  function render() {
    $('pname').value = work.name || '';
    $('status').textContent = status(saved);
    const box = $('slots');
    box.replaceChildren();
    const range = ranges(work.slots);
    if (!work.slots.length) {
      const p = document.createElement('p');
      p.className = 'empty';
      p.textContent = 'No time slots: the player chooses with no programme to steer it.';
      box.appendChild(p);
    }
    work.slots.forEach((s, i) => {
      const card = document.createElement('div');
      card.className = 'card';
      const head = document.createElement('div');
      head.className = 'slot-head';
      const name = document.createElement('input');
      name.className = 'slot-name'; name.value = s.name; name.placeholder = 'time slot name';
      name.oninput = () => { s.name = name.value; touched(); };
      // A 24-hour text field, not `type=time`: a browser's time picker
      // follows its locale and showed "04:00 AM" above a range reading
      // "04:00 – 05:30". The player tidies "5:30" into "05:30".
      const start = document.createElement('input');
      start.className = 'slot-start'; start.value = s.start || '';
      start.placeholder = 'HH:MM'; start.inputMode = 'numeric'; start.maxLength = 5;
      start.title = 'When it comes on air, 24-hour; every time slot needs one';
      // A slot an older build left without a start is listed so it can be
      // given one: until it is, the programme cannot be saved, and the
      // player does not put it on air [ENT-SLOT-010].
      start.required = true;
      const missing = () => start.classList.toggle('missing', !start.value.trim());
      missing();
      start.oninput = missing;
      start.onchange = () => { s.start = start.value.trim() || null; touched(true); };
      // A Pause slot [SPEC-PAU-010]: the player pauses while it is on air.
      // Ticking it on a slot with no name yet names it -- "Pause", or
      // "Pause HH:MM" once a slot is already called that [SPEC-PAU-050].
      const pauseBox = document.createElement('label');
      pauseBox.className = 'slot-pause';
      pauseBox.title = "Pause the player from this slot's start until the next music slot; " +
                       'it plays again then if it was playing when the pause began';
      const pause = document.createElement('input');
      pause.type = 'checkbox'; pause.checked = Boolean(s.pause);
      pause.onchange = () => {
        s.pause = pause.checked;
        if (s.pause && !s.name.trim()) {
          const taken = work.slots.some(o => o !== s && o.name.trim().toLowerCase() === 'pause');
          s.name = taken ? `Pause ${s.start || ''}`.trim() : 'Pause';
        }
        touched(true);
      };
      pauseBox.append(pause, ' Pause');
      head.append(name, start, pauseBox, button('Remove', 'Remove this time slot', () => {
        work.slots.splice(i, 1); touched(true);
      }));
      const r = document.createElement('div');
      r.className = 'range';
      r.textContent = range(s) + (s.pause ? ' · paused' : '');
      card.classList.toggle('pause', Boolean(s.pause));
      const ol = document.createElement('ol');
      ol.className = 'seeds';
      if (!s.seeds.length) {
        const li = document.createElement('li');
        li.className = 'empty';
        // A Pause slot needs none: if someone presses Play while it is on
        // air, the slot before it with seeds shapes what plays [SPEC-PAU-040].
        li.textContent = s.pause ? 'no seeds: if Play is pressed, the seeds of the slot before it are used'
                                 : 'no seeds';
        ol.appendChild(li);
      }
      // A slot's seeds are a set: the player never reads their order
      // [SPEC-PGM-115], so there is nothing to move, only to add or remove.
      s.seeds.forEach((seed, j) => {
        const li = document.createElement('li');
        const t = document.createElement('span');
        t.textContent = seedText(seed);
        if (seed.title) t.title = seed.mbid;
        li.append(t);
        // A seed with no flavor shapes nothing: the Director passes it over
        // and the slot is shaped by its other seeds [SPEC-DIR-142].
        if (seed.has_flavor === false) {
          const flag = document.createElement('span');
          flag.className = 'no-flavor';
          flag.textContent = 'no flavor: shapes nothing';
          flag.title = 'This recording has no flavor yet, so it cannot say what the slot sounds like. '
                     + 'The Director passes it over; the slot is shaped by its other seeds.';
          li.append(' ', flag);
        }
        li.append(button('✕', 'Remove this seed', () => { s.seeds.splice(j, 1); touched(true); }));
        ol.appendChild(li);
      });
      card.append(head, r, ol, seedSearch(s));
      box.appendChild(card);
    });
    buttons();
  }

  // "Add a seed…" under a time slot [SPEC-PGM-420]: search the library by
  // title or artist and pick a recording. It joins the slot's seeds in the
  // working copy, saved with everything else.
  function seedSearch(slot) {
    const wrap = document.createElement('div');
    wrap.className = 'seed-add';
    const open = button('Add a seed…', 'Find a recording by title or artist', () => {
      open.hidden = true; form.hidden = false; input.focus();
    });
    const form = document.createElement('div');
    form.hidden = true;
    const input = document.createElement('input');
    input.type = 'search'; input.placeholder = 'title or artist'; input.autocomplete = 'off';
    const close = button('Done', null, () => { form.hidden = true; open.hidden = false; input.value = ''; list.replaceChildren(); });
    const list = document.createElement('ul');
    list.className = 'seed-results';
    let timer = 0, asked = 0;
    input.oninput = () => {
      clearTimeout(timer);
      timer = setTimeout(async () => {
        const q = input.value.trim();
        const mine = ++asked;
        if (q.length < 2) { list.replaceChildren(); return; }
        const r = await fetch(`/programme/search?q=${encodeURIComponent(q)}`).catch(() => null);
        if (mine !== asked) return; // a later keystroke has asked since
        list.replaceChildren();
        if (!r || !r.ok) { list.append(Object.assign(document.createElement('li'), { textContent: 'The search did not answer.' })); return; }
        const rows = await r.json();
        if (!rows.length) { list.append(Object.assign(document.createElement('li'), { textContent: 'Nothing found.', className: 'empty' })); return; }
        for (const c of rows) {
          const li = document.createElement('li');
          const t = document.createElement('span');
          t.textContent = seedText(c);
          if (c.has_flavor === false) t.textContent += ' (no flavor: would shape nothing)';
          const already = slot.seeds.some(x => x.mbid === c.mbid);
          const add = button(already ? 'added' : 'Add', null, () => {
            if (!slot.seeds.some(x => x.mbid === c.mbid)) {
              slot.seeds.push({ mbid: c.mbid, title: c.title, artist: c.artist, album: c.album,
                                has_flavor: c.has_flavor });
            }
            add.disabled = true; add.textContent = 'added';
            refreshSeeds();
          });
          add.disabled = already;
          li.append(t, add);
          list.appendChild(li);
        }
      }, 250);
    };
    form.append(input, close, list);
    wrap.append(open, form);
    return wrap;
  }

  // Redraw after a seed is added from a search, keeping that search open:
  // a full render would close it under the person's finger.
  function refreshSeeds() {
    const open = [...document.querySelectorAll('.seed-add')].map(w => {
      const f = w.querySelector('div');
      return f && !f.hidden ? w.querySelector('input').value : null;
    });
    render();
    document.querySelectorAll('.seed-add').forEach((w, i) => {
      if (open[i] == null) return;
      w.querySelector('button').click();
      const input = w.querySelector('input');
      input.value = open[i];
      input.dispatchEvent(new Event('input'));
    });
  }

  // `redraw`: a change that moves ranges or rows; typing in a name does not.
  function touched(redraw) {
    note('');
    if (redraw) render(); else buttons();
  }
  function buttons() {
    const c = changed();
    $('save').disabled = !c;
    $('discard').disabled = !c;
  }

  async function load() {
    const r = await fetch('/programme/current').catch(() => null);
    if (!r || !r.ok) { note('The player did not answer; reload to try again.', 'bad'); return; }
    saved = await r.json();
    work = clone(saved);
    render();
  }

  async function save(name) {
    const r = await fetch('/programme/current', {
      method: 'POST', headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify(payload(work, name)),
    }).catch(() => null);
    if (!r) { note('The player did not answer; nothing was saved.', 'bad'); return false; }
    if (!r.ok) { note(await r.text() || `Not saved (${r.status}).`, 'bad'); return false; }
    saved = await r.json();
    work = clone(saved);
    render();
    note('Saved. The player takes the new time slots at its next choice.', 'good');
    return true;
  }

  $('pname').oninput = () => { work.name = $('pname').value; touched(); };
  $('addslot').onclick = () => {
    work.slots.push({ id: null, name: '', start: null, seeds: [] });
    touched(true);
    const names = document.querySelectorAll('.slot-name');
    if (names.length) names[names.length - 1].focus();
  };
  $('save').onclick = () => save();
  $('discard').onclick = () => { work = clone(saved); note(''); render(); };

  // Saving as a new programme: the one this node ran stays as it was
  // wherever else it lives -- the household's copy above all -- and this
  // node now runs the new one [SPEC-PGM-405].
  $('saveas').onclick = () => {
    $('newname').hidden = false;
    $('newnameinput').value = '';
    $('newnameinput').focus();
  };
  $('newnamecancel').onclick = () => { $('newname').hidden = true; };
  $('newnamesave').onclick = async () => {
    const n = $('newnameinput').value.trim();
    if (!n) { note('A new programme needs a name.', 'bad'); return; }
    const was = (saved.name || '').trim().toLowerCase();
    if (was && n.toLowerCase() === was) {
      note(`That is the name it already has; use Save to keep it as ${saved.name}.`, 'bad');
      return;
    }
    if (await save(n)) $('newname').hidden = true;
  };

  // ---- the hub's programme, waiting [SPEC-PGM-410] -----------------------
  // What a replacement would change, slot by slot, read against what this
  // node runs now. Seeds are a set [SPEC-PGM-115], so a slot's change is
  // counted in seeds gained and lost, never in their order.
  async function arriving() {
    let got;
    try {
      const r = await fetch('/programme/pending', { cache: 'no-store' });
      if (!r.ok) return;
      got = await r.json();
    } catch (e) {
      return;
    }
    const p = got.pending;
    $('arriving').hidden = !p || p.kept;
    if (!p || p.kept) return;
    $('arriving-q').textContent =
      `The household sent ${p.name} (version ${p.hub_version}). Replace this node's programme?`;
    const key = s => s.name.trim().toLowerCase();
    const now = new Map(got.current.slots.map(s => [key(s), s]));
    const sent = new Map(p.slots.map(s => [key(s), s]));
    const lines = [];
    for (const s of p.slots) {
      const o = now.get(key(s));
      if (!o) {
        lines.push(`${s.name}: new${s.pause ? ' Pause slot' : ''}, from ${s.start || '(no start yet)'}, ` +
                   `${s.seeds.length} seed(s)`);
        continue;
      }
      const parts = [];
      if (Boolean(o.pause) !== Boolean(s.pause)) parts.push(s.pause ? 'becomes a Pause slot' : 'plays music again');
      if ((o.start || null) !== (s.start || null)) parts.push(`starts ${s.start || '(no start yet)'} instead of ${o.start || '(none)'}`);
      const gained = s.seeds.filter(m => !o.seeds.includes(m)).length;
      const lost = o.seeds.filter(m => !s.seeds.includes(m)).length;
      if (gained) parts.push(`${gained} seed(s) added`);
      if (lost) parts.push(`${lost} seed(s) removed`);
      lines.push(`${s.name}: ${parts.length ? parts.join(', ') : 'unchanged'}`);
    }
    for (const o of got.current.slots) {
      if (!sent.has(key(o))) lines.push(`${o.name}: removed`);
    }
    const ul = $('arriving-diff');
    ul.textContent = '';
    for (const t of lines) {
      const li = document.createElement('li');
      li.textContent = t;
      ul.appendChild(li);
    }
    const answer = async replace => {
      const r = await fetch('/programme/pending/answer', {
        method: 'POST',
        headers: { 'Content-Type': 'application/json' },
        body: JSON.stringify({ fingerprint: p.fingerprint, replace }),
      });
      if (!r.ok) { note(await r.text(), 'bad'); return; }
      location.reload();
    };
    $('arriving-replace').onclick = () => answer(true);
    $('arriving-keep').onclick = () => answer(false);
  }

  load();
  arriving();
})();
