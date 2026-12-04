//! Playback control: volume, seek, queue actions, the WebSocket command
//! verb, and the handful of process-level actions (power, restart, backend
//! switch, programme slot override) that do not fit any other topic here.
#![deny(clippy::print_stdout, clippy::print_stderr)]

// Only the power routes use these, and only an appliance build has them.
#[cfg(feature = "appliance")]
use std::time::Duration;

use axum::extract::State;
use axum::http::StatusCode;
#[cfg(feature = "appliance")]
use axum::response::{IntoResponse, Response};

use crate::engine::{Command, Placement};
use crate::output::Volume;

use super::Ui;

/// Master level in dB relative to full scale, `-72.0` to `0.0`.
///
/// Fractional now that the control moves a pixel at a time `[REQ-AUD-156]`: at
/// the top of its travel a pixel is worth less than a hundredth of a dB, so
/// whole decibels would quantise away most of the resolution the curve exists
/// to provide. Rust parses a decimal point locale-independently, so the earlier
/// worry about one crossing a URL does not apply to the parser -- only to
/// anything that might have formatted it, and the browser formats with
/// `toFixed`.
///
/// It becomes an amplitude here, at the edge, so that everything inward of this
/// point -- engine, device, saved state -- speaks in amplitude, which is what
/// multiplies samples, and only the listener's control speaks in dB
/// `[REQ-AUD-154]`.
pub(super) async fn set_volume(
    State(ui): State<Ui>,
    axum::extract::Path(db): axum::extract::Path<f32>,
) -> StatusCode {
    ui.handle.send(Command::SetVolume(Volume::amplitude_at_db(db)));
    let db_path = ui.db.clone();
    let library = ui.library.clone();
    tokio::task::spawn_blocking(move || {
        if let Ok(store) = crate::db::PlayerStore::open_split(&db_path, &library) {
            let active = store.get_active_output();
            let _ = store.save_output_volume(&active, db, false);
        }
    });
    StatusCode::NO_CONTENT
}

/// Start the underrun count again from now `[REQ-VIS-230]`.
///
/// **The counter itself is not reset.** The engine moves a baseline and
/// reports the difference, so whatever wants the whole-process figure can
/// still have it — and a display that has been restarted does not make the
/// player forget it ever glitched.
pub(super) async fn restart_underruns(State(ui): State<Ui>) -> StatusCode {
    ui.handle.send(Command::RestartUnderruns);
    StatusCode::NO_CONTENT
}

/// Move to a point inside the passage that is sounding `[REQ-VIS-225]`.
///
/// **In milliseconds into the passage, not a fraction of it.** The browser
/// knows where it clicked as a proportion of a bar, and could have sent that
/// — but a fraction means nothing without the duration, and the two sides
/// would then have to agree about which duration. The engine owns the span;
/// the browser converts once, here, against the duration it was shown.
pub(super) async fn seek_to(
    State(ui): State<Ui>,
    axum::extract::Path(ms): axum::extract::Path<u64>,
) -> StatusCode {
    let Ok(mut c) = ui.controls.lock() else { return StatusCode::INTERNAL_SERVER_ERROR };
    c.seek_requested = Some((None, ms));
    StatusCode::ACCEPTED
}

/// The same, naming the passage the offset was measured against
/// `[REQ-VIS-225]`.
///
/// A click can race a track change: the browser measured against one
/// passage, and by the time the seek arrives another is on air. Named, the
/// sounding side refuses it rather than moving the wrong passage (review
/// O-01). Still 202: whether it moved is decided on the playback thread,
/// after this has answered.
pub(super) async fn seek_passage(
    State(ui): State<Ui>,
    passage: super::passage_ref::Passage,
    axum::extract::Path((_, ms)): axum::extract::Path<(String, u64)>,
) -> StatusCode {
    let passage = passage.number();
    let Ok(mut c) = ui.controls.lock() else { return StatusCode::INTERNAL_SERVER_ERROR };
    c.seek_requested = Some((Some(passage), ms));
    StatusCode::ACCEPTED
}

