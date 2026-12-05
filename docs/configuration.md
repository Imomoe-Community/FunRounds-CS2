# 配置指南 / Configuration Guide

先按[快速开始](quickstart.md)跑一回合，再从随包的[通用示例](../configs/funrounds.example.jsonc)改起。下面用同一个 `example` 模式演示怎么覆盖默认值，再把模式拆成单独的文件。<br><sub><sup>Play a round using the [quickstart](quickstart.md), then customize the [bundled example](../configs/funrounds.example.jsonc). This guide uses the same `example` mode to show how to override defaults and then move the mode into its own file.</sup></sub>

---

<a name="files"></a>

## 该改哪个文件？ / Where do settings go?

下面的路径都相对于服务器上的 `game/csgo/addons/plugify/configs/funrounds/`。<br><sub><sup>Paths below are relative to `game/csgo/addons/plugify/configs/funrounds/` on the server.</sup></sub>

| 文件 / File | 放什么 / What goes here | 字段参考 / Reference |
| --- | --- | --- |
| `funrounds.jsonc` | 全局语言和日志、共享的 `defaults` 和 `weapon_groups`，以及 `warmup`。只有几个模式时，可以直接放在这里的 `modes` 数组。<br><sub><sup>Global language and logging, shared `defaults` and `weapon_groups`, and `warmup`. With only a few modes, keep them in this file's `modes` array.</sup></sub> | [主配置 / Main config](../configs/schemas/funrounds.schema.json) |
| `modes/*.jsonc` | 按文件管理模式；每个文件可以是模式数组，也可以是含 `modes` 数组的对象。<br><sub><sup>Organize modes in separate files. Each file can be a mode array or an object containing a `modes` array.</sup></sub> | [模式 / Modes](../configs/schemas/modes.schema.json) |
| `i18n/*.jsonc` | 模式名称、玩法说明和游戏内提示。<br><sub><sup>Mode names, descriptions, and in-game messages.</sup></sub> | [语言文件 / Catalogs](../configs/schemas/i18n.schema.json) |

给 JSONC 文件设置 `$schema`，支持 JSON Schema 的编辑器就能提示字段和取值。Schema 文件已随包提供，路径按当前文件所在目录计算。<br><sub><sup>Set `$schema` in a JSONC file to get field and value suggestions in editors that support JSON Schema. The schemas are included in the package; paths are relative to the file being edited.</sup></sub>

## 改一个模式，还是让所有模式都继承？ / Change one mode or set a default?

下面是一份可以单独使用的主配置。每个模式都要有 `id`、`enabled`、名称和说明。`id` 只能用英文字母、数字、下划线和短横线，是 `fr_next` 使用的标识；玩家看到的是名称。<br><sub><sup>This main config can be used on its own. Each mode needs an `id`, `enabled`, a name, and a description. Use only ASCII letters, digits, underscores, or hyphens in the `id`. It is what you pass to `fr_next`; players see the name instead.</sup></sub>

```jsonc
{
  "$schema": "./schemas/funrounds.schema.json",
  "defaults": {
    "stats": { "health": 120, "armor": 50 },
    "movement": { "friction": 4 }
  },
  "modes": [
    {
      "id": "example",
      "enabled": true,
      "name": "Example",
      "description": "Demonstrates how to override shared settings.",
      "stats": { "health": 150 },
      "movement": { "friction": null }
    }
  ]
}
```

- `health` 在模式里写了 `150`，所以覆盖 `120`；`armor` 没写，仍然是 `50`。<br><sub><sup>The mode overrides `health` from `120` to `150`; it leaves `armor` unset, so it inherits `50`.</sup></sub>
- `friction: null` 清除继承的摩擦力覆盖，让该模式保留服务器自己的摩擦力。只有字段允许时才用 `null` 或 `false` 清除选项；例如 `loadout.weapons` 可以用 `[]` 明确替换成空配装，不能用 `null`。<br><sub><sup>`friction: null` clears the inherited friction override, leaving the server's friction in place. Use `null` or `false` to clear an option only when that field allows it. For example, `loadout.weapons` accepts `[]` to replace the plan with an empty one, not `null`.</sup></sub>
- 热身单独配置在 `warmup`，不会继承 `defaults`，也不会加入正式回合的随机池。热身和正式回合都可以引用同一组 `weapon_groups`。<br><sub><sup>Set up warmup separately in `warmup`: it does not inherit `defaults` or enter the live round's random pool. Warmup and live modes can still refer to the same `weapon_groups`.</sup></sub>

## 把模式拆成多个文件 / Split modes into separate files

