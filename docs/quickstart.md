# 快速开始 / Quickstart

本页带你装好 **FunRounds 0.7.0-beta.test.1**，并在服务器上跑第一个示例回合。用发布包安装时，不需要编译插件或自己写模式。<br><sub><sup>Install **FunRounds 0.7.0-beta.test.1** and play your first example round. With the release ZIP, there is no need to compile the plugin or write a mode.</sup></sub>

## 安装插件 / Install the plugin

1. 在 Windows x64 或 Linux x64 的 CS2 专用服务端装好 [Plugify](https://github.com/untrustedmodders/plugify)，启用 Rust 和 C++ 语言模块，并安装 PolyHook（至少 `2.5.7`）和 Configs（至少 `2.1.2`）。<br><sub><sup>Set up [Plugify](https://github.com/untrustedmodders/plugify) on a Windows x64 or Linux x64 CS2 dedicated server. Enable its Rust and C++ language modules and install PolyHook (`2.5.7` or newer) and Configs (`2.1.2` or newer).</sup></sub>
2. 从 [NativeBase v0.5.1 发布页](https://github.com/Imomoe-Community/Imomoe-NativeBase-CS2/releases/tag/v0.5.1) 下载同平台的 **NativeBase** 和配套 **S2SDK 3.5.2**，按包内目录安装。<br><sub><sup>Download both **NativeBase** and its matching **S2SDK 3.5.2** for your platform from the [NativeBase v0.5.1 release](https://github.com/Imomoe-Community/Imomoe-NativeBase-CS2/releases/tag/v0.5.1). Install them using each archive's directory layout.</sup></sub>
3. 从 [FunRounds 发布页](https://github.com/Imomoe-Community/FunRounds-CS2/releases) 下载同平台的 `0.7.0-beta.test.1` ZIP，把里面的 `addons/` 解压到服务器的 `game/csgo/`。FunRounds 的 ZIP 不含 NativeBase 或 S2SDK。如果发布页还没有这个版本，用 [README 的源码编译步骤](../README.md#源码编译--building-from-source)打包；旧版 ZIP 使用的配置不同。<br><sub><sup>Download the `0.7.0-beta.test.1` ZIP for your platform from [FunRounds Releases](https://github.com/Imomoe-Community/FunRounds-CS2/releases) and extract its `addons/` into the server's `game/csgo/`. The FunRounds ZIP does not include NativeBase or S2SDK. If that version is not listed yet, [build the package from source](../README_EN.md#building-from-source); older ZIPs use a different config.</sup></sub>

## 跑第一个回合 / Play your first round

在 `game/csgo/addons/plugify/configs/funrounds/` 里，把 `funrounds.example.jsonc` 复制为 `funrounds.jsonc`，保留同级的 `i18n/` 和 `schemas/`。如果已有正在使用的 `funrounds.jsonc`，不要用示例覆盖它。<br><sub><sup>In `game/csgo/addons/plugify/configs/funrounds/`, copy `funrounds.example.jsonc` to `funrounds.jsonc` and keep the adjacent `i18n/` and `schemas/` directories. Do not replace an existing active config with the example.</sup></sub>

启动服务器并载入地图，在服务端控制台或 RCON 执行：<br><sub><sup>Start the server, load a map, then run these commands in the server console or over RCON:</sup></sub>

```text
fr_status
fr_list next
```

看到 `example eligibility=eligible` 后，执行 `fr_next example`，再开始下一场正式回合。进入游戏后用 `!frinfo` 查看当前模式；通用示例会给玩家发放 FAMAS 和 P250，出生生命值是 120。<br><sub><sup>When you see `example eligibility=eligible`, run `fr_next example` and start the next live round. In game, use `!frinfo` to check the active mode. The generic example gives players a FAMAS and a P250 and starts them with 120 health.</sup></sub>

示例跑通后，去[配置指南](configuration.md)调整自己的模式。<br><sub><sup>Once the example works, use the [configuration guide](configuration.md) to customize your own mode.</sup></sub>

---

<a name="upgrade"></a>

## 从 0.4 升级 / Upgrade from 0.4

1. 停服，备份旧插件、配置、语言文件和玩家偏好。切换到配套的 NativeBase 和 S2SDK 时，把旧 `funrounds_native` 移出部署目录，避免与新插件一起加载。<br><sub><sup>Stop the server and back up the old plugin, config, catalogs, and player preferences. When switching to the paired NativeBase and S2SDK, move the old `funrounds_native` out of the deployment directory so it does not load alongside the new plugins.</sup></sub>
2. 新版不会自动转换旧 TOML。用通用示例作参考，在副本中把 `health` 移到 `stats`，`weapons` 移到 `loadout`，`gravity` 移到 `movement`，再把其余旧字段逐项对照 [配置指南和 Schema](configuration.md#files)。有现成的 JSONC 配置或语言文件时，备份后合并所需改动，不要覆盖。<br><sub><sup>The new version does not convert old TOML automatically. Use the generic example as a reference: in a copy, move `health` into `stats`, `weapons` into `loadout`, and `gravity` into `movement`. Check the remaining fields against the [configuration guide and schemas](configuration.md#files). Back up existing JSONC configs and catalogs, then merge the changes you need.</sup></sub>
3. 按[配置指南](configuration.md#validate)校验迁移后的主文件、模式和语言。启动新版后，先用 `fr_status` 和 `fr_list next` 检查，再试一回合。<br><sub><sup>Follow the [configuration guide](configuration.md#validate) to validate the migrated main file, modes, and catalogs. After starting the new version, run `fr_status` and `fr_list next` before trying a round.</sup></sub>

如需保留旧 `fr_players.toml` 里的开火自推偏好，在启动新版前从源码仓库运行下列命令。参数是服务器的 Plugify `configs` 目录。旧文件会保留，已有的 `funrounds/players.jsonc` 不会被覆盖。<br><sub><sup>To keep shot-knockback preferences from `fr_players.toml`, run this command from the source repository before starting the new version. Pass the server's Plugify `configs` directory. The tool keeps the old file and does not overwrite an existing `funrounds/players.jsonc`.</sup></sub>

```sh
cargo run --locked -p funrounds-core --features legacy-preferences --bin migrate-player-preferences -- "path/to/server/game/csgo/addons/plugify/configs"
```

<a name="troubleshooting"></a>

## 没跑起来？ / Troubleshooting

| 看到什么 / What you see | 先检查这里 / Start here |
| --- | --- |
| 控制台找不到 `fr_status`<br><sub><sup>`fr_status` is not recognized</sup></sub> | 确认是在服务端控制台或 RCON 执行，再查 Plugify 是否加载了 FunRounds、NativeBase 和 S2SDK。<br><sub><sup>Use the server console or RCON, then check whether Plugify loaded FunRounds, NativeBase, and S2SDK.</sup></sub> |
| `fr_list next` 提示没有有效的配置，或日志报配置错误<br><sub><sup>`fr_list next` reports no valid active config, or the log shows a config error</sup></sub> | 用 `fr_status` 的 `config=` 确认插件读取的是哪个 `funrounds.jsonc`，再检查报错指向的文件和字段。<br><sub><sup>Use the `config=` line in `fr_status` to find the `funrounds.jsonc` the plugin reads, then check the file and field named in the error.</sup></sub> |
| `fr_list next` 显示 `disabled` 或 `missing` | `disabled` 表示模式配置中未启用；`missing` 后面会列出这张地图或当前运行环境缺少的能力。<br><sub><sup>`disabled` means the mode is turned off in its config. `missing` lists capabilities unavailable on the current map or runtime.</sup></sub> |
| 已选模式但这回合没变<br><sub><sup>The selected mode has not started yet</sup></sub> | `fr_next` 只指定下一场正式回合。用 `fr_status` 确认 `enabled=true`，然后等热身结束或当前回合打完。<br><sub><sup>`fr_next` queues the next live round. Confirm `enabled=true` in `fr_status`, then wait for warmup or the current round to finish.</sup></sub> |

更多细节见 Plugify 日志目录下的 `funrounds/funrounds-YYYY-MM-DD.log`。需要临时增加日志时，把 `logging.file_level` 设为 `debug` 并执行 `fr_reload`；排查结束后改回 `info` 并再次重载。<br><sub><sup>For more detail, look in `funrounds/funrounds-YYYY-MM-DD.log` under the Plugify logs directory. To log more temporarily, set `logging.file_level` to `debug` and run `fr_reload`. Restore `info` and reload again when you're done.</sup></sub>
