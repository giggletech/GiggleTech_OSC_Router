# Standalone Quest integration handoff

## Objective and latest user decision

Implement native OSCQuery in the existing Rust GiggleTech OSC Router so VRChat running natively on a standalone Meta Quest can drive existing GigglePuck hardware over the LAN.

The user authorized implementation and asked for best practices and simplicity. They then requested this handoff for a fresh agent. Integrated Rust OSCQuery is now part of the initial implementation, superseding the earlier plan to modify the C# helper first or leave integration as a nice-to-have.

- One Windows executable runs the router and OSCQuery during the initial test.
- VRChat runs only on Quest. No PCVR, Quest Link, Air Link, SteamVR, or desktop VRChat is required.
- A Windows computer running the router is acceptable for this milestone. A Quest APK, phone app, or headless Linux port is out of scope.
- Leave the C# helper project untouched. The new Rust path must not require its process or installer.
- Reuse existing motor processing and hardware protocol; no firmware changes for this milestone.
- Preserve existing desktop use and numeric receive-port configuration.

## Current state

As of this handoff, no application code has been changed for Quest integration. The only prior change is the TODO list. Inspect git status and applicable AGENTS.md before starting; preserve unrelated user work.

Workspace: `C:/Users/jason/orca/workspaces/GiggleTech_OSC_Router/leatherjacket`

Reference helper: `C:/Users/jason/orca/OSCQ_Giggletech/Giggletech_OSCQuery/Program.cs`

The helper's real project is `Giggletech_OSCQuery/giggletech_oscq.csproj`, using VRChat.OSCQuery 0.0.7 and .NET 8. The top-level Program.cs is only a Hello World placeholder.

## Relevant existing code

- `giggletech-router/src/config.rs`: `port_rx: OSCQuery` currently launches the external helper while parsing configuration. Refactor this so configuration describes intent and runtime startup owns sockets/services.
- `giggletech-router/src/config/oscq_giggletech.rs`: starts the helper from LocalAppData/Giggletech and calls its local `/start` and `/port_udp` endpoints. The helper supplies the router's receive port, not VRChat's receive port.
- `giggletech-router/src/giggletech_osc.rs`: `setup_rx_socket` currently binds to 127.0.0.1. Hardware output sends integer commands to UDP 8888 using `/motor` and a legacy address.
- `giggletech-router/src/router.rs`: owns sessions/config reloads and dispatches incoming parameters. Currently discards the sender address and ignores OSC bundles. `/avatar/change` is only logged.
- `giggletech-router/src/vrc_osc.rs`: optional online-status replies currently target 127.0.0.1:9000. Quest status replies are deferred; do not claim they work remotely.
- `giggletech-router/src/device_discovery.rs`: already uses mdns-sd for hardware discovery; reuse conventions without confusing hardware discovery with OSCQuery advertisement.
- `giggletech-router/src/config_editor.rs`, `log_ui.rs`: inspect for minimal network settings and receive diagnostics.
- `giggletech-router/src/osc_timeout.rs`: existing device timeout logic.
- `giggletech-router/Cargo.toml`: already includes mdns-sd, serde_json, and several HTTP/runtime dependencies. Choose an existing suitable HTTP stack rather than adding unnecessary dependencies or another process.

## Implementation checklist

- [ ] Inspect startup, config serialization/UI saving, socket APIs, shutdown, and current tests before editing.
- [ ] Verify the OSCQuery protocol details against the primary sources below. Implement only the HTTP/mDNS functionality needed for VRChat receiver discovery, with correct JSON types and access metadata.
- [ ] Add a small Rust OSCQuery module owned by the router session.
- [ ] Bind the UDP receiver first and keep it bound. Advertise its actual assigned port; avoid selecting a free port and releasing it before binding.
- [ ] Serve OSCQuery root/address-tree requests and `?HOST_INFO` over HTTP on a reachable LAN interface. Include the actual OSC IP, port, transport, and supported capabilities. Advertise `/avatar`, matching the current helper and VRChat's documented receiver matching.
- [ ] Advertise OSCQuery and OSC services through `_oscjson._tcp.local.` and `_osc._udp.local.` with a recognizable GiggleTech instance name and the correct ports.
- [ ] Provide automatic LAN IPv4 selection plus a simple user override for multiple interfaces/VPNs. Advertise a real reachable IP, never 0.0.0.0; localhost is only appropriate for local desktop communication.
- [ ] Bind HTTP/UDP before advertising. Withdraw advertisements and clean up listeners/tasks on reload, shutdown, and startup failure. Handle network/address changes through a clear refresh/restart path.
- [ ] Replace external-helper startup in the integrated path. Keep numeric port support and old config files usable; document any config migration.
- [ ] Show advertised IP/ports, last sender, last received address/value, and message activity in existing UI/logging. Log before configured-parameter filtering. Keep high-rate logging bounded or opt-in.
- [ ] Provide a receive-only diagnostic mode that suppresses all motor command paths, including test controls, for the first Quest test. Preserve normal operation outside that mode.
- [ ] Validate expected parameter types/finite values and keep existing output limits. Keep packet handling bounded; support bundles if needed without unbounded recursion.
- [ ] Keep the initial test to one Quest, with explicit sender selection/filtering where appropriate so another LAN client cannot accidentally drive the configured puck.
- [ ] Preserve desktop online-status behaviour; clearly defer remote Quest feedback rather than sending misleading status to localhost in Quest mode.
- [ ] Update setup documentation and TODOs to describe the final implementation and private-LAN firewall requirements. Do not disable the firewall or expose unrelated management endpoints.

