# SPEC061: Travel Wi-Fi Failover and Hotspot Pivot

**Design Specification — Tier 2 · written 2026-10-07, updated 2026-10-25 · built 2026-10-07 (`88e249a`); on request since 2026-10-25 · autonomous off-infrastructure access point failover, standalone offline operation, and in-browser hotspot pivot**

When a Lempi appliance travels outside its home network, it loses infrastructure Wi-Fi association. This specification defines the local access point (`lempi-ap`) -- autonomous failover until 2026-10-25, on request since `[SPEC-WFO-090]` -- establishes first-class standalone offline operation (Approach 1), and provides an in-browser pivot mechanism (Approach 3D) to transfer the appliance onto a mobile hotspot or venue network with confirm-or-revert safety.

> **Related:** [SPEC034](SPEC034-wifi-configuration.md) `[SPEC-WIFI-010..050]` (Wi-Fi config, confirm-or-revert, port 80 listener) · [SPEC050](SPEC050-node-discovery.md) `[SPEC-DSC-010..020]` (UDP node discovery) · [SPEC051](SPEC051-trusted-networks.md) `[SPEC-TN-020]` (network trust boundaries) · [SPEC052](SPEC052-web-access-guard.md) `[SPEC-WAG-020]` (host allowance on LAN/AP) · [REQ003](REQ003-audio-playback.md) `[REQ-AUD-150]` (Bluetooth audio coexistence) · [IMPL022](../IMPL022-travel-wifi-failover.md) (implementation plan)

---

## 1. Requirements

**`[REQ-WFO-010]` The access point on request.**
With no Wi-Fi link, the appliance MUST bring up its internal access point (`lempi-ap`) when the listener asks -- the speaker's Left key, or a screen's button -- without manual console interaction, and MUST NOT bring it up otherwise, except on a node where nobody could ask `[SPEC-WFO-090]`. Bringup MUST be standing and MUST NOT schedule an automatic revert timer. *Until 2026-10-25 it was automatic, after 45 s of boot and 30 s without a link; an access point on the radio a speaker's audio shares is now up only while someone wants it* [PI031](../../LempiPi/PI031-settling-the-shared-radio.md).

**`[REQ-WFO-020]` Standalone offline operation (Approach 1).**
A listener joining `lempi-ap` MUST be able to operate the player entirely offline. Full playback, catalog browsing, volume adjustments, and queue management MUST succeed with zero internet access, zero external app installation, and zero obligation to pivot.

**`[REQ-WFO-030]` In-browser hotspot pivot (Approach 3D).**
When operating in AP mode, the web interface MUST provide an accessible pivot workflow enabling the user to configure and connect to a mobile hotspot or venue Wi-Fi, supporting both scanned networks and manual SSID entry for single-phone hotspot scenarios.

**`[REQ-WFO-040]` Confirm-or-revert connection safety.**
Every pivot attempt MUST be protected by an automatic OS-level timer `[SPEC-WIFI-010]`. Pending confirmation state MUST persist across browser disconnections and page reloads. If unconfirmed within the timeout, the player MUST revert to `lempi-ap` without poisoning `lempi-ap`'s autoconnect settings.

**`[REQ-WFO-050]` RF coexistence and audio stream preservation.**
Wi-Fi scanning and mode switching MUST NEVER run periodically in the background while Bluetooth A2DP audio is streaming, preventing buffer underruns and acoustic stutter `[PI012]`.

---

## 2. Autonomous Failover Timing & State Machine

**`[SPEC-WFO-010]` The Wi-Fi keeper's tick.**
The keeper (`lempi-wifi-failover`, every 20 s from 20 s after boot) evaluates NetworkManager's state:
1. **Radio State Guard**: If Wi-Fi is soft-blocked via `rfkill` (`radio wlan off`), the keeper exits immediately (`0`) to honor operator intent.
2. **In-Flight Revert Guard**: If an active `lempi-revert-*.timer` is running, a user-directed network switch is underway; the keeper exits immediately (`0`) and defers to the revert timer.
3. **On the access point**: its clients and the way home are watched `[SPEC-WFO-080]`.
4. **On a network**: held after 30 s, no roaming and no background scans `[PI3-AIM-160]`.
5. **No link**: the LED shows its no-link brightness `[PI3-LED-020]`; nothing is started, except as `[SPEC-WFO-090]` allows. `lempi-btctl ap-failover` still writes the scoped `dnsmasq` configuration and brings up `lempi-ap` without the 5-minute self-destruct timer interactive `ap-start` schedules.

