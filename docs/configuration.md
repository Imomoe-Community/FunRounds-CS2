# 配置指南 / Configuration Guide

先按[快速开始](quickstart.md)跑一回合，再改随包的[通用示例](../configs/funrounds.example.jsonc)。下面用同一个 `example` 模式讲清 v2 的默认值、配装和预设。已有 JSONC v1 配置时，先按[升级指南](migration.md#jsonc-v1)转换。<br><sub><sup>Play a round using the [quickstart](quickstart.md), then customize the [bundled example](../configs/funrounds.example.jsonc). This guide uses one `example` mode to explain v2 defaults, loadouts, and presets. If you already have a JSONC v1 config, follow the [upgrade guide](migration.md#jsonc-v1) first.</sup></sub>

---

<a name="files"></a>

## 该改哪个文件？ / Where do settings go?

下面的路径都相对于服务器上的 `game/csgo/addons/plugify/configs/funrounds/`。主文件必须有 `"schema_version": 2`。<br><sub><sup>Paths are relative to `game/csgo/addons/plugify/configs/funrounds/` on the server. The main file must contain `"schema_version": 2`.</sup></sub>

| 文件 / File | 放什么 / What goes here | 字段参考 / Reference |
| --- | --- | --- |
| `funrounds.jsonc` | 全局设置、共享的 `defaults`、`weapon_groups` 和独立的 `warmup`；也可以直接写 `modes`。<br><sub><sup>Global settings, shared `defaults`, `weapon_groups`, and separate `warmup` settings. Modes can also go inline.</sup></sub> | [主配置 / Main config](../configs/schemas/funrounds.schema.json) |
| `modes/*.jsonc` | 按文件管理模式。文件可以是模式数组，也可以是包含 `modes` 数组的对象。<br><sub><sup>Keep modes in separate files as arrays or as objects containing a `modes` array.</sup></sub> | [模式 / Modes](../configs/schemas/modes.schema.json) |
| `presets/*.jsonc` | 可复用的玩家设置，例如移速、配装和事件规则。<br><sub><sup>Reusable player settings such as movement speed, loadouts, and event rules.</sup></sub> | [玩家预设 / Player presets](../configs/schemas/presets.schema.json) |
| `world_presets/*.jsonc` | 可供随机抽取的全场效果，例如摩擦力或游戏时钟倍率。<br><sub><sup>Round-wide effects, such as friction or time scale, that can be drawn from a pool.</sup></sub> | [全场预设 / World presets](../configs/schemas/world_presets.schema.json) |
| `i18n/*.jsonc` | 模式名称、说明和游戏内提示。<br><sub><sup>Mode names, descriptions, and in-game messages.</sup></sub> | [语言文件 / Catalogs](../configs/schemas/i18n.schema.json) |

`$schema` 让编辑器提示字段和取值。随包提供的五份 Schema 放在 `schemas/`，路径从正在编辑的文件所在目录算起。<br><sub><sup>`$schema` lets an editor suggest fields and values. The five schemas ship in `schemas/`; write the path relative to the file being edited.</sup></sub>

## 先改一个模式 / Start with one mode

`world` 放影响整场回合的规则，`base` 放应用给玩家的设置，`teams.t` 和 `teams.ct` 用于按队补充或覆盖玩家设置。下面这份主文件可以单独使用，名称和说明用随包的语言文件。<br><sub><sup>Use `world` for round-wide rules, `base` for player settings, and `teams.t` or `teams.ct` to extend or override those settings for one team. This main file works on its own with the bundled catalogs for the name and description.</sup></sub>

```jsonc
{
  "$schema": "./schemas/funrounds.schema.json",
  "schema_version": 2,
  "defaults": {
    "base": {
      "modifiers": { "health": 120, "armor": 50 }
    }
  },
  "modes": [
    {
      "id": "example",
      "enabled": true,
      "name_key": "mode.example.name",
      "description_key": "mode.example.description",
      "base": {
        "loadout": { "clear": true, "weapons": ["famas", "p250"] },
        "modifiers": { "health": { "add": 30 } }
      },
      "teams": { "ct": { "modifiers": { "armor": 75 } } }
    }
  ]
}
```

- 玩家先应用 `defaults.base`，再应用模式的 `base`，最后应用对应队伍的设置。本例所有玩家有 150 生命，T 队有 50 护甲、CT 队有 75 护甲。<br><sub><sup>Player settings apply in this order: `defaults.base`, the mode's `base`, then the team settings. Everyone gets 150 health; Ts get 50 armor and CTs get 75.</sup></sub>
- 热身用独立的 `warmup`，不继承正式回合的 `defaults`，也不进正式回合的随机池。热身仍可复用武器组和适用的玩家预设。<br><sub><sup>Warmup has its own `warmup` section. It neither inherits live-round `defaults` nor enters the random mode pool. It can still reuse weapon groups and compatible player presets.</sup></sub>
- `id` 是 `fr_next` 使用的标识，只能用英文字母、数字、下划线和短横线。每个模式还要有 `enabled`、名称和说明。<br><sub><sup>The `id` is what you pass to `fr_next`. It can contain ASCII letters, digits, underscores, and hyphens. Each mode also needs `enabled`, a name, and a description.</sup></sub>

## 拆分模式并复用预设 / Split a mode and reuse a preset

下面三个文件一起替换上面的单文件示例。主文件留下公共设置，模式移入 `modes/`，可复用的移速设置放入 `presets/`。移走模式后从主文件删掉原条目；同一类型的 ID 不能在多个文件中重复。<br><sub><sup>The following three files replace the single-file example. Shared settings stay in the main file, the mode moves into `modes/`, and the reusable speed setting goes into `presets/`. Remove the inline mode entry when moving it. IDs must be unique across files of the same kind.</sup></sub>

**`funrounds.jsonc`**

```jsonc
{
  "$schema": "./schemas/funrounds.schema.json",
  "schema_version": 2,
  "i18n": { "default_language": "zh-CN" },
  "weapon_groups": { "primary_options": ["famas", "galilar"] },
  "defaults": {
    "base": {
      "loadout": { "clear": true },
      "modifiers": { "health": 120, "armor": 50 }
    }
  }
}
```

**`presets/01-example.jsonc`**

```jsonc
{
  "$schema": "../schemas/presets.schema.json",
  "presets": {
    "example_speed": { "modifiers": { "speed": 1.1 } }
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
      "base": {
        "include": ["example_speed"],
        "loadout": { "weapons": ["@primary_options", "p250"] }
      }
    }
  ]
}
```

`base.include` 按 ID 引用玩家预设；这里给玩家 1.1 倍移速。武器简写按物品栏选取：主武器从 `@primary_options` 引用的组里抽，副武器固定为 `p250`。物品 ID 不带 `weapon_` 前缀。<br><sub><sup>`base.include` refers to player presets by ID; this gives players 1.1× movement speed. The loadout shorthand picks by slot: a primary from the group referenced by `@primary_options` and a fixed `p250` secondary. Omit the `weapon_` prefix from item IDs.</sup></sub>

要让整个回合共用一个随机效果，可在 `world_presets/` 中定义全场预设，然后在模式的 `world.mutators.entries` 里用 `{"world_preset": "preset_id"}` 引用。只想改某个模式的固定场地规则，直接写在该模式的 `world`。<br><sub><sup>For a random effect shared by the whole round, define a world preset in `world_presets/` and reference it in the mode's `world.mutators.entries` as `{"world_preset": "preset_id"}`. For a fixed round-wide rule, set it directly in the mode's `world`.</sup></sub>

### 每次出生重新抽配装 / Redraw equipment on each spawn

把拆分示例中的 `base.loadout.weapons` 数组换成下面的对象。若省略 `draw`，默认 `shared`（同一抽取组和方案在回合内共用结果）；也可以选 `per_player`（每人一次）或 `per_spawn`（每次出生重新抽）。<br><sub><sup>Replace the `base.loadout.weapons` array in the split example with this object. If you omit `draw`, it defaults to `shared` (the same draw group and plan share a result for the round). Use `per_player` to draw once per player or `per_spawn` to redraw on every spawn.</sup></sub>

```jsonc
{
  "give": ["p250"],
  "pick": [{ "from": "@primary_options", "count": 1 }],
  "draw": "per_spawn"
}
```

## 常用字段怎么选 / Common settings

下表中的路径相对于模式。如果要给所有正式回合共用，放在主文件的 `defaults` 对应位置。<br><sub><sup>Paths below are relative to a mode. To share them across live modes, use the matching fields in the main file's `defaults`.</sup></sub>

| 想改什么 / Goal | 字段和取值 / Fields and values |
| --- | --- |
| 出生属性、移速、重力 / Spawn stats, speed, and gravity | `base.modifiers` 下的 `health`、`armor`、`speed` 和 `gravity` 可直接设值；`{"add": 30}` 表示在当前值上加 30。移速与重力是倍率，例如 `1.1` 表示 110%。<br><sub><sup>Set `health`, `armor`, `speed`, or `gravity` under `base.modifiers`. An object such as `{"add": 30}` adds 30 to the current value. Speed and gravity are multipliers: `1.1` means 110%.</sup></sub> |
| 出生时清空装备或更换配装 / Clear or replace equipment | `base.loadout.clear: true` 在出生时清空原装备；要替换继承的武器方案，在新的 `weapons` 旁写 `"weapons_policy": "replace"`。只改一队时，把同样的字段放进 `teams.t.loadout` 或 `teams.ct.loadout`。<br><sub><sup>Set `base.loadout.clear: true` to clear existing equipment on spawn. To replace an inherited weapons plan, use `"weapons_policy": "replace"` alongside the new `weapons`. Use `teams.t.loadout` or `teams.ct.loadout` to change one team only.</sup></sub> |
| 弹药或手雷补充 / Ammo and grenade refills | `base.loadout.ammo` 支持 `inherit`（原设）、`reserve`（无限备弹）、`clip`（无限弹匣）、`single_shot`（单发装填）。`replenish` 中的手雷应已在有效配装里。<br><sub><sup>`base.loadout.ammo` supports `inherit` (native), `reserve` (unlimited reserve), `clip` (unlimited magazine), and `single_shot` (one shot at a time). Grenades in `replenish` should already be in the effective loadout.</sup></sub> |
| 开启能力、事件效果或个人选择 / Abilities, event effects, and player choices | 在 `base.mechanisms` 找连跳、抓钩等能力，`base.rules` 用 `when` 和 `do` 连接事件与效果；`grants` 用来指定哪些玩家获得预设或从候选中选择。<br><sub><sup>Find abilities such as bunnyhopping and grappling in `base.mechanisms`. Use `when` and `do` in `base.rules` to connect events to effects. Use `grants` to give presets or a choice of options to selected players.</sup></sub> |

## 给模式加中英文 / Translate mode labels

示例的 `name_key` 和 `description_key` 已在[中文](../configs/i18n/zh-CN.jsonc)和[英文](../configs/i18n/en.jsonc)的 `messages` 里定义。为自定义模式加翻译时，在各语言文件中用相同的键写不同语言的文字。可以直接写 `name` 或 `description`；同一项同时写文本和键时，直接写的文本优先。<br><sub><sup>The example's `name_key` and `description_key` are already defined in `messages` in the [Chinese](../configs/i18n/zh-CN.jsonc) and [English](../configs/i18n/en.jsonc) catalogs. For your own mode, use the same keys in each catalog with translations. You can also supply literal `name` or `description` values; if a literal and a key are both present, the literal wins.</sup></sub>

找不到玩家语言中的某条消息时，插件先找 `i18n.default_language` 的文本，再找内置文本。自定义文本键要能在默认语言中找到；改写已有提示时保留 `{version}` 等占位符。<br><sub><sup>Missing player-language messages fall back to `i18n.default_language`, then to built-in text. Custom keys need to resolve in the default language. Keep placeholders such as `{version}` when editing existing messages.</sup></sub>

<a name="validate"></a>

## 校验并应用 / Validate and apply

在源码仓库根目录执行下列命令，把两处路径换成实际位置。校验器会读取主文件和同级的 `modes/`、`presets/`、`world_presets/`，并检查指定的语言目录。只检查玩法时可省略 `--i18n-dir` 及路径；语言文件有意只写部分翻译时，保留 `--i18n-dir`，在末尾加 `--allow-fallback`。<br><sub><sup>Run this from the source repository and replace both paths with your own. The validator reads the main file and adjacent `modes/`, `presets/`, and `world_presets/`, then checks the selected catalogs. Omit `--i18n-dir` and its path to check gameplay only. For intentionally partial catalogs, keep `--i18n-dir` and append `--allow-fallback`.</sup></sub>

```sh
cargo run --locked -p funrounds-core --bin validate-config -- "path/to/funrounds/funrounds.jsonc" --i18n-dir "path/to/funrounds/i18n"
```

校验通过后，把改好的文件放到服务器配置目录，在服务端控制台或 RCON 执行 `fr_reload`。重载成功后，日志设置立即生效，玩法和语言在下一回合开始时生效；重载失败则继续使用上一次有效配置。<br><sub><sup>Once validation passes, put the updated files in the server's config directory and run `fr_reload` in the server console or over RCON. Logging changes take effect immediately; gameplay and text changes apply at the start of the next round. A failed reload leaves the last valid config in place.</sup></sub>

执行 `fr_list next` 检查新配置：`example eligibility=eligible` 表示可以进候选池；`missing` 后面会列出缺少的能力。用 `fr_next example` 可直接指定下一回合试跑。<br><sub><sup>Use `fr_list next` to inspect the new config: `example eligibility=eligible` means the mode can enter the pool, while `missing` lists unavailable capabilities. Use `fr_next example` to try it in the next round.</sup></sub>