先在配置目录的副本里试改，保留原有 `i18n/` 和 `schemas/`。下面这两个文件一起替换上面的单文件示例，并增加一个武器组供模式引用。若把已有模式移到 `modes/`，记得从主文件删掉原条目：两处都会读取，同一个 `id` 只能出现一次。<br><sub><sup>Try this in a copy of the config directory, keeping `i18n/` and `schemas/`. The two files below replace the single-file example and add a reusable weapon group. If you move an existing mode to `modes/`, remove its old entry from the main file: both locations are read, and each `id` must be unique.</sup></sub>

**`funrounds.jsonc`**

```jsonc
{
  "$schema": "./schemas/funrounds.schema.json",
  "i18n": { "default_language": "zh-CN" },
  "weapon_groups": { "primary_options": ["famas", "galilar"] },
  "defaults": {
    "loadout": { "clear_weapons": "all", "give_weapons": "all" },
    "stats": { "health": 120, "armor": 50 }
  }
}
```

**`modes/01-example.jsonc`**

```jsonc
{
  "$schema": "../schemas/modes.schema.json",
  "modes": [
    {
      "id": "example",
      "enabled": true,
      "name_key": "mode.example.name",
      "description_key": "mode.example.description",
      "loadout": { "weapons": ["@primary_options", "p250"] },
      "stats": { "health": 150 }
    }
  ]
}
```

这个模式的生命值是 150，护甲沿用默认的 50。配装的简写按武器槽各选一件：主武器从 `@primary_options` 引用的武器组里选，副武器固定为 `p250`。物品 ID 不带 `weapon_` 前缀。<br><sub><sup>This mode sets health to 150 and inherits 50 armor. The loadout shorthand picks one weapon per listed slot: a primary from the group referenced by `@primary_options` and a `p250` as the secondary. Use item IDs without the `weapon_` prefix.</sup></sub>

### 每次出生重新抽配装 / Redraw equipment on each spawn

想让每次出生都重新抽主武器，可以把上面的 `loadout.weapons` 换成下面的对象。`give` 固定发放，`pick` 指定从哪组抽几件。`per_spawn` 设为 `true` 时，每次出生都抽；省略或设为 `false` 时，整回合共用一次抽取结果。<br><sub><sup>To redraw the primary on each spawn, replace `loadout.weapons` with the object below. `give` lists the fixed items; `pick` specifies the pool and how many to draw. Set `per_spawn` to `true` for a fresh draw on each spawn, or leave it unset or `false` to share one draw for the round.</sup></sub>

```jsonc
{
  "give": ["p250"],
  "pick": [{ "from": "@primary_options", "count": 1 }],
  "per_spawn": true
}
```

## 常用字段怎么选 / Common settings

路径是相对于某个模式的。如果这些设置要给所有正式回合共用，可以放在主文件的 `defaults`。<br><sub><sup>Paths are relative to a mode. To share these settings across live modes, put them under `defaults` in the main file.</sup></sub>

| 想改什么 / Goal | 字段和取值 / Fields and values |
| --- | --- |
| 调整出生属性 / Spawn attributes | `stats.health` 和 `stats.armor` 可用固定整数，或用 `{"min": 100, "max": 120}` 这样的范围。<br><sub><sup>Use an integer or a range such as `{"min": 100, "max": 120}` for `stats.health` and `stats.armor`.</sup></sub> |
| 调整移速和重力 / Speed and gravity | `movement.speed` 与 `movement.gravity` 是倍率，大于 `0` 且不超过 `10`。`1.0` 保持原速或原重力，`0.8` 表示 80%。<br><sub><sup>`movement.speed` and `movement.gravity` are multipliers above `0` and at most `10`. `1.0` keeps native speed or gravity; `0.8` means 80%.</sup></sub> |
| 决定哪队清除或获得配装 / Who loses or receives equipment | `loadout.clear_weapons`、`loadout.give_weapons` 可分别设为 `all`、`terrorists`、`counter_terrorists` 或 `none`。指定一套新的 `loadout.weapons` 会替换继承的配装，不会把两套拼在一起。<br><sub><sup>Set `loadout.clear_weapons` and `loadout.give_weapons` separately to `all`, `terrorists`, `counter_terrorists`, or `none`. A new `loadout.weapons` plan replaces the inherited plan instead of appending to it.</sup></sub> |
| 改弹药或补手雷 / Ammo and grenade refills | `loadout.ammo` 用 `inherit` 保持原设，`reserve` 无限备弹，`clip` 无限弹匣，`single_shot` 单发装填。`loadout.replenish` 只能填写有效配装中已经有的手雷，例如 `hegrenade`。<br><sub><sup>For `loadout.ammo`, use `inherit` for native ammo, `reserve` for unlimited reserve, `clip` for unlimited magazine ammo, or `single_shot` for one shot at a time. `loadout.replenish` can only list grenades already in the effective loadout, such as `hegrenade`.</sup></sub> |
| 调整爆头规则 / Headshot rules | `combat.headshots` 用 `normal` 保持原规则，`only` 限制玩家造成的非爆头伤害，`disabled` 禁用爆头伤害。`only` 不会取消所有环境伤害。<br><sub><sup>For `combat.headshots`, use `normal` for native behavior, `only` to restrict non-headshot damage dealt by players, or `disabled` to block headshot damage. `only` does not turn off all environmental damage.</sup></sub> |