/// Set playback tempo in milli-x, clamped to `250..=4000` (`1000` = `1.00x`)
/// `[SPEC-TPL-120]`.
pub(super) async fn set_tempo(
    State(ui): State<Ui>,
    axum::extract::Path(milli): axum::extract::Path<u32>,
) -> StatusCode {
    let milli = milli.clamp(crate::stretch::TEMPO_MIN_MILLI, crate::stretch::TEMPO_MAX_MILLI);
    ui.handle.send(Command::SetTempo(milli));
    StatusCode::ACCEPTED
}

/// Set pitch shift in cents, clamped to `-1200..=1200` (`0` = neutral)
/// `[SPEC-TPL-120]`.
pub(super) async fn set_pitch(
    State(ui): State<Ui>,
    axum::extract::Path(cents): axum::extract::Path<String>,
) -> StatusCode {
    // Not a number is the one thing refused: there is nothing to clamp.
    let Ok(v) = cents.trim().trim_start_matches('+').parse::<i32>() else {
        return StatusCode::BAD_REQUEST;
    };
    let v = v.clamp(crate::stretch::PITCH_MIN_CENTS, crate::stretch::PITCH_MAX_CENTS);
    ui.handle.send(Command::SetPitch(v));
    StatusCode::ACCEPTED
}

/// Mark loop point `A` at `ms` into the current passage `[SPEC-TPL-120]`.
pub(super) async fn set_loop_a(
    State(ui): State<Ui>,
    axum::extract::Path(ms): axum::extract::Path<u64>,
) -> StatusCode {
    ui.handle.send(Command::SetLoopA(ms));
    StatusCode::ACCEPTED
}

/// Mark loop point `B` at `ms` into the current passage `[SPEC-TPL-120]`.
/// The engine owns the rules -- `A` defaults to the start, and a span under
/// the minimum changes nothing `[SPEC-TPL-020]` -- so this only relays.
pub(super) async fn set_loop_b(
    State(ui): State<Ui>,
    axum::extract::Path(ms): axum::extract::Path<u64>,
) -> StatusCode {
    ui.handle.send(Command::SetLoopB(ms));
    StatusCode::ACCEPTED
}

/// Clear any active or half-set `A-B` loop `[SPEC-TPL-120]`.
pub(super) async fn clear_loop(State(ui): State<Ui>) -> StatusCode {
    ui.handle.send(Command::ClearLoop);
    StatusCode::ACCEPTED
}

/// Enqueue a shutdown event at the tail of the queue `[IMPL-QSD-020]`.
///
/// The queue enforces cardinality 0 <= n <= 1; returns 204 No Content on success
/// and 409 Conflict if a shutdown event is already queued.
pub(super) async fn queue_shutdown(State(ui): State<Ui>) -> StatusCode {
    if ui.handle.snapshot().shutdown_queued {
        return StatusCode::CONFLICT;
    }
    ui.handle.send(Command::EnqueueShutdown);
    StatusCode::NO_CONTENT
}

