# Direct IP for Workshop LAN (draft plan)

Status: draft. Waiting on the other dev's view of exposing host IPs before any work starts.

## Goal

Stop starting the `hebnix-tc` tailnet sidecar (~30 MB working set, ~94 MB private) for hosts and guests who can connect directly. The game already joins by IP: `direct_connect.rs` installs `ext-patches/direct-connect.lua`, which makes `!connect <ip>:<port>` in text chat run the UE3 console command `open <ip>:<port>`.

## Design

1. **Direct is the default.** The tailnet is only the fallback when a host is not directly reachable.
2. **Host reachability.** When someone hosts, Hebnix asks the router for a UDP mapping of the game port (UPnP / NAT-PMP). The mapping alone is not trusted.
3. **Outside probe by the directory server.** The directory server tries the host's public `ip:port` from outside and reports whether it is reachable. Only a verified host is listed as `direct`.
4. **Directory entry gets a transport field.** `direct` carries a public `ip:port`. `tailnet` keeps the current behaviour.
5. **Join.** For a `direct` row, Join runs `open ip:port` through the existing direct-connect patch. `hebnix-tc` is not started. For a `tailnet` row the sidecar starts on demand, as today.
6. **Slot identity.** Unchanged. The slot-based map load works the same way as now, except the connection target is a public IP instead of a tailnet/local address.

## Privacy

- The host's public IP is sent to the directory server.
- The public list shows room names only. The IP is handed to a joiner when they press Join.
- Open question for the other dev: is exposing the host IP to joiners acceptable?

## Auth

A bare UDP port accepts anyone. Options: reuse the room token in the directory handshake, or accept the same exposure `!connect` has today.

## Fallback cases

- Host behind CGNAT or a router without UPnP: probe fails, entry is listed as `tailnet`, sidecar starts on demand.
- Far-fetched alternatives, not planned: STUN hole punching (the game's own socket cannot punch), a Hebnix UDP relay with a loopback forwarder, userspace WireGuard (`boringtun`).

## Open questions

- Other dev's view on host IP exposure.
- Whether the directory server can run the outside probe on the existing service.
- Auth model for direct hosts.
