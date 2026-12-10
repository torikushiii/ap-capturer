English | [日本語](README.ja.md)

# About

A packet capture based Kibo exporter for the JP server of Azure Promilia. It
reads your whole Kibo bag from the game's network traffic as you log in, then
exports it as JSON in a single click: every individual Kibo with its level,
skills, genes, talents and work scores, plus per-species counts and your item
counts.

It does not touch the game process or its files. While it runs, it relays the
game's UDP 32001 connection through WinDivert and decrypts the bag updates the
server sends at login.

# Usage

- Get `AP-Capture-win64.zip` and extract it to a folder of your choice. Keep
  the `resources\` folder next to `ap-capture.exe`: it holds the WinDivert
  driver the capture needs
- Start `ap-capture.exe` and approve the UAC prompt. The app asks for
  administrator rights by itself: capturing needs the WinDivert driver, which
  only loads elevated
- Click **Start listener**
- Close the game if it is already running, or return to the title screen
- Start the game, log in and enter the world. The status line counts the Kibos
  as they arrive
- Kibos working at buildings can arrive up to a few minutes after login. Wait
  until the status line says **"…including all N working at buildings"**
- Click **Copy JSON** to copy the export to the clipboard, or **Export JSON**
  to save it to a file
- Click **Stop** when you are done

## Troubleshooting

- **Nothing is captured** - the listener has to be running *before* you log
  in; it cannot read a session whose login it did not see. Return to the title
  screen and log in again
- **Access denied** - the app is not running as administrator (the UAC prompt
  was declined)
- **The game reconnects after Stop** - expected. The listener re-keys the
  session at login, so the game and server can no longer talk directly once it
  stops; the game reconnects once with a fresh login and carries on
- **After Stop** - log in to the game again before starting the listener again
- Only one WinDivert capture on UDP 32001 can run at a time. Close other
  capture tools and other AP Capture windows first
- Windows SmartScreen may warn because the exe is unsigned. Use "More info" →
  "Run anyway" only if you trust the build

# Output

The export holds `promilia.petIndividuals` (one row per Kibo, keyed by GUID),
`promilia.speciesCounts` (Kibos per species), and a `coverage` block.
`coverage.petIndividuals.workingPets.pendingGuids` lists stationed Kibos that
have not arrived yet; when it is empty the bag is complete. `complete` itself
always stays `false`, because the game never states how many Kibos you own.

Each row's `grade` is the Kibo's overall score (the number on its card), and
`aptitude` gives the radar letter (F to SSS) for HP, Attack, DEF, CRIT Rate,
Break Value, and EX Power. Recognized species also carry their JP name, farm
size, and work score roll ranges.

`promilia.items` lists every item you own as `{ config_id, count }` (stacks of
the same item are added up), and `promilia.currencies` lists currencies as
`{ id, count }`. Both come from the login snapshot, so when
`coverage.items.complete` is `true`, an item that is not listed really is 0.

# Disclaimer

This works against one game build and will likely break when the game updates
its network protocol. It is an interoperability tool for your own account and
is not affiliated with the game publisher. Use it at your own risk.

# Building

Requirements:

- Windows 10/11 x64
- Rust 1.95+ with the `x86_64-pc-windows-msvc` target
- Visual Studio or Visual Studio Build Tools with the "Desktop development with
  C++" workload and the Windows SDK

```powershell
cargo build --release --locked
```

This produces `ap-capture.exe` (the window) and `kibo.exe` (the console tool:
`replay` / `live` / `listen`) in `target\release\`. Copy `resources\` next to
them. The release `ap-capture.exe` embeds a manifest that requests
administrator rights on launch. Debug builds do not (so `cargo test` runs
unelevated); run `cargo run --locked --bin ap-capture` from an administrator
terminal instead.

# Credits

WinDivert 2.2.0 by basil00, licensed LGPL-3.0; see `resources/LICENSE` and
`resources/THIRD-PARTY-NOTICES.md`.