/// Act on a passage's place in the queue `[REQ-VIS-185]`.
///
/// Six verbs on one route, because they are one idea -- where does this go --
/// and splitting them across six routes would spread that idea thin:
///
/// * `now` — to the front, then skip into it. The only one that interrupts.
/// * `next` — after the current passage.
/// * `last` — to the back, behind everything already waiting.
/// * `remove` — out of the queue.
/// * `sooner` / `later` — one place each way, clamped at the ends.
///
/// The first three take a passage from the library; the last three act on one
/// already queued, and need no library read at all.
pub(super) async fn queue_passage(
    State(ui): State<Ui>,
    axum::extract::Path((passages, action)): axum::extract::Path<(String, String)>,
) -> StatusCode {
    // A comma-separated list, so one selected passage and thirty travel the same
    // path `[REQ-VIS-195]`. They must arrive together: three passages sent as
    // three requests and inserted one at a time at the same place come out
    // backwards, which looks like a UI fault and is not.
    // Two identifier spaces meet on this route, and conflating them was a bug
    // `[REQ-VIS-186]`. The verbs that ADD name passages in the library; the
    // verbs that EDIT name entries already in the queue, which is not the same
    // thing the moment a passage appears twice.
    //
    // Editing the queue is a rearrangement, not a lookup: what is named is
    // already there, so none of these touch the database.
    match action.as_str() {
        "remove" => {
            let qids: Vec<u64> =
                passages.split(',').filter_map(|s| s.trim().parse().ok()).collect();
            if qids.is_empty() {
                return StatusCode::NOT_FOUND;
            }
            for qid in qids {
                ui.handle.send(Command::RemoveQueued(qid));
            }
            return StatusCode::NO_CONTENT;
        }
        "sooner" | "later" => {
            let Ok(qid) = passages.trim().parse::<u64>() else {
                return StatusCode::NOT_FOUND;
            };
            let delta = if action == "sooner" { -1 } else { 1 };
            ui.handle.send(Command::ShiftQueued(qid, delta));
            return StatusCode::NO_CONTENT;
        }
        _ => {}
    }
    // Added by uid, so a list carried from another node's page adds the same
    // passages or none `[IMPL-UID-072]`. One that is not a uid refuses the
    // whole list: it is a link built wrongly, not a passage missing here.
    let Some(uids) = passages.split(',').map(|s| crate::db::PassageUid::parse(s.trim())).collect::<Option<Vec<_>>>()
    else {
        return StatusCode::BAD_REQUEST;
    };
    if uids.is_empty() {
        return StatusCode::NOT_FOUND;
    }
    let place = match action.as_str() {
        "now" => Placement::Now,
        "next" => Placement::Next,
        "last" => Placement::Last,
        _ => return StatusCode::NOT_FOUND,
    };
    let db = ui.db.clone();
    let library = ui.library.clone();
    let entries = tokio::task::spawn_blocking(move || {
        let lib = crate::db::Library::open_split(&db, &library).ok()?;
        // Order is the caller's, and it is the order they were looking at.
        // A passage that cannot be read is dropped rather than failing the
        // batch: nineteen passages queued beats none.
        let mut out = Vec::with_capacity(uids.len());
        for id in uids.iter().filter_map(|u| lib.number_of(u).ok().flatten()) {
            if let Ok(mut e) = lib.passage(id) {
                lib.describe(&mut e);
                if let Some(t) = lib.stored_tags(id) {
                    e.naming.apply_tags(t);
                }
                // The listener chose this one directly, not the Program
                // Director `[REQ-VIS-300]` -- the play-frequency panel's
                // own "User" row.
                e.selected_by = Some("user".into());
                out.push(e);
            }
        }
        Some(out)
    })
    .await;
    match entries {
        Ok(Some(v)) if !v.is_empty() => {
            ui.handle.send(Command::EnqueueMany(v, place));
            StatusCode::NO_CONTENT
        }
        _ => StatusCode::NOT_FOUND,
    }
}

/// Choose a programme by hand, or `auto` to revert to time of day
/// `[SPEC-DIR-185]`. Applied by the engine on its next refill, so an override
/// changes what is selected NEXT rather than interrupting what is playing.
/// Make imported music selectable without restarting the player
/// `[IMPL-SUI-075]`.
///
/// Browse reads the library live and sees an import at once; the Program
/// Director does not, because it is loaded once at startup and nothing reloaded
/// it. This asks for a rebuild — it does not perform one. The engine picks the
/// intent up on its next refill and starts only when the queue can afford it,
/// which is why the reply is *accepted* rather than *done*.
pub(super) async fn reload_library(State(ui): State<Ui>) -> StatusCode {
    let Ok(mut c) = ui.controls.lock() else { return StatusCode::INTERNAL_SERVER_ERROR };
    c.reload_requested = true;
    c.reload_status = Some("requested".into());
    StatusCode::ACCEPTED
}