想找更专门的玩法，从 [模式 Schema](../configs/schemas/modes.schema.json) 中的 `abilities`、`rules`、`visual` 查起。`triggers` 是触发时机，`recipes` 描述触发后做什么；模式是否能在当前地图运行，最终看 `fr_list next`。<br><sub><sup>For more specialized rules, look under `abilities`, `rules`, and `visual` in the [mode schema](../configs/schemas/modes.schema.json). `triggers` define when to act, and `recipes` define what to do. Use `fr_list next` to check whether the mode can run on the current map.</sup></sub>

## 给模式加中英文 / Translate mode labels

只用一种语言时，可以直接填 `name` 和 `description`，就像上面的单文件示例。要按玩家语言显示，改用 `name_key` 和 `description_key`，在 [中文](../configs/i18n/zh-CN.jsonc) 和 [英文](../configs/i18n/en.jsonc) 文件的 `messages` 里用同样的键写各自的文字，例如 `mode.example.name`。同一项不能同时写文本和键。<br><sub><sup>For a single language, use `name` and `description` as in the single-file example. To display labels in the player's language, use `name_key` and `description_key` instead. Define the same keys, such as `mode.example.name`, in `messages` in both the [Chinese](../configs/i18n/zh-CN.jsonc) and [English](../configs/i18n/en.jsonc) catalogs. Do not set both a literal and a key for the same label.</sup></sub>

找不到玩家语言中的某条消息时，插件先找 `i18n.default_language` 对应的文本，再找内置文本。自定义模式的文本键要能在默认语言中找到；改写已有提示时要保留 `{version}` 之类的占位符。<br><sub><sup>Missing player-language messages fall back to `i18n.default_language`, then to built-in text. Custom mode keys need to resolve in the default language. When editing existing messages, keep placeholders such as `{version}`.</sup></sub>

<a name="validate"></a>

## 校验并应用 / Validate and apply

在源码仓库根目录执行下列命令，把两处路径换成实际位置。校验器会一起检查主配置、旁边的 `modes/` 和指定的语言目录。只想检查玩法时，可以省略 `--i18n-dir` 和其后的路径；语言文件有意只写部分翻译时，可在带 `--i18n-dir` 的命令末尾加 `--allow-fallback`。<br><sub><sup>Run this from the source repository and replace both paths with your own. The validator checks the main file, its adjacent `modes/` directory, and the specified catalogs. Omit `--i18n-dir` and its path to check gameplay only. For intentionally partial catalogs, keep `--i18n-dir` and append `--allow-fallback`.</sup></sub>

```sh
cargo run --locked -p funrounds-core --bin validate-config -- "path/to/funrounds/funrounds.jsonc" --i18n-dir "path/to/funrounds/i18n"
```

校验通过后，把改好的文件放到服务器配置目录，在服务端控制台或 RCON 执行 `fr_reload`。重载成功后，日志设置立即生效，玩法和语言在下一回合开始时生效；重载失败则继续使用上一次有效配置。<br><sub><sup>After validation passes, put the updated files in the server's config directory and run `fr_reload` in the server console or over RCON. On success, logging changes apply immediately, while gameplay and text apply at the start of the next round. A failed reload leaves the last valid config in place.</sup></sub>

执行 `fr_list next` 检查新配置：`example eligibility=eligible` 表示能进候选池；`missing` 会在同一行列出缺少的能力。想直接试改好的模式，就用 `fr_next example` 指定下一回合。<br><sub><sup>Run `fr_list next` to inspect the new configuration: `example eligibility=eligible` means it can enter the pool; `missing` lists unavailable capabilities on the same line. To try the updated mode next, run `fr_next example`.</sup></sub>