**`[SPEC-WFO-020]` Access point network topology.**
When `lempi-ap` is activated by failover:
- SSID defaults to `Lempi` (or configured override), WPA-PSK defaults to `Lempi321` `[SPEC-WIFI-040]`.
- Static IP: `10.42.0.1/24` on `wlan0`.
- DHCP & DNS: NetworkManager's scoped `dnsmasq` serves IP leases and maps `lempi` and `lempi.lan` to `10.42.0.1` `[SPEC-WIFI-030]`.
- Web Endpoints: Served concurrently on port `5720` and port `80` (`http://lempi/` or `http://10.42.0.1/`) via `CAP_NET_BIND_SERVICE` `[SPEC-WIFI-050]`.
- Physical Status: ACT LED indicates radio status via `lempi-btctl led wifi` `[PI3-LED-010]`; in its `on` mode, a second brightness with no link at all `[PI3-LED-020]`.

---

## 3. Standalone Offline Operation (Approach 1)

**`[SPEC-WFO-030]` Offline web UI state and mobile routing guidance.**
When accessed over `lempi-ap`, the web skin:
1. Detects AP mode (`active_connection == "lempi-ap"` via `GET /wifi/known`).
2. Renders an **Offline Player** status banner:
   - Identifies active output (Hardware DAC or Bluetooth speaker).
   - Informs the listener that playback is operating entirely from local storage.
3. Displays mobile data routing guidance:
   - Explains that modern phones (especially Android) may route browser traffic over cellular data when a Wi-Fi link lacks WAN internet. If the page fails to open or disconnects, the user is advised to temporarily disable mobile data or accept "Stay connected without internet".
   - Highlights that `http://10.42.0.1` or `http://lempi` on port 80 avoids typing port numbers `[SPEC-WIFI-050]`.
4. Leaves the full player controls (library, albums, playback, volume) immediately accessible without modal gates.

**`[SPEC-WFO-040]` Stopping at Approach 1.**
The user is under no obligation to configure further networking. The appliance remains in AP mode indefinitely while power is maintained, providing complete offline playback capabilities.

---

## 4. In-Browser Hotspot Pivot (Approach 3D)

**`[SPEC-WFO-050]` Scan and manual selection.**
When the user chooses to pivot to a mobile hotspot or venue Wi-Fi:
1. **Multi-device / Venue Path**: User taps **"Pivot to Hotspot / Wi-Fi"**; the UI triggers `GET /wifi/scan` on demand and lists nearby SSIDs.
2. **Single-Phone Hotspot Path**: A smartphone cannot broadcast a Wi-Fi hotspot while joined to `lempi-ap`. The UI provides an **"Enter manually"** option allowing the user to pre-fill their hotspot SSID and passphrase *before* enabling the hotspot on their phone.
3. Periodic polling is prohibited to protect audio buffers `[SPEC-WFO-070]`.

**`[SPEC-WFO-060]` Pivot handshake, reload persistence, and reachability.**
1. User submits network credentials via `POST /wifi/connect`.
2. The server writes transition state to `/run/lempi/wifi_pending` and schedules the hard revert timer (`systemd-run --unit=lempi-revert-<id> --on-active=3min /usr/local/bin/lempi-wifi-revert lempi-ap <target>`) `[SPEC-WIFI-010]`.
3. If the switch reverts, `lempi-wifi-revert` restores `lempi-ap` but MUST NOT set `autoconnect yes` on `lempi-ap`.
4. **Reachability on Pivot Networks**:
   - *Direct IP Access*: On a phone hotspot, Lempi is a DHCP client and no longer runs the subnet's DNS server; `.lan` will not resolve. On iOS Hotspot (`172.20.10.x`), Lempi is typically `.2`. On Android, the IP is shown in Hotspot Connected Devices. Lempi's port 80 listener (`http://<ip>/`) allows direct connection without port numbers.
   - *Application Discovery*: Lempi native apps discover the player directly via UDP broadcast on port 13492 `[SPEC-DSC-010]` without DNS.
   - *Screen-Equipped Nodes*: Appliances with a display (e.g. framebuffer [SPEC036](SPEC036-framebuffer-touch-ui.md) or OLED) render the newly acquired IP address and network name directly on screen.
   - *Public/Hotel Client Isolation*: On venue Wi-Fi with client isolation, inter-device traffic is blocked; the user cannot reach Lempi, and the 3-minute revert timer safely restores `lempi-ap` (where Approach 1 applies).