/// Ask for the other backend `[SPEC-BK-030]`.
///
/// Asks; it does not perform. The engine takes the intent on its next pass,
/// where the backends actually live — the same reason `reload_library` is a
/// request. The reply is *accepted*, and what the switch managed to carry
/// appears in `switch_status` a moment later `[SPEC-BK-045]`.
pub(super) async fn switch_backend(
    State(ui): State<Ui>,
    axum::extract::Path(which): axum::extract::Path<String>,
) -> StatusCode {
    if which != "lempi" && which != "mpd" {
        return StatusCode::BAD_REQUEST;
    }
    let Ok(mut c) = ui.controls.lock() else { return StatusCode::INTERNAL_SERVER_ERROR };
    if !c.guest_available {
        return StatusCode::CONFLICT; // nothing to switch to
    }
    c.switch_requested = Some(which);
    c.switch_status = Some("requested".into());
    StatusCode::ACCEPTED
}

/// Hold a programme slot by hand, or `auto` to let time of day choose again
/// `[SPEC-DIR-185]`.
pub(super) async fn set_slot(
    State(ui): State<Ui>,
    axum::extract::Path(id): axum::extract::Path<String>,
) -> StatusCode {
    let new_value = {
        let Ok(mut c) = ui.controls.lock() else { return StatusCode::INTERNAL_SERVER_ERROR };
        if id == "auto" {
            c.manual_slot = None;
            Some(None)
        } else {
            match id.parse::<i64>() {
                Ok(n) if c.slots.iter().any(|p| p.0 == n) => {
                    c.manual_slot = Some(n);
                    Some(Some(n))
                }
                _ => None,
            }
        }
    };
    let Some(new_value) = new_value else { return StatusCode::NOT_FOUND };
    // Persisted so it survives a restart rather than reverting to
    // time-of-day selection every power cycle `[SPEC-DIR-185]`. Best-effort,
    // off the request's own success: a save that fails here costs the choice
    // not surviving the *next* restart, not this one working.
    let db = ui.db.clone();
    let library = ui.library.clone();
    let _ = tokio::task::spawn_blocking(move || match crate::db::PlayerStore::open_split(&db, &library) {
        Ok(store) => {
            if let Err(e) = store.save_manual_slot(new_value) {
                tracing::error!("save manual slot: {e}");
            }
        }
        Err(e) => tracing::error!("save manual slot: {e}"),
    })
    .await;
    StatusCode::NO_CONTENT
}

/// Set this player's profanity tolerance, 0.0 to 1.0 `[SPEC-PTL-010]`.
///
/// For every slot, and this player's alone `[SPEC-PTL-030]`. Taken by the
/// engine on its next refill, and persisted as the held slot is: a save that
/// fails costs the value surviving a restart, said in the log, not this
/// change working.
pub(super) async fn set_profanity_tolerance(
    State(ui): State<Ui>,
    axum::extract::Path(value): axum::extract::Path<String>,
) -> StatusCode {
    let Some(t) = value.parse::<f64>().ok().filter(|v| v.is_finite()) else {
        return StatusCode::BAD_REQUEST;
    };
    let t = crate::director::frequency::ProfanityTolerance::new(t);
    {
        let Ok(mut c) = ui.controls.lock() else { return StatusCode::INTERNAL_SERVER_ERROR };
        c.profanity_tolerance = Some(t);
    }
    let db = ui.db.clone();
    let library = ui.library.clone();
    let _ = tokio::task::spawn_blocking(move || match crate::db::PlayerStore::open_split(&db, &library) {
        Ok(store) => {
            if let Err(e) = store.save_profanity_tolerance(t) {
                tracing::error!("save profanity tolerance: {e}");
            }
        }
        Err(e) => tracing::error!("save profanity tolerance: {e}"),
    })
    .await;
    StatusCode::NO_CONTENT
}

