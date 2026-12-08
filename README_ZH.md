<div align="center">

# FunRounds-CS2

[![License: AGPL-3.0](https://img.shields.io/badge/License-AGPL--3.0-blue.svg)](LICENSE)
[![Version](https://img.shields.io/badge/Version-0.8.3--beta.test.1.1-informational.svg)](Cargo.toml)
[![Rust Version](https://img.shields.io/badge/Rust-1.100.1-orange.svg)](rust-toolchain.toml)
![Platform: Windows and Linux x64](https://img.shields.io/badge/Platform-Windows%20%7C%20Linux%20x64-lightgrey.svg)
[![Framework](https://img.shields.io/badge/Framework-Plugify%20%2B%20S2SDK-success.svg)](https://github.com/untrustedmodders/plugify)

**在 CS2 专用服务端组合自己的娱乐回合**

[English](README_EN.md) • [简体中文](README_ZH.md)

</div>

---

### 项目简介

**FunRounds-CS2** 是基于 [Plugify](https://github.com/untrustedmodders/plugify) 的 Rust 服务端插件。用 JSONC v2 把配装、移速、伤害或回合目标组合成模式。插件会在开局选择可用模式，管理员也可以指定下一回合。发布包提供一个通用示例。

0.8.3-Beta Test 1.1 搭配 Rust 语言模块 `1.3.0`、NativeBase `0.8.0` 和 S2SDK `3.5.2`。下载和安装顺序见[快速开始](docs/quickstart.md)。

---

### 文档

| 指南 | 适合什么时候看 |
| --- | --- |
| [快速开始](docs/quickstart.md) | 安装依赖、跑第一个回合和排查常见问题。 |
| [升级指南](docs/migration.md) | 把 JSONC v1 或旧 TOML 迁到 v2，再切换服务器。 |
| [配置指南](docs/configuration.md) | 用 JSONC v2 改配装、按队叠加设置、复用预设和校验配置。 |
| [贡献指南](CONTRIBUTING.md) | 报告问题、修改代码和提交 PR。 |

---

### 核心特性

| 玩法 | 效果 |
| --- | --- |
| **配装与弹药** | 按队伍发放武器和刀具，可按物品栏抽选、击杀换枪。弹药可保留游戏原设、无限备弹、无限弹匣或单发装填；还可同步换弹。 |
| **属性与机动** | 可设置固定或随机生命与护甲，调整移速、重力和摩擦力。支持连跳、空中转向辅助、挂墙、抓钩，以及在找到安全落点的地图上放置蹦床。 |
| **战斗与治疗** | 可按武器调整伤害、后坐和射速。也可开启吸血、反伤、友军射击治疗、脱战回血和死亡爆炸。 |
| **武器能力** | 支持蓄力射击、下挂榴弹发射器、电击枪能力切换，以及飞刀与刀具格挡。 |
| **手雷与区域** | 可组合投掷后补充、近炸引信、追踪手雷、随机引信、爆风推力及医疗烟雾。 |
| **回合目标与小鸡** | 支持原生、鸡携带和可拾取的特殊炸弹，也可配置小鸡刷新、吃鸡和医疗针。 |
| **视角与提示** | 支持第三人称、幽灵显隐、大头、夜视与 HUD 隐藏。模式名称、说明和游戏提示可分别翻译。 |
| **玩法组合** | 可按事件触发能力，也可配置首领玩法、足球、木墙与斜坡搭建，或在回合中加入随机变化。 |

<details>
<summary><b>展开查看操作和配置细节</b></summary>

- 在启用该能力的模式里，按住开火可以蓄力；用检视键切换下挂发射器。两项设置都在 `base.mechanisms`。
- 自动连跳、空中辅助转向和自推可独立组合。挂墙时按住跳跃；抓钩时瞄准场景表面并按住使用键。
- 用 `world.grenade_guidance` 配置手雷追踪，用 `base.loadout.replenish` 补充已配发的手雷。
- 用 `base.rules` 把事件和效果连起来，或用 `grants` 给选中的玩家发放能力。

</details>

---

### 项目目录结构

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
runtime/               # 运行时版本
scripts/
ui-addon/              # 可选的 HUD 源文件
```

<details>
<summary><b>架构与可靠性</b></summary>

- `funrounds-core` 解析配置并处理玩法规则；`funrounds-plugin` 在游戏主线程调用 S2SDK 和 NativeBase。
- 回合切换或停用玩法时，插件会尝试恢复自己改过的设置。缺少能力的模式不会进入随机池，可用 `fr_list next` 查看原因。

</details>

---

### 指令列表

#### 服务端与管理指令

| 指令 | 参数 | 作用 |
| --- | --- | --- |
| `fr_status` | — | 查看当前模式、运行阶段和能力故障。 |
| `fr_list` | `[next]` | 不带参数列出当前配置中的模式（含停用模式）；加 `next` 查看下一回合的可用性和缺少的能力。 |
| `fr_next` | `<id \| random \| id <id>>` | 指定下一回合的模式，或恢复随机选择。模式 ID 恰好为 `random` 时用 `fr_next id random`。 |
| `fr_reload` | — | 校验配置和语言文件。成功后日志设置立即更新，玩法和语言文件在下一回合生效；失败时保留上一次有效配置。 |
| `fr_enable` | `<0 \| 1>` | `0` 停用玩法并清理当前效果；`1` 启用玩法。 |

`fr_status` 和 `fr_list` 仅限服务端控制台或 RCON。使用可选的 Permissions 插件时，已登录的玩家也可在游戏控制台运行已获授权的管理指令，权限节点分别为 `funrounds.admin.next`、`funrounds.admin.reload` 和 `funrounds.admin.enable`。

#### 玩家控制台与聊天指令

| 控制台 | 聊天 | 参数 | 作用 |
| --- | --- | --- | --- |
| `fr_info` | `!info` | — | 查看当前模式和玩法说明。 |
| `fr_menu` | `!fr` | — | 打开 FunRounds 图形菜单，需要额外的 HUD 资源。 |
| `fr_pick` | `!pick` | `[1–4 \| random]` | 查看或选择当前提供的能力；如果允许随机，可用 `random`。 |
| `fr_knock` | `!knock` | `[0\|1\|2]` | 设置开火自推偏好：`0` 关闭，`1` 地面和空中，`2` 仅空中（默认）；不带参数时轮换。模式可以强制开启自推。 |
| `fr_c4` | `!c4` | — | 模式允许时，T 队可用游戏现金购买 C4。 |
| `fr_suicide` | `!suicide` | — | 模式允许时启动 C4 自爆。 |
| `fr_chicken` | `!chicken` | — | 条件满足时购买一只普通小鸡。 |
| `fr_healthshot` | `!healthshot` | — | 条件满足时购买一支医疗针。 |
| `fr_nvg` | `!nvg` | — | 切换夜视仪。 |

---

<a name="build-from-source"></a>

### 源码编译

使用仓库固定的 Rust 工具链和 Python 3.11+。下例在 Windows 构建并打包。Linux 请按 [CI 的 Steam Runtime 构建步骤](.github/workflows/ci.yml)编译，再将打包参数改为 `--platform linux-x64`。ZIP 输出到 `dist/`。

```sh
cargo build --release --locked -p funrounds-plugin
python scripts/ci.py package --platform windows-x64
```

[CI](.github/workflows/ci.yml) 在 Windows 和 Linux 上验证并打包 FunRounds，Linux 使用 Steam Runtime。只有默认分支的推送更新了版本号、且两个平台都构建成功时，才会自动发布；预发布版本会标成 Pre-release。

---

### 开源协议与作者

- **作者**: Mai Ooizumi ([@Mai-Ooizumi](https://github.com/Mai-Ooizumi))
- **开源协议**: GNU Affero General Public License v3.0 or later ([AGPL-3.0-or-later](LICENSE))
