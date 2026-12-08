# 快速开始 / Quickstart

本页带你装好 **FunRounds 0.8.3-Beta Test 1.1**，并在服务器上跑第一个示例回合。已经有旧版配置？先看[升级指南](migration.md)。<br><sub><sup>Install **FunRounds 0.8.3-Beta Test 1.1** and play your first example round. If you already have an older configuration, start with the [upgrade guide](migration.md).</sup></sub>

## 安装插件 / Install the plugin

1. 在 Windows x64 或 Linux x64 的 CS2 专用服务端装好 [Plugify](https://github.com/untrustedmodders/plugify)，启用 [Rust 语言模块 `1.3.0`](https://github.com/untrustedmodders/plugify-module-rust/releases/tag/v1.3.0) 和 [C++ 语言模块 `2.4.5`](https://github.com/untrustedmodders/plugify-module-cpp/releases/tag/v2.4.5)。S2SDK 还需要 PolyHook（至少 `2.5.7`）和 Configs（至少 `2.1.2`）。<br><sub><sup>Set up [Plugify](https://github.com/untrustedmodders/plugify) on a Windows x64 or Linux x64 CS2 dedicated server. Enable the [Rust language module `1.3.0`](https://github.com/untrustedmodders/plugify-module-rust/releases/tag/v1.3.0) and [C++ language module `2.4.5`](https://github.com/untrustedmodders/plugify-module-cpp/releases/tag/v2.4.5). S2SDK also needs PolyHook (`2.5.7` or newer) and Configs (`2.1.2` or newer).</sup></sub>
2. 从 [NativeBase `v0.8.0` 发布页](https://github.com/Imomoe-Community/Imomoe-NativeBase-CS2/releases/tag/v0.8.0) 下载同平台的 **NativeBase** 和配套 **S2SDK `3.5.2`** 两个 ZIP，分别按包内目录安装。FunRounds 的发布包不包含这两个依赖。<br><sub><sup>Download both the **NativeBase** ZIP and the matching **S2SDK `3.5.2`** ZIP for your platform from the [NativeBase `v0.8.0` release](https://github.com/Imomoe-Community/Imomoe-NativeBase-CS2/releases/tag/v0.8.0). Install each using its archive layout. The FunRounds ZIP does not include these dependencies.</sup></sub>
3. 从 [FunRounds 发布页](https://github.com/Imomoe-Community/FunRounds-CS2/releases) 下载同平台的 `0.8.3-beta.test.1.1` ZIP，把里面的 `addons/` 解压到服务器的 `game/csgo/`。如果该版本尚未发布，可[从源码构建](../README_ZH.md#build-from-source)。Linux 包内的 `libfunrounds_plugin.so` 请保留文件名。<br><sub><sup>Download the `0.8.3-beta.test.1.1` ZIP for your platform from [FunRounds Releases](https://github.com/Imomoe-Community/FunRounds-CS2/releases) and extract its `addons/` into the server's `game/csgo/`. If this version is not listed yet, [build it from source](../README_EN.md#build-from-source). Keep the filename `libfunrounds_plugin.so` on Linux.</sup></sub>

## 跑第一个回合 / Play your first round

首次安装时，在 `game/csgo/addons/plugify/configs/funrounds/` 里把 `funrounds.example.jsonc` 复制为 `funrounds.jsonc`，保留同级的 `i18n/` 和 `schemas/`。主文件里的 `"schema_version": 2` 表明它采用 JSONC v2。已有主配置时，请迁移或合并，不要用示例覆盖。<br><sub><sup>On a fresh install, copy `funrounds.example.jsonc` to `funrounds.jsonc` in `game/csgo/addons/plugify/configs/funrounds/` and keep the adjacent `i18n/` and `schemas/` directories. The main file's `"schema_version": 2` identifies it as JSONC v2. If you already have a config, migrate or merge it instead of replacing it with the example.</sup></sub>

启动服务器并载入地图，在服务端控制台或 RCON 执行：<br><sub><sup>Start the server, load a map, then run these commands in the server console or over RCON:</sup></sub>

```text
fr_status
fr_list next
```

看到 `example eligibility=eligible` 后，执行 `fr_next example`，再开始下一场正式回合。进游戏后用 `!info` 查看当前模式。通用示例会给玩家发放 FAMAS 和 P250，出生生命值为 120。<br><sub><sup>When you see `example eligibility=eligible`, run `fr_next example` and start the next live round. In game, use `!info` to check the active mode. The example gives players a FAMAS and a P250 and starts them with 120 health.</sup></sub>

示例跑通后，去[配置指南](configuration.md)调整自己的模式。<br><sub><sup>Once the example works, use the [configuration guide](configuration.md) to customize your own mode.</sup></sub>

---

<a name="upgrade"></a>

## 从旧版升级 / Upgrade an existing installation

如果旧 `funrounds.jsonc` 还是 v1，请先用 `funrounds-migrate` 把配置和模式文件转到新目录，再校验和替换。旧 `funrounds.toml` 需要按 v2 格式手动迁移。两条路线、语言文件和玩家偏好的处理都见[升级指南](migration.md)。<br><sub><sup>If your existing `funrounds.jsonc` is v1, use `funrounds-migrate` to convert the config and mode files into a new directory before validating and replacing them. Convert an older `funrounds.toml` by hand. The [upgrade guide](migration.md) covers both paths, catalogs, and player preferences.</sup></sub>

<a name="hud"></a>

## 安装可选 HUD / Install the optional HUD

想用 `!fr` 打开图形菜单，先编译随源码提供的 HUD，再让服务器和玩家客户端挂载同一份 addon。FunRounds ZIP 不包含这些资源。<br><sub><sup>To open the graphical menu with `!fr`, compile the HUD from the source checkout and mount the same addon on the server and clients. The FunRounds ZIP does not include these assets.</sup></sub>

在 Windows 的 CS2 Workshop Tools 中创建 `imomoe_ui` addon，把仓库中的 [`panorama/`](../ui-addon/content/csgo_addons/imomoe_ui/panorama) 复制到 CS2 安装目录下的 `content/csgo_addons/imomoe_ui/`。在 PowerShell 中把 `path/to/CS2` 换成实际安装目录，再运行下面的命令。每个页面先编译样式，再编译布局。<br><sub><sup>Create an addon named `imomoe_ui` in the Windows CS2 Workshop Tools. Copy the repository's [`panorama/`](../ui-addon/content/csgo_addons/imomoe_ui/panorama) into `content/csgo_addons/imomoe_ui/` under your CS2 installation. Replace `path/to/CS2` in the PowerShell example with your installation folder. Each page's stylesheet is compiled before its layout.</sup></sub>

```powershell
$cs2 = (Resolve-Path 'path/to/CS2').Path
$compiler = Join-Path $cs2 'game/bin/win64/resourcecompiler.exe'
$panorama = Join-Path $cs2 'content/csgo_addons/imomoe_ui/panorama'

Push-Location -LiteralPath (Split-Path -Parent $compiler)
try {
    foreach ($name in 'menu', 'round_banner', 'quick_defuse', 'choice_card') {
        foreach ($resource in "styles/custom_game/imomoe_ui/$name.css", "layout/custom_game/imomoe_ui/$name.xml") {
            & $compiler -i (Join-Path $panorama $resource)
            if ($LASTEXITCODE -ne 0) { throw "HUD compile failed: $resource" }
        }
    }
} finally {
    Pop-Location
}
```

在 `game/csgo_addons/imomoe_ui/panorama/` 下检查 `.vcss_c` 和 `.vxml_c`。将编译结果放入你自己的 Workshop addon，保留包内 `panorama/` 的相对路径。若服务器使用 [MultiAddonManager](https://github.com/Source2ZE/MultiAddonManager#convars)，在 `game/csgo/cfg/multiaddonmanager/multiaddonmanager.cfg` 的 `mm_extra_addons` 中加入自己的 Workshop ID；已有 ID 时用逗号追加。服务器也要读这些资源，不能只加到客户端列表。<br><sub><sup>Check for the compiled `.vcss_c` and `.vxml_c` files under `game/csgo_addons/imomoe_ui/panorama/`. Include them in your own Workshop addon, keeping their paths under `panorama/`. If you use [MultiAddonManager](https://github.com/Source2ZE/MultiAddonManager#convars), add your Workshop ID to `mm_extra_addons` in `game/csgo/cfg/multiaddonmanager/multiaddonmanager.cfg`, separating any existing IDs with commas. The server also needs these files, so use the shared list rather than the client-only list.</sup></sub>

保存挂载配置后，先重启测试服，确认 addon 已加载，再连进服务器输入 `!fr`。如果菜单仍不可用，检查服务器的 `GAME` 搜索路径和客户端是否挂载了同一版本，以及 `menu.vxml_c` 和 `menu.vcss_c` 是否齐全。<br><sub><sup>After saving the mount settings, restart the test server, confirm the addon loaded, then connect and type `!fr`. If the menu is still unavailable, check that the server's `GAME` search path and the client have the same addon version mounted and that both `menu.vxml_c` and `menu.vcss_c` are present.</sup></sub>

<a name="troubleshooting"></a>

## 没跑起来？ / Troubleshooting

| 看到什么 / What you see | 先检查这里 / Start here |
| --- | --- |
| 控制台找不到 `fr_status`<br><sub><sup>`fr_status` is not recognized</sup></sub> | 确认是在服务端控制台或 RCON 执行，再查 Plugify 是否加载了 FunRounds、NativeBase 和 S2SDK。Linux 还要确认 Rust 语言模块版本和 `libfunrounds_plugin.so` 文件名。<br><sub><sup>Use the server console or RCON, then check whether Plugify loaded FunRounds, NativeBase, and S2SDK. On Linux, also check the Rust language module version and the filename `libfunrounds_plugin.so`.</sup></sub> |
| `fr_list next` 提示没有有效的配置，或日志报配置错误<br><sub><sup>`fr_list next` reports no valid active config, or the log shows a config error</sup></sub> | 用 `fr_status` 的 `config=` 确认插件读取的是哪个 `funrounds.jsonc`，再检查报错指向的文件和字段。<br><sub><sup>Use the `config=` line in `fr_status` to find the `funrounds.jsonc` the plugin reads, then check the file and field named in the error.</sup></sub> |
| `fr_list next` 显示 `disabled` 或 `missing` | `disabled` 表示模式配置中未启用；`missing` 后面会列出这张地图或当前运行环境缺少的能力。<br><sub><sup>`disabled` means the mode is turned off in its config. `missing` lists capabilities unavailable on the current map or runtime.</sup></sub> |
| 已选模式但这回合没变<br><sub><sup>The selected mode has not started yet</sup></sub> | `fr_next` 只指定下一场正式回合。用 `fr_status` 确认 `enabled=true`，然后等热身结束或当前回合打完。<br><sub><sup>`fr_next` queues the next live round. Confirm `enabled=true` in `fr_status`, then wait for warmup or the current round to finish.</sup></sub> |
| `!fr` 提示菜单不可用<br><sub><sup>`!fr` reports that the menu is unavailable</sup></sub> | 按 [HUD 安装步骤](#hud)检查资源；也可继续用 `!info`、`!knock` 和 `!nvg`。<br><sub><sup>Check the assets using the [HUD setup steps](#hud), or use `!info`, `!knock`, and `!nvg` instead.</sup></sub> |

更多细节见 Plugify 日志目录下的 `funrounds/funrounds-YYYY-MM-DD.log`。需要临时增加日志时，把 `logging.file_level` 设为 `debug` 并执行 `fr_reload`；排查结束后改回 `info` 并再次重载。<br><sub><sup>For more detail, look in `funrounds/funrounds-YYYY-MM-DD.log` under the Plugify logs directory. To log more temporarily, set `logging.file_level` to `debug` and run `fr_reload`. Restore `info` and reload again when you're done.</sup></sub>