/// Turn this player's Christmas reserve on or off `[SPEC-XMR-080]`: `on` or
/// `off` (or true/false, 1/0).
///
/// This player's alone, and persisted as the tolerance is: a save that fails
/// costs the choice surviving a restart, said in the log, not this change
/// working.
pub(super) async fn set_christmas_reserve(
    State(ui): State<Ui>,
    axum::extract::Path(value): axum::extract::Path<String>,
) -> StatusCode {
    let Some(on) = crate::director::library::parse_switch(&value) else {
        return StatusCode::BAD_REQUEST;
    };
    {
        let Ok(mut c) = ui.controls.lock() else { return StatusCode::INTERNAL_SERVER_ERROR };
        c.christmas_reserve = Some(on);
    }
    let db = ui.db.clone();
    let library = ui.library.clone();
    let _ = tokio::task::spawn_blocking(move || match crate::db::PlayerStore::open_split(&db, &library) {
        Ok(store) => {
            if let Err(e) = store.save_christmas_reserve(on) {
                tracing::error!("save Christmas reserve: {e}");
            }
        }
        Err(e) => tracing::error!("save Christmas reserve: {e}"),
    })
    .await;
    StatusCode::NO_CONTENT
}

/// Choose how this player's Director measures likeness `[SPEC-FDR-012]`:
/// `distance` or `direction`. This player's alone, and persisted as the
/// Christmas switch is.
pub(super) async fn set_director_similarity(
    State(ui): State<Ui>,
    axum::extract::Path(value): axum::extract::Path<String>,
) -> StatusCode {
    let Some(sim) = crate::director::library::parse_similarity(&value) else {
        return StatusCode::BAD_REQUEST;
    };
    {
        let Ok(mut c) = ui.controls.lock() else { return StatusCode::INTERNAL_SERVER_ERROR };
        c.director_similarity = Some(sim);
    }
    let db = ui.db.clone();
    let library = ui.library.clone();
    let _ = tokio::task::spawn_blocking(move || match crate::db::PlayerStore::open_split(&db, &library) {
        Ok(store) => {
            if let Err(e) = store.save_director_similarity(sim) {
                tracing::error!("save likeness switch: {e}");
            }
        }
        Err(e) => tracing::error!("save likeness switch: {e}"),
    })
    .await;
    StatusCode::NO_CONTENT
}

/// Set this player's rank decay `[SPEC-DIR-208]`: a number from 0.85 to
/// 0.98, both included; anything else is refused and changes nothing.
/// Persisted as the switches are.
pub(super) async fn set_rank_decay(
    State(ui): State<Ui>,
    axum::extract::Path(value): axum::extract::Path<String>,
) -> StatusCode {
    let Some(decay) = crate::director::library::parse_rank_decay(&value) else {
        return StatusCode::BAD_REQUEST;
    };
    {
        let Ok(mut c) = ui.controls.lock() else { return StatusCode::INTERNAL_SERVER_ERROR };
        c.rank_decay = Some(decay);
    }
    let db = ui.db.clone();
    let library = ui.library.clone();
    let _ = tokio::task::spawn_blocking(move || match crate::db::PlayerStore::open_split(&db, &library) {
        Ok(store) => {
            if let Err(e) = store.save_rank_decay(decay) {
                tracing::error!("save rank decay: {e}");
            }
        }
        Err(e) => tracing::error!("save rank decay: {e}"),
    })
    .await;
    StatusCode::NO_CONTENT
}

