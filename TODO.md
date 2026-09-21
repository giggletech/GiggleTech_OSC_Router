

NEED TO ADD

## Priority: standalone Quest integration

- [ ] Follow [QUEST_INTEGRATION_HANDOFF.md](QUEST_INTEGRATION_HANDOFF.md) for the current agreed scope and test plan.
- [x] Integrate OSCQuery HTTP serving and mDNS advertising into the Rust router for a single executable. Leave the C# helper project untouched.
- [ ] Test native Quest VRChat -> integrated Rust router -> GigglePuck over the LAN. VRChat must run entirely on Quest, without PCVR, Quest Link, Air Link, SteamVR, or desktop VRChat. Initially, the computer runs only the router.
- [x] Bind and advertise the selected interface and actual UDP port; add receive-only diagnostics and sender filtering.
- [ ] Prove changing avatar parameters arrive from native Quest in receive-only mode before testing motors.
- [ ] Verify puck response, stop behaviour, and reconnection on real hardware before expanding the implementation.

Implementation and real-device procedure: [QUEST_SETUP.md](QUEST_SETUP.md). Local automated checks passed; hardware acceptance remains outstanding.

## Later

- [ ] Add optional online-status replies to the Quest's discovered OSC endpoint after incoming avatar data works.


start with windows things test









