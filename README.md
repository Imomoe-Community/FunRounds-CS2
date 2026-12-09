<div align="center">

# FunRounds-CS2

[![License: AGPL-3.0](https://img.shields.io/badge/License-AGPL--3.0-blue.svg)](LICENSE)
[![Version](https://img.shields.io/badge/Version-0.8.3--beta.test.1.1-informational.svg)](Cargo.toml)
[![Rust Version](https://img.shields.io/badge/Rust-1.100.1-orange.svg)](rust-toolchain.toml)
![Platform: Windows and Linux x64](https://img.shields.io/badge/Platform-Windows%20%7C%20Linux%20x64-lightgrey.svg)
[![Framework](https://img.shields.io/badge/Framework-Plugify%20%2B%20S2SDK-success.svg)](https://github.com/untrustedmodders/plugify)

**在 CS2 专用服务端组合自己的娱乐回合**<br><sub><sup>**Build your own special rounds for Counter-Strike 2 dedicated servers.**</sup></sub>

[English](README_EN.md) • [简体中文](README_ZH.md)

</div>

---

### 项目简介 / Overview

**FunRounds-CS2** 是基于 [Plugify](https://github.com/untrustedmodders/plugify) 的 Rust 服务端插件。用 JSONC v2 把配装、移速、伤害或回合目标组合成模式。插件会在开局选择可用模式，管理员也可以指定下一回合。发布包提供一个通用示例。<br><sub><sup>**FunRounds-CS2** is a Rust server plugin for [Plugify](https://github.com/untrustedmodders/plugify). Use JSONC v2 to combine loadouts, movement, damage, and objectives into modes. The plugin picks an eligible mode at the start of the round, or an admin can choose the next one. The release includes one generic example.</sup></sub>

0.8.3-Beta Test 1.1 搭配 Rust 语言模块 `1.3.0`、NativeBase `0.8.0` 和 S2SDK `3.5.2`。下载和安装顺序见[快速开始](docs/quickstart.md)。<br><sub><sup>Use 0.8.3-Beta Test 1.1 with Rust language module `1.3.0`, NativeBase `0.8.0`, and S2SDK `3.5.2`. See the [quickstart](docs/quickstart.md) for downloads and installation order.</sup></sub>

---

### 文档 / Documentation

| 指南 / Guide | 适合什么时候看 / When to use it |
| --- | --- |
| [快速开始 / Quickstart](docs/quickstart.md) | 安装依赖、跑第一个回合和排查常见问题。<br><sub><sup>Install the dependencies, play your first round, and troubleshoot common problems.</sup></sub> |
| [升级指南 / Upgrade Guide](docs/migration.md) | 把 JSONC v1 或旧 TOML 迁到 v2，再切换服务器。<br><sub><sup>Move from JSONC v1 or legacy TOML to v2, then switch the server over.</sup></sub> |
| [配置指南 / Configuration Guide](docs/configuration.md) | 用 JSONC v2 改配装、按队叠加设置、复用预设和校验配置。<br><sub><sup>Change loadouts, layer team settings, reuse presets, and validate your JSONC v2 config.</sup></sub> |
| [贡献指南 / Contributing](CONTRIBUTING.md) | 报告问题、修改代码和提交 PR。<br><sub><sup>Report bugs, make changes, and submit a pull request.</sup></sub> |

---

### 核心特性 / Key Features

| 玩法<br><sub><sup>Category</sup></sub> | 效果<br><sub><sup>What it does</sup></sub> |
| --- | --- |
| **配装与弹药<br><sub><sup>Loadouts & ammunition</sup></sub>** | 按队伍发放武器和刀具，可按物品栏抽选、击杀换枪。弹药可保留游戏原设、无限备弹、无限弹匣或单发装填；还可同步换弹。<br><sub><sup>Assign weapons and knives by team, draw equipment by slot, or change weapons after a kill. Keep native ammo, use unlimited reserve or magazine ammo, or load one shot at a time. Manual reloads can also be synchronized.</sup></sub> |
| **属性与机动<br><sub><sup>Attributes & movement</sup></sub>** | 可设置固定或随机生命与护甲，调整移速、重力和摩擦力。支持连跳、空中转向辅助、挂墙、抓钩，以及在找到安全落点的地图上放置蹦床。<br><sub><sup>Set fixed or random health and armor, adjust speed, gravity and friction, and enable bunnyhopping, air steering, wall hang, grappling or a trampoline on maps with a safe placement.</sup></sub> |
| **战斗与治疗<br><sub><sup>Combat & healing</sup></sub>** | 可按武器调整伤害、后坐和射速。也可开启吸血、反伤、友军射击治疗、脱战回血和死亡爆炸。<br><sub><sup>Tune weapon damage, recoil and fire rate. Add lifesteal, reflected damage, friendly-fire healing, regeneration or explosions when selected players die.</sup></sub> |
| **武器能力<br><sub><sup>Weapon abilities</sup></sub>** | 支持蓄力射击、下挂榴弹发射器、电击枪能力切换，以及飞刀与刀具格挡。<br><sub><sup>Add charged shots, underbarrel grenade launchers, switchable Zeus abilities, throwing knives and knife parries.</sup></sub> |
| **手雷与区域<br><sub><sup>Grenades & zones</sup></sub>** | 可组合投掷后补充、近炸引信、追踪手雷、随机引信、爆风推力及医疗烟雾。<br><sub><sup>Combine grenade refills, proximity fuses, homing grenades, randomized fuses, blast impulse and healing smoke.</sup></sub> |
| **回合目标与小鸡<br><sub><sup>Objectives & chickens</sup></sub>** | 支持原生、鸡携带和可拾取的特殊炸弹，也可配置小鸡刷新、吃鸡和医疗针。<br><sub><sup>Use native, chicken-carried or pickup-style special bombs, and configure chicken spawning, eating and healthshots.</sup></sub> |
| **视角与提示<br><sub><sup>Camera & feedback</sup></sub>** | 支持第三人称、幽灵显隐、大头、夜视与 HUD 隐藏。模式名称、说明和游戏提示可分别翻译。<br><sub><sup>Use third-person views, ghost visibility, big heads, night vision and HUD hiding. Mode names, descriptions and game messages can be localized.</sup></sub> |
| **玩法组合<br><sub><sup>Combining abilities</sup></sub>** | 可按事件触发能力，也可配置首领玩法、足球、木墙与斜坡搭建，或在回合中加入随机变化。<br><sub><sup>Trigger abilities on events, configure boss rounds or football, build wooden walls and ramps, or introduce random changes during a round.</sup></sub> |

<details>
<summary><b>展开查看操作和配置细节 / Controls and configuration details</b></summary>

- 在启用该能力的模式里，按住开火可以蓄力；用检视键切换下挂发射器。两项设置都在 `base.mechanisms`。<br><sub><sup>In modes with these abilities, hold fire to charge a shot and use inspect to toggle the underbarrel launcher. Both are configured under `base.mechanisms`.</sup></sub>
- 自动连跳、空中辅助转向和自推可独立组合。挂墙时按住跳跃；抓钩时瞄准场景表面并按住使用键。<br><sub><sup>Bunnyhopping, air steering and shot knockback can be combined independently. Hold Jump to hang on a wall; aim at a world surface and hold Use to grapple.</sup></sub>
- 用 `world.grenade_guidance` 配置手雷追踪，用 `base.loadout.replenish` 补充已配发的手雷。<br><sub><sup>Configure homing grenades under `world.grenade_guidance` and refill grenades already in the loadout with `base.loadout.replenish`.</sup></sub>
- 用 `base.rules` 把事件和效果连起来，或用 `grants` 给选中的玩家发放能力。<br><sub><sup>Use `base.rules` to connect events to effects, or `grants` to give abilities to selected players.</sup></sub>

</details>

---

### 项目目录结构 / Project Layout

```text
bindings/              # S2SDK / NativeBase
configs/
├── funrounds.example.jsonc
├── i18n/
└── schemas/
crates/
├── funrounds-core/
└── funrounds-plugin/
docs/
packaging/
runtime/               # Runtime version pins
scripts/
ui-addon/              # Optional HUD sources
```

<details>
<summary><b>架构与可靠性 / Architecture & reliability</b></summary>

- `funrounds-core` 解析配置并处理玩法规则；`funrounds-plugin` 在游戏主线程调用 S2SDK 和 NativeBase。<br><sub><sup>`funrounds-core` parses configuration and applies game rules; `funrounds-plugin` calls S2SDK and NativeBase on the game thread.</sup></sub>
- 回合切换或停用玩法时，插件会尝试恢复自己改过的设置。缺少能力的模式不会进入随机池，可用 `fr_list next` 查看原因。<br><sub><sup>On a round change or when disabled, the plugin attempts to restore the settings it changed. Modes missing a capability stay out of random selection; use `fr_list next` to see why.</sup></sub>

</details>

---

### 指令列表 / Commands Reference

#### 服务端与管理指令 / Server and admin commands

| 指令<br><sub><sup>Command</sup></sub> | 参数<br><sub><sup>Arguments</sup></sub> | 作用<br><sub><sup>Use</sup></sub> |
| --- | --- | --- |
| `fr_status` | — | 查看当前模式、运行阶段和能力故障。<br><sub><sup>Show the current mode, round phase and capability failures.</sup></sub> |
| `fr_list` | `[next]` | 不带参数列出当前配置中的模式（含停用模式）；加 `next` 查看下一回合的可用性和缺少的能力。<br><sub><sup>List all modes in the active configuration, including disabled ones. Add `next` to see which modes can run next and what they are missing.</sup></sub> |
| `fr_next` | `<id \| random \| id <id>>` | 指定下一回合的模式，或恢复随机选择。模式 ID 恰好为 `random` 时用 `fr_next id random`。<br><sub><sup>Queue a mode for the next round or return to random selection. Use `fr_next id random` if the mode itself is named `random`.</sup></sub> |
| `fr_reload` | — | 校验配置和语言文件。成功后日志设置立即更新，玩法和语言文件在下一回合生效；失败时保留上一次有效配置。<br><sub><sup>Validate configuration and catalogs. On success, logging settings apply immediately; gameplay and text changes apply next round. A failed reload keeps the last valid configuration.</sup></sub> |
| `fr_enable` | `<0 \| 1>` | `0` 停用玩法并清理当前效果；`1` 启用玩法。<br><sub><sup>`0` disables gameplay and cleans up active effects; `1` enables gameplay.</sup></sub> |

`fr_status` 和 `fr_list` 仅限服务端控制台或 RCON。使用可选的 Permissions 插件时，已登录的玩家也可在游戏控制台运行已获授权的管理指令，权限节点分别为 `funrounds.admin.next`、`funrounds.admin.reload` 和 `funrounds.admin.enable`。<br><sub><sup>`fr_status` and `fr_list` are server-console/RCON only. With the optional Permissions plugin, authenticated players can run authorized management commands in the game console using `funrounds.admin.next`, `funrounds.admin.reload` and `funrounds.admin.enable`.</sup></sub>

#### 玩家控制台与聊天指令 / Player console and chat commands

| 控制台<br><sub><sup>Console</sup></sub> | 聊天<br><sub><sup>Chat</sup></sub> | 参数<br><sub><sup>Arguments</sup></sub> | 作用<br><sub><sup>Use</sup></sub> |
| --- | --- | --- | --- |
| `fr_info` | `!info` | — | 查看当前模式和玩法说明。<br><sub><sup>Show the current mode and its description.</sup></sub> |
| `fr_menu` | `!fr` | — | 打开 FunRounds 图形菜单，需要额外的 HUD 资源。<br><sub><sup>Open the FunRounds graphical menu. Requires optional HUD assets.</sup></sub> |
| `fr_pick` | `!pick` | `[1–4 \| random]` | 查看或选择当前提供的能力；如果允许随机，可用 `random`。<br><sub><sup>Review or select a currently offered ability. Use `random` when random selection is allowed.</sup></sub> |
| `fr_knock` | `!knock` | `[0\|1\|2]` | 设置开火自推偏好：`0` 关闭，`1` 地面和空中，`2` 仅空中（默认）；不带参数时轮换。模式可以强制开启自推。<br><sub><sup>Set shot knockback preference: `0` off, `1` ground and air, `2` airborne only (default); omit the value to cycle. A mode can force knockback.</sup></sub> |
| `fr_c4` | `!c4` | — | 模式允许时，T 队可用游戏现金购买 C4。<br><sub><sup>Buy C4 as a Terrorist when the mode allows it.</sup></sub> |
| `fr_suicide` | `!suicide` | — | 模式允许时启动 C4 自爆。<br><sub><sup>Start C4 self-detonation when the mode allows it.</sup></sub> |
| `fr_chicken` | `!chicken` | — | 条件满足时购买一只普通小鸡。<br><sub><sup>Buy an ordinary chicken when available.</sup></sub> |
| `fr_healthshot` | `!healthshot` | — | 条件满足时购买一支医疗针。<br><sub><sup>Buy a healthshot when available.</sup></sub> |
| `fr_nvg` | `!nvg` | — | 切换夜视仪。<br><sub><sup>Toggle night vision.</sup></sub> |

---

<a name="build-from-source"></a>

### 源码编译 / Building from Source

使用仓库固定的 Rust 工具链和 Python 3.11+。下例在 Windows 构建并打包。Linux 请按 [CI 的 Steam Runtime 构建步骤](.github/workflows/ci.yml)编译，再将打包参数改为 `--platform linux-x64`。ZIP 输出到 `dist/`。<br><sub><sup>Use the pinned Rust toolchain and Python 3.11+. The commands below build and package on Windows. On Linux, follow the [Steam Runtime build in CI](.github/workflows/ci.yml), then package with `--platform linux-x64`. The ZIP is written to `dist/`.</sup></sub>

```sh
cargo build --release --locked -p funrounds-plugin
python scripts/ci.py package --platform windows-x64
```

[CI](.github/workflows/ci.yml) 在 Windows 和 Linux 上验证并打包 FunRounds，Linux 使用 Steam Runtime。只有默认分支的推送更新了版本号、且两个平台都构建成功时，才会自动发布；预发布版本会标成 Pre-release。<br><sub><sup>[CI](.github/workflows/ci.yml) checks and packages FunRounds for Windows and Linux, using the Steam Runtime for Linux. A version change pushed to the default branch publishes only after both builds pass. Prerelease versions are marked as such.</sup></sub>

---

### 开源协议与作者 / License & Author

- **作者 / Author**: Mai Ooizumi ([@Mai-Ooizumi](https://github.com/Mai-Ooizumi))
- **开源协议 / License**: GNU Affero General Public License v3.0 or later ([AGPL-3.0-or-later](LICENSE))