/// `GET /director/similar` `[SPEC-SSD-060]`: whether the recompute is
/// available, how many recordings are rated by hand, and the sentence that
/// says why, for the Settings button.
pub(super) async fn similar_status(State(ui): State<Ui>) -> axum::response::Response {
    // Here rather than at the top, where it is the appliance's alone.
    use axum::response::IntoResponse;
    let db = ui.db.clone();
    let library = ui.library.clone();
    let got = tokio::task::spawn_blocking(move || {
        crate::db::PlayerStore::open_split(&db, &library).map(|s| crate::similar::status(&s))
    })
    .await;
    match got {
        Ok(Ok(status)) => axum::Json(status).into_response(),
        Ok(Err(e)) => (StatusCode::INTERNAL_SERVER_ERROR, e.message().to_string()).into_response(),
        Err(_) => StatusCode::INTERNAL_SERVER_ERROR.into_response(),
    }
}

/// `POST /director/similar/recompute` `[SPEC-SSD-020]`: recompute every
/// recording's similar-song values at the next rebuild. Refused with 409, and
/// the reason, while fewer than the threshold are rated by hand -- the button
/// is disabled then, and a request that gets past it is refused all the same.
pub(super) async fn recompute_similar(State(ui): State<Ui>) -> axum::response::Response {
    // Here rather than at the top, where it is the appliance's alone.
    use axum::response::IntoResponse;
    let db = ui.db.clone();
    let library = ui.library.clone();
    let got = tokio::task::spawn_blocking(move || {
        crate::db::PlayerStore::open_split(&db, &library).map(|s| crate::similar::status(&s))
    })
    .await;
    let status = match got {
        Ok(Ok(s)) => s,
        Ok(Err(e)) => return (StatusCode::INTERNAL_SERVER_ERROR, e.message().to_string()).into_response(),
        Err(_) => return StatusCode::INTERNAL_SERVER_ERROR.into_response(),
    };
    if !status.available {
        return (StatusCode::CONFLICT, status.explain).into_response();
    }
    let Ok(mut c) = ui.controls.lock() else { return StatusCode::INTERNAL_SERVER_ERROR.into_response() };
    c.similar_recompute_requested = true;
    c.reload_requested = true;
    c.reload_status = Some("requested".into());
    StatusCode::ACCEPTED.into_response()
}

/// Where the audio is actually going `[PI3-API-020]`.
///
/// On demand rather than in the state snapshot: it costs a subprocess, and the
/// settings panel is the only thing that needs it.
///
/// Also says whether the player is playing into it, which is what lets
/// `lempi-speaker` count time *heard* on a speaker rather than time connected
/// to one `[PI3-AIM-130]`. The live state rides the websocket, and a shell
/// script has no business holding one open.
pub(super) async fn audio_sink(State(ui): State<Ui>) -> axum::Json<serde_json::Value> {
    let mut v = serde_json::to_value(crate::sink::current()).unwrap_or_default();
    v["playing"] = serde_json::Value::Bool(ui.handle.snapshot().playing);
    axum::Json(v)
}

/// Restart the player, without restarting the machine `[REQ-VIS-250]`.
///
/// **Several settings only take effect at startup**, because what they change
/// is read once: cue tracks are mapped when the guest is attached
/// `[REQ-VIS-205]`, and the Director builds its pool from the library as it
/// stands. Telling a listener to "restart the player" on an appliance whose
/// only interface is this page previously meant an SSH session or the plug.
///
/// The same first step as a shutdown, and for the same reason: the resume
/// point is otherwise written on an interval `[REQ-VIS-155]`, so a deliberate
/// restart would still lose up to that much position — in exactly the case
/// somebody took care over.
///
/// **202, not 204.** The service is about to be stopped by the thing it is
/// asking, so this reply cannot honestly claim the restart finished
/// `[PI3-API-030]`.
#[cfg(feature = "appliance")]
pub(super) async fn restart_player(State(ui): State<Ui>) -> Response {
    ui.handle.send(Command::Persist);
    tokio::time::sleep(Duration::from_millis(400)).await;

    // `restart` rather than `stop` then `start`: systemd owns the ordering,
    // and this process does not survive to run a second command anyway.
    match std::process::Command::new("sudo")
        .arg("-n")
        .arg("systemctl")
        .arg("restart")
        .arg("lempi")
        .spawn()
    {
        Ok(_) => (
            StatusCode::ACCEPTED,
            "restarting; the page will reconnect on its own in a few seconds",
        )
            .into_response(),
        Err(e) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            format!("could not restart: {e}"),
        )
            .into_response(),
    }
}

