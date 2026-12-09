# 升级指南 / Upgrade Guide

FunRounds `0.8.3-Beta Test 1.1` 读取 **JSONC v2**。先看服务器的旧主配置是哪一种，再选升级路线。<br><sub><sup>FunRounds `0.8.3-Beta Test 1.1` reads **JSONC v2**. Identify your current main config to choose the right upgrade path.</sup></sub>

| 现有配置 / Current config | 怎么升级 / Upgrade path |
| --- | --- |
| JSONC v1（例如 0.7 的 `funrounds.jsonc`，主文件没有 `"schema_version": 2`）<br><sub><sup>JSONC v1, such as the 0.7 `funrounds.jsonc` without `"schema_version": 2` in the main file</sup></sub> | 用 [`funrounds-migrate`](#jsonc-v1) 转成 v2；只加 `"schema_version": 2` 不会转换字段。<br><sub><sup>Use [`funrounds-migrate`](#jsonc-v1) to convert it. Adding `"schema_version": 2` alone does not convert the fields.</sup></sub> |
| 旧版 `funrounds.toml` / Legacy `funrounds.toml` | 按 [v2 格式手动迁移](#legacy-toml)。<br><sub><sup>Rebuild the config manually in [v2 format](#legacy-toml).</sup></sub> |
| `funrounds.jsonc` 已有 `"schema_version": 2` / Already on v2 | 升级运行时和插件前，先用新版[校验器](configuration.md#validate)检查现有配置。<br><sub><sup>Check your config with the new [validator](configuration.md#validate) before upgrading the runtime dependencies and plugin.</sup></sub> |

<a name="jsonc-v1"></a>

## 把 JSONC v1 转成 v2 / Convert JSONC v1 to v2

把旧配置目录复制一份，带上主文件、`modes/` 和自定义 `i18n/`。在 **新版源码仓库** 根目录执行下面的命令。输出选新的空目录，并放在输入目录之外。<br><sub><sup>Copy the old config directory, including the main file, `modes/`, and any custom `i18n/` catalogs. Run this from the **new release's source checkout**. Choose a new, empty output directory outside the input directory.</sup></sub>

```sh
cargo run --locked -p funrounds-core --bin funrounds-migrate -- --input "path/to/funrounds-v1" --output "path/to/funrounds-v2"
```

`--input` 可以是目录，也可以是其中的主 JSONC 文件。工具读取主文件旁的 `modes/` 和 `i18n/`，不改写源文件；输出包括 v2 主配置、转换后的模式和语言文件（如果有），以及 `presets/01-extracted.jsonc` 和 `world_presets/01-mutators.jsonc`。把新版随包的 `schemas/` 复制到新配置目录，编辑器里的 Schema 路径才会指向新版定义。<br><sub><sup>Pass either the directory or its main JSONC file as `--input`. The tool reads the adjacent `modes/` and `i18n/` without changing the source files. It writes a v2 main config, any converted modes and catalogs, plus `presets/01-extracted.jsonc` and `world_presets/01-mutators.jsonc`. Copy `schemas/` from the new package into the new config directory so editor validation uses the new definitions.</sup></sub>

### 迁移工具报错怎么办？ / If the converter reports an error

| 提示 / Message | 怎么处理 / What to do |
| --- | --- |
| 输出目录非空或含多余 JSONC 文件<br><sub><sup>Non-empty output or extra JSONC fragment</sup></sub> | 换一个空目录。旧文件留在输出里，插件加载时会把它们也读进去。<br><sub><sup>Choose an empty directory. Any leftover config fragments would also be loaded by the plugin.</sup></sub> |
| 旧语言文件缺少新增提示<br><sub><sup>Old catalogs are missing new messages</sup></sub> | 在转换命令末尾加 `--allow-fallback`。转换后以新版随包语言文件为底，合并自己的译文和自定义键，再重新校验。缺失的必需标签或占位符错误仍需要修正。<br><sub><sup>Append `--allow-fallback` to the conversion command. After conversion, start with the new bundled catalogs, merge your translations and custom keys, and validate again. Missing required labels and invalid placeholders still need fixing.</sup></sub> |
| 数值叠加与 v1 的结果不同<br><sub><sup>Numeric stacking would differ from v1</sup></sub> | 先按提示检查相关模式和预设。确认接受新结果后，才用 `--allow-v2-numeric-stacking` 重新转换，并在测试服核对。<br><sub><sup>Review the mode and presets named in the warning. Use `--allow-v2-numeric-stacking` only if you accept the new result, and check it on a test server.</sup></sub> |

没有自定义语言文件时，直接用新包的 `i18n/`。有自定义翻译时，保留自定义名称、说明键，以及新版提示使用的占位符，例如 `{version}`。单独运行下列命令检查完整的候选目录：<br><sub><sup>If you have no custom catalogs, use `i18n/` from the new package. Otherwise, keep your custom label keys and the placeholders used by the new messages, such as `{version}`. Validate the complete candidate separately:</sup></sub>

```sh
cargo run --locked -p funrounds-core --bin validate-config -- "path/to/funrounds-v2/funrounds.jsonc" --i18n-dir "path/to/funrounds-v2/i18n"
```

<a name="legacy-toml"></a>

## 从旧 TOML 迁移 / Migrate from legacy TOML

`funrounds-migrate` 只转换 JSONC v1。用[通用 v2 示例](../configs/funrounds.example.jsonc)另建主文件，逐项搬入需要保留的设置：例如生命值放在 `base.modifiers.health`，武器放在 `base.loadout.weapons`，重力放在 `base.modifiers.gravity`。按[配置指南](configuration.md)核对其他配置项，再校验新配置。<br><sub><sup>`funrounds-migrate` only converts JSONC v1. Start a separate main file from the [generic v2 example](../configs/funrounds.example.jsonc) and transfer the settings you want to keep. For example, put health in `base.modifiers.health`, weapons in `base.loadout.weapons`, and gravity in `base.modifiers.gravity`. Use the [configuration guide](configuration.md) for the rest, then validate the new config.</sup></sub>

玩家偏好是另一份数据。已有 `funrounds/players.jsonc` 时继续保留；如果只有旧 `fr_players.toml`，可在启动新版前，用下面的命令转换开火自推偏好。参数是服务器的 Plugify `configs` 目录。工具保留旧文件，也不会覆盖已有的 `players.jsonc`。<br><sub><sup>Player preferences are separate. Keep an existing `funrounds/players.jsonc`. If you only have `fr_players.toml`, use this command before starting the new version to convert shot-knockback preferences. Pass the server's Plugify `configs` directory. The converter keeps the source and does not overwrite an existing `players.jsonc`.</sup></sub>

```sh
cargo run --locked -p funrounds-core --features legacy-preferences --bin migrate-player-preferences -- "path/to/server/game/csgo/addons/plugify/configs"
```

## 切换服务器 / Switch the server over

1. 停服，备份旧插件、运行时依赖、完整配置和玩家偏好。按[安装步骤](quickstart.md)更新运行时和 FunRounds；如果还装有独立的 `funrounds_native`，将它移出部署目录。Linux 上用新版的 `libfunrounds_plugin.so`，把旧的无 `lib` 前缀文件留在备份里。<br><sub><sup>Stop the server and back up the old plugin, runtime dependencies, full config, and preferences. Follow the [installation steps](quickstart.md) to update the runtime and FunRounds. If a standalone `funrounds_native` is still installed, take it out of the deployment directory. On Linux, use the new `libfunrounds_plugin.so` and keep the old file without the `lib` prefix in the backup.</sup></sub>
2. 把已校验的 v2 主文件、模式、预设和语言作为一套配置放上去，保留 `players.jsonc`。不要把旧模式或预设文件混进新目录。<br><sub><sup>Install the validated v2 main file, modes, presets, and catalogs as a set, keeping `players.jsonc`. Leave old mode or preset fragments out of the new directory.</sup></sub>
3. 启动并载入地图。先执行 `fr_status` 和 `fr_list next`，再用 `fr_next <id>` 试一个自己的模式。需要回退时，停服并一起恢复旧插件、运行时和配置，不要让旧插件读取 v2 配置。<br><sub><sup>Start the server and load a map. Run `fr_status` and `fr_list next`, then try one of your modes with `fr_next <id>`. To roll back, stop the server and restore the old plugin, runtime, and config together. Do not run the old plugin against a v2 config.</sup></sub>
