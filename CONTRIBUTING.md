# 贡献指南 / Contributing

### 报告问题和建议 / Report bugs and suggest changes

遇到问题或想讨论新玩法，可以先到 [GitHub Issues](https://github.com/Imomoe-Community/FunRounds-CS2/issues) 看看有没有相关条目。报错时，请写明 FunRounds、NativeBase、S2SDK 的版本和服务器平台；如果问题出现在回合里，再补上地图、复现步骤、预期结果和实际结果。<br><sub><sup>Check [GitHub Issues](https://github.com/Imomoe-Community/FunRounds-CS2/issues) for existing bug reports and ideas. For a bug, include the FunRounds, NativeBase and S2SDK versions and the server platform. For a round-specific issue, also include the map, reproduction steps, and what you expected to happen versus what happened.</sup></sub>

如果有帮助，附上相关的 `fr_status`、`fr_list next` 输出或一小段日志。需要提供配置时，尽量缩减成一个能复现问题的通用示例，去掉玩家数据、凭据和本机绝对路径。<br><sub><sup>Include relevant `fr_status` or `fr_list next` output or a short log excerpt if it helps. If the bug needs a config to reproduce, reduce it to a generic example and remove player data, credentials, and absolute local paths.</sup></sub>

---

### 找到要改的地方 / Find the right place to make a change

| 目录 / Path | 用途 / What belongs here |
| :--- | :--- |
| [`crates/funrounds-core`](crates/funrounds-core) | 配置解析和可脱离游戏服务端测试的玩法规则。<br><sub><sup>Configuration parsing and game rules that can be tested without a game server.</sup></sub> |
| [`crates/funrounds-plugin`](crates/funrounds-plugin) | 插件运行时、游戏事件和 S2SDK / NativeBase 调用。<br><sub><sup>The plugin runtime, game events, and S2SDK / NativeBase calls.</sup></sub> |
| [`configs/`](configs) | 一个通用示例、语言文件和供编辑器使用的 Schema。<br><sub><sup>One generic example, language catalogs, and editor schemas.</sup></sub> |

新增或修改配置字段后，用下列命令更新 Schema；要检查现有文件是否与代码一致，在命令末尾加 `--check`。修改玩家可见文本时，同步检查 `configs/i18n/` 下的中英文条目，并保留用到的占位符。<br><sub><sup>After changing config fields, regenerate the schemas with the command below. Append `--check` to check that the existing files match the code. For player-facing text changes, update the Chinese and English entries in `configs/i18n/` and keep their placeholders intact.</sup></sub>

```sh
cargo run --locked -p funrounds-core --features schema --bin generate-config-schema -- --out-dir configs/schemas
```

### 提交 PR 前 / Before opening a pull request

用仓库固定的 Rust 工具链，在仓库根目录运行这些检查：<br><sub><sup>Run these checks from the repository root with the pinned Rust toolchain:</sup></sub>

```sh
cargo fmt --all -- --check
cargo clippy --workspace --all-targets --locked -- -D warnings
cargo test --workspace --locked
```

- 改了配置或翻译，按[配置校验步骤](docs/configuration.md#validate)检查受影响的示例和语言文件。<br><sub><sup>For config or translation changes, follow the [validation steps](docs/configuration.md#validate) to check affected examples and catalogs.</sup></sub>
- 改了 CI、打包或发布脚本，运行 `python -B -m unittest discover -s scripts/tests -v`。需要测试可选工具时，使用 [CI 工作流](.github/workflows/ci.yml) 中该工具对应的检查命令。<br><sub><sup>For CI, packaging, or release scripts, run `python -B -m unittest discover -s scripts/tests -v`. For an optional tool, use its check command in the [CI workflow](.github/workflows/ci.yml).</sup></sub>
- 改了实际玩法或游戏内交互，在测试服走一遍受影响的操作。PR 里简要写清改了什么、怎么验证，相关 Issue 可以一起附上。<br><sub><sup>For gameplay or in-game interaction changes, try the affected action on a test server. In the PR, briefly describe what changed and how you verified it, and link any related issue.</sup></sub>
