# 0818: A dedicated server reached by join code

Date: 2027-01-01. Status: accepted. Package NET-22 (`roadmap/network-3.md`). On decisions
0565, 0570, 0571, 0572, 0775 and 0811.

## Problem

`serve` refused any `relay`, and no command joined by code: `CodeLink` was a library only. A
server behind a home router, or one whose address the players do not know, could not be used.
And a relay that restarted ended every room on it for good, which a server that runs for weeks
will meet.

## Decision

- `serve` config `relay` (`host:port`), `netplay host --relay` and `netplay join --relay --code`
  open the session over `CodeLink`. `Wire` (`engine-cli/src/netlink.rs`) is either a UDP socket
  or a room; the loops above it are the same. A server with a relay takes players by code only.
- The code is said once each time it changes: a `{"status": "room", "code": ...}` line from a
  server, a line on stderr from a host (`--code-file` writes it too). Status lines and reports
  have a `room` part: the code, how many players are direct and how many through the relay.
- A relay that forgot the room answers the next keep-alive (5 s) so. A host then stays ready and
  asks for a new room every 2 s for as long as it takes; `CodeLink::code` is `None` meanwhile and
  a new code after. Players with a direct path play on, on both sides: their packets never
  needed the relay. Players who were reached through it are out and join again by the new code.
- Members of the forgotten room keep their ids while they play. A number the new room gives out
  again gets the next free id above, so two players are never mixed up. What the relay forwards
  counts only for the room it knows, so nobody can speak for a member of the earlier one.
- The relay counts the host's allowance for each other member. At eight streaming players a
  host sends about 310 KB a second, more than the 256 KiB one member may have forwarded; if
  several needed the relay they would have lost frames all the time.
- With a relay, a socket bound to every address is bound to the one that leads to the relay,
  because the others of the same home network are told it.
- The room takes 16 members, all a relay allows; the session itself refuses a ninth player with a
  reason. A player who comes back early would otherwise find its own old place taken.

## Why not

- The same code after a restart: the relay would have to trust whoever asks first for a room
  number, or keep its rooms on disk. It knows nothing worth keeping today. A game that wants a
  lasting address for its server uses a list of its own, or plain UDP.
- The server gives up when the relay is gone: a service manager would restart it, and the
  players with a direct path would lose their game for nothing.
- Code and address at once: two sockets and two kinds of ids in one session, for no case asked.

## Checked

`engine-relay --test code_session`: eight players behind both kinds of router for 3,600 ticks,
six direct and two by relay, a relay restart in the middle, the two back by the new code, equal
hashes; an empty server for an hour, a relay down for a minute, then a player by the new code.
`engine-cli --test serve_by_code`: the same commands as processes over UDP.