5. **Stateful Reload Confirmation (`GET /wifi/pending`)**:
   - When the user reconnects on the new network and loads the page, `skin.js` queries `GET /wifi/pending`.
   - The UI immediately restores the **"Keep this network?"** confirmation banner with live remaining seconds. Tapping **"Keep Network"** calls `POST /wifi/confirm/:change_id`, which removes `/run/lempi/wifi_pending` and cancels the revert timer.

---

## 5. RF Coexistence & Return to Infrastructure

**`[SPEC-WFO-070]` Audio stream RF protection.**
Wi-Fi scanning aggressively hops all 2.4 GHz channels, creating heavy RF contention with active Bluetooth A2DP audio streams `[PI012]`:
- Before invoking `nmcli dev wifi list --rescan yes`, the helper/service layer checks whether Bluetooth audio is actively streaming via `lempi_routed()` (querying `http://localhost:5720/audio/sink`) or player session state.
- If audio is streaming to a Bluetooth sink, the helper passes `--rescan no` to return cached BSSID results without forcing off-channel radio hops. Unsolicited background scans while playing are strictly prohibited.

**`[SPEC-WFO-080]` Return-to-home infrastructure hysteresis.**
When the appliance returns to its home network:
1. **Reboot Path**: On power cycle, known autoconnect profiles are joined as usual; the access point does not start by itself `[SPEC-WFO-090]`.
2. **Runtime Manual Path**: User can tap **"Stop AP, return to Wi-Fi"** (`POST /wifi/ap/stop`), which reconnects to preferred known networks. *Until 2026-10-10 it never could: it looked for type `wifi`, which terse nmcli never prints `[PI3-FOUND-800]`. Nor did it record its change where the page reloaded at home looks for one, so a good return would have reverted to the access point five minutes later, with no banner to confirm it; it does now.*
3. **Idle Return (built 2026-10-10)**: while `lempi-ap` is up, the failover keeper counts its associated client stations (`iw dev wlan0 station dump`) and logs each change — the record of when anyone joined or left [PI028](../../LempiPi/PI028-started-before-its-audio.md). With no clients, the way home is `[SPEC-WFO-085]`'s. Not conditioned on idle audio, as first written: an appliance that plays all day never is.

**`[SPEC-WFO-085]` The way home: the speaker's key, or the keeper's backoff.** Decided by the maintainer 2026-10-10, on the reasoning that a Bluetooth speaker usually means a battery, and a wired one mains power:

- **A Bluetooth speaker connected — the listener's way.** The speaker's Left key (previous track), reserved for a "like" on a network `[PI3-ROCKER-010]`, means "I'm home" while the access point is up. The player runs `lempi-btctl ap-request`, which is `ap-return` there, off its input thread. The keeper tries nothing itself: a try is a switch on the one radio the speaker's audio shares `[SPEC-WFO-070]`.
- **No speaker connected — the keeper's way.** After 90 s with no clients it tries; each failure doubles the wait (3, 6, 12 min) to 15 min at most, and a client resets it.
- **`ap-return`** refuses while a client is on the access point, prints `{"trying":true}` the moment it starts the switch, waits 15 s at most (every try takes the access point off the air for that long), and puts the access point straight back if the known network does not answer. No confirm-or-revert timer: nobody is there to confirm.
- **Cues**, because the speaker has no screen: a soft click when a try starts, two rising notes when it reaches home, one low note when it does not. Nothing for a press refused — then the key did nothing. Laid over the output in the device callback, at the listener's volume, so they are heard at once, over the music or a pause, and never pass through the ring or the history.
- A speaker that powers the Pi has a third way already: off and on is a reboot, and the boot path goes home first (item 1).