Keep changes focused. No wholesale runtime/UI rewrite, custom discovery protocol, polling avatar values as a substitute for OSC streaming, or firmware work.

## Verification and acceptance criteria

### Local checks

- [ ] Build and run appropriate existing checks.
- [ ] Verify HTTP root, `/avatar`, and HOST_INFO responses agree with the bound UDP receiver and advertisement. Verify advertised capabilities are actually implemented.
- [ ] Send OSC from a synthetic client and confirm diagnostics and existing parameter processing, including invalid input handling and fixed-port compatibility.
- [ ] Check repeated reload/start/stop leaves no duplicate advertisements, occupied ports, or orphaned tasks.
- [ ] Verify receive-only mode sends no motor commands and normal desktop operation remains compatible.

### Real standalone Quest test (requires user hardware)

1. Put the Windows router computer and Quest on the same LAN, without client isolation. Permit the app's relevant HTTP/UDP traffic and mDNS on the private network.
2. Run only the integrated router on the computer; the old helper and desktop VRChat must not be needed. Start in receive-only mode.
3. Open native VRChat on Quest and enable OSC. Look for the notification naming the GiggleTech receiver.
4. Change avatars and confirm `/avatar/change` arrives from the Quest's LAN IP.
5. Move a menu slider mapped to a float expression parameter on a Quest-compatible avatar. Confirm repeated, changing `/avatar/parameters/...` values arrive. Avatar-change messages alone are NOT a pass.
6. Test the actual Quest avatar contact receiver and `proximity_01` (or the configured equivalent). Confirm touch and release values.
7. Enable hardware output at a low power cap and verify the existing puck responds and stops on release.
8. Test avatar changes, Quest sleep, OSC disable, Wi-Fi interruption, router reload/restart, and reconnect. Report exact observed behaviour and remaining limits.

Failure localization: no discovery notification suggests advertisement/HTTP/firewall problems; discovery with no packets suggests advertised UDP address/port or binding; avatar-change-only traffic requires investigating avatar setup and Quest output bugs; slider success with contact failure points toward the Android avatar/contact setup.

Do not claim end-to-end success from simulated packets or documentation. If hardware is unavailable, finish the build/local verification and give the user exact test steps, identifying the real-device check as outstanding.

## Motor stopping limitation

The current README says hardware holds the last motor value when OSC stops. Router timeouts can send zero while the router and network are functioning; they cannot guarantee stopping after a process crash or lost connection to the puck. Verify zero commands on clean shutdown, avatar change, and timeout, including cancellation of stale pending motor work. Report limitations honestly. A firmware watchdog is a separate future improvement, not part of this task.

## Evidence and uncertainty

Primary sources checked during planning:

- https://github.com/vrchat-community/osc/wiki/OSCQuery#scenarios explicitly describes VRChat running on Quest sending to an application elsewhere on the network.
- https://github.com/vrchat-community/osc/wiki/OSCQuery#automatically-receiving-osc-in-your-application documents service advertisement and `/avatar` matching for outgoing avatar data.
- https://docs.vrchat.com/docs/oscquery identifies OSCQuery support starting with VRChat 2023.3.1.
- https://github.com/vrchat-community/vrc-oscquery-lib/blob/main/getting-started.md describes the reference library's HTTP and OSC address defaults and configuration.
- https://github.com/Vidvox/OSCQueryProposal is the protocol specification; read relevant sections before implementing.
- https://github.com/vrchat-community/osc/issues/129 is a July 2022 report of Quest sending avatar changes but dropping avatar parameters. It remained marked open when checked; that does not establish current behaviour or a confirmed fix.
- https://docs.slimevr.dev/server/osc-information.html and https://docs.slimevr.dev/tools/mobile-installation.html document native Quest OSC setups, but tracking INPUT does not prove avatar parameter OUTPUT works. The mobile guide also discourages running SlimeVR directly on Quest due to OS issues.

The user specifically challenged confusing input support, PCVR compatibility, or generic OSC documentation with demonstrated standalone avatar output. Keep this distinction explicit. The decisive evidence is a changing avatar parameter received from the native Quest client.

## Suggested prompt for the fresh agent

Read QUEST_INTEGRATION_HANDOFF.md and implement the integrated Rust OSCQuery receiver for standalone Quest. Keep it simple, reuse existing infrastructure, preserve desktop compatibility, and leave the C# helper untouched. Complete local verification and provide the exact real-Quest test procedure; do not claim hardware validation unless actually performed.