/// Shut the appliance down gracefully `[PI5-PWR-010]`.
///
/// An appliance whose only interface is a web page has no other way to be
/// turned off, and pulling its power is how an SD card is corrupted and how a
/// database is left mid-write. This exists so that stops being the only option.
///
/// Three steps, in order, and the first is the one a bare `poweroff` misses:
///
/// 1. **Write the resume point now.** It is otherwise saved on an interval
///    `[REQ-VIS-155]`, so a deliberate shutdown would still lose up to that
///    much position -- in exactly the case someone took care over.
/// 2. **Hand off to systemd**, which stops the services and unmounts, rather
///    than cutting power under a live filesystem.
/// 3. **Answer 202, not 204.** The request is accepted; whether the machine
///    completes it is not something this reply can honestly claim, since the
///    process making it is about to be stopped.
#[cfg(feature = "appliance")]
pub(super) async fn power_off(State(ui): State<Ui>) -> Response {
    ui.handle.send(Command::Persist);
    // Long enough for the engine to take the command off the channel and write
    // one row; short enough that a person does not wonder if the click landed.
    tokio::time::sleep(Duration::from_millis(400)).await;

    // Detached, and deliberately not awaited: systemd stops this very service
    // as part of the transition, so waiting for the child to exit would mean
    // waiting to be killed.
    match std::process::Command::new("sudo")
        .arg("-n")
        .arg("systemctl")
        .arg("poweroff")
        .spawn()
    {
        Ok(_) => (
            StatusCode::ACCEPTED,
            "shutting down; wait for the light to go out before pulling power",
        )
            .into_response(),
        Err(e) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            format!("could not begin shutdown: {e}"),
        )
            .into_response(),
    }
}

/// Controls are named rather than numbered so the wire stays readable and an
/// unknown name is a clean 404 rather than a silently wrong action.
pub(super) async fn command(
    State(ui): State<Ui>,
    axum::extract::Path(name): axum::extract::Path<String>,
) -> StatusCode {
    let h = &ui.handle;
    match name.as_str() {
        "play" => h.send(Command::Play),
        "pause" => h.send(Command::Pause),
        "toggle" => h.send(Command::TogglePlayPause),
        // The passage editor pausing the player so only its preview sounds
        // `[SPEC-SUI-217]`: not a person's Pause, so a Pause slot does not
        // remember it as one `[SPEC-PAU-030]`.
        "editor-pause" => h.send(Command::AutoPause),
        "skip" => h.send(Command::Skip),
        // Asked, not sent: the history row is resolved against the library
        // on the playback thread, which also refuses it there when Rew is
        // disabled `[SPEC-REW-010]`, `[SPEC-REW-060]`. Hence accepted, not
        // done.
        "rew" => {
            let Ok(mut c) = ui.controls.lock() else { return StatusCode::INTERNAL_SERVER_ERROR };
            c.rewind_requested = true;
            return StatusCode::ACCEPTED;
        }
        // Named rather than folded into a settings write because it is an
        // action with an audible consequence, not a stored preference: the
        // speaker panel calls it after changing the default sink, without
        // which the change is silent `[PI3-API-010]`.
        "reopen-output" => h.send(Command::ReopenOutput),
        // Deliberately no "stop": there are two states [REQ-AUD-142].
        _ => return StatusCode::NOT_FOUND,
    }
    StatusCode::NO_CONTENT
}