**`[SPEC-WFO-090]` The access point only on request.** Decided by the maintainer 2026-10-25 [PI031](../../LempiPi/PI031-settling-the-shared-radio.md): an access point broadcasts on the one radio a speaker's audio shares, so it runs only while someone wants it.
- **Asked for** by the speaker's Left key, or fbui's **WI-FI** on its Settings page `[SPEC-FBUI-120]`, both through `lempi-btctl ap-request`: with no link it prints `{"trying":true}`, asks for the known network by name `[SPEC-WFO-095]`, and only if that does not answer within 15 s brings up `lempi-ap` standing, as `ap-failover`; on the access point it is `ap-return`; on a network, or while one is being joined, it refuses, and the key stays silent. The cues are `[SPEC-WFO-085]`'s: a click, then two rising notes when it did what was asked, one low note when it did not.
- **Shown** by the LED's no-link brightness `[PI3-LED-020]`, and by the button's label.
- **Except where nobody could ask.** A node with no paired speaker -- no paired device offering an Audio Sink; a paired phone or keyboard has no Left key -- has no key to press and no audio sharing the radio; brought to a new home, it would be unreachable short of rewriting its card. After 75 s with no link and no paired speaker, and not while a network is being joined, the keeper brings up `lempi-ap` itself, as `[SPEC-WFO-010]` always did.

**`[SPEC-WFO-095]` A lost link is asked for again, by name.** NetworkManager does not retry a connection it failed for want of a password, and a driver that refuses a key mid-handshake fails exactly that way. Measured on lp3-wifi 2026-10-27: the router dropped the link (reason 7), the re-association's key was refused by the driver (`key not allowed`, with a `cfg80211` warning), NetworkManager took it as a wrong password, and with no agent to ask it marked `MangoCats-g` failed and never tried again -- two hours off the network, the password stored and right, until a reboot. Asking for the connection by name uses the stored password.
- **The keeper asks** (`lempi-btctl wifi-rejoin`) from a plain `disconnected`, never while a network is being joined: first after 60 s, so NetworkManager's own retries of an ordinary drop come first, then on a doubling wait to 15 min at most. A paired speaker does not stop it; the speaker decides only whether the access point may start by itself. Each ask is an association on the radio a speaker's audio may share, which is what the backoff bounds; with no link NetworkManager scans on its own anyway.
- **The button and the key ask too**, by `ap-request` above, so a person need not wait for the keeper.

---

## 6. Traceability Summary

- Reference `[REQ-WFO-010]`: The access point on request (`lempi-btctl ap-request`, `avrcp.rs`, `fbui.rs`)
- Reference `[REQ-WFO-020]`: First-class standalone offline operation (Web UI / `skin.js`)
- Reference `[REQ-WFO-030]`: In-browser hotspot pivot workflow with manual SSID entry (`player/src/web/wifi.rs`)
- Reference `[REQ-WFO-040]`: Confirm-or-revert pivot safety net without autoconnect poisoning (`lempi-wifi-revert`)
- Reference `[REQ-WFO-050]`: Suppress active rescan during BT audio (`lempi-btctl` / WirePlumber)
- Reference `[SPEC-WFO-010]`: The keeper's tick: rfkill/revert guards, the access point watched, a link held, the LED (`lempi-wifi-failover`)
- Reference `[SPEC-WFO-020]`: Fallback AP topology (`10.42.0.1`, port 80/5720, ACT LED) (`lempi-btctl` / `dnsmasq`)
- Reference `[SPEC-WFO-030]`: Offline UI banner & mobile routing advisory (`skin.html` / `skin.js`)
- Reference `[SPEC-WFO-040]`: Permanent stop-at-Approach-1 capability (Web UI)
- Reference `[SPEC-WFO-050]`: On-demand scan & manual SSID pivot selection (`skin.js`)
- Reference `[SPEC-WFO-060]`: Pivot handshake, IP discovery, reload persistence, and 3-min revert (`lempi-wifi-revert`)
- Reference `[SPEC-WFO-070]`: RF scan suppression during active playback via `lempi_routed` (`lempi-btctl`)
- Reference `[SPEC-WFO-080]`: Return-to-infrastructure boot & idle hysteresis (`lempi-wifi-failover`)
- Reference `[SPEC-WFO-085]`: The way home by speaker key or by backoff, and the cues (`avrcp.rs`, `output.rs`, `lempi-wifi-failover`, `lempi-btctl ap-return`)
- Reference `[SPEC-WFO-090]`: The access point only on request, and on its own only where nobody could ask (`lempi-btctl ap-request`, `lempi-wifi-failover`)
- Reference `[SPEC-WFO-095]`: A lost link asked for again by name, on a backoff, and first by the button and the key (`lempi-btctl wifi-rejoin`, `ap-request`, `lempi-wifi-failover`)

---

**Traceability:** `[REQ-WFO-010..050]`, `[SPEC-WFO-010..095]` · cites `[REQ-AUD-150]` · footer added 2026-12-10 from the document's own tags
