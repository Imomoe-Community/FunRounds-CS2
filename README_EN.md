<div align="center">

# FunRounds-CS2

[![License: AGPL-3.0](https://img.shields.io/badge/License-AGPL--3.0-blue.svg)](LICENSE)
[![Version](https://img.shields.io/badge/Version-0.7.0--beta.test.1-informational.svg)](Cargo.toml)
[![Rust Version](https://img.shields.io/badge/Rust-1.100.0-orange.svg)](rust-toolchain.toml)
![Platform: Windows and Linux x64](https://img.shields.io/badge/Platform-Windows%20%7C%20Linux%20x64-lightgrey.svg)
[![Framework](https://img.shields.io/badge/Framework-Plugify%20%2B%20S2SDK-success.svg)](https://github.com/untrustedmodders/plugify)

**Build your own special rounds for Counter-Strike 2 dedicated servers.**

[English](README_EN.md) • [简体中文](README_ZH.md)

</div>

---

### Overview

**FunRounds-CS2** is a Rust server plugin for [Plugify](https://github.com/untrustedmodders/plugify). Combine loadouts, movement, damage and objectives into modes. The plugin picks an eligible mode at the start of the round, or an admin can choose the next one. The release includes a single example to build on.

---

### Documentation

| Guide | When to use it |
| --- | --- |
| [Quickstart](docs/quickstart.md) | Install and play your first round, or jump to [upgrading from 0.4](docs/quickstart.md#upgrade) or [troubleshooting](docs/quickstart.md#troubleshooting). |
| [Configuration Guide](docs/configuration.md) | Customize loadouts and rules, split modes into files, translate labels, and validate your config. |
| [Contributing](CONTRIBUTING.md) | Report bugs, make changes, and submit a pull request. |

---

### Key Features

| Category | What it does |
| --- | --- |
| **Loadouts & ammunition** | Assign weapons and knives by team, draw equipment by slot, or change weapons after a kill. Keep native ammo, use unlimited reserve or magazine ammo, or load one shot at a time. Manual reloads can also be synchronized. |
| **Attributes & movement** | Set fixed or random health and armor, adjust speed, gravity and friction, and enable bunnyhopping, air steering, wall hang, grappling or a trampoline on maps with a safe placement. |
| **Combat & healing** | Tune weapon damage, recoil and fire rate. Add lifesteal, reflected damage, friendly-fire healing, regeneration or explosions when selected players die. |
| **Weapon abilities** | Add charged shots, underbarrel grenade launchers, switchable Zeus abilities, throwing knives and knife parries. |
| **Grenades & zones** | Combine grenade refills, proximity fuses, homing grenades, randomized fuses, blast impulse and healing smoke. |
| **Objectives & chickens** | Use native, chicken-carried or pickup-style special bombs, and configure chicken spawning, eating and healthshots. |
| **Camera & feedback** | Use third-person views, ghost visibility, big heads, night vision and HUD hiding. Mode names, descriptions and game messages can be localized. |
| **Combining abilities** | Trigger abilities on events, configure boss rounds or football, build wooden walls and ramps, or introduce random changes during a round. |

<details>
<summary><b>Controls and configuration details</b></summary>

- In modes with the ability enabled, hold fire to charge a shot (`abilities.weapon_charge`). Use inspect to switch into or out of the underbarrel launcher (`abilities.grenade_launcher`).
- Bunnyhopping, air steering and shot knockback can be combined independently. Hold Jump to hang on a wall; aim at a world surface and hold Use to grapple.
- Use `abilities.grenade_guidance` for homing grenades; it defaults to HE grenades. Use `loadout.replenish` for grenades already in the effective loadout.
- Use `triggers` and `recipes` to connect events with effects, such as running a configured action after an actual shot.

</details>

---

### Project Layout

```text
bindings/              # S2SDK / NativeBase
configs/
├── funrounds.example.jsonc
├── i18n/
└── schemas/
crates/
├── funrounds-core/
└── funrounds-plugin/
packaging/
scripts/
```

<details>
<summary><b>Architecture & reliability</b></summary>

- `funrounds-core` parses configuration and applies game rules; `funrounds-plugin` calls S2SDK and NativeBase on the game thread.
- On a round change or when disabled, the plugin attempts to restore the settings it changed. Modes missing a capability stay out of random selection; use `fr_list next` to see why.

</details>

---

### Commands Reference

#### Server and admin commands

| Command | Arguments | Use |
| --- | --- | --- |
| `fr_status` | — | Show the current mode, round phase and capability failures. |
| `fr_list` | `[next]` | List all modes in the active configuration, including disabled ones. Add `next` to see which modes can run next and what they are missing. |
| `fr_next` | `<id \| random \| id <id>>` | Queue a mode for the next round or return to random selection. Use `fr_next id random` if the mode itself is named `random`. |
| `fr_reload` | — | Validate configuration and catalogs. On success, logging settings apply immediately; gameplay and text changes apply next round. A failed reload keeps the last valid configuration. |
| `fr_enable` | `<0 \| 1>` | `0` disables gameplay and cleans up active effects; `1` enables gameplay. |

`fr_status` and `fr_list` are server-console/RCON only. With the optional Permissions plugin, authenticated players can run authorized management commands in the game console using `funrounds.admin.next`, `funrounds.admin.reload` and `funrounds.admin.enable`.

#### Player console and chat commands

| Console | Chat | Arguments | Use |
| --- | --- | --- | --- |
| `fr_info` | `!info` / `!frinfo` | — | Show the current mode and its description. |
| `fr_help` | `!help` / `!frhelp` | — | Show player commands. |
| `fr_knock` | `!knock` | `[0\|1\|2]` | Set shot knockback preference: `0` off, `1` ground and air, `2` airborne only (default); omit the value to cycle. A mode can force knockback. |
| `fr_c4` | `!c4` | — | Buy C4 as a Terrorist when the mode allows it. |
| `fr_suicide` | `!suicide` | — | Start C4 self-detonation when the mode allows it. |
| `fr_chicken` | `!chicken` | — | Buy an ordinary chicken when available. |
| `fr_healthshot` | `!healthshot` | — | Buy a healthshot when available. |
| `fr_nvg` | `!nvg` | — | Toggle night vision. |
| `fr_wire` | `!wire` | `<color>` | Choose a wire color for planting or defusing: `blue`, `yellow`, `red`, or `green`. |

---

### Building from Source

Use the pinned Rust toolchain and Python 3.11+. The commands below build and package on Windows. On Linux, follow the [Steam Runtime build in CI](.github/workflows/ci.yml), then package with `--platform linux-x64`. The ZIP is written to `dist/`.

```sh
cargo build --release --locked -p funrounds-plugin
python scripts/ci.py package --platform windows-x64
```

[CI](.github/workflows/ci.yml) checks and packages FunRounds for Windows and Linux, using the Steam Runtime for Linux. A version change pushed to the default branch publishes only after both builds pass. Prerelease versions are marked as such.

---

### License & Author

- **Author**: Mai Ooizumi ([@Mai-Ooizumi](https://github.com/Mai-Ooizumi))
- **License**: GNU Affero General Public License v3.0 or later ([AGPL-3.0-or-later](LICENSE))
