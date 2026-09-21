# Standalone Quest setup (integrated Rust receiver)

Build this branch with `cargo build --release --bin GiggleTech`. The executable is
`target/release/GiggleTech.exe`. Keep your existing config.yml beside it, or run from
the workspace. The router includes OSCQuery HTTP and mDNS; the C# helper and its
installer are neither launched nor required. No PCVR or desktop VRChat is required.

## Configure

Open **Quest / LAN receiver**, enable **Standalone Quest**, click **Find Quest**
(or enter the Quest's IPv4 address), and Save. Enabling Quest selects OSCQuery automatically. Motor output and
test controls work once a Quest IP is set; start with a low device power limit. Leave the computer IPv4
override blank for automatic route selection, or enter its Wi-Fi/Ethernet IPv4 if
VPNs/multiple adapters select the wrong interface. These controls save under:

```yaml
setup:
  port_rx: OSCQuery
  # Keep your other existing setup keys.
  network:
    lan: true
    bind_ip: ""             # automatic; e.g. "192.168.1.103" to override
    sender_ip: "192.168.1.20" # replace with YOUR Quest address
```

**Find Quest** searches for six seconds using VRChat's `_oscjson._tcp.local.` mDNS
advertisements, then verifies `HOST_INFO` at the advertised HTTP port. Keep VRChat
open with OSC enabled and use the same Wi-Fi/LAN. One verified result fills the IP;
multiple results offer a chooser. Save applies your choice. Discovery does not change
the receiver's ports, send motor commands, or save settings automatically. Manual IP
entry remains available when multicast is blocked or a service cannot be reached.
An advertisement identifies VRChat, not the headset model: VRChat on a phone can also
appear, so choose your Quest if multiple devices are running. This computer's own
addresses and unrelated OSCQuery apps are excluded. Optional Computer IP also selects
the discovery interface. Searches stop automatically; failed probes go to the error log.

Protocol reference: [VRChat OSCQuery documentation](https://github.com/vrchat-community/osc/wiki/OSCQuery).

Without a sender IP, LAN mode always suppresses motor output. With an IP, packets
from other senders are logged as rejected and cannot change motors or avatar state.
This prevents accidental cross-control; IP filtering is not authentication against
an adversarial LAN client. Only one Quest is supported for this milestone.

Old configs remain usable: absent `network` means localhost desktop mode and normal
hardware output. Numeric `port_rx` keeps a fixed UDP receiver without HTTP/mDNS;
LAN settings also apply to it. `OSCQuery` now means an integrated receiver with an
OS-assigned UDP port, never VRChat's receive port. The socket stays bound throughout
advertising. Desktop online-status replies still target localhost:9000; LAN mode
disables these replies because remote Quest feedback is not implemented.

Save refreshes listeners and advertisements, including after Wi-Fi, VPN, IP, or
sender changes. If startup reports a bind/configuration error, correct the settings
and restart the app. Do not run the old helper alongside the integrated receiver.

## Private LAN and firewall

Put Windows, Quest, and puck on the same trusted LAN, without guest/client isolation.
Allow GiggleTech.exe inbound TCP (OSCQuery's assigned HTTP port), inbound UDP (the
assigned OSC port and mDNS UDP 5353), and outbound mDNS and motor UDP 8888 on the
Windows **Private** profile, scoped to the local subnet. An app rule accommodates
ports changing on restart. Use the IP/ports printed in Console for inspection.
Do not disable the firewall, allow Public-profile access, or forward router ports.
The HTTP listener exposes only OSCQuery GET metadata, no management controls.

## Live OSC stream in GiggleTech

Expand **Quest / LAN receiver** and turn on **Show OSC stream**. This takes effect
immediately; no Save is needed for the debug toggle. The messages appear directly
under it, with time, sender IP/port, OSC address, argument types, and values. Use
**Filter** to find a sender/address, or **Copy** to send the visible history to a tester.
Turning it off stops debug capture and clears its history; OSC routing and motors
continue normally.

The panel shows the actual UDP destination. To test with a phone OSC app, put both
on the same LAN, enable Standalone Quest/LAN and Save, then enter that destination
IP and port in the phone app. Send a message such as `/phone/test` with a float.
All received addresses appear, including ones not configured for a puck and senders
blocked from motor control. It cannot sniff OSC traffic sent to other apps or ports.
If the displayed destination is `127.0.0.1`, LAN reception has not been enabled.

The view keeps the latest 256 messages and refreshes four times per second. It reports
history gaps if traffic exceeds that capacity between updates. Up to eight arguments
are shown per message; long strings/addresses and arrays are abbreviated, and blobs
show their byte count. Malformed packets appear as decode errors (sender unavailable
at that decoder stage). The regular **Console** still shows startup/runtime errors.
OSC message history is in memory; Copy saves it to the clipboard. Errors are saved
automatically, independently of the stream toggle, as described below.

## Error log for testers

Open **Console** and click **Open logs folder**. Send `errors.log` and, if present,
`errors.previous.log` when reporting a problem. The folder is
`%LOCALAPPDATA%\GiggleTech\logs` (usually `C:\Users\<name>\AppData\Local\GiggleTech\logs`).

The file records dated errors, process ID, and a startup line with app version and
config path. It includes startup/configuration failures, settings load/save errors,
reported network/device failures, malformed OSC reports, and Rust panics. Each entry
is written immediately and survives normal app restarts. It works in tray and console
modes, even with the OSC stream off. Ordinary OSC values are not written to this file.

At 1 MiB, the file rotates to `errors.previous.log`; only that previous file and the
current one are kept. Malformed-packet reports are limited to one per second. If the
log folder cannot be written, Console reports the failure. Forced termination, power
loss, and crashes outside Rust's panic handler cannot always produce an error entry.

## Real Quest acceptance test — outstanding

1. Run only this router on Windows with a low device power limit. Open Console.
   Confirm the advertised IP belongs to the computer's LAN adapter, and note HTTP/UDP ports.
2. Start native VRChat on Quest and enable OSC. Look for the HUD notification naming
   `GiggleTech-<port>`. Change avatar; confirm `/avatar/change` from the Quest IP.
3. On a Quest-compatible avatar, move a menu slider mapped to a float expression
   parameter. Confirm repeated, changing `/avatar/parameters/...` values and an
   increasing RX count. **Avatar-change traffic alone is not a pass.** Diagnostics
   show the latest message every 500 ms, before configured-parameter filtering.
4. Test the actual avatar contact receiver and `proximity_01` (or your configured
   parameter). Confirm both touch and release values. Motor parameters require one
   finite OSC float; malformed values, integers, strings, and booleans are ignored.
5. With the Quest sender IP saved, confirm the puck responds and stops on release.
   The normal device test slider is available too. Without a Quest IP, incoming
   proximity still appears in the visualizer, but motor output stays disabled.
6. Test avatar changes, Quest sleep, OSC disable, Wi-Fi interruption, router Save,
   Exit/restart, and reconnect. Record observed values, motor stops, and recovery.
   Update the sender IP if DHCP changes it. Motor output is integer UDP 8888 using
   the existing `/motor` and legacy addresses; firmware is unchanged.

No discovery notification: inspect mDNS, HTTP, and firewall. Discovery but no RX:
inspect advertised UDP IP/port. Avatar-change only: investigate the Quest avatar's
parameter output. Slider works but contact does not: investigate Android avatar
contact setup. HTTP can be inspected with `http://<advertised-ip>:<http-port>/`,
`/avatar`, and `/?HOST_INFO`.

## Local verification and limits

`cargo test --workspace --no-fail-fast` covers HTTP root/address/HOST_INFO responses,
three start/stop cycles and port rebinding, actual receive-loop reloads, sender rejection,
bundled UDP delivery, decoder depth/framing limits,
config compatibility, sender policy, invalid values, and synthetic loopback motor
output (suppression, release, avatar change, timeout, shutdown). The synthetic motor
test binds localhost:8888 and never targets a real puck.

`cargo test --bin GiggleTech lan_mdns_advertises_bound_ports -- --ignored --nocapture`
checks LAN and localhost mDNS resolution, agreement with the HTTP/UDP bound ports,
and withdrawal of both advertisements on stop.
This check needs a usable LAN interface and multicast. These local checks do not
establish that native Quest sends changing avatar parameters or that a puck responds.

Bundles are processed in wire order immediately; future timetags are not scheduled.
Packets are limited to 16 bundle/array levels and 256 bundle nodes before decoding.
Diagnostics are sampled into the existing 100-line log. Clean Exit, Ctrl+C in console
mode, reload, and avatar change cancel stale work and send zeros; timeout sends zero
while the process and connection remain functional. **A crash or lost connection to
the puck cannot guarantee stopping:** hardware can hold its last value. A firmware
watchdog is a separate future task.

For developer diagnostics only, YAML still accepts `network.receive_only: true` to
suppress every motor packet, including stops. The tester UI has no receive-only
switch; saving settings clears that developer override.

Protocol references: [VRChat receiver discovery and Quest scenario](https://github.com/vrchat-community/osc/wiki/OSCQuery),
[OSCQuery specification](https://github.com/Vidvox/OSCQueryProposal).
