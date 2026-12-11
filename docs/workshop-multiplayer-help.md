# Workshop multiplayer: VPNs, proxies and common problems

Workshop multiplayer connects every player through a small helper program,
`hebnix-tc.exe`, which Hebnix starts when you click **Connect**. It lives in
`%AppData%\Hebnix\multiplayer-lan`. The helper signs in to the Hebnix player
directory (`mp.hebnix.com`) and connects to every other player there, either
directly or through Tailscale's relay servers. Rocket League then sees their
LAN matches as if they were on your network.

It needs no administrator rights, no network adapter and no Windows service,
and Rocket League starts normally, so online play keeps working while you're
connected.

Most problems come from something on the PC getting in the way of the helper:
a VPN or proxy app, a firewall, or an antivirus. Find your symptom below.

- [I use a VPN or proxy](#i-use-a-vpn-or-proxy)
- [It says "the multiplayer helper did not start in time"](#the-helper-did-not-start-in-time)
- [It says the multiplayer helper is missing](#the-helper-is-missing)
- [A player shows "can't reach them right now"](#cant-reach-them-right-now)
- [We see each other but no game shows up in Local Matches](#no-game-in-local-matches)
- [Coming from an older Hebnix](#coming-from-an-older-hebnix)
- [Still stuck?](#still-stuck)

## I use a VPN or proxy

Most VPN and proxy apps work. Some block the helper's connections, or answer
name lookups with fake addresses, and then connecting fails.

### Clash, Mihomo, Clash Verge, FlClash, sing-box, v2rayN, Hiddify, Throne

Your app is in **TUN mode** (sometimes called "virtual adapter" or "service
mode"), usually with **fake-IP DNS** (addresses like `198.18.x.x`). Let the
multiplayer traffic go direct. In the config file (or the app's DNS override
and rules settings), add:

```yaml
dns:
  fake-ip-filter:
    - "mp.hebnix.com"
    - "+.tailscale.com"

rules:
  # put these at the very top of your rules
  - DOMAIN,mp.hebnix.com,DIRECT
  - DOMAIN-SUFFIX,tailscale.com,DIRECT
  - PROCESS-NAME,hebnix-tc.exe,DIRECT
```

If your rules use a named "no VPN" group instead of `DIRECT`, use that name.

Restart the app, then in Hebnix click **Disconnect** and **Connect** again.

### Mullvad, Proton VPN, NordVPN, Windscribe, and other VPN apps

- Turn on **split tunneling** (or "exclude apps") and exclude
  `hebnix-tc.exe` from `%AppData%\Hebnix\multiplayer-lan`.
- Turn off the **kill switch** ("block connections without VPN", "lockdown
  mode") while playing. A kill switch drops everything that doesn't go
  through the VPN.
- Quickest test: disconnect the VPN and try again. If it works then, it's the
  VPN's settings.

### Your country blocks direct connections

If you need a proxy to reach most sites, your ISP may block the directory or
the relay servers. The fixes above can't help then. Try a different network
(a mobile hotspot, for example) to confirm.

## The helper did not start in time

`the multiplayer helper did not start in time` means `hebnix-tc.exe` started
but couldn't sign in to the player directory within 30 seconds.

1. VPN or proxy running? See [the section above](#i-use-a-vpn-or-proxy). This
   is the most common cause.
2. A firewall or antivirus suite may block `hebnix-tc.exe` from going online.
   Allow it.
3. Is the internet reachable from that PC right now?

## The helper is missing

`the multiplayer helper (hebnix-tc.exe) is missing` almost always means an
antivirus removed it. Restore it from quarantine or add an exception for
`%AppData%\Hebnix\multiplayer-lan`, then restart Hebnix. Hebnix puts the file
back each time it starts.

## Can't reach them right now

The player list shows each player's connection: **direct**, **through a
relay**, or **can't reach them right now**.

- **Through a relay** works, with more ping. Turning on **Hide my IP from
  other players** forces this on purpose.
- **Can't reach them right now** means neither a direct nor a relayed
  connection works. Check for a VPN, proxy or firewall on **both** PCs, as
  above.
- For direct connections, Hebnix adds Windows Firewall rules for
  `hebnix-tc.exe` when it can. Without them, Windows asks once whether to
  allow it. Click **Allow**. If you clicked Cancel, allow it in
  *Windows Security > Firewall & network protection > Allow an app through
  firewall*. A **third-party firewall** (Norton, Kaspersky, Bitdefender,
  ESET, ...) ignores Windows' rules, so allow `hebnix-tc.exe` there.

## No game in Local Matches

You see each other in Hebnix, but Rocket League's **Local Matches** is empty.

- **Both players need the same Workshop map in the same slot**: the same
  in-game map replaced with the same Workshop map on every PC. **Maps in
  use** shows who has what and says **everyone has it** when they match. You
  can install a missing map from another player there. Only install from
  players you trust.
- If Hebnix says Rocket League was started with `-multihome`, remove that
  launch option and restart Rocket League. Older Hebnix versions added it;
  it isn't used anymore.
- Check the player shows **direct** or **through a relay**, not
  [can't reach them](#cant-reach-them-right-now).
- Press **Refresh List** in Local Matches after the host has started the
  match.

Everyone connected can see your LAN match, so set a match password in Rocket
League if it's private.

## Coming from an older Hebnix

Older versions ran Workshop multiplayer through a `HebnixTailscale` Windows
service and needed administrator rights. Hebnix removes that service and its
leftovers by itself. If you added VPN rules for `tailscaled.exe`,
`hs.xplodingeggo.space` or `10.242.77.0/24`, replace them with the ones in
[I use a VPN or proxy](#i-use-a-vpn-or-proxy).

## Still stuck?

Ask in the [Hebnix Discord](https://discord.gg/yr6xXb5wQd) or open an issue on
GitHub, with:

- your Windows version, and whether you use a VPN, proxy, firewall or
  antivirus app
- the error text from Hebnix's Multiplayer tab
- `%AppData%\Hebnix\hebnix.log`, which has the helper's `hebnix-tc` lines
